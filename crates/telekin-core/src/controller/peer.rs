//! WebRTC Offerer 控制端引擎（基于 `webrtc-rs` 0.12）。
//!
//! 职责：
//! - 注册与 `telekin-host/src/rtc.rs` 对齐的 H.264 编解码配置与 Opus 48kHz/2ch 音轨；
//! - 创建 2 条 `recvonly` 音视频 Transceiver 与 5 条协议标准 DataChannel
//!   (`pointer` / `control` / `media_raw` / `media_key` / `file_transfer`)；
//! - 完成 Offer/Answer 协商、ICE Restart 与远端描述前到达的 Trickle ICE 候选缓存回放；
//! - 接收视频 RTP 轨（经 `H264RtpDepacketizer` 解包、陈旧非关键帧丢弃与 RTCP PLI 恢复）与音频 RTP 轨；
//! - 处理 `control` / `pointer` / `media_raw` / `media_key` 下行事件、1 秒周期 `PingControl` RTT 与统计上报，
//!   以及背压流控的二进制分片文件传输。

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as SyncMutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use telekin_protocol::{
    BuiltinAgentTaskRequest, CONTROL_CHANNEL_LABEL, ChromaSubsampling, ClipboardSource,
    ColorDepth, ControlChunkAssembler, ControlMessage, CursorShapeKind, FILE_CHANNEL_LABEL,
    encode_control_message_frames,
    FileConflictPolicy, IceServerConfig, MEDIA_CHANNEL_LABEL, MEDIA_KEYFRAME_CHANNEL_LABEL,
    MIC_UPLINK_CHANNEL_LABEL, MIC_UPLINK_MAX_FRAME_BYTES, MouseButtonKind,
    POINTER_CHANNEL_LABEL, PointerMessage, TouchEventPhase, TouchPoint, VideoCodec,
    clamp_normalized_coord, sanitize_touch_points,
};
use tokio::sync::{Mutex, Notify, mpsc, oneshot, watch};
use tracing::{debug, info, warn};
use uuid::Uuid;
use webrtc::api::APIBuilder;
use webrtc::api::interceptor_registry::register_default_interceptors;
use webrtc::api::media_engine::{MIME_TYPE_H264, MIME_TYPE_OPUS, MediaEngine};
use webrtc::api::setting_engine::SettingEngine;
use webrtc::data_channel::RTCDataChannel;
use webrtc::data_channel::data_channel_init::RTCDataChannelInit;
use webrtc::data_channel::data_channel_message::DataChannelMessage;
use webrtc::data_channel::data_channel_state::RTCDataChannelState;
use webrtc::ice_transport::ice_candidate::RTCIceCandidateInit;
use webrtc::ice_transport::ice_server::RTCIceServer;
use webrtc::interceptor::registry::Registry;
use webrtc::peer_connection::RTCPeerConnection;
use webrtc::peer_connection::configuration::RTCConfiguration;
use webrtc::peer_connection::offer_answer_options::RTCOfferOptions;
use webrtc::peer_connection::peer_connection_state::RTCPeerConnectionState;
use webrtc::peer_connection::sdp::session_description::RTCSessionDescription;
use webrtc::rtcp::payload_feedbacks::picture_loss_indication::PictureLossIndication;
use webrtc::rtp_transceiver::RTCPFeedback;
use webrtc::rtp_transceiver::RTCRtpTransceiverInit;
use webrtc::rtp_transceiver::rtp_codec::{
    RTCRtpCodecCapability, RTCRtpCodecParameters, RTPCodecType,
};
use webrtc::rtp_transceiver::rtp_transceiver_direction::RTCRtpTransceiverDirection;

use crate::error::{CoreError, CoreResult};
use crate::input::{InputEncoder, encode_file_chunk_packet};
use crate::media::{
    H264RtpDepacketizer, MediaFrameAssembler, OpusRtpState, STALE_NON_KEYFRAME_THRESHOLD,
    extract_opus_rtp_packet,
};
use crate::types::{
    ClipboardSnapshot, ConsentSnapshot, CoreListener, CursorSnapshot, FileTransferSnapshot,
    FileTransferStatus, SessionStats, StreamOptions, VideoConfig,
};

const POINTER_MAX_BUFFERED_BYTES: usize = 8 * 1024;
const POINTER_LOW_WATER_BYTES: usize = 4 * 1024;
const POINTER_BACKPRESSURE_FALLBACK: Duration = Duration::from_millis(16);
const FILE_CHUNK_SIZE_BYTES: usize = 32 * 1024;
const FILE_HIGH_WATER_BYTES: usize = 512 * 1024;
const FILE_LOW_WATER_BYTES: usize = 128 * 1024;
const FILE_OFFER_TIMEOUT: Duration = Duration::from_secs(15);
const FILE_PROGRESS_INTERVAL: Duration = Duration::from_millis(80);
const PLI_MIN_INTERVAL: Duration = Duration::from_millis(800);

/// 远端 SDP Answer 就绪标志与前置 Trickle ICE 候选缓存，统一由单个互斥锁保护以消除 TOCTOU 竞态。
#[derive(Default)]
struct RemoteIceState {
    remote_desc_ready: bool,
    pending: Vec<RTCIceCandidateInit>,
}

/// 面向低延迟 `pointer` 通道的“最新值覆盖 + 增量累加”合并槽位。
///
/// 在 SCTP 发送缓冲区高于水位时绝不丢帧，而是持续合并最新状态并在缓冲回落后按固定顺序刷出：
/// `abs` -> `rel` -> `wheel` -> `touch_move`。
#[derive(Debug, Default)]
pub(crate) struct PendingPointerSlot {
    pub(crate) abs: Option<(f64, f64, u32)>,
    pub(crate) rel: Option<(f64, f64, u32)>,
    pub(crate) wheel: Option<(f64, f64)>,
    pub(crate) touch_move: Option<(Vec<TouchPoint>, u32)>,
}

impl PendingPointerSlot {
    /// 写入最新绝对光标位置，同时清除早于该绝对定位的相对位移增量。
    pub(crate) fn push_abs(&mut self, x: f64, y: f64, seq: u32) {
        self.abs = Some((clamp_normalized_coord(x), clamp_normalized_coord(y), seq));
        self.rel = None;
    }

    /// 累加相对光标位移并保留最新序号；忽略非有限值或 `(0, 0)`，且不清除已有的绝对位置。
    pub(crate) fn push_rel(&mut self, dx: f64, dy: f64, seq: u32) -> bool {
        if !dx.is_finite() || !dy.is_finite() || (dx == 0.0 && dy == 0.0) {
            return false;
        }
        match &mut self.rel {
            Some((acc_x, acc_y, latest_seq)) => {
                let next_x = *acc_x + dx;
                let next_y = *acc_y + dy;
                if next_x.is_finite() && next_y.is_finite() {
                    *acc_x = next_x;
                    *acc_y = next_y;
                    *latest_seq = seq;
                }
            }
            None => {
                self.rel = Some((dx, dy, seq));
            }
        }
        true
    }

    /// 累加有限鼠标滚轮位移（非有限分量归零，全零忽略）。
    pub(crate) fn push_wheel(&mut self, dx: f64, dy: f64) -> bool {
        let dx = if dx.is_finite() { dx } else { 0.0 };
        let dy = if dy.is_finite() { dy } else { 0.0 };
        if dx == 0.0 && dy == 0.0 {
            return false;
        }
        match &mut self.wheel {
            Some((acc_x, acc_y)) => {
                let next_x = *acc_x + dx;
                let next_y = *acc_y + dy;
                if next_x.is_finite() && next_y.is_finite() {
                    *acc_x = next_x;
                    *acc_y = next_y;
                }
            }
            None => {
                self.wheel = Some((dx, dy));
            }
        }
        true
    }

    /// 替换为最新清洗后的多点触控移动帧与序号。
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn push_touch_move(&mut self, points: &[TouchPoint], seq: u32) -> bool {
        let sanitized = sanitize_touch_points(points);
        self.push_touch_move_sanitized(sanitized, seq)
    }

    pub(crate) fn push_touch_move_sanitized(
        &mut self,
        sanitized: Vec<TouchPoint>,
        seq: u32,
    ) -> bool {
        if sanitized.is_empty() {
            return false;
        }
        self.touch_move = Some((sanitized, seq));
        true
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.abs.is_none()
            && self.rel.is_none()
            && self.wheel.is_none()
            && self.touch_move.is_none()
    }

    /// 按固定顺序 `abs` -> `rel` -> `wheel` -> `touch_move` 取出下一条待发送 JSON。
    pub(crate) fn take_next_encoded(&mut self) -> Option<String> {
        if let Some((x, y, seq)) = self.abs.take() {
            return Some(InputEncoder::encode_mouse_move_with_seq(x, y, seq));
        }
        if let Some((dx, dy, seq)) = self.rel.take()
            && let Some(encoded) = InputEncoder::encode_mouse_move_relative_with_seq(dx, dy, seq)
        {
            return Some(encoded);
        }
        if let Some((dx, dy)) = self.wheel.take()
            && (dx != 0.0 || dy != 0.0)
        {
            return Some(InputEncoder::encode_mouse_wheel_values(dx, dy));
        }
        if let Some((points, seq)) = self.touch_move.take()
            && let Some(encoded) = InputEncoder::encode_touch_move_with_seq(points, seq)
        {
            return Some(encoded);
        }
        None
    }
}

/// `ControllerPeer` 向上层 `TelekinCoreClient` 上报的内部控制事件。
#[derive(Debug, Clone)]
pub enum PeerInternalEvent {
    LocalIceCandidate {
        session_id: String,
        candidate: String,
        sdp_mid: Option<String>,
        sdp_mline_index: Option<u16>,
    },
    ConnectionStateChanged(RTCPeerConnectionState),
    DataChannelReady,
    ConsentStateChanged(ConsentSnapshot),
}

#[derive(Debug, Clone, Default)]
struct HostTelemetryCache {
    capture_fps: f32,
    encode_fps: f32,
    encoder: String,
    width: u32,
    height: u32,
    audio_active: bool,
}

#[derive(Default)]
struct PeerStatsState {
    video_frames: AtomicU64,
    video_bytes: AtomicU64,
    packets_lost: AtomicU64,
    video_width: AtomicU32,
    video_height: AtomicU32,
    rtt_ms: SyncMutex<Option<u32>>,
    telemetry: SyncMutex<HostTelemetryCache>,
}

enum FileOfferOutcome {
    Accepted { offset: u64 },
    Finished,
    Cancelled,
}

struct ActiveFileTransfer {
    snapshot: FileTransferSnapshot,
    cancel_flag: Arc<AtomicBool>,
    offer_tx: Option<oneshot::Sender<FileOfferOutcome>>,
}

#[derive(Default)]
struct FileTransferRegistry {
    items: SyncMutex<HashMap<String, ActiveFileTransfer>>,
}

impl FileTransferRegistry {
    fn insert_offering(
        &self,
        transfer_id: String,
        file_name: String,
        file_size: u64,
        offer_tx: oneshot::Sender<FileOfferOutcome>,
    ) -> (FileTransferSnapshot, Arc<AtomicBool>) {
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let snapshot = FileTransferSnapshot {
            transfer_id: transfer_id.clone(),
            file_name,
            file_size,
            bytes_sent: 0,
            status: FileTransferStatus::Offering,
            error: None,
        };
        let mut guard = self.items.lock().unwrap_or_else(|e| e.into_inner());
        guard.insert(
            transfer_id,
            ActiveFileTransfer {
                snapshot: snapshot.clone(),
                cancel_flag: Arc::clone(&cancel_flag),
                offer_tx: Some(offer_tx),
            },
        );
        (snapshot, cancel_flag)
    }

    fn on_accept(&self, transfer_id: &str, offset: u64) -> Option<FileTransferSnapshot> {
        let mut guard = self.items.lock().unwrap_or_else(|e| e.into_inner());
        let entry = guard.get_mut(transfer_id)?;
        if matches!(
            entry.snapshot.status,
            FileTransferStatus::Cancelled
                | FileTransferStatus::Completed
                | FileTransferStatus::Skipped
                | FileTransferStatus::Error
        ) {
            return None;
        }
        entry.snapshot.bytes_sent = offset.min(entry.snapshot.file_size);
        entry.snapshot.status = FileTransferStatus::Transferring;
        if let Some(tx) = entry.offer_tx.take() {
            let _ = tx.send(FileOfferOutcome::Accepted { offset });
        }
        Some(entry.snapshot.clone())
    }

    fn on_paused(&self, transfer_id: &str, offset: u64) -> Option<FileTransferSnapshot> {
        let mut guard = self.items.lock().unwrap_or_else(|e| e.into_inner());
        let entry = guard.get_mut(transfer_id)?;
        entry.snapshot.bytes_sent = offset.min(entry.snapshot.file_size);
        entry.snapshot.status = FileTransferStatus::Paused;
        entry.cancel_flag.store(true, Ordering::Release);
        Some(entry.snapshot.clone())
    }

    fn on_complete(
        &self,
        transfer_id: &str,
        bytes_written: u64,
        skipped: bool,
    ) -> Option<FileTransferSnapshot> {
        let mut guard = self.items.lock().unwrap_or_else(|e| e.into_inner());
        let entry = guard.get_mut(transfer_id)?;
        if entry.snapshot.status == FileTransferStatus::Cancelled {
            return None;
        }
        entry.snapshot.status = if skipped {
            FileTransferStatus::Skipped
        } else {
            FileTransferStatus::Completed
        };
        if !skipped {
            entry.snapshot.bytes_sent = entry.snapshot.bytes_sent.max(bytes_written);
        }
        if let Some(tx) = entry.offer_tx.take() {
            let _ = tx.send(FileOfferOutcome::Finished);
        }
        Some(entry.snapshot.clone())
    }

    fn on_error(&self, transfer_id: &str, reason: String) -> Option<FileTransferSnapshot> {
        let mut guard = self.items.lock().unwrap_or_else(|e| e.into_inner());
        let entry = guard.get_mut(transfer_id)?;
        if entry.snapshot.status == FileTransferStatus::Cancelled {
            return None;
        }
        entry.snapshot.status = FileTransferStatus::Error;
        entry.snapshot.error = Some(reason.clone());
        entry.cancel_flag.store(true, Ordering::Release);
        if let Some(tx) = entry.offer_tx.take() {
            let _ = tx.send(FileOfferOutcome::Finished);
        }
        Some(entry.snapshot.clone())
    }

    fn cancel(&self, transfer_id: &str) -> Option<FileTransferSnapshot> {
        let mut guard = self.items.lock().unwrap_or_else(|e| e.into_inner());
        let entry = guard.get_mut(transfer_id)?;
        if matches!(
            entry.snapshot.status,
            FileTransferStatus::Completed
                | FileTransferStatus::Skipped
                | FileTransferStatus::Cancelled
                | FileTransferStatus::Error
        ) {
            return None;
        }
        entry.snapshot.status = FileTransferStatus::Cancelled;
        entry.cancel_flag.store(true, Ordering::Release);
        if let Some(tx) = entry.offer_tx.take() {
            let _ = tx.send(FileOfferOutcome::Cancelled);
        }
        Some(entry.snapshot.clone())
    }

    fn update_progress(&self, transfer_id: &str, bytes_sent: u64) -> Option<FileTransferSnapshot> {
        let mut guard = self.items.lock().unwrap_or_else(|e| e.into_inner());
        let entry = guard.get_mut(transfer_id)?;
        if entry.snapshot.status != FileTransferStatus::Transferring {
            return None;
        }
        entry.snapshot.bytes_sent = bytes_sent.min(entry.snapshot.file_size);
        Some(entry.snapshot.clone())
    }

    fn cancel_all(&self) -> Vec<FileTransferSnapshot> {
        let mut guard = self.items.lock().unwrap_or_else(|e| e.into_inner());
        let mut out = Vec::new();
        for entry in guard.values_mut() {
            if matches!(
                entry.snapshot.status,
                FileTransferStatus::Offering
                    | FileTransferStatus::Transferring
                    | FileTransferStatus::Paused
            ) {
                entry.snapshot.status = FileTransferStatus::Cancelled;
                entry.cancel_flag.store(true, Ordering::Release);
                if let Some(tx) = entry.offer_tx.take() {
                    let _ = tx.send(FileOfferOutcome::Cancelled);
                }
                out.push(entry.snapshot.clone());
            }
        }
        out
    }
}

/// 控制端 WebRTC Offerer 连接实例。
/// ICE Restart 期间缓存的本地候选列表。
type RestartCandidateBuffer = Arc<SyncMutex<Option<Vec<(String, Option<String>, Option<u16>)>>>>;

pub struct ControllerPeer {
    session_id: String,
    pc: Arc<RTCPeerConnection>,
    pointer_dc: Arc<RTCDataChannel>,
    control_dc: Arc<RTCDataChannel>,
    media_dc: Arc<RTCDataChannel>,
    media_key_dc: Arc<RTCDataChannel>,
    file_dc: Arc<RTCDataChannel>,
    mic_dc: Arc<RTCDataChannel>,
    input: Arc<InputEncoder>,
    listener: Arc<dyn CoreListener>,
    remote_ice: Arc<Mutex<RemoteIceState>>,
    /// ICE Restart 期间暂存本地候选，确保新 Offer 先于对应候选发出。
    restart_candidate_buffer: RestartCandidateBuffer,
    restart_in_progress: Arc<AtomicBool>,
    control_tx: SyncMutex<mpsc::UnboundedSender<String>>,
    pli_notify: Arc<Notify>,
    pointer_slot: Arc<SyncMutex<PendingPointerSlot>>,
    pointer_notify: Arc<Notify>,
    video_ssrc: Arc<AtomicU32>,
    stats_state: Arc<PeerStatsState>,
    clipboard_seq: Arc<AtomicU64>,
    file_transfers: Arc<FileTransferRegistry>,
    stats_loop_started: AtomicBool,
    closed: Arc<AtomicBool>,
    shutdown_tx: watch::Sender<bool>,
    shutdown_rx: watch::Receiver<bool>,
}

impl ControllerPeer {
    /// 创建 WebRTC Offerer PeerConnection、2 条 `recvonly` 音视频 Transceiver 与全部 5 条 DataChannel。
    pub async fn new(
        session_id: String,
        ice_servers: Vec<IceServerConfig>,
        listener: Arc<dyn CoreListener>,
        peer_events_tx: mpsc::UnboundedSender<PeerInternalEvent>,
    ) -> CoreResult<Self> {
        let mut media_engine = MediaEngine::default();

        let video_rtcp_feedback = vec![
            RTCPFeedback {
                typ: "goog-remb".to_owned(),
                parameter: String::new(),
            },
            RTCPFeedback {
                typ: "ccm".to_owned(),
                parameter: "fir".to_owned(),
            },
            RTCPFeedback {
                typ: "nack".to_owned(),
                parameter: String::new(),
            },
            RTCPFeedback {
                typ: "nack".to_owned(),
                parameter: "pli".to_owned(),
            },
        ];

        // 与 `telekin-host/src/rtc.rs` 对齐 H.264 profiles，并额外涵盖 64001f High Profile。
        for (payload_type, profile) in [
            (102, "42e01f"),
            (106, "42001f"),
            (108, "4d001f"),
            (112, "640c1f"),
            (114, "64001f"),
        ] {
            media_engine
                .register_codec(
                    RTCRtpCodecParameters {
                        capability: RTCRtpCodecCapability {
                            mime_type: MIME_TYPE_H264.to_owned(),
                            clock_rate: 90000,
                            channels: 0,
                            sdp_fmtp_line: format!(
                                "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id={profile}"
                            ),
                            rtcp_feedback: video_rtcp_feedback.clone(),
                        },
                        payload_type,
                        ..Default::default()
                    },
                    RTPCodecType::Video,
                )
                .map_err(|err| CoreError::WebRtc(format!("注册 H.264 编解码器失败: {err}")))?;
        }

        media_engine
            .register_codec(
                RTCRtpCodecParameters {
                    capability: RTCRtpCodecCapability {
                        mime_type: MIME_TYPE_OPUS.to_owned(),
                        clock_rate: 48000,
                        channels: 2,
                        sdp_fmtp_line: "minptime=10;useinbandfec=1".to_owned(),
                        rtcp_feedback: vec![],
                    },
                    payload_type: 111,
                    ..Default::default()
                },
                RTPCodecType::Audio,
            )
            .map_err(|err| CoreError::WebRtc(format!("注册 Opus 编解码器失败: {err}")))?;

        let mut registry = Registry::new();
        registry = register_default_interceptors(registry, &mut media_engine)
            .map_err(|err| CoreError::WebRtc(format!("注册 WebRTC 拦截器失败: {err}")))?;

        // 过滤代理/虚拟网卡及 Fake-IP，启用 IPv4 + IPv6 UDP 收集。
        let mut setting_engine = SettingEngine::default();
        crate::net::configure_ice_setting_engine(&mut setting_engine);

        let api = APIBuilder::new()
            .with_setting_engine(setting_engine)
            .with_media_engine(media_engine)
            .with_interceptor_registry(registry)
            .build();

        let rtc_ice_servers: Vec<RTCIceServer> = ice_servers
            .into_iter()
            .map(|s| RTCIceServer {
                urls: s.urls,
                username: s.username.unwrap_or_default(),
                credential: s.credential.unwrap_or_default(),
            })
            .collect();

        let pc = Arc::new(
            api.new_peer_connection(RTCConfiguration {
                ice_servers: rtc_ice_servers,
                ..Default::default()
            })
            .await
            .map_err(|err| CoreError::WebRtc(format!("创建 RTCPeerConnection 失败: {err}")))?,
        );

        // 显式添加 2 条仅接收音视频 Transceiver，使 Offer SDP 携带视频与音频 m-line。
        pc.add_transceiver_from_kind(
            RTPCodecType::Video,
            Some(RTCRtpTransceiverInit {
                direction: RTCRtpTransceiverDirection::Recvonly,
                send_encodings: Vec::new(),
            }),
        )
        .await
        .map_err(|err| CoreError::WebRtc(format!("添加视频 recvonly transceiver 失败: {err}")))?;

        pc.add_transceiver_from_kind(
            RTPCodecType::Audio,
            Some(RTCRtpTransceiverInit {
                direction: RTCRtpTransceiverDirection::Recvonly,
                send_encodings: Vec::new(),
            }),
        )
        .await
        .map_err(|err| CoreError::WebRtc(format!("添加音频 recvonly transceiver 失败: {err}")))?;

        // 创建全部 5 条协议标准 DataChannel（精确匹配 label 与可靠性参数）。
        let pointer_dc = pc
            .create_data_channel(
                POINTER_CHANNEL_LABEL,
                Some(RTCDataChannelInit {
                    ordered: Some(false),
                    max_retransmits: Some(0),
                    ..Default::default()
                }),
            )
            .await
            .map_err(|err| CoreError::WebRtc(format!("创建 pointer 通道失败: {err}")))?;

        let control_dc = pc
            .create_data_channel(
                CONTROL_CHANNEL_LABEL,
                Some(RTCDataChannelInit {
                    ordered: Some(true),
                    ..Default::default()
                }),
            )
            .await
            .map_err(|err| CoreError::WebRtc(format!("创建 control 通道失败: {err}")))?;

        let media_dc = pc
            .create_data_channel(
                MEDIA_CHANNEL_LABEL,
                Some(RTCDataChannelInit {
                    ordered: Some(false),
                    max_retransmits: Some(2),
                    ..Default::default()
                }),
            )
            .await
            .map_err(|err| CoreError::WebRtc(format!("创建 media_raw 通道失败: {err}")))?;

        let media_key_dc = pc
            .create_data_channel(
                MEDIA_KEYFRAME_CHANNEL_LABEL,
                Some(RTCDataChannelInit {
                    ordered: Some(true),
                    ..Default::default()
                }),
            )
            .await
            .map_err(|err| CoreError::WebRtc(format!("创建 media_key 通道失败: {err}")))?;

        let file_dc = pc
            .create_data_channel(
                FILE_CHANNEL_LABEL,
                Some(RTCDataChannelInit {
                    ordered: Some(true),
                    ..Default::default()
                }),
            )
            .await
            .map_err(|err| CoreError::WebRtc(format!("创建 file_transfer 通道失败: {err}")))?;

        let mic_dc = pc
            .create_data_channel(
                MIC_UPLINK_CHANNEL_LABEL,
                Some(RTCDataChannelInit {
                    ordered: Some(false),
                    max_retransmits: Some(0),
                    ..Default::default()
                }),
            )
            .await
            .map_err(|err| CoreError::WebRtc(format!("创建 mic_up 通道失败: {err}")))?;

        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let input = Arc::new(InputEncoder::new());
        let remote_ice = Arc::new(Mutex::new(RemoteIceState::default()));
        let restart_candidate_buffer: RestartCandidateBuffer =
            Arc::new(SyncMutex::new(None));
        let restart_in_progress = Arc::new(AtomicBool::new(false));
        let (control_tx, control_rx) = mpsc::unbounded_channel::<String>();
        let pli_notify = Arc::new(Notify::new());
        let pointer_slot = Arc::new(SyncMutex::new(PendingPointerSlot::default()));
        let pointer_notify = Arc::new(Notify::new());
        let pointer_open_notify = Arc::new(Notify::new());
        let pointer_buffered_low_notify = Arc::new(Notify::new());
        let video_ssrc = Arc::new(AtomicU32::new(0));
        let stats_state = Arc::new(PeerStatsState::default());
        let cursor_state = Arc::new(SyncMutex::new(CursorSnapshot {
            x: 0.0,
            y: 0.0,
            shape: CursorShapeKind::Default,
            visible: true,
        }));
        let clipboard_seq = Arc::new(AtomicU64::new(0));
        let file_transfers = Arc::new(FileTransferRegistry::default());
        let closed = Arc::new(AtomicBool::new(false));

        // 为 pointer 通道配置背压低水位唤醒通知，确保拥塞时合并最新状态而非丢帧。
        pointer_dc
            .set_buffered_amount_low_threshold(POINTER_LOW_WATER_BYTES)
            .await;
        {
            let low_notify = Arc::clone(&pointer_buffered_low_notify);
            pointer_dc
                .on_buffered_amount_low(Box::new(move || {
                    let low_notify = Arc::clone(&low_notify);
                    Box::pin(async move {
                        low_notify.notify_one();
                    })
                }))
                .await;
        }
        {
            let open_notify = Arc::clone(&pointer_open_notify);
            let data_notify = Arc::clone(&pointer_notify);
            pointer_dc.on_open(Box::new(move || {
                let open_notify = Arc::clone(&open_notify);
                let data_notify = Arc::clone(&data_notify);
                Box::pin(async move {
                    open_notify.notify_one();
                    data_notify.notify_one();
                })
            }));
        }

        // 启动单一消费者 FIFO control_writer（不持有 Arc<ControllerPeer>，避免循环引用）。
        {
            let control_dc_ref = Arc::clone(&control_dc);
            let pc_weak = Arc::downgrade(&pc);
            let video_ssrc_ref = Arc::clone(&video_ssrc);
            let listener_ref = Arc::clone(&listener);
            let closed_ref = Arc::clone(&closed);
            let sd_rx = shutdown_rx.clone();
            let pli_notify_ref = Arc::clone(&pli_notify);
            tokio::spawn(run_control_writer(
                control_dc_ref,
                pc_weak,
                video_ssrc_ref,
                listener_ref,
                closed_ref,
                sd_rx,
                control_rx,
                pli_notify_ref,
            ));
        }

        // 启动单一消费者最新值合并 pointer_writer（不持有 Arc<ControllerPeer>，避免循环引用）。
        {
            let pointer_dc_ref = Arc::clone(&pointer_dc);
            let pointer_slot_ref = Arc::clone(&pointer_slot);
            let pointer_notify_ref = Arc::clone(&pointer_notify);
            let pointer_open_ref = Arc::clone(&pointer_open_notify);
            let pointer_low_ref = Arc::clone(&pointer_buffered_low_notify);
            let closed_ref = Arc::clone(&closed);
            let sd_rx = shutdown_rx.clone();
            tokio::spawn(run_pointer_writer(
                pointer_dc_ref,
                pointer_slot_ref,
                pointer_notify_ref,
                pointer_open_ref,
                pointer_low_ref,
                closed_ref,
                sd_rx,
            ));
        }

        // 1. 转发本地 Trickle ICE 候选。
        {
            let sid = session_id.clone();
            let ev_tx = peer_events_tx.clone();
            let closed_ref = Arc::clone(&closed);
            let restart_buffer_ref = Arc::clone(&restart_candidate_buffer);
            pc.on_ice_candidate(Box::new(move |candidate| {
                let sid = sid.clone();
                let ev_tx = ev_tx.clone();
                let closed_ref = Arc::clone(&closed_ref);
                let restart_buffer_ref = Arc::clone(&restart_buffer_ref);
                Box::pin(async move {
                    if closed_ref.load(Ordering::Acquire) {
                        return;
                    }
                    if let Some(c) = candidate
                        && let Ok(json) = c.to_json()
                        && !json.candidate.is_empty()
                    {
                        {
                            let mut buffer = restart_buffer_ref
                                .lock()
                                .unwrap_or_else(|err| err.into_inner());
                            if let Some(buffered) = buffer.as_mut() {
                                buffered.push((
                                    json.candidate,
                                    json.sdp_mid,
                                    json.sdp_mline_index,
                                ));
                                return;
                            }
                        }
                        let _ = ev_tx.send(PeerInternalEvent::LocalIceCandidate {
                            session_id: sid,
                            candidate: json.candidate,
                            sdp_mid: json.sdp_mid,
                            sdp_mline_index: json.sdp_mline_index,
                        });
                    }
                })
            }));
        }

        // 2. 监听 PeerConnection 状态变更。
        {
            let sid = session_id.clone();
            let ev_tx = peer_events_tx.clone();
            let closed_ref = Arc::clone(&closed);
            pc.on_peer_connection_state_change(Box::new(move |state| {
                let sid = sid.clone();
                let ev_tx = ev_tx.clone();
                let closed_ref = Arc::clone(&closed_ref);
                Box::pin(async move {
                    info!(session_id = %sid, state = ?state, "控制端 WebRTC 连接状态变更");
                    if closed_ref.load(Ordering::Acquire) {
                        return;
                    }
                    let _ = ev_tx.send(PeerInternalEvent::ConnectionStateChanged(state));
                })
            }));
        }

        // 3. 绑定远端视频 (H.264) 与音频 (Opus) RTP Track 读取任务。
        {
            let pc_weak = Arc::downgrade(&pc);
            let control_weak = Arc::downgrade(&control_dc);
            let input_for_track = Arc::clone(&input);
            let listener_ref = Arc::clone(&listener);
            let video_ssrc_ref = Arc::clone(&video_ssrc);
            let stats_ref = Arc::clone(&stats_state);
            let sd_rx_proto = shutdown_rx.clone();
            let closed_ref = Arc::clone(&closed);
            pc.on_track(Box::new(move |track, _receiver, _transceiver| {
                let pc_weak = pc_weak.clone();
                let control_weak = control_weak.clone();
                let input_for_track = Arc::clone(&input_for_track);
                let listener_ref = Arc::clone(&listener_ref);
                let video_ssrc_ref = Arc::clone(&video_ssrc_ref);
                let stats_ref = Arc::clone(&stats_ref);
                let mut sd_rx = sd_rx_proto.clone();
                let closed_ref = Arc::clone(&closed_ref);
                Box::pin(async move {
                    let kind = track.kind();
                    let ssrc = track.ssrc();
                    info!(kind = ?kind, ssrc, codec = %track.codec().capability.mime_type, "收到远端 RTP 轨道");
                    match kind {
                        RTPCodecType::Video => {
                            video_ssrc_ref.store(ssrc, Ordering::Relaxed);
                            tokio::spawn(async move {
                                let mut depacketizer = H264RtpDepacketizer::new();
                                let mut reorder = crate::media::RtpReorderBuffer::new(
                                    crate::media::DEFAULT_REORDER_WINDOW,
                                    crate::media::MAX_REORDER_PACKETS,
                                );
                                let mut reorder_tick =
                                    tokio::time::interval(std::time::Duration::from_millis(8));
                                reorder_tick.set_missed_tick_behavior(
                                    tokio::time::MissedTickBehavior::Skip,
                                );
                                let mut last_pli: Option<Instant> = None;
                                let mut received_initial_keyframe = false;

                                loop {
                                    if closed_ref.load(Ordering::Acquire) || *sd_rx.borrow() {
                                        break;
                                    }
                                    enum RtpLoopEvent {
                                        Packet(webrtc::rtp::packet::Packet),
                                        Tick,
                                        Stop,
                                    }
                                    let event = tokio::select! {
                                        biased;
                                        changed = sd_rx.changed() => {
                                            if changed.is_err() || *sd_rx.borrow() {
                                                RtpLoopEvent::Stop
                                            } else {
                                                continue;
                                            }
                                        }
                                        _ = reorder_tick.tick() => RtpLoopEvent::Tick,
                                        res = track.read_rtp() => {
                                            match res {
                                                Ok((pkt, _attrs)) => RtpLoopEvent::Packet(pkt),
                                                Err(err) => {
                                                    debug!(error = %err, "视频 RTP 读取结束");
                                                    RtpLoopEvent::Stop
                                                }
                                            }
                                        }
                                    };
                                    if closed_ref.load(Ordering::Acquire) {
                                        break;
                                    }
                                    let batch = match event {
                                        RtpLoopEvent::Stop => break,
                                        RtpLoopEvent::Packet(pkt) => reorder.push(pkt, Instant::now()),
                                        RtpLoopEvent::Tick => reorder.poll_expired(Instant::now()),
                                    };
                                    if batch.timed_out_missing > 0 {
                                        stats_ref.packets_lost.fetch_add(
                                            batch.timed_out_missing,
                                            Ordering::Relaxed,
                                        );
                                    }
                                    if !batch.packets.is_empty() {
                                        process_ordered_video_packets(
                                            batch.packets,
                                            &mut depacketizer,
                                            &stats_ref,
                                            &listener_ref,
                                            &mut received_initial_keyframe,
                                            &mut last_pli,
                                            &pc_weak,
                                            &control_weak,
                                            &input_for_track,
                                            ssrc,
                                        )
                                        .await;
                                    }
                                }
                            });
                        }
                        RTPCodecType::Audio => {
                            tokio::spawn(async move {
                                let mut opus_state = OpusRtpState::new();
                                loop {
                                    if closed_ref.load(Ordering::Acquire) || *sd_rx.borrow() {
                                        break;
                                    }
                                    let pkt = tokio::select! {
                                        biased;
                                        changed = sd_rx.changed() => {
                                            if changed.is_err() || *sd_rx.borrow() {
                                                break;
                                            }
                                            continue;
                                        }
                                        res = track.read_rtp() => {
                                            match res {
                                                Ok((pkt, _attrs)) => pkt,
                                                Err(err) => {
                                                    debug!(error = %err, "音频 RTP 读取结束");
                                                    break;
                                                }
                                            }
                                        }
                                    };
                                    if closed_ref.load(Ordering::Acquire) {
                                        break;
                                    }
                                    if let Some(opus_pkt) =
                                        extract_opus_rtp_packet(&pkt, &mut opus_state)
                                    {
                                        listener_ref.on_audio_opus(opus_pkt);
                                    }
                                }
                            });
                        }
                        _ => {}
                    }
                })
            }));
        }

        // 4. 绑定 `pointer` 通道下行光标位置与形态。
        {
            let listener_ref = Arc::clone(&listener);
            let cursor_ref = Arc::clone(&cursor_state);
            let closed_ref = Arc::clone(&closed);
            pointer_dc.on_message(Box::new(move |msg: DataChannelMessage| {
                let listener_ref = Arc::clone(&listener_ref);
                let cursor_ref = Arc::clone(&cursor_ref);
                let closed_ref = Arc::clone(&closed_ref);
                Box::pin(async move {
                    if closed_ref.load(Ordering::Acquire) {
                        return;
                    }
                    let Ok(parsed) = serde_json::from_slice::<PointerMessage>(&msg.data) else {
                        return;
                    };
                    if let PointerMessage::CursorState {
                        x,
                        y,
                        shape,
                        visible,
                    } = parsed
                        && x.is_finite()
                        && y.is_finite()
                    {
                        let snapshot = CursorSnapshot {
                            x,
                            y,
                            shape,
                            visible,
                        };
                        *cursor_ref.lock().unwrap_or_else(|e| e.into_inner()) = snapshot;
                        listener_ref.on_cursor(snapshot);
                    }
                })
            }));
        }

        // 5. 绑定 `media_raw` 与 `media_key` 二进制媒体分片通道，共享同一重组器。
        {
            let assembler = Arc::new(SyncMutex::new(MediaFrameAssembler::new()));
            let last_dropped = Arc::new(AtomicU64::new(0));
            let last_raw_cfg = Arc::new(SyncMutex::new(None::<(
                VideoCodec,
                u32,
                u32,
                bool,
                bool,
            )>));
            for dc in [&media_dc, &media_key_dc] {
                let assembler_ref = Arc::clone(&assembler);
                let last_dropped_ref = Arc::clone(&last_dropped);
                let control_dc_ref = Arc::clone(&control_dc);
                let input_ref = Arc::clone(&input);
                let last_cfg_ref = Arc::clone(&last_raw_cfg);
                let listener_ref = Arc::clone(&listener);
                let stats_ref = Arc::clone(&stats_state);
                let closed_ref = Arc::clone(&closed);
                dc.on_message(Box::new(move |msg: DataChannelMessage| {
                    let assembler_ref = Arc::clone(&assembler_ref);
                    let last_dropped_ref = Arc::clone(&last_dropped_ref);
                    let control_dc_ref = Arc::clone(&control_dc_ref);
                    let input_ref = Arc::clone(&input_ref);
                    let last_cfg_ref = Arc::clone(&last_cfg_ref);
                    let listener_ref = Arc::clone(&listener_ref);
                    let stats_ref = Arc::clone(&stats_ref);
                    let closed_ref = Arc::clone(&closed_ref);
                    Box::pin(async move {
                        if closed_ref.load(Ordering::Acquire) {
                            return;
                        }
                        stats_ref
                            .video_bytes
                            .fetch_add(msg.data.len() as u64, Ordering::Relaxed);
                        let (assembled, dropped) = {
                            let mut guard = assembler_ref.lock().unwrap_or_else(|e| e.into_inner());
                            let frame = guard.push_chunk(&msg.data);
                            (frame, guard.dropped_frames())
                        };
                        if dropped > last_dropped_ref.swap(dropped, Ordering::Relaxed)
                            && control_dc_ref.ready_state() == RTCDataChannelState::Open
                        {
                            let _ = control_dc_ref
                                .send_text(input_ref.encode_request_keyframe())
                                .await;
                        }
                        if let Some(frame) = assembled {
                            let hdr10 = frame.color_depth == ColorDepth::Bit10Hdr10;
                            let yuv444 = frame.chroma == ChromaSubsampling::Yuv444;
                            let key = (
                                frame.au.codec,
                                frame.au.width,
                                frame.au.height,
                                hdr10,
                                yuv444,
                            );
                            let changed = {
                                let mut guard =
                                    last_cfg_ref.lock().unwrap_or_else(|e| e.into_inner());
                                if *guard != Some(key) {
                                    *guard = Some(key);
                                    true
                                } else {
                                    false
                                }
                            };
                            if changed {
                                listener_ref.on_video_config(VideoConfig {
                                    codec: frame.au.codec,
                                    width: frame.au.width,
                                    height: frame.au.height,
                                    sps: Vec::new(),
                                    pps: Vec::new(),
                                    hdr10,
                                    yuv444,
                                });
                            }
                            if frame.au.width > 0 {
                                stats_ref
                                    .video_width
                                    .store(frame.au.width, Ordering::Relaxed);
                            }
                            if frame.au.height > 0 {
                                stats_ref
                                    .video_height
                                    .store(frame.au.height, Ordering::Relaxed);
                            }
                            stats_ref.video_frames.fetch_add(1, Ordering::Relaxed);
                            listener_ref.on_video_au(frame.au);
                        }
                    })
                }));
            }
        }

        // 6. 绑定 `control` 通道开启与下行控制事件。
        {
            let control_weak = Arc::downgrade(&control_dc);
            let input_ref = Arc::clone(&input);
            let ev_tx = peer_events_tx.clone();
            let closed_ref = Arc::clone(&closed);
            control_dc.on_open(Box::new(move || {
                let control_weak = control_weak.clone();
                let input_ref = Arc::clone(&input_ref);
                let ev_tx = ev_tx.clone();
                let closed_ref = Arc::clone(&closed_ref);
                Box::pin(async move {
                    if closed_ref.load(Ordering::Acquire) {
                        return;
                    }
                    let _ = ev_tx.send(PeerInternalEvent::DataChannelReady);
                    if let Some(dc) = control_weak.upgrade() {
                        let _ = dc.send_text(input_ref.encode_request_keyframe()).await;
                    }
                })
            }));
        }

        {
            let listener_ref = Arc::clone(&listener);
            let stats_ref = Arc::clone(&stats_state);
            let cursor_ref = Arc::clone(&cursor_state);
            let file_reg = Arc::clone(&file_transfers);
            let ev_tx = peer_events_tx.clone();
            let closed_ref = Arc::clone(&closed);
            let control_chunk_assembler = Arc::new(SyncMutex::new(ControlChunkAssembler::new()));
            control_dc.on_message(Box::new(move |msg: DataChannelMessage| {
                let control_chunk_assembler = Arc::clone(&control_chunk_assembler);
                let listener_ref = Arc::clone(&listener_ref);
                let stats_ref = Arc::clone(&stats_ref);
                let cursor_ref = Arc::clone(&cursor_ref);
                let file_reg = Arc::clone(&file_reg);
                let ev_tx = ev_tx.clone();
                let closed_ref = Arc::clone(&closed_ref);
                Box::pin(async move {
                    if closed_ref.load(Ordering::Acquire) {
                        return;
                    }
                    let Ok(parsed) = serde_json::from_slice::<ControlMessage>(&msg.data) else {
                        return;
                    };
                    let Some(parsed) = control_chunk_assembler
                        .lock()
                        .unwrap_or_else(|err| err.into_inner())
                        .push(parsed)
                    else {
                        return;
                    };
                    match parsed {
                        ControlMessage::ClipboardSync {
                            text,
                            seq,
                            source: ClipboardSource::Host,
                            html,
                            image_png_base64,
                        } => {
                            listener_ref.on_clipboard(ClipboardSnapshot {
                                text,
                                seq,
                                html,
                                image_png_base64,
                            });
                        }
                        ControlMessage::HostTelemetry {
                            capture_fps,
                            encode_fps,
                            encoder,
                            width,
                            height,
                            audio_active,
                            ..
                        } => {
                            let mut guard =
                                stats_ref.telemetry.lock().unwrap_or_else(|e| e.into_inner());
                            guard.capture_fps = capture_fps;
                            guard.encode_fps = encode_fps;
                            guard.encoder = encoder;
                            guard.width = width;
                            guard.height = height;
                            guard.audio_active = audio_active;
                        }
                        ControlMessage::CursorShape { shape, asset } => {
                            let snapshot = {
                                let mut guard =
                                    cursor_ref.lock().unwrap_or_else(|e| e.into_inner());
                                guard.shape = shape;
                                *guard
                            };
                            listener_ref.on_cursor(snapshot);
                            if let Some(asset) = asset {
                                listener_ref.on_cursor_asset(shape, asset);
                            }
                        }
                        ControlMessage::HostFeatureState(state) => {
                            listener_ref.on_feature_state(state);
                        }
                        ControlMessage::FeatureActionResult {
                            ok,
                            feature,
                            message,
                        } => {
                            listener_ref.on_feature_action_result(ok, feature, message);
                        }
                        ControlMessage::ControlOwnershipChanged(state) => {
                            listener_ref.on_control_ownership(state);
                        }
                        ControlMessage::AgentTaskUpdate(report) => {
                            listener_ref.on_agent_task_update(report);
                        }
                        ControlMessage::AgentReportSnapshot(snapshot) => {
                            listener_ref.on_agent_report_snapshot(snapshot);
                        }
                        ControlMessage::SessionConsentState {
                            status,
                            host_name,
                            client_name,
                            reason,
                        } => {
                            let snap = ConsentSnapshot {
                                status,
                                host_name,
                                client_name,
                                reason,
                            };
                            listener_ref.on_consent_state(snap.clone());
                            let _ = ev_tx.send(PeerInternalEvent::ConsentStateChanged(snap));
                        }
                        ControlMessage::PongControl { ts_ms } => {
                            let rtt = now_ms().saturating_sub(ts_ms).min(u64::from(u32::MAX)) as u32;
                            *stats_ref.rtt_ms.lock().unwrap_or_else(|e| e.into_inner()) = Some(rtt);
                        }
                        ControlMessage::FileTransferAccept {
                            transfer_id,
                            offset,
                            ..
                        } => {
                            if let Some(snap) = file_reg.on_accept(&transfer_id, offset) {
                                listener_ref.on_file_transfer(snap);
                            }
                        }
                        ControlMessage::FileTransferPaused {
                            transfer_id,
                            offset,
                        } => {
                            if let Some(snap) = file_reg.on_paused(&transfer_id, offset) {
                                listener_ref.on_file_transfer(snap);
                            }
                        }
                        ControlMessage::FileTransferComplete {
                            transfer_id,
                            bytes_written,
                            skipped,
                            ..
                        } => {
                            if let Some(snap) =
                                file_reg.on_complete(&transfer_id, bytes_written, skipped)
                            {
                                listener_ref.on_file_transfer(snap);
                            }
                        }
                        ControlMessage::FileTransferError {
                            transfer_id,
                            reason,
                        } => {
                            if let Some(snap) = file_reg.on_error(&transfer_id, reason) {
                                listener_ref.on_file_transfer(snap);
                            }
                        }
                        ControlMessage::FileTransferCancel { transfer_id } => {
                            if let Some(snap) = file_reg.cancel(&transfer_id) {
                                listener_ref.on_file_transfer(snap);
                            }
                        }
                        _ => {}
                    }
                })
            }));
        }

        Ok(Self {
            session_id,
            pc,
            pointer_dc,
            control_dc,
            media_dc,
            media_key_dc,
            file_dc,
            mic_dc,
            input,
            listener,
            remote_ice,
            restart_candidate_buffer,
            restart_in_progress,
            control_tx: SyncMutex::new(control_tx),
            pli_notify,
            pointer_slot,
            pointer_notify,
            video_ssrc,
            stats_state,
            clipboard_seq,
            file_transfers,
            stats_loop_started: AtomicBool::new(false),
            closed,
            shutdown_tx,
            shutdown_rx,
        })
    }

    /// 返回当前会话 ID。
    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    /// 订阅该 `ControllerPeer` 的关闭通知，供上层事件循环在 `close()` 时立即退出并释放引用。
    pub fn subscribe_shutdown(&self) -> watch::Receiver<bool> {
        self.shutdown_rx.clone()
    }

    /// 检查指定标签的 DataChannel 当前是否处于 `Open` 状态。
    pub fn is_channel_open(&self, label: &str) -> bool {
        let dc = match label {
            POINTER_CHANNEL_LABEL => &self.pointer_dc,
            CONTROL_CHANNEL_LABEL => &self.control_dc,
            MEDIA_CHANNEL_LABEL => &self.media_dc,
            MEDIA_KEYFRAME_CHANNEL_LABEL => &self.media_key_dc,
            FILE_CHANNEL_LABEL => &self.file_dc,
            _ => return false,
        };
        dc.ready_state() == RTCDataChannelState::Open
    }

    /// 生成初始 SDP Offer、应用为本地描述，并启动 1 秒周期的 `PingControl` 与统计采样循环。
    pub async fn create_offer(&self) -> CoreResult<String> {
        let offer = self
            .pc
            .create_offer(None)
            .await
            .map_err(|err| CoreError::WebRtc(format!("创建 SDP Offer 失败: {err}")))?;
        let sdp = offer.sdp.clone();
        self.pc
            .set_local_description(offer)
            .await
            .map_err(|err| CoreError::WebRtc(format!("设置本地 SDP Offer 失败: {err}")))?;
        self.start_stats_loop_once();
        Ok(sdp)
    }

    /// 触发 ICE Restart 并生成新的 SDP Offer（供网络切换/Wi-Fi↔5G 恢复调用）。
    ///
    /// Restart 开始即把远端 Answer 状态置为未就绪并清空旧 pending，同时暂存本地新候选，
    /// 直到调用方先把新 Offer 送入信令后再调用 [`Self::take_restart_candidates`] 回放，
    /// 避免新候选先于 Offer/Answer 到达主机并被旧 ICE generation 吸收后清除。
    pub async fn request_ice_restart(&self) -> CoreResult<String> {
        if self.closed.load(Ordering::Acquire) {
            return Err(CoreError::InvalidState("会话已关闭，无法触发 ICE Restart".into()));
        }
        if self.restart_in_progress.swap(true, Ordering::AcqRel) {
            return Err(CoreError::InvalidState("ICE Restart 正在进行中".into()));
        }
        {
            let mut state = self.remote_ice.lock().await;
            state.remote_desc_ready = false;
            state.pending.clear();
        }
        *self
            .restart_candidate_buffer
            .lock()
            .unwrap_or_else(|err| err.into_inner()) = Some(Vec::new());

        let created = self
            .pc
            .create_offer(Some(RTCOfferOptions {
                ice_restart: true,
                voice_activity_detection: false,
            }))
            .await;
        let offer = match created {
            Ok(offer) => offer,
            Err(err) => {
                self.restart_in_progress.store(false, Ordering::Release);
                *self
                    .restart_candidate_buffer
                    .lock()
                    .unwrap_or_else(|err| err.into_inner()) = None;
                {
                    let mut state = self.remote_ice.lock().await;
                    state.remote_desc_ready = true;
                }
                return Err(CoreError::WebRtc(format!("创建 ICE Restart Offer 失败: {err}")));
            }
        };
        let sdp = offer.sdp.clone();
        if let Err(err) = self.pc.set_local_description(offer).await {
            self.restart_in_progress.store(false, Ordering::Release);
            *self
                .restart_candidate_buffer
                .lock()
                .unwrap_or_else(|err| err.into_inner()) = None;
            {
                let mut state = self.remote_ice.lock().await;
                state.remote_desc_ready = true;
            }
            return Err(CoreError::WebRtc(format!("设置 ICE Restart 本地描述失败: {err}")));
        }
        Ok(sdp)
    }

    /// 取出并关闭 Restart 本地候选缓冲；应在 RtcOffer 成功入队/发送之后调用。
    pub fn take_restart_candidates(&self) -> Vec<(String, Option<String>, Option<u16>)> {
        let taken = self
            .restart_candidate_buffer
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .take()
            .unwrap_or_default();
        self.restart_in_progress.store(false, Ordering::Release);
        taken
    }

    /// 应用远端 SDP Answer，并按顺序补放远端描述就绪前缓存的全部 Trickle ICE 候选。
    pub async fn apply_remote_answer(&self, sdp: String) -> CoreResult<()> {
        if self.closed.load(Ordering::Acquire) {
            return Ok(());
        }
        let answer = RTCSessionDescription::answer(sdp)
            .map_err(|err| CoreError::WebRtc(format!("解析远端 SDP Answer 失败: {err}")))?;
        self.pc
            .set_remote_description(answer)
            .await
            .map_err(|err| CoreError::WebRtc(format!("应用远端 SDP Answer 失败: {err}")))?;

        let queued = {
            let mut state = self.remote_ice.lock().await;
            state.remote_desc_ready = true;
            std::mem::take(&mut state.pending)
        };
        for candidate in queued {
            if let Err(err) = self.pc.add_ice_candidate(candidate).await {
                debug!(error = %err, "忽略单条缓存远端 ICE 候选错误");
            }
        }
        Ok(())
    }

    /// 添加远端 Trickle ICE 候选；若尚未收到远端 Answer，则先缓存并在 `apply_remote_answer` 后回放。
    pub async fn add_remote_ice_candidate(
        &self,
        candidate: String,
        sdp_mid: Option<String>,
        sdp_mline_index: Option<u16>,
    ) -> CoreResult<()> {
        if self.closed.load(Ordering::Acquire) || candidate.is_empty() {
            return Ok(());
        }
        let init = RTCIceCandidateInit {
            candidate,
            sdp_mid,
            sdp_mline_index,
            username_fragment: None,
        };
        {
            let mut state = self.remote_ice.lock().await;
            if !state.remote_desc_ready {
                state.pending.push(init);
                return Ok(());
            }
        }
        if let Err(err) = self.pc.add_ice_candidate(init).await {
            debug!(error = %err, "忽略单条远端 ICE 候选错误");
        }
        Ok(())
    }

    /// 同步非阻塞入队归一化绝对鼠标移动（在调用点分配单调 `seq`，写入最新值槽位，绝不丢帧）。
    pub fn enqueue_mouse_move(&self, x: f64, y: f64) -> CoreResult<()> {
        if self.closed.load(Ordering::Acquire) {
            return Err(CoreError::InvalidState("会话已关闭".into()));
        }
        {
            let mut slot = self
                .pointer_slot
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let seq = self.input.next_seq();
            slot.push_abs(x, y, seq);
        }
        self.pointer_notify.notify_one();
        Ok(())
    }

    /// 同步非阻塞入队相对鼠标移动增量（在调用点分配单调 `seq` 并累加至最新槽位）。
    pub fn enqueue_mouse_move_relative(&self, dx: f64, dy: f64) -> CoreResult<()> {
        if self.closed.load(Ordering::Acquire) {
            return Err(CoreError::InvalidState("会话已关闭".into()));
        }
        if !dx.is_finite() || !dy.is_finite() || (dx == 0.0 && dy == 0.0) {
            return Ok(());
        }
        let pushed = {
            let mut slot = self
                .pointer_slot
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let seq = self.input.next_seq();
            slot.push_rel(dx, dy, seq)
        };
        if pushed {
            self.pointer_notify.notify_one();
        }
        Ok(())
    }

    /// 同步非阻塞入队鼠标滚轮增量（累加至最新槽位）。
    pub fn enqueue_mouse_wheel(&self, dx: f64, dy: f64) -> CoreResult<()> {
        if self.closed.load(Ordering::Acquire) {
            return Err(CoreError::InvalidState("会话已关闭".into()));
        }
        let pushed = {
            let mut slot = self
                .pointer_slot
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            slot.push_wheel(dx, dy)
        };
        if pushed {
            self.pointer_notify.notify_one();
        }
        Ok(())
    }

    /// 同步非阻塞入队鼠标按键按下/抬起（在调用点分配单调 `seq` 并按严格 FIFO 写入 `control` 队列）。
    pub fn enqueue_mouse_button(
        &self,
        button: MouseButtonKind,
        pressed: bool,
        x: Option<f64>,
        y: Option<f64>,
    ) -> CoreResult<()> {
        self.enqueue_control_with(|input| Some(input.encode_mouse_button(button, pressed, x, y)))
    }

    /// 同步非阻塞入队多点触控事件：`Move` 写入最新值合并槽位，`Down`/`Up`/`Cancel` 严格 FIFO 入队 `control`。
    pub fn enqueue_touch_event(
        &self,
        phase: TouchEventPhase,
        points: &[TouchPoint],
    ) -> CoreResult<()> {
        if self.closed.load(Ordering::Acquire) {
            return Err(CoreError::InvalidState("会话已关闭".into()));
        }
        if phase == TouchEventPhase::Move {
            let sanitized = sanitize_touch_points(points);
            if sanitized.is_empty() {
                return Ok(());
            }
            let pushed = {
                let mut slot = self
                    .pointer_slot
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let seq = self.input.next_seq();
                slot.push_touch_move_sanitized(sanitized, seq)
            };
            if pushed {
                self.pointer_notify.notify_one();
            }
            return Ok(());
        }
        self.enqueue_control_with(|input| input.encode_touch_event(phase, points))
    }

    /// 同步非阻塞入队物理键码按下/抬起事件（严格 FIFO）。
    pub fn enqueue_key_event(&self, code: impl Into<String>, pressed: bool) -> CoreResult<()> {
        let code = code.into();
        if self.closed.load(Ordering::Acquire) {
            return Err(CoreError::InvalidState("会话已关闭".into()));
        }
        if code.is_empty() {
            return Ok(());
        }
        self.enqueue_control_with(|input| Some(input.encode_key_event(code, pressed)))
    }

    /// 同步非阻塞入队组合快捷键（严格 FIFO）。
    pub fn enqueue_shortcut(&self, codes: Vec<String>) -> CoreResult<()> {
        self.enqueue_control_with(|input| input.encode_shortcut(codes))
    }

    /// 同步非阻塞入队 Unicode 直输文本（严格 FIFO）。
    pub fn enqueue_text_input(&self, text: impl Into<String>) -> CoreResult<()> {
        let text = text.into();
        self.enqueue_control_with(|input| input.encode_text_input(text))
    }

    /// 同步非阻塞入队释放全部按键指令（严格 FIFO）。
    pub fn enqueue_release_all_keys(&self) -> CoreResult<()> {
        self.enqueue_control_with(|input| Some(input.encode_release_all_keys()))
    }

    /// 同步非阻塞入队纯文本剪贴板同步消息（在调用点原子递增剪贴板序号并按严格 FIFO 入队）。
    pub fn enqueue_clipboard_text(&self, text: impl Into<String>) -> CoreResult<()> {
        let text = text.into();
        if self.closed.load(Ordering::Acquire) {
            return Err(CoreError::InvalidState("会话已关闭".into()));
        }
        if self.control_dc.ready_state() != RTCDataChannelState::Open {
            return Err(CoreError::InvalidState("control 通道尚未打开".into()));
        }
        let tx = self.control_tx.lock().unwrap_or_else(|e| e.into_inner());
        let seq = self.clipboard_seq.fetch_add(1, Ordering::Relaxed) + 1;
        let payload = self.input.encode_clipboard_text(text, seq);
        tx.send(payload)
            .map_err(|_| CoreError::InvalidState("control 写入队列已关闭".into()))
    }

    /// 同步非阻塞入队关键帧请求（同时在 `control` 通道入队 `RequestKeyframe` 并唤醒 RTCP PLI）。
    pub fn enqueue_request_keyframe(&self) -> CoreResult<()> {
        if self.closed.load(Ordering::Acquire) {
            return Err(CoreError::InvalidState("会话已关闭".into()));
        }
        if self.control_dc.ready_state() == RTCDataChannelState::Open {
            let tx = self.control_tx.lock().unwrap_or_else(|e| e.into_inner());
            let payload = self.input.encode_request_keyframe();
            let _ = tx.send(payload);
        }
        if self.video_ssrc.load(Ordering::Relaxed) != 0 {
            self.pli_notify.notify_one();
        }
        Ok(())
    }

    /// 同步非阻塞入队隐私黑屏开关指令（严格 FIFO）。
    pub fn enqueue_privacy_screen(&self, enabled: bool) -> CoreResult<()> {
        self.enqueue_control_with(|input| Some(input.encode_privacy_screen(enabled)))
    }

    /// 同步非阻塞入队安全注意序列 (`Ctrl+Alt+Del`) 指令（严格 FIFO）。
    pub fn enqueue_sas(&self) -> CoreResult<()> {
        self.enqueue_control_with(|input| Some(input.encode_send_sas()))
    }

    /// 同步非阻塞入队完整画质/编码/帧率/显示器流配置。
    pub fn enqueue_stream_config(&self, opts: &StreamOptions) -> CoreResult<()> {
        self.enqueue_control_with(|input| Some(input.encode_stream_config(opts)))
    }

    fn enqueue_control_message(&self, message: ControlMessage) -> CoreResult<()> {
        self.enqueue_control_with(|_| serde_json::to_string(&message).ok())
    }

    /// 同步锁定键状态。
    pub fn enqueue_lock_keys_sync(
        &self,
        caps_lock: bool,
        num_lock: bool,
        scroll_lock: bool,
    ) -> CoreResult<()> {
        self.enqueue_control_message(ControlMessage::LockKeysSync {
            caps_lock,
            num_lock,
            scroll_lock,
        })
    }

    /// 人工请求立即夺回桌面控制权，中断正在执行的 Agent 动作。
    pub fn enqueue_human_takeover(&self) -> CoreResult<()> {
        self.enqueue_control_message(ControlMessage::RequestHumanTakeover)
    }

    /// 人工允许或禁止外部 MCP Agent 申请桌面控制权。
    pub fn enqueue_external_agent_allowed(&self, allowed: bool) -> CoreResult<()> {
        self.enqueue_control_message(ControlMessage::SetExternalAgentAllowed { allowed })
    }

    /// 发起主机内置 Agent 任务。
    pub fn enqueue_builtin_agent_start(&self, request: BuiltinAgentTaskRequest) -> CoreResult<()> {
        self.enqueue_control_message(ControlMessage::BuiltinAgentStart { request })
    }

    /// 取消正在执行的主机内置 Agent 任务。
    pub fn enqueue_builtin_agent_cancel(&self, task_id: Option<String>) -> CoreResult<()> {
        self.enqueue_control_message(ControlMessage::BuiltinAgentCancel { task_id })
    }

    /// 请求主机推送最新的控制权与 Agent 任务汇报快照。
    pub fn enqueue_agent_snapshot_request(&self) -> CoreResult<()> {
        self.enqueue_control_message(ControlMessage::RequestAgentSnapshot)
    }

    fn enqueue_control_with<F>(&self, encode: F) -> CoreResult<()>
    where
        F: FnOnce(&InputEncoder) -> Option<String>,
    {
        if self.closed.load(Ordering::Acquire) {
            return Err(CoreError::InvalidState("会话已关闭".into()));
        }
        if self.control_dc.ready_state() != RTCDataChannelState::Open {
            return Err(CoreError::InvalidState("control 通道尚未打开".into()));
        }
        let tx = self.control_tx.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(payload) = encode(&self.input) {
            tx.send(payload)
                .map_err(|_| CoreError::InvalidState("control 写入队列已关闭".into()))?;
        }
        Ok(())
    }

    /// 发送归一化绝对鼠标移动（经最新值合并 `pointer` 写入器发送）。
    pub async fn send_mouse_move(&self, x: f64, y: f64) -> CoreResult<()> {
        self.enqueue_mouse_move(x, y)
    }

    /// 发送相对鼠标移动增量（经增量累加 `pointer` 写入器发送）。
    pub async fn send_mouse_move_relative(&self, dx: f64, dy: f64) -> CoreResult<()> {
        self.enqueue_mouse_move_relative(dx, dy)
    }

    /// 发送滚轮滚动增量（经增量累加 `pointer` 写入器发送）。
    pub async fn send_mouse_wheel(&self, dx: f64, dy: f64) -> CoreResult<()> {
        self.enqueue_mouse_wheel(dx, dy)
    }

    /// 发送鼠标按键按下/抬起（可靠有序 `control` 通道）。
    pub async fn send_mouse_button(
        &self,
        button: MouseButtonKind,
        pressed: bool,
        x: Option<f64>,
        y: Option<f64>,
    ) -> CoreResult<()> {
        let payload = self.input.encode_mouse_button(button, pressed, x, y);
        self.send_control_text(payload).await
    }

    /// 发送多点触控事件：`Move` 走 `pointer` 合并写入器，`Down`/`Up`/`Cancel` 走 `control` 通道。
    pub async fn send_touch_event(
        &self,
        phase: TouchEventPhase,
        points: &[TouchPoint],
    ) -> CoreResult<()> {
        if phase == TouchEventPhase::Move {
            return self.enqueue_touch_event(phase, points);
        }
        if let Some(payload) = self.input.encode_touch_event(phase, points) {
            self.send_control_text(payload).await?;
        }
        Ok(())
    }

    /// 发送单个物理键码按下/抬起事件。
    pub async fn send_key_event(&self, code: impl Into<String>, pressed: bool) -> CoreResult<()> {
        let code = code.into();
        if code.is_empty() {
            return Ok(());
        }
        let payload = self.input.encode_key_event(code, pressed);
        self.send_control_text(payload).await
    }

    /// 发送组合快捷键。
    pub async fn send_shortcut(&self, codes: Vec<String>) -> CoreResult<()> {
        if let Some(payload) = self.input.encode_shortcut(codes) {
            self.send_control_text(payload).await?;
        }
        Ok(())
    }

    /// 发送 Unicode 直输文本。
    pub async fn send_text_input(&self, text: impl Into<String>) -> CoreResult<()> {
        if let Some(payload) = self.input.encode_text_input(text) {
            self.send_control_text(payload).await?;
        }
        Ok(())
    }

    /// 通知被控端立即释放全部按住的按键。
    pub async fn release_all_keys(&self) -> CoreResult<()> {
        self.send_control_text(self.input.encode_release_all_keys())
            .await
    }

    /// 向被控端同步纯文本剪贴板。
    pub async fn send_clipboard_text(&self, text: impl Into<String>) -> CoreResult<()> {
        let seq = self.clipboard_seq.fetch_add(1, Ordering::Relaxed) + 1;
        let payload = self.input.encode_clipboard_text(text, seq);
        self.send_control_text(payload).await
    }

    /// 运行时动态更新串流画质、帧率、显示器或音频配置。
    pub async fn send_stream_config(&self, opts: &StreamOptions) -> CoreResult<()> {
        let payload = self.input.encode_stream_config(opts);
        self.send_control_text(payload).await
    }

    /// 同时经 `control` 通道与 RTCP PLI 请求被控端立即下发关键帧。
    pub async fn request_keyframe(&self) -> CoreResult<()> {
        let _ = self
            .send_control_text(self.input.encode_request_keyframe())
            .await;
        let ssrc = self.video_ssrc.load(Ordering::Relaxed);
        if ssrc != 0 {
            let _ = self
                .pc
                .write_rtcp(&[Box::new(PictureLossIndication {
                    sender_ssrc: 0,
                    media_ssrc: ssrc,
                })])
                .await;
        }
        Ok(())
    }

    /// 启停被控端本地物理屏幕隐私黑屏。
    pub async fn set_privacy_screen(&self, enabled: bool) -> CoreResult<()> {
        let payload = self.input.encode_privacy_screen(enabled);
        self.send_control_text(payload).await
    }

    /// 触发被控端安全注意序列 (`Ctrl+Alt+Del`)。
    pub async fn send_sas(&self) -> CoreResult<()> {
        self.send_control_text(self.input.encode_send_sas()).await
    }

    /// 发起本地文件到被控端的分片传输，返回生成的 `transfer_id`。
    pub async fn send_file(
        &self,
        path: impl AsRef<Path>,
        conflict_policy: FileConflictPolicy,
    ) -> CoreResult<String> {
        if self.closed.load(Ordering::Acquire) {
            return Err(CoreError::InvalidState("会话已关闭，无法传输文件".into()));
        }
        if self.control_dc.ready_state() != RTCDataChannelState::Open {
            return Err(CoreError::InvalidState("控制通道尚未就绪".into()));
        }

        let path_buf: PathBuf = path.as_ref().to_path_buf();
        let meta = std::fs::metadata(&path_buf)?;
        if !meta.is_file() {
            return Err(CoreError::Protocol(format!(
                "目标路径不是普通文件: {}",
                path_buf.display()
            )));
        }
        let file_size = meta.len();
        let file_name = path_buf
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| CoreError::Protocol("无法提取有效文件名".into()))?
            .to_string();

        let transfer_id = format!("ft-{}", Uuid::new_v4().simple());
        let (offer_tx, offer_rx) = oneshot::channel();
        let (snapshot, cancel_flag) = self.file_transfers.insert_offering(
            transfer_id.clone(),
            file_name.clone(),
            file_size,
            offer_tx,
        );
        self.listener.on_file_transfer(snapshot);

        let offer_json = self.input.encode_file_transfer_offer(
            &transfer_id,
            &file_name,
            file_size,
            conflict_policy,
        );
        if let Err(err) = self.send_control_text(offer_json).await {
            if let Some(snap) = self.file_transfers.on_error(&transfer_id, err.to_string()) {
                self.listener.on_file_transfer(snap);
            }
            return Err(err);
        }

        let file_dc = Arc::clone(&self.file_dc);
        let file_reg = Arc::clone(&self.file_transfers);
        let listener = Arc::clone(&self.listener);
        let closed = Arc::clone(&self.closed);
        let mut sd_rx = self.shutdown_rx.clone();
        let tid = transfer_id.clone();

        tokio::spawn(async move {
            let outcome = tokio::select! {
                biased;
                changed = sd_rx.changed() => {
                    let _ = changed;
                    FileOfferOutcome::Cancelled
                }
                res = tokio::time::timeout(FILE_OFFER_TIMEOUT, offer_rx) => {
                    match res {
                        Ok(Ok(o)) => o,
                        Ok(Err(_)) => FileOfferOutcome::Cancelled,
                        Err(_) => {
                            if let Some(snap) = file_reg.on_error(&tid, "等待被控端确认文件传输超时".into()) {
                                listener.on_file_transfer(snap);
                            }
                            return;
                        }
                    }
                }
            };

            let start_offset = match outcome {
                FileOfferOutcome::Accepted { offset } => offset,
                FileOfferOutcome::Finished | FileOfferOutcome::Cancelled => return,
            };

            if closed.load(Ordering::Acquire) || cancel_flag.load(Ordering::Acquire) {
                return;
            }

            if file_size == 0 {
                if file_dc.ready_state() != RTCDataChannelState::Open {
                    if let Some(snap) = file_reg.on_error(&tid, "文件传输通道未就绪".into()) {
                        listener.on_file_transfer(snap);
                    }
                    return;
                }
                if let Some(pkt) = encode_file_chunk_packet(&tid, 0, &[])
                    && let Err(err) = file_dc.send(&Bytes::from(pkt)).await
                    && let Some(snap) = file_reg.on_error(&tid, format!("发送空文件分片失败: {err}"))
                {
                    listener.on_file_transfer(snap);
                }
                return;
            }

            let mut file = match std::fs::File::open(&path_buf) {
                Ok(f) => f,
                Err(err) => {
                    if let Some(snap) = file_reg.on_error(&tid, format!("打开本地文件失败: {err}")) {
                        listener.on_file_transfer(snap);
                    }
                    return;
                }
            };
            let mut offset = start_offset.min(file_size);
            if offset > 0
                && let Err(err) = file.seek(SeekFrom::Start(offset))
            {
                if let Some(snap) = file_reg.on_error(&tid, format!("定位文件偏移失败: {err}")) {
                    listener.on_file_transfer(snap);
                }
                return;
            }

            let mut buf = vec![0u8; FILE_CHUNK_SIZE_BYTES];
            let mut last_emit: Option<Instant> = None;

            while offset < file_size {
                if closed.load(Ordering::Acquire)
                    || cancel_flag.load(Ordering::Acquire)
                    || *sd_rx.borrow()
                {
                    return;
                }
                if file_dc.ready_state() != RTCDataChannelState::Open {
                    if let Some(snap) = file_reg.on_error(&tid, "文件传输通道已关闭".into()) {
                        listener.on_file_transfer(snap);
                    }
                    return;
                }

                // 背压流控：等待 SCTP 发送缓冲回落到低水位以下。
                if file_dc.buffered_amount().await > FILE_HIGH_WATER_BYTES {
                    while file_dc.buffered_amount().await > FILE_LOW_WATER_BYTES {
                        if closed.load(Ordering::Acquire)
                            || cancel_flag.load(Ordering::Acquire)
                            || *sd_rx.borrow()
                            || file_dc.ready_state() != RTCDataChannelState::Open
                        {
                            return;
                        }
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                }

                let read_len = match file.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => n,
                    Err(err) => {
                        if let Some(snap) =
                            file_reg.on_error(&tid, format!("读取文件分片失败: {err}"))
                        {
                            listener.on_file_transfer(snap);
                        }
                        return;
                    }
                };
                let Some(pkt) = encode_file_chunk_packet(&tid, offset, &buf[..read_len]) else {
                    if let Some(snap) = file_reg.on_error(&tid, "编码文件分片头失败".into()) {
                        listener.on_file_transfer(snap);
                    }
                    return;
                };
                if let Err(err) = file_dc.send(&Bytes::from(pkt)).await {
                    if let Some(snap) = file_reg.on_error(&tid, format!("发送文件分片失败: {err}")) {
                        listener.on_file_transfer(snap);
                    }
                    return;
                }
                offset += read_len as u64;
                if offset >= file_size
                    || last_emit.is_none_or(|t| t.elapsed() >= FILE_PROGRESS_INTERVAL)
                {
                    last_emit = Some(Instant::now());
                    if let Some(snap) = file_reg.update_progress(&tid, offset) {
                        listener.on_file_transfer(snap);
                    }
                }
            }
        });

        Ok(transfer_id)
    }

    /// 取消进行中的文件传输并通知被控端清理临时文件。
    pub async fn cancel_file_transfer(&self, transfer_id: &str) -> CoreResult<()> {
        if let Some(snap) = self.file_transfers.cancel(transfer_id) {
            self.listener.on_file_transfer(snap);
        }
        let _ = self
            .send_control_text(self.input.encode_file_transfer_cancel(transfer_id))
            .await;
        Ok(())
    }

    /// 安全释放所有按住按键、通知后台任务退出并关闭所有 DataChannel 与 PeerConnection。
    pub async fn close(&self) {
        if self.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        if self.control_dc.ready_state() == RTCDataChannelState::Open {
            let _ = self
                .control_dc
                .send_text(self.input.encode_release_all_keys())
                .await;
        }
        let _ = self.shutdown_tx.send(true);
        for snap in self.file_transfers.cancel_all() {
            self.listener.on_file_transfer(snap);
        }
        let _ = self.pointer_dc.close().await;
        let _ = self.control_dc.close().await;
        let _ = self.media_dc.close().await;
        let _ = self.media_key_dc.close().await;
        let _ = self.file_dc.close().await;
        let _ = self.mic_dc.close().await;
        let _ = self.pc.close().await;
    }

    /// 发送一帧 16kHz 单声道 16-bit PCM 麦克风音频；通道未打开或拥塞时丢帧而不阻塞采集线程。
    pub async fn send_mic_frame(&self, data: Vec<u8>) -> CoreResult<()> {
        if self.closed.load(Ordering::Acquire) {
            return Err(CoreError::InvalidState("会话已关闭".into()));
        }
        if data.is_empty() || data.len() > MIC_UPLINK_MAX_FRAME_BYTES || !data.len().is_multiple_of(2) {
            return Err(CoreError::Protocol("麦克风音频帧格式无效".into()));
        }
        if self.mic_dc.ready_state() != RTCDataChannelState::Open {
            return Ok(());
        }
        if self.mic_dc.buffered_amount().await > 32 * 1024 {
            return Ok(());
        }
        self.mic_dc
            .send(&bytes::Bytes::from(data))
            .await
            .map(|_| ())
            .map_err(|err| CoreError::WebRtc(format!("发送麦克风音频帧失败: {err}")))
    }

    async fn send_control_text(&self, text: String) -> CoreResult<()> {
        if self.closed.load(Ordering::Acquire) {
            return Err(CoreError::InvalidState("会话已关闭".into()));
        }
        if self.control_dc.ready_state() != RTCDataChannelState::Open {
            return Err(CoreError::InvalidState("control 通道尚未打开".into()));
        }
        let frames = match serde_json::from_str::<ControlMessage>(&text) {
            Ok(message) => encode_control_message_frames(&message)
                .map_err(CoreError::Protocol)?,
            Err(_) => vec![text],
        };
        for frame in frames {
            self.control_dc
                .send_text(frame)
                .await
                .map_err(|err| CoreError::WebRtc(format!("发送 control 消息失败: {err}")))?;
        }
        Ok(())
    }

    fn start_stats_loop_once(&self) {
        if self.stats_loop_started.swap(true, Ordering::AcqRel) {
            return;
        }
        let pc = Arc::clone(&self.pc);
        let control_dc = Arc::clone(&self.control_dc);
        let input = Arc::clone(&self.input);
        let stats_state = Arc::clone(&self.stats_state);
        let listener = Arc::clone(&self.listener);
        let closed = Arc::clone(&self.closed);
        let mut sd_rx = self.shutdown_rx.clone();

        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(1));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut prev_frames = 0u64;
            let mut prev_bytes = 0u64;
            let mut last_tick = Instant::now();

            loop {
                if closed.load(Ordering::Acquire) || *sd_rx.borrow() {
                    break;
                }
                tokio::select! {
                    biased;
                    changed = sd_rx.changed() => {
                        if changed.is_err() || *sd_rx.borrow() {
                            break;
                        }
                    }
                    _ = ticker.tick() => {
                        if closed.load(Ordering::Acquire) {
                            break;
                        }
                        if control_dc.ready_state() == RTCDataChannelState::Open {
                            let ping = input.encode_ping_control(now_ms());
                            let _ = control_dc.send_text(ping).await;
                        }

                        let now = Instant::now();
                        let elapsed_secs = now.duration_since(last_tick).as_secs_f64().max(0.05);
                        last_tick = now;

                        let cur_frames = stats_state.video_frames.load(Ordering::Relaxed);
                        let cur_bytes = stats_state.video_bytes.load(Ordering::Relaxed);
                        let packets_lost = stats_state.packets_lost.load(Ordering::Relaxed);

                        let delta_frames = cur_frames.saturating_sub(prev_frames);
                        let delta_bytes = cur_bytes.saturating_sub(prev_bytes);
                        prev_frames = cur_frames;
                        prev_bytes = cur_bytes;

                        let video_fps = (delta_frames as f64 / elapsed_secs).round() as u32;
                        let bitrate_kbps = ((delta_bytes as f64 * 8.0) / 1000.0 / elapsed_secs).round() as u32;

                        let ice_path = detect_ice_path(&pc).await;
                        let rtt_ms = *stats_state.rtt_ms.lock().unwrap_or_else(|e| e.into_inner());
                        let tel = stats_state
                            .telemetry
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .clone();

                        let width = match stats_state.video_width.load(Ordering::Relaxed) {
                            0 => tel.width,
                            w => w,
                        };
                        let height = match stats_state.video_height.load(Ordering::Relaxed) {
                            0 => tel.height,
                            h => h,
                        };

                        listener.on_stats(SessionStats {
                            rtt_ms,
                            video_fps,
                            video_width: width,
                            video_height: height,
                            bitrate_kbps,
                            packets_lost,
                            ice_path: ice_path.to_string(),
                            capture_fps: tel.capture_fps,
                            encode_fps: tel.encode_fps,
                            encoder: tel.encoder,
                            audio_active: tel.audio_active,
                        });
                    }
                }
            }
        });
    }
}

async fn detect_ice_path(pc: &RTCPeerConnection) -> &'static str {
    let pair = pc
        .sctp()
        .transport()
        .ice_transport()
        .get_selected_candidate_pair()
        .await;
    match pair {
        Some(pair) => classify_ice_pair_display(&pair.to_string()),
        None => "unknown",
    }
}

/// 根据选中的候选对判断实际传输路径：`relay`（TURN 中继）、`ipv6`（IPv6 直连）、
/// `lan`（双方 IPv4 host 直连）、`p2p`（IPv4 打洞直连）。
///
/// RTCIceCandidatePair 的 Display 形如 `(local) udp host 10.0.0.2:5000 <-> (remote) udp srflx 1.2.3.4:6000`。
fn classify_ice_pair_display(display: &str) -> &'static str {
    fn candidate_view(part: &str) -> (Option<&str>, Option<&str>) {
        let tokens: Vec<&str> = part.split_whitespace().collect();
        let Some(index) = tokens
            .iter()
            .position(|token| *token == "udp" || *token == "tcp")
        else {
            return (None, None);
        };
        (tokens.get(index + 1).copied(), tokens.get(index + 2).copied())
    }
    fn is_ipv6_address(address: Option<&str>) -> bool {
        address
            .map(|value| value.matches(':').count() > 1)
            .unwrap_or(false)
    }

    let lower = display.to_ascii_lowercase();
    let (local_part, remote_part) = lower.split_once("<->").unwrap_or((lower.as_str(), ""));
    let (local_kind, local_address) = candidate_view(local_part);
    let (remote_kind, remote_address) = candidate_view(remote_part);
    if matches!(local_kind, Some("relay")) || matches!(remote_kind, Some("relay")) {
        "relay"
    } else if is_ipv6_address(local_address) || is_ipv6_address(remote_address) {
        "ipv6"
    } else if matches!(local_kind, Some("host")) && matches!(remote_kind, Some("host")) {
        "lan"
    } else {
        "p2p"
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

trait ControlTextSink: Send + Sync {
    fn is_control_open(&self) -> bool;
    fn write_control_text(
        &self,
        payload: String,
    ) -> impl std::future::Future<Output = Result<(), String>> + Send;
}

impl ControlTextSink for Arc<RTCDataChannel> {
    fn is_control_open(&self) -> bool {
        self.ready_state() == RTCDataChannelState::Open
    }

    async fn write_control_text(&self, payload: String) -> Result<(), String> {
        RTCDataChannel::send_text(self, payload)
            .await
            .map(|_| ())
            .map_err(|err| err.to_string())
    }
}

trait PointerTextSink: Send + Sync {
    fn pointer_ready_state(&self) -> RTCDataChannelState;
    fn pointer_buffered_amount(&self) -> impl std::future::Future<Output = usize> + Send;
    fn write_pointer_text(
        &self,
        payload: String,
    ) -> impl std::future::Future<Output = Result<(), String>> + Send;
}

impl PointerTextSink for Arc<RTCDataChannel> {
    fn pointer_ready_state(&self) -> RTCDataChannelState {
        RTCDataChannel::ready_state(self)
    }

    async fn pointer_buffered_amount(&self) -> usize {
        RTCDataChannel::buffered_amount(self).await
    }

    async fn write_pointer_text(&self, payload: String) -> Result<(), String> {
        RTCDataChannel::send_text(self, payload)
            .await
            .map(|_| ())
            .map_err(|err| err.to_string())
    }
}

/// 处理一批已经过重排窗口按序列号排好序的视频 RTP 包：解包、分发配置与 AU 并在需要时发送 PLI。
#[allow(clippy::too_many_arguments)]
async fn process_ordered_video_packets(
    pkts: Vec<webrtc::rtp::packet::Packet>,
    depacketizer: &mut H264RtpDepacketizer,
    stats_ref: &Arc<PeerStatsState>,
    listener_ref: &Arc<dyn CoreListener>,
    received_initial_keyframe: &mut bool,
    last_pli: &mut Option<Instant>,
    pc_weak: &std::sync::Weak<RTCPeerConnection>,
    control_weak: &std::sync::Weak<RTCDataChannel>,
    input_for_track: &Arc<InputEncoder>,
    ssrc: u32,
) {
    let mut need_pli = false;
    for pkt in pkts {
        stats_ref
            .video_bytes
            .fetch_add(pkt.payload.len() as u64, Ordering::Relaxed);
        let au_started_at = depacketizer.current_au_started_at();
        let out = depacketizer.push_packet(&pkt);
        if out.packets_lost_count > 0 {
            stats_ref
                .packets_lost
                .fetch_add(out.packets_lost_count, Ordering::Relaxed);
        }
        need_pli |= out.packet_loss;
        if let Some(cfg) = out.video_config {
            if cfg.width > 0 {
                stats_ref.video_width.store(cfg.width, Ordering::Relaxed);
            }
            if cfg.height > 0 {
                stats_ref.video_height.store(cfg.height, Ordering::Relaxed);
            }
            listener_ref.on_video_config(cfg);
        }
        for au in out.access_units {
            if !*received_initial_keyframe {
                if !au.keyframe {
                    // 首个关键帧到来前忽略不可解码的 P 帧并请求 PLI。
                    need_pli = true;
                    continue;
                }
                *received_initial_keyframe = true;
            }
            // 丢弃超过陈旧阈值才完成拼装的极端延迟非关键帧，保留关键帧以保证恢复。
            if !au.keyframe
                && au_started_at.is_some_and(|t| t.elapsed() > STALE_NON_KEYFRAME_THRESHOLD)
            {
                continue;
            }
            if au.width > 0 {
                stats_ref.video_width.store(au.width, Ordering::Relaxed);
            }
            if au.height > 0 {
                stats_ref.video_height.store(au.height, Ordering::Relaxed);
            }
            stats_ref.video_frames.fetch_add(1, Ordering::Relaxed);
            listener_ref.on_video_au(au);
        }
    }
    if need_pli && last_pli.is_none_or(|t| t.elapsed() >= PLI_MIN_INTERVAL) {
        *last_pli = Some(Instant::now());
        if let Some(pc_ref) = pc_weak.upgrade() {
            let _ = pc_ref
                .write_rtcp(&[Box::new(PictureLossIndication {
                    sender_ssrc: 0,
                    media_ssrc: ssrc,
                })])
                .await;
        }
        if !*received_initial_keyframe
            && let Some(dc) = control_weak.upgrade()
            && dc.ready_state() == RTCDataChannelState::Open
        {
            let _ = dc
                .send_text(input_for_track.encode_request_keyframe())
                .await;
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_control_writer(
    control_dc: Arc<RTCDataChannel>,
    pc_weak: std::sync::Weak<RTCPeerConnection>,
    video_ssrc: Arc<AtomicU32>,
    listener: Arc<dyn CoreListener>,
    closed: Arc<AtomicBool>,
    sd_rx: watch::Receiver<bool>,
    control_rx: mpsc::UnboundedReceiver<String>,
    pli_notify: Arc<Notify>,
) {
    run_control_writer_with_sink(
        control_dc,
        Some((pc_weak, video_ssrc)),
        listener,
        closed,
        sd_rx,
        control_rx,
        pli_notify,
    )
    .await;
}

async fn run_control_writer_with_sink<S: ControlTextSink>(
    sink: S,
    pli_target: Option<(std::sync::Weak<RTCPeerConnection>, Arc<AtomicU32>)>,
    listener: Arc<dyn CoreListener>,
    closed: Arc<AtomicBool>,
    mut sd_rx: watch::Receiver<bool>,
    mut control_rx: mpsc::UnboundedReceiver<String>,
    pli_notify: Arc<Notify>,
) {
    loop {
        if closed.load(Ordering::Acquire) || *sd_rx.borrow() {
            break;
        }
        tokio::select! {
            biased;
            changed = sd_rx.changed() => {
                if changed.is_err() || *sd_rx.borrow() {
                    break;
                }
            }
            maybe_payload = control_rx.recv() => {
                let Some(payload) = maybe_payload else {
                    break;
                };
                if closed.load(Ordering::Acquire) || *sd_rx.borrow() {
                    break;
                }
                if !sink.is_control_open() {
                    continue;
                }
                if let Err(err) = sink.write_control_text(payload).await
                    && !closed.load(Ordering::Acquire)
                    && sink.is_control_open()
                {
                    warn!(error = %err, "control DataChannel 发送输入失败");
                    listener.on_error(
                        "input_send_failed".to_string(),
                        format!("发送控制输入失败: {err}"),
                    );
                }
            }
            _ = pli_notify.notified() => {
                if closed.load(Ordering::Acquire) || *sd_rx.borrow() {
                    break;
                }
                if let Some((pc_weak, video_ssrc)) = &pli_target {
                    let ssrc = video_ssrc.load(Ordering::Relaxed);
                    if ssrc != 0
                        && let Some(pc_ref) = pc_weak.upgrade()
                    {
                        let _ = pc_ref
                            .write_rtcp(&[Box::new(PictureLossIndication {
                                sender_ssrc: 0,
                                media_ssrc: ssrc,
                            })])
                            .await;
                    }
                }
            }
        }
    }
}

async fn run_pointer_writer(
    pointer_dc: Arc<RTCDataChannel>,
    pointer_slot: Arc<SyncMutex<PendingPointerSlot>>,
    pointer_notify: Arc<Notify>,
    pointer_open_notify: Arc<Notify>,
    pointer_buffered_low_notify: Arc<Notify>,
    closed: Arc<AtomicBool>,
    sd_rx: watch::Receiver<bool>,
) {
    run_pointer_writer_with_sink(
        pointer_dc,
        pointer_slot,
        pointer_notify,
        pointer_open_notify,
        pointer_buffered_low_notify,
        closed,
        sd_rx,
    )
    .await;
}

async fn run_pointer_writer_with_sink<S: PointerTextSink>(
    sink: S,
    pointer_slot: Arc<SyncMutex<PendingPointerSlot>>,
    pointer_notify: Arc<Notify>,
    pointer_open_notify: Arc<Notify>,
    pointer_buffered_low_notify: Arc<Notify>,
    closed: Arc<AtomicBool>,
    mut sd_rx: watch::Receiver<bool>,
) {
    loop {
        if closed.load(Ordering::Acquire) || *sd_rx.borrow() {
            break;
        }

        let is_empty = pointer_slot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_empty();
        if is_empty {
            tokio::select! {
                biased;
                changed = sd_rx.changed() => {
                    if changed.is_err() || *sd_rx.borrow() {
                        break;
                    }
                }
                _ = pointer_notify.notified() => {}
            }
            continue;
        }

        match sink.pointer_ready_state() {
            RTCDataChannelState::Open => {}
            RTCDataChannelState::Connecting => {
                tokio::select! {
                    biased;
                    changed = sd_rx.changed() => {
                        if changed.is_err() || *sd_rx.borrow() {
                            break;
                        }
                    }
                    _ = pointer_open_notify.notified() => {}
                }
                continue;
            }
            RTCDataChannelState::Closing
            | RTCDataChannelState::Closed
            | RTCDataChannelState::Unspecified => {
                break;
            }
        }

        while sink.pointer_buffered_amount().await > POINTER_MAX_BUFFERED_BYTES {
            if closed.load(Ordering::Acquire)
                || *sd_rx.borrow()
                || sink.pointer_ready_state() != RTCDataChannelState::Open
            {
                break;
            }
            tokio::select! {
                biased;
                changed = sd_rx.changed() => {
                    if changed.is_err() || *sd_rx.borrow() {
                        return;
                    }
                }
                _ = tokio::time::timeout(
                    POINTER_BACKPRESSURE_FALLBACK,
                    pointer_buffered_low_notify.notified(),
                ) => {}
            }
        }

        if closed.load(Ordering::Acquire)
            || *sd_rx.borrow()
            || sink.pointer_ready_state() != RTCDataChannelState::Open
        {
            continue;
        }

        let next_payload = {
            let mut slot = pointer_slot.lock().unwrap_or_else(|e| e.into_inner());
            slot.take_next_encoded()
        };
        if let Some(payload) = next_payload
            && let Err(err) = sink.write_pointer_text(payload).await
            && !closed.load(Ordering::Acquire)
            && sink.pointer_ready_state() == RTCDataChannelState::Open
        {
            warn!(error = %err, "pointer DataChannel 发送指针输入失败");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    use crate::types::NoopCoreListener;

    #[test]
    fn classifies_selected_ice_pair_path() {
        assert_eq!(
            classify_ice_pair_display("(local) udp host 10.0.0.2:5000 <-> (remote) udp host 10.0.0.3:6000"),
            "lan"
        );
        assert_eq!(
            classify_ice_pair_display("(local) udp host 10.0.0.2:5000 <-> (remote) udp srflx 203.0.113.9:6000 related 10.0.0.3:6000"),
            "p2p"
        );
        assert_eq!(
            classify_ice_pair_display("(local) udp srflx 203.0.113.8:5000 related 10.0.0.2:5000 <-> (remote) udp srflx 203.0.113.9:6000 related 10.0.0.3:6000"),
            "p2p"
        );
        assert_eq!(
            classify_ice_pair_display("(local) udp host [2408:8207::1]:5000 <-> (remote) udp host [2408:8207::2]:6000"),
            "ipv6"
        );
        assert_eq!(
            classify_ice_pair_display("(local) udp srflx 203.0.113.8:5000 related 10.0.0.2:5000 <-> (remote) udp relay 203.0.113.10:49160 related 10.0.0.3:6000"),
            "relay"
        );
        assert_eq!(
            classify_ice_pair_display("(local) udp relay 203.0.113.10:49160 related [2408:8207::1]:5000 <-> (remote) udp host [2408:8207::2]:6000"),
            "relay"
        );
    }

    struct MockControlSink {
        open: AtomicBool,
        fail_next: AtomicBool,
        sent: SyncMutex<Vec<String>>,
    }

    impl MockControlSink {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                open: AtomicBool::new(true),
                fail_next: AtomicBool::new(false),
                sent: SyncMutex::new(Vec::new()),
            })
        }
    }

    impl ControlTextSink for Arc<MockControlSink> {
        fn is_control_open(&self) -> bool {
            self.open.load(Ordering::Acquire)
        }

        async fn write_control_text(&self, payload: String) -> Result<(), String> {
            if self.fail_next.swap(false, Ordering::AcqRel) {
                return Err("simulated sctp write failure".to_string());
            }
            self.sent.lock().unwrap().push(payload);
            Ok(())
        }
    }

    struct MockPointerSink {
        buffered: AtomicUsize,
        sent: SyncMutex<Vec<String>>,
        sent_notify: Notify,
    }

    impl MockPointerSink {
        fn new(initial_buffered: usize) -> Arc<Self> {
            Arc::new(Self {
                buffered: AtomicUsize::new(initial_buffered),
                sent: SyncMutex::new(Vec::new()),
                sent_notify: Notify::new(),
            })
        }
    }

    impl PointerTextSink for Arc<MockPointerSink> {
        fn pointer_ready_state(&self) -> RTCDataChannelState {
            RTCDataChannelState::Open
        }

        async fn pointer_buffered_amount(&self) -> usize {
            self.buffered.load(Ordering::Acquire)
        }

        async fn write_pointer_text(&self, payload: String) -> Result<(), String> {
            self.sent.lock().unwrap().push(payload);
            self.sent_notify.notify_waiters();
            Ok(())
        }
    }

    struct ErrorRecordingListener {
        errors: SyncMutex<Vec<(String, String)>>,
        notify: Notify,
    }

    impl ErrorRecordingListener {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                errors: SyncMutex::new(Vec::new()),
                notify: Notify::new(),
            })
        }
    }

    impl CoreListener for ErrorRecordingListener {
        fn on_error(&self, code: String, message: String) {
            self.errors.lock().unwrap().push((code, message));
            self.notify.notify_waiters();
        }
    }

    #[test]
    fn pending_pointer_slot_coalesces_and_drains_in_strict_order() {
        let mut slot = PendingPointerSlot::default();
        assert!(slot.is_empty());

        // rel 先到，随后 abs 到来必须清除旧 rel。
        assert!(slot.push_rel(10.0, -5.0, 1));
        assert_eq!(slot.rel, Some((10.0, -5.0, 1)));
        slot.push_abs(1.5, -0.25, 2);
        assert_eq!(slot.abs, Some((1.0, 0.0, 2)));
        assert!(slot.rel.is_none());

        // 新的 abs 覆盖旧 abs。
        slot.push_abs(0.4, 0.6, 3);
        assert_eq!(slot.abs, Some((0.4, 0.6, 3)));

        // rel 累加并更新最新 seq，且不清除 abs；非有限值与 (0,0) 被忽略。
        assert!(!slot.push_rel(0.0, 0.0, 4));
        assert!(!slot.push_rel(f64::NAN, 1.0, 5));
        assert!(!slot.push_rel(1.0, f64::INFINITY, 6));
        assert!(slot.push_rel(3.5, -2.0, 7));
        assert!(slot.push_rel(-1.5, 6.0, 8));
        assert_eq!(slot.abs, Some((0.4, 0.6, 3)));
        assert_eq!(slot.rel, Some((2.0, 4.0, 8)));

        // wheel 累加有限值。
        assert!(!slot.push_wheel(0.0, 0.0));
        assert!(slot.push_wheel(f64::INFINITY, -120.0));
        assert!(slot.push_wheel(15.0, -60.0));
        assert_eq!(slot.wheel, Some((15.0, -180.0)));

        // touch_move 用最新清洗后的触控点替换旧值。
        assert!(slot.push_touch_move(
            &[TouchPoint {
                id: 1,
                x: 0.1,
                y: 0.2,
                pressure: None,
                radius_x: None,
                radius_y: None,
            }],
            9,
        ));
        assert!(slot.push_touch_move(
            &[TouchPoint {
                id: 1,
                x: 1.8,
                y: -0.5,
                pressure: None,
                radius_x: None,
                radius_y: None,
            }],
            10,
        ));

        // 严格刷出顺序：abs -> rel -> wheel -> touch_move。
        let p1: PointerMessage = serde_json::from_str(&slot.take_next_encoded().unwrap()).unwrap();
        let p2: PointerMessage = serde_json::from_str(&slot.take_next_encoded().unwrap()).unwrap();
        let p3: PointerMessage = serde_json::from_str(&slot.take_next_encoded().unwrap()).unwrap();
        let p4: PointerMessage = serde_json::from_str(&slot.take_next_encoded().unwrap()).unwrap();
        assert!(slot.take_next_encoded().is_none());
        assert!(slot.is_empty());

        assert_eq!(
            p1,
            PointerMessage::MouseMove {
                x: 0.4,
                y: 0.6,
                seq: 3
            }
        );
        assert_eq!(
            p2,
            PointerMessage::MouseMoveRelative {
                dx: 2.0,
                dy: 4.0,
                seq: 8
            }
        );
        assert_eq!(
            p3,
            PointerMessage::MouseWheel {
                delta_x: 15.0,
                delta_y: -180.0
            }
        );
        match p4 {
            PointerMessage::TouchMove { seq, points } => {
                assert_eq!(seq, 10);
                assert_eq!(points.len(), 1);
                assert_eq!(points[0].x, 1.0);
                assert_eq!(points[0].y, 0.0);
            }
            other => panic!("expected TouchMove, got {other:?}"),
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn control_writer_preserves_strict_fifo_and_surfaces_send_errors() {
        let sink = MockControlSink::new();
        let listener = ErrorRecordingListener::new();
        let closed = Arc::new(AtomicBool::new(false));
        let (sd_tx, sd_rx) = watch::channel(false);
        let (tx, rx) = mpsc::unbounded_channel();
        let pli_notify = Arc::new(Notify::new());
        let encoder = InputEncoder::new();

        let writer_handle = tokio::spawn(run_control_writer_with_sink(
            Arc::clone(&sink),
            None,
            Arc::clone(&listener) as Arc<dyn CoreListener>,
            Arc::clone(&closed),
            sd_rx,
            rx,
            pli_notify,
        ));

        for i in 0..64 {
            let msg = encoder.encode_mouse_button(
                MouseButtonKind::Left,
                i % 2 == 0,
                Some(0.5),
                Some(0.5),
            );
            tx.send(msg).unwrap();
        }

        // 等待全部 64 条 FIFO 刷出并校验 seq 严格单调递增。
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if sink.sent.lock().unwrap().len() == 64 {
                break;
            }
            assert!(Instant::now() < deadline, "timed out waiting for FIFO drain");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let seqs: Vec<u32> = sink
            .sent
            .lock()
            .unwrap()
            .iter()
            .map(|raw| match serde_json::from_str::<ControlMessage>(raw).unwrap() {
                ControlMessage::MouseButton { seq: Some(seq), .. } => seq,
                other => panic!("unexpected message: {other:?}"),
            })
            .collect();
        assert_eq!(seqs, (1..=64u32).collect::<Vec<_>>());
        assert!(listener.errors.lock().unwrap().is_empty());

        // 模拟打开通道上的写入失败，应通过 on_error("input_send_failed", ...) 上报。
        sink.fail_next.store(true, Ordering::Release);
        tx.send(encoder.encode_key_event("KeyA", true)).unwrap();
        let err_deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if !listener.errors.lock().unwrap().is_empty() {
                break;
            }
            assert!(
                Instant::now() < err_deadline,
                "expected input_send_failed callback"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(listener.errors.lock().unwrap()[0].0, "input_send_failed");

        closed.store(true, Ordering::Release);
        let _ = sd_tx.send(true);
        tokio::time::timeout(Duration::from_secs(2), writer_handle)
            .await
            .expect("control_writer should exit promptly")
            .unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn pointer_writer_coalesces_under_backpressure_without_dropping() {
        let sink = MockPointerSink::new(POINTER_MAX_BUFFERED_BYTES + 1024);
        let slot = Arc::new(SyncMutex::new(PendingPointerSlot::default()));
        let pointer_notify = Arc::new(Notify::new());
        let open_notify = Arc::new(Notify::new());
        let low_notify = Arc::new(Notify::new());
        let closed = Arc::new(AtomicBool::new(false));
        let (sd_tx, sd_rx) = watch::channel(false);

        let writer = tokio::spawn(run_pointer_writer_with_sink(
            Arc::clone(&sink),
            Arc::clone(&slot),
            Arc::clone(&pointer_notify),
            Arc::clone(&open_notify),
            Arc::clone(&low_notify),
            Arc::clone(&closed),
            sd_rx,
        ));

        // 缓冲高于阈值期间连续推入多次 abs / rel / wheel，均应持续合并而非丢弃。
        {
            let mut guard = slot.lock().unwrap();
            guard.push_abs(0.1, 0.1, 1);
            guard.push_abs(0.8, 0.9, 2);
            guard.push_rel(4.0, -2.0, 3);
            guard.push_rel(6.0, 5.0, 4);
            guard.push_wheel(0.0, -120.0);
            guard.push_wheel(0.0, -120.0);
        }
        pointer_notify.notify_one();
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(
            sink.sent.lock().unwrap().is_empty(),
            "must wait while buffered_amount > POINTER_MAX_BUFFERED_BYTES"
        );

        // 缓冲回落并触发 low_notify 后应按 abs -> rel -> wheel 顺序立即刷出全部合并状态。
        sink.buffered.store(0, Ordering::Release);
        low_notify.notify_one();

        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if sink.sent.lock().unwrap().len() == 3 {
                break;
            }
            assert!(Instant::now() < deadline, "timed out waiting for pointer flush");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let sent = sink.sent.lock().unwrap().clone();
        assert_eq!(
            serde_json::from_str::<PointerMessage>(&sent[0]).unwrap(),
            PointerMessage::MouseMove {
                x: 0.8,
                y: 0.9,
                seq: 2
            }
        );
        assert_eq!(
            serde_json::from_str::<PointerMessage>(&sent[1]).unwrap(),
            PointerMessage::MouseMoveRelative {
                dx: 10.0,
                dy: 3.0,
                seq: 4
            }
        );
        assert_eq!(
            serde_json::from_str::<PointerMessage>(&sent[2]).unwrap(),
            PointerMessage::MouseWheel {
                delta_x: 0.0,
                delta_y: -240.0
            }
        );

        closed.store(true, Ordering::Release);
        let _ = sd_tx.send(true);
        tokio::time::timeout(Duration::from_secs(2), writer)
            .await
            .expect("pointer_writer should exit promptly")
            .unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn enqueue_assigns_monotonic_seq_at_call_site() {
        let (ev_tx, _ev_rx) = mpsc::unbounded_channel();
        let peer = Arc::new(
            ControllerPeer::new(
                "seq-test".to_string(),
                Vec::new(),
                Arc::new(NoopCoreListener),
                ev_tx,
            )
            .await
            .expect("create peer"),
        );

        // 多次调用 enqueue_mouse_move / enqueue_mouse_move_relative，在调用点严格递增 seq。
        peer.enqueue_mouse_move(0.2, 0.3).expect("abs 1");
        let seq1 = peer.pointer_slot.lock().unwrap().abs.unwrap().2;
        peer.enqueue_mouse_move(0.4, 0.5).expect("abs 2");
        let seq2 = peer.pointer_slot.lock().unwrap().abs.unwrap().2;
        peer.enqueue_mouse_move_relative(2.0, -1.0).expect("rel 3");
        let seq3 = peer.pointer_slot.lock().unwrap().rel.unwrap().2;
        assert!(seq1 < seq2 && seq2 < seq3);

        // 关闭后同步入队返回 InvalidState 错误。
        peer.close().await;
        assert!(matches!(
            peer.enqueue_mouse_move(0.5, 0.5),
            Err(CoreError::InvalidState(_))
        ));
        assert!(matches!(
            peer.enqueue_mouse_button(MouseButtonKind::Left, true, None, None),
            Err(CoreError::InvalidState(_))
        ));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn controller_peer_close_breaks_event_loop_reference_cycle_promptly() {
        let (ev_tx, mut ev_rx) = mpsc::unbounded_channel::<PeerInternalEvent>();
        let peer = Arc::new(
            ControllerPeer::new(
                "cycle-test".to_string(),
                Vec::new(),
                Arc::new(NoopCoreListener),
                ev_tx,
            )
            .await
            .expect("create peer"),
        );
        let weak = Arc::downgrade(&peer);

        // 模拟 run_peer_event_loop 持有 Arc<ControllerPeer> 与 peer_ev_rx，并通过 subscribe_shutdown 退出。
        let loop_peer = Arc::clone(&peer);
        let loop_task = tokio::spawn(async move {
            let mut shutdown_rx = loop_peer.subscribe_shutdown();
            loop {
                if *shutdown_rx.borrow() {
                    break;
                }
                tokio::select! {
                    biased;
                    changed = shutdown_rx.changed() => {
                        if changed.is_err() || *shutdown_rx.borrow() {
                            break;
                        }
                    }
                    maybe_ev = ev_rx.recv() => {
                        if maybe_ev.is_none() {
                            break;
                        }
                    }
                }
            }
        });

        peer.close().await;
        drop(peer);

        tokio::time::timeout(Duration::from_secs(2), loop_task)
            .await
            .expect("peer event loop must exit immediately on close")
            .unwrap();

        let deadline = Instant::now() + Duration::from_secs(2);
        while weak.upgrade().is_some() {
            assert!(
                Instant::now() < deadline,
                "ControllerPeer leaked via reference cycle after close()"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}
