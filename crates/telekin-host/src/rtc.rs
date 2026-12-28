//! Windows 被控端 WebRTC 会话引擎模块。
//!
//! 职责：
//! - 使用纯 Rust `webrtc-rs` 构建 `RTCPeerConnection`，注册 H.264 视频轨与 Opus 音频轨；
//! - 完成 SDP Offer/Answer 协商、Trickle ICE 候选收发（支持 STUN/TURN）；
//! - 驱动桌面采集与多格式编码，经 RTP 或 `media_raw` 推流，响应 RTCP PLI 与运行期画质/显示器热切换；
//! - 驱动 WASAPI 系统音频 -> Opus 推流；
//! - 解析 `pointer` / `control` DataChannel，执行键鼠注入、双向剪贴板同步与遥测上报；
//! - 同步控制端的锁定键状态，并通过控制通道上报主机光标形状；
//! - 在会话结束时通知后台任务退出、关闭 PeerConnection，并释放仍按下的键鼠输入。
//!
//! 通过 Tokio 调度采集、编码和数据通道任务。上层信令负责账号认证、会话路由和重连。

use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex as SyncMutex, Weak};
use std::time::{Duration, Instant};

use telekin_protocol::{
    AudioProcessingMode, CONTROL_CHANNEL_LABEL, ChromaSubsampling, ClipboardSource, ColorDepth,
    ConsentStatus, ControlChunkAssembler, ControlMessage, ControlOwnershipMode, CursorShapeKind,
    FILE_CHANNEL_LABEL, MIC_UPLINK_CHANNEL_LABEL, MIC_UPLINK_MAX_FRAME_BYTES,
    encode_control_message_frames,
    GamepadState, HostFeatureState, IceServerConfig, MAX_GAMEPAD_SLOTS, MAX_TOUCH_POINTS,
    MAX_VIRTUAL_MONITORS, MEDIA_CHANNEL_LABEL, MEDIA_KEYFRAME_CHANNEL_LABEL, MediaTransportMode,
    MonitorInfo, POINTER_CHANNEL_LABEL, PointerMessage, PrivilegeLevel, QualityTier,
    SignalingMessage, StreamConfig, TouchEventPhase, TouchPoint, VideoCodec, VirtualDisplayCommand,
};
use tokio::sync::{Mutex, Notify, RwLock, mpsc, oneshot, watch};
use tracing::{debug, info, warn};
use webrtc::api::APIBuilder;
use webrtc::api::interceptor_registry::register_default_interceptors;
use webrtc::api::media_engine::{MIME_TYPE_H264, MIME_TYPE_OPUS, MediaEngine};
use webrtc::api::setting_engine::SettingEngine;
use webrtc::data_channel::RTCDataChannel;
use webrtc::data_channel::data_channel_message::DataChannelMessage;
use webrtc::data_channel::data_channel_state::RTCDataChannelState;
use webrtc::ice_transport::ice_candidate::RTCIceCandidateInit;
use webrtc::ice_transport::ice_server::RTCIceServer;
use webrtc::interceptor::registry::Registry;
use webrtc::media::Sample;
use webrtc::peer_connection::RTCPeerConnection;
use webrtc::peer_connection::configuration::RTCConfiguration;
use webrtc::peer_connection::peer_connection_state::RTCPeerConnectionState;
use webrtc::peer_connection::sdp::session_description::RTCSessionDescription;
use webrtc::rtcp::payload_feedbacks::full_intra_request::FullIntraRequest;
use webrtc::rtcp::payload_feedbacks::picture_loss_indication::PictureLossIndication;
use webrtc::rtcp::payload_feedbacks::receiver_estimated_maximum_bitrate::ReceiverEstimatedMaximumBitrate;
use webrtc::rtp_transceiver::RTCPFeedback;
use webrtc::rtp_transceiver::rtp_codec::{
    RTCRtpCodecCapability, RTCRtpCodecParameters, RTPCodecType,
};
use webrtc::track::track_local::TrackLocal;
use webrtc::track::track_local::track_local_static_sample::TrackLocalStaticSample;

use crate::agent_hub::{AgentControlHub, HostAgentEvent};
use crate::audio::{
    AudioPipelineOptions, MicUplinkPlayer, SystemAudioPipeline, enumerate_audio_devices,
    should_mute_physical_endpoint,
};
use crate::builtin_agent::start_builtin_agent_task;
use crate::capture::{
    CapturedFrameRef, FramePixelFormat, FrameSource, HostCursorState, create_frame_source,
    enumerate_monitors,
};
use crate::clipboard::ClipboardPayload;
use crate::config::{HostConfig, MAX_STREAM_BITRATE_KBPS, MAX_STREAM_FPS};
use crate::desktop_controller::DesktopController;
use crate::display::{DisplayTopologyManager, DwmPrivacyScreen, PrivacyScreenController};
use crate::encoder::{
    EncoderParams, EncoderQualityLevel, InputPixelFormat, ResolvedEncoder, VideoEncodeProfile,
    VideoEncoder, build_profile_ffmpeg_args_with_quality, compute_output_dimensions,
    encoder_quality_level_for_tier, profile_supports_nv12_input,
};
use crate::file_transfer::{FileOfferResult, FileTransferReceiver, decode_file_chunk};
use crate::gamepad::GamepadManager;
use crate::gpu_policy::{EvaluatedCodecPolicy, detect_and_evaluate_policy};
use crate::media_transport::{
    EncodedVideoFrame, HostCodecCapabilities, MAX_DELTA_FRAME_AGE,
    probe_codec_capabilities_with_policy, send_frame_over_data_channel,
};
use crate::service::{
    detect_privilege_level, ensure_thread_on_input_desktop, query_service_status, trigger_send_sas,
};
use crate::signaling::{ConsentHandler, HostConsentDecision};

const DISABLED_FEATURE_MESSAGE: &str = "主机已禁用输入（--disable-input），无法执行此桌面操作";
const CONSENT_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_UNSEQUENCED_CLIPBOARD_QUEUE: usize = 16;

/// 进程级缓存：同一台主机在多次连接之间复用 GPU 策略与 FFmpeg 编码能力探测结果，
/// 避免每次建立会话都重新启动 FFmpeg 探测进程而拉长首帧等待。
struct CachedCodecProbe {
    key: String,
    gpu_policy: EvaluatedCodecPolicy,
    codec_caps: HostCodecCapabilities,
}

static CODEC_PROBE_CACHE: SyncMutex<Option<CachedCodecProbe>> = SyncMutex::new(None);

/// 进程级记录最近一次在实际采集输入上失败后回退的编码器，避免每次新会话都重新等待
/// 硬件编码器首帧超时（例如 AMF 在当前桌面分辨率/驱动下无法出帧时直接使用 libx264）。
static RUNTIME_ENCODER_FALLBACK: SyncMutex<Option<ResolvedEncoder>> = SyncMutex::new(None);

/// 首帧等待上限：硬件编码器在真实采集输入上迟迟不出帧时尽快回退，避免连接加载过久。
const ENCODER_FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(2);

fn preferred_runtime_encoder(initial: ResolvedEncoder) -> ResolvedEncoder {
    RUNTIME_ENCODER_FALLBACK
        .lock()
        .ok()
        .and_then(|guard| *guard)
        .unwrap_or(initial)
}

fn remember_runtime_encoder_fallback(encoder: ResolvedEncoder) {
    if let Ok(mut guard) = RUNTIME_ENCODER_FALLBACK.lock() {
        *guard = Some(encoder);
    }
}

fn cached_codec_probe(
    ffmpeg_path: &str,
    policy_path: Option<&std::path::Path>,
    extra_encoders: &[String],
    extra_codecs: &[telekin_protocol::VideoCodec],
) -> (EvaluatedCodecPolicy, HostCodecCapabilities) {
    let key = format!(
        "{ffmpeg_path}\x1f{policy_path:?}\x1f{extra_encoders:?}\x1f{extra_codecs:?}"
    );
    if let Ok(guard) = CODEC_PROBE_CACHE.lock()
        && let Some(cached) = guard.as_ref()
        && cached.key == key
    {
        return (cached.gpu_policy.clone(), cached.codec_caps.clone());
    }
    let policy = detect_and_evaluate_policy(policy_path, extra_encoders, extra_codecs);
    let caps = probe_codec_capabilities_with_policy(ffmpeg_path, &policy);
    if let Ok(mut guard) = CODEC_PROBE_CACHE.lock() {
        *guard = Some(CachedCodecProbe {
            key,
            gpu_policy: policy.clone(),
            codec_caps: caps.clone(),
        });
    }
    (policy, caps)
}

/// 等待 WebRTC 媒体传输真正就绪后再启动采集/编码，避免首帧 IDR 在 DTLS/SRTP 建立前被丢弃。
async fn wait_for_media_ready(
    ready_rx: &mut watch::Receiver<bool>,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> bool {
    loop {
        if *ready_rx.borrow() {
            return true;
        }
        if *shutdown_rx.borrow() {
            return false;
        }
        tokio::select! {
            biased;
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    return false;
                }
            }
            changed = ready_rx.changed() => {
                if changed.is_err() {
                    return false;
                }
            }
        }
    }
}

#[derive(Default)]
struct InboundClipboardState {
    highest_seq: u64,
    pending_sequenced: Option<(u64, ClipboardPayload)>,
    unsequenced_queue: VecDeque<ClipboardPayload>,
}

/// 入站远端剪贴板有界串行队列（带单调 `seq` 纪元防乱序覆盖）。
///
/// `webrtc-rs` 的 `on_message` 回调按消息独立 spawn 异步任务，高并发连续到达的多条
/// `ClipboardSync` 可能逆序入队。对于携带 `seq > 0` 的消息，仅接受严格大于当前最高
/// 纪元 `highest_seq` 的最新负载并合并中间待写项；对于无序号旧客户端（`seq == 0`），
/// 放入有界 FIFO 队列顺序消费，由唯一后台消费者逐条串行写入 OS 剪贴板。
#[derive(Default)]
struct InboundClipboardQueue {
    state: SyncMutex<InboundClipboardState>,
    notify: Notify,
}

impl InboundClipboardQueue {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn push(&self, seq: u64, payload: ClipboardPayload) -> bool {
        let accepted = {
            let mut state = self.state.lock().unwrap_or_else(|err| err.into_inner());
            if seq > 0 {
                if seq <= state.highest_seq {
                    false
                } else {
                    state.highest_seq = seq;
                    state.pending_sequenced = Some((seq, payload));
                    true
                }
            } else {
                while state.unsequenced_queue.len() >= MAX_UNSEQUENCED_CLIPBOARD_QUEUE {
                    state.unsequenced_queue.pop_front();
                }
                state.unsequenced_queue.push_back(payload);
                true
            }
        };
        if accepted {
            self.notify.notify_one();
        }
        accepted
    }

    fn pop_next(&self) -> Option<(u64, ClipboardPayload)> {
        let mut state = self.state.lock().unwrap_or_else(|err| err.into_inner());
        if let Some(item) = state.pending_sequenced.take() {
            return Some(item);
        }
        state.unsequenced_queue.pop_front().map(|p| (0, p))
    }

    /// 校验已出队项在写入前是否已被更高 `seq` 取代（仅用于 `seq > 0`）。
    fn is_stale(&self, seq: u64) -> bool {
        if seq == 0 {
            return false;
        }
        let state = self.state.lock().unwrap_or_else(|err| err.into_inner());
        seq < state.highest_seq
    }
}

/// 会话级本机接入确认配置（默认不启用确认回调，保留同账号无人值守直连）。
#[derive(Clone, Default)]
pub(crate) struct SessionConsentOptions {
    pub handler: Option<ConsentHandler>,
    pub trusted_clients: Arc<RwLock<HashSet<String>>>,
}

fn is_client_trusted(
    client_name: &str,
    config_trusted: &[String],
    runtime_trusted: &HashSet<String>,
) -> bool {
    let trimmed = client_name.trim();
    if trimmed.is_empty() {
        return false;
    }
    runtime_trusted.contains(trimmed)
        || config_trusted.iter().any(|entry| entry.trim() == trimmed)
}

/// 等待控制端首个 StreamConfig 到达（最多 500ms）：主机默认 30fps/4Mbps 通常与控制端
/// 画质档位不同，如果先按默认参数启动编码器再应用配置，会导致一次不必要的编码器重建。
async fn wait_for_initial_stream_config(
    rx: &mut watch::Receiver<bool>,
    timeout: Duration,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> bool {
    if *rx.borrow() {
        return true;
    }
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if *rx.borrow() {
            return true;
        }
        if *shutdown_rx.borrow() {
            return false;
        }
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return true;
        }
        tokio::select! {
            biased;
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    return false;
                }
            }
            changed = rx.changed() => {
                if changed.is_err() {
                    return true;
                }
            }
            _ = tokio::time::sleep(remaining) => return true,
        }
    }
}

/// 在本机确认放行前挂起媒体与桌面同步管线，会话关闭时立即退出。
async fn wait_for_consent(
    approved: &AtomicBool,
    notify: &Notify,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> bool {
    while !approved.load(Ordering::Acquire) {
        if *shutdown_rx.borrow() {
            return false;
        }
        let notified = notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if approved.load(Ordering::Acquire) {
            return !*shutdown_rx.borrow();
        }
        tokio::select! {
            biased;
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    return false;
                }
            }
            _ = notified => {}
        }
    }
    !*shutdown_rx.borrow()
}

type DataChannelSlot = Arc<Mutex<Option<Arc<RTCDataChannel>>>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyframeRequestAction {
    IgnoreRecentIdr,
    WakeCaptureOnly,
    RebuildEncoder,
}

fn decide_keyframe_action(
    last_idr_elapsed: Duration,
    last_rebuild_elapsed: Duration,
    wake_elapsed: Option<Duration>,
    force_initial: bool,
) -> KeyframeRequestAction {
    use KeyframeRequestAction::*;
    if force_initial {
        if last_idr_elapsed >= Duration::from_millis(600) {
            RebuildEncoder
        } else {
            IgnoreRecentIdr
        }
    } else if last_idr_elapsed < Duration::from_millis(500) {
        IgnoreRecentIdr
    } else if last_rebuild_elapsed < Duration::from_secs(4)
        || last_idr_elapsed < Duration::from_millis(1500)
        || wake_elapsed.is_none_or(|elapsed| elapsed < Duration::from_millis(1100))
    {
        WakeCaptureOnly
    } else {
        RebuildEncoder
    }
}

struct KeyframeTimingState {
    last_idr_at: Option<Instant>,
    last_rebuild_at: Option<Instant>,
    wake_started_at: Option<Instant>,
}

#[derive(Clone)]
struct CaptureControl {
    keyframe_timing: Arc<SyncMutex<KeyframeTimingState>>,
    force_capture_wake: Arc<AtomicBool>,
    live_fps: Arc<AtomicU32>,
    live_embed_cursor: Arc<AtomicBool>,
}

impl CaptureControl {
    fn new(fps: u32) -> Self {
        Self {
            keyframe_timing: Arc::new(SyncMutex::new(KeyframeTimingState {
                last_idr_at: None,
                last_rebuild_at: None,
                wake_started_at: None,
            })),
            force_capture_wake: Arc::new(AtomicBool::new(false)),
            live_fps: Arc::new(AtomicU32::new(fps)),
            live_embed_cursor: Arc::new(AtomicBool::new(true)),
        }
    }

    fn record_idr(&self) {
        let mut state = self.keyframe_timing.lock().unwrap();
        state.last_idr_at = Some(Instant::now());
        state.wake_started_at = None;
        self.force_capture_wake.store(false, Ordering::Relaxed);
    }

    fn has_sent_idr(&self) -> bool {
        self.keyframe_timing.lock().unwrap().last_idr_at.is_some()
    }

    fn record_encoder_rebuild(&self) {
        let mut state = self.keyframe_timing.lock().unwrap();
        state.last_rebuild_at = Some(Instant::now());
        state.wake_started_at = None;
    }

    // 统一串行化 RTCP 和控制通道的重建决定，避免并发请求穿透冷却期或在自然 GOP 恢复前强杀编码器。
    fn request_keyframe(&self, tx: &watch::Sender<LiveStreamState>, force_initial: bool) {
        let mut state = self.keyframe_timing.lock().unwrap();
        let now = Instant::now();
        if state.last_idr_at.is_none() && !force_initial {
            // 编码管线尚未产出首个 IDR（尚未启动或仍在预热）：先唤醒采集，等待自然关键帧。
            // 唤醒窗口（1.1s）耗尽仍无 IDR 时升级为重建编码器，避免控制端永久停在加载画面。
            let wake_started = *state.wake_started_at.get_or_insert(now);
            self.force_capture_wake.store(true, Ordering::Relaxed);
            let wake_elapsed = now.saturating_duration_since(wake_started);
            let last_rebuild_elapsed = state
                .last_rebuild_at
                .map_or(Duration::MAX, |at| now.saturating_duration_since(at));
            if wake_elapsed >= Duration::from_millis(1100)
                && last_rebuild_elapsed >= Duration::from_secs(4)
            {
                state.last_rebuild_at = Some(now);
                state.wake_started_at = None;
                tx.send_modify(|s| s.generation = s.generation.wrapping_add(1));
            }
            return;
        }
        let last_idr_elapsed = state
            .last_idr_at
            .map_or(Duration::MAX, |at| now.saturating_duration_since(at));
        let last_rebuild_elapsed = state
            .last_rebuild_at
            .map_or(Duration::MAX, |at| now.saturating_duration_since(at));
        match decide_keyframe_action(
            last_idr_elapsed,
            last_rebuild_elapsed,
            state
                .wake_started_at
                .map(|started| now.saturating_duration_since(started)),
            force_initial,
        ) {
            KeyframeRequestAction::IgnoreRecentIdr => {
                // 即使最近 500ms 内刚发过 IDR，也可能发生在解码端尚未就绪之前；
                // 轻量唤醒采集按目标帧率补帧，让下一个自然 GOP 边界尽快产出新 IDR。
                self.force_capture_wake.store(true, Ordering::Relaxed);
            }
            KeyframeRequestAction::WakeCaptureOnly => {
                state.wake_started_at.get_or_insert(now);
                self.force_capture_wake.store(true, Ordering::Relaxed);
            }
            KeyframeRequestAction::RebuildEncoder => {
                state.last_rebuild_at = Some(now);
                state.wake_started_at = None;
                tx.send_modify(|s| s.generation = s.generation.wrapping_add(1));
            }
        }
    }
}

fn smooth_remb_kbps(prev_kbps: u32, sample_kbps: u32) -> u32 {
    if prev_kbps == 0 {
        sample_kbps
    } else {
        ((3 * u64::from(prev_kbps) + u64::from(sample_kbps) + 2) / 4) as u32
    }
}

#[derive(Default)]
struct RembTracker {
    smoothed: u32,
    low_since: Option<Instant>,
    last_adjustment: Option<Instant>,
}

impl RembTracker {
    fn observe(&mut self, sample: u32, tx: &watch::Sender<LiveStreamState>) -> bool {
        let prev = self.smoothed;
        self.smoothed = smooth_remb_kbps(prev, sample);
        if prev.abs_diff(self.smoothed) * 100 >= prev * 15 {
            debug!(sample, smoothed = self.smoothed, "RTCP REMB 带宽估计变化");
        }
        let now = Instant::now();
        tx.send_if_modified(|s| {
            let current = s.bitrate_kbps;
            if current <= 800 || self.smoothed >= current * 65 / 100 {
                self.low_since = None;
                return false;
            }
            if now.duration_since(*self.low_since.get_or_insert(now)) < Duration::from_secs(5)
                || self
                    .last_adjustment
                    .is_some_and(|last| now.duration_since(last) < Duration::from_secs(12))
            {
                return false;
            }
            let target = (self.smoothed * 85 / 100).clamp(800, current);
            if target * 100 > current * 85 {
                return false;
            }
            s.bitrate_kbps = target;
            s.last_bitrate_rebuild_at = Some(now);
            s.generation = s.generation.wrapping_add(1);
            self.last_adjustment = Some(now);
            self.low_since = None;
            debug!(current, target, "持续低带宽，降低视频码率");
            true
        })
    }
}

fn seq_is_newer(candidate: u32, current: u32) -> bool {
    candidate == 0 || current == 0 || (candidate.wrapping_sub(current) as i32) > 0
}

#[derive(Default)]
struct PointerSlot {
    latest_abs: Option<(u32, f64, f64)>,
    accum_rel: (f64, f64),
    accum_rel_seq: u32,
    accum_wheel: (f64, f64),
    latest_touch_move: Option<(u32, Vec<TouchPoint>)>,
    latest_gamepad: [Option<GamepadState>; MAX_GAMEPAD_SLOTS as usize],
    last_applied_seq: u32,
}

struct CoalescedPointerBatch {
    abs: Option<(f64, f64)>,
    rel: (f64, f64),
    wheel: (f64, f64),
    touch_move: Option<Vec<TouchPoint>>,
    gamepads: Vec<GamepadState>,
}

impl PointerSlot {
    fn push_abs(&mut self, x: f64, y: f64, seq: u32) {
        if !seq_is_newer(seq, self.last_applied_seq)
            || self
                .latest_abs
                .is_some_and(|(pending, _, _)| !seq_is_newer(seq, pending))
        {
            return;
        }
        self.latest_abs = Some((seq, x, y));
    }
    fn push_rel(&mut self, dx: f64, dy: f64, seq: u32) {
        if !seq_is_newer(seq, self.last_applied_seq) {
            return;
        }
        self.accum_rel.0 += dx;
        self.accum_rel.1 += dy;
        if seq != 0 && seq_is_newer(seq, self.accum_rel_seq) {
            self.accum_rel_seq = seq;
        }
    }
    fn push_wheel(&mut self, dx: f64, dy: f64) {
        self.accum_wheel.0 += dx;
        self.accum_wheel.1 += dy;
    }
    fn push_touch_move(&mut self, points: Vec<TouchPoint>, seq: u32) {
        if !seq_is_newer(seq, self.last_applied_seq)
            || self
                .latest_touch_move
                .as_ref()
                .is_some_and(|(pending, _)| !seq_is_newer(seq, *pending))
        {
            return;
        }
        self.latest_touch_move = Some((seq, points));
    }
    fn push_gamepad(&mut self, state: GamepadState) {
        let idx = usize::from(state.slot);
        if idx >= self.latest_gamepad.len() {
            return;
        }
        if self.latest_gamepad[idx]
            .as_ref()
            .is_some_and(|pending| !seq_is_newer(state.seq, pending.seq))
        {
            return;
        }
        self.latest_gamepad[idx] = Some(state);
    }
    fn advance(&mut self, seq: u32) {
        if seq != 0 && seq_is_newer(seq, self.last_applied_seq) {
            self.last_applied_seq = seq;
        }
    }
    fn take_rel(&mut self) -> (f64, f64) {
        let seq = std::mem::take(&mut self.accum_rel_seq);
        self.advance(seq);
        std::mem::take(&mut self.accum_rel)
    }
    fn has_pending(&self) -> bool {
        self.latest_abs.is_some()
            || self.accum_rel != (0., 0.)
            || self.accum_wheel != (0., 0.)
            || self.latest_touch_move.is_some()
            || self.latest_gamepad.iter().any(Option::is_some)
    }
    fn drain(&mut self) -> Option<CoalescedPointerBatch> {
        if !self.has_pending() {
            return None;
        }
        let abs = self.latest_abs.take().map(|(seq, x, y)| {
            self.advance(seq);
            (x, y)
        });
        let touch_move = self.latest_touch_move.take().map(|(seq, points)| {
            self.advance(seq);
            points
        });
        let gamepads = self
            .latest_gamepad
            .iter_mut()
            .filter_map(Option::take)
            .collect();
        Some(CoalescedPointerBatch {
            abs,
            rel: self.take_rel(),
            wheel: std::mem::take(&mut self.accum_wheel),
            touch_move,
            gamepads,
        })
    }
    fn accept_button(&mut self, seq: Option<u32>, has_abs_coords: bool) -> (f64, f64) {
        self.advance(seq.unwrap_or_default());
        if has_abs_coords
            && self.latest_abs.is_some_and(|(pending, _, _)| {
                pending == 0 || !seq_is_newer(pending, self.last_applied_seq)
            })
        {
            self.latest_abs = None;
        }
        self.take_rel()
    }
    fn accept_touch_event(&mut self, seq: u32) {
        self.advance(seq);
        if self
            .latest_touch_move
            .as_ref()
            .is_some_and(|(pending, _)| {
                *pending == 0 || !seq_is_newer(*pending, self.last_applied_seq)
            })
        {
            self.latest_touch_move = None;
        }
    }
}

/// 运行期编码 preset 实时健康度监测器：仅在活动画面（高采集帧率）下连续 3 秒编码落后时
/// 触发从 `Balanced`/`Quality` 自动回退至 `Speed`（`p1`/`ultrafast`），避免静止桌面误判。
#[derive(Debug, Default)]
struct EncoderPresetHealthTracker {
    slow_windows: u8,
}

impl EncoderPresetHealthTracker {
    const CONSECUTIVE_SLOW_LIMIT: u8 = 3;

    #[cfg(test)]
    fn reset(&mut self) {
        self.slow_windows = 0;
    }

    /// 评估单个 1 秒遥测窗口；返回 `true` 表示需要立即回退至 `EncoderQualityLevel::Speed`。
    fn observe_window(
        &mut self,
        quality: EncoderQualityLevel,
        target_fps: u32,
        capture_fps: f32,
        encode_fps: f32,
    ) -> bool {
        if quality == EncoderQualityLevel::Speed || target_fps < 15 {
            self.slow_windows = 0;
            return false;
        }
        let target = target_fps as f32;
        // 静止桌面会跳过重复采集帧，仅在采集活跃喂帧时判定编码器是否跟不上。
        if capture_fps < target * 0.80 {
            self.slow_windows = 0;
            return false;
        }
        let budget_floor = (capture_fps * 0.82).min(target * 0.82);
        if encode_fps < budget_floor {
            self.slow_windows = self.slow_windows.saturating_add(1);
            if self.slow_windows >= Self::CONSECUTIVE_SLOW_LIMIT {
                self.slow_windows = 0;
                return true;
            }
        } else {
            self.slow_windows = 0;
        }
        false
    }
}

/// 运行期可热更新的串流参数。
#[derive(Debug, Clone)]
struct LiveStreamState {
    fps: u32,
    bitrate_kbps: u32,
    last_bitrate_rebuild_at: Option<Instant>,
    max_width: u32,
    quality_tier: Option<QualityTier>,
    /// 运行期高画质 preset 掉帧时置 `true`，强制回退至速度优先直至档位切换或会话重启。
    force_speed_preset: bool,
    monitor_index: u32,
    audio_enabled: bool,
    audio_device_id: Option<String>,
    audio_processing_mode: AudioProcessingMode,
    mute_host_audio: bool,
    /// 音频设备、处理模式或物理静音策略变化时递增，供音频管线判断是否重建。
    audio_generation: u64,
    codec: VideoCodec,
    chroma: ChromaSubsampling,
    color_depth: ColorDepth,
    transport_mode: MediaTransportMode,
    monitors: Arc<Vec<MonitorInfo>>,
    /// 编码结构变化、码率调整或关键帧恢复需要重启时递增，供视频管线判断是否重建。
    generation: u64,
}

impl LiveStreamState {
    /// 计算当前生效的 H.264 编码质量 preset（运行期触发降级后强制保持 `Speed`）。
    fn effective_quality_level(&self) -> EncoderQualityLevel {
        if self.force_speed_preset {
            EncoderQualityLevel::Speed
        } else {
            encoder_quality_level_for_tier(self.quality_tier)
        }
    }
    /// 提取 FFmpeg 编码参数。传输方式由会话单独管理。
    fn profile(&self) -> VideoEncodeProfile {
        VideoEncodeProfile {
            codec: self.codec,
            chroma: self.chroma,
            color_depth: self.color_depth,
        }
    }

    /// 提取 WASAPI 系统音频采集与滤镜选项。
    fn audio_options(&self) -> AudioPipelineOptions {
        AudioPipelineOptions {
            device_id: self.audio_device_id.clone(),
            processing_mode: self.audio_processing_mode,
            mute_host_output: self.mute_host_audio,
        }
    }

    /// 更新编码格式和路由。高级格式只能写入二进制数据通道。
    fn set_profile(&mut self, profile: VideoEncodeProfile, requested: Option<MediaTransportMode>) {
        let changed = profile != self.profile();
        self.codec = profile.codec;
        self.chroma = profile.chroma;
        self.color_depth = profile.color_depth;
        self.transport_mode = if profile != VideoEncodeProfile::default() {
            MediaTransportMode::WebCodecsDataChannel
        } else {
            requested.unwrap_or(if changed {
                MediaTransportMode::WebRtcRtp
            } else {
                self.transport_mode
            })
        };
    }
}

/// 串行执行显示变更与恢复，析构时也可同步恢复物理屏幕。
struct SessionFeatures {
    privacy_screen: Arc<DwmPrivacyScreen>,
    display_manager: Arc<SyncMutex<DisplayTopologyManager>>,
    media_dc_slot: DataChannelSlot,
    media_key_dc_slot: DataChannelSlot,
    pointer_dc_slot: DataChannelSlot,
    mic_uplink: Arc<SyncMutex<Option<(MicUplinkPlayer, std::sync::mpsc::SyncSender<Vec<u8>>)>>>,
    pointer_slot: Arc<SyncMutex<PointerSlot>>,
    pointer_notify: Arc<Notify>,
    capture: CaptureControl,
    codec_caps: HostCodecCapabilities,
    gpu_policy: EvaluatedCodecPolicy,
    gamepad_manager: Arc<SyncMutex<GamepadManager>>,
    counters: Arc<TelemetryCounters>,
    input_backend_name: &'static str,
    peer_available: AtomicBool,
    disable_input: bool,
}

impl SessionFeatures {
    /// 恢复显示设置，释放虚拟手柄，并阻止断线期间仍在分发的控制消息重启隐私模式。
    fn restore(&self) {
        // 释放麦克风上行播放线程与 waveOut 句柄。
        let _ = self
            .mic_uplink
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .take();
        self.gamepad_manager
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .release_all();
        let mut manager = self
            .display_manager
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        self.peer_available.store(false, Ordering::Relaxed);
        if self.disable_input {
            return;
        }
        if let Err(err) = self.privacy_screen.set_enabled(false) {
            warn!(error = %err, "关闭隐私黑屏失败");
        }
        if let Err(err) = manager.restore_all() {
            warn!(error = %err, "恢复原始显示拓扑失败");
        }
    }

    /// 连接恢复后允许新的显示操作。与析构共用锁，避免关闭时重新开放控制。
    fn reconnect(&self, shutdown: &watch::Sender<bool>) {
        let _manager = self
            .display_manager
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        if !*shutdown.borrow() {
            self.peer_available.store(true, Ordering::Relaxed);
        }
    }

    /// 合并实时服务状态、拓扑、已选编码格式和会话启动时探测的编码能力。
    async fn send_snapshot(&self, dc: &RTCDataChannel, live: &watch::Sender<LiveStreamState>) {
        let service = query_service_status();
        let display = DisplayTopologyManager::probe_virtual_display();
        let state = live.borrow().clone();
        let max_virtual_monitors = if display.driver_name.is_some() {
            MAX_VIRTUAL_MONITORS
        } else {
            0
        };
        let supports_multi_touch = crate::input::host_supports_multi_touch();
        let max_touch_points = if supports_multi_touch {
            MAX_TOUCH_POINTS as u32
        } else {
            0
        };
        let gamepad_info = self
            .gamepad_manager
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .driver_info();
        let audio_devices = enumerate_audio_devices();
        let default_audio_id = audio_devices
            .iter()
            .find(|d| d.is_default)
            .map(|d| d.id.as_str())
            .unwrap_or("");
        let captured_audio = state
            .audio_device_id
            .as_deref()
            .filter(|id| !id.trim().is_empty())
            .and_then(|wanted| {
                audio_devices
                    .iter()
                    .find(|d| d.id.eq_ignore_ascii_case(wanted))
            })
            .or_else(|| audio_devices.iter().find(|d| d.is_default));
        let host_audio_muted = state.audio_enabled
            && captured_audio.is_some_and(|dev| {
                should_mute_physical_endpoint(
                    &dev.id,
                    default_audio_id,
                    dev.is_virtual,
                    state.mute_host_audio,
                )
            });
        let snapshot = HostFeatureState {
            privilege_level: service.privilege_level,
            can_send_sas: service.can_send_sas,
            privacy_screen: self.privacy_screen.current_mode(),
            virtual_display_driver: display.driver_name,
            virtual_monitor_count: display.virtual_monitor_count,
            max_virtual_monitors,
            auto_restore_display_on_disconnect: true,
            active_codec: state.codec,
            active_chroma: state.chroma,
            active_color_depth: state.color_depth,
            active_transport: state.transport_mode,
            supported_codecs: self.codec_caps.supported_codecs.clone(),
            supports_yuv444: self.codec_caps.supports_yuv444,
            supports_hdr10: self.codec_caps.supports_hdr10,
            supports_multi_touch,
            max_touch_points,
            capture_pixel_format: self.counters.capture_pixel_format(),
            input_backend: Some(self.input_backend_name.to_string()),
            gpu_adapter: self.gpu_policy.primary_gpu.clone(),
            codec_policy_notes: self.gpu_policy.notes.clone(),
            supports_gamepad: gamepad_info.available,
            max_gamepads: gamepad_info.max_slots,
            gamepad_driver: gamepad_info.driver_name,
            audio_devices,
            active_audio_device_id: state.audio_device_id.clone(),
            audio_processing_mode: state.audio_processing_mode,
            host_audio_muted,
        };
        send_control(dc, ControlMessage::HostFeatureState(snapshot)).await;
    }

    /// 高级控制操作和显示恢复共用互斥量，避免断开后再次改变屏幕状态。
    fn with_display<T>(
        &self,
        action: impl FnOnce(&mut DisplayTopologyManager) -> Result<T, String>,
    ) -> Result<T, String> {
        if self.disable_input {
            return Err(DISABLED_FEATURE_MESSAGE.into());
        }
        let mut manager = self
            .display_manager
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        if !self.peer_available.load(Ordering::Relaxed) {
            return Err("远程会话已断开".into());
        }
        action(&mut manager)
    }
}

/// 编码控制消息。回复失败通常表示会话正在关闭。
async fn send_control(dc: &RTCDataChannel, message: ControlMessage) {
    match encode_control_message_frames(&message) {
        Ok(frames) => {
            for frame in frames {
                if let Err(err) = dc.send_text(frame).await {
                    warn!(error = %err, "发送控制消息失败");
                    break;
                }
            }
        }
        Err(err) => warn!(error = %err, "控制消息分片失败"),
    }
}

/// 将平台操作结果统一转换为控制通道回复。
async fn send_feature_result(dc: &RTCDataChannel, feature: &str, result: Result<String, String>) {
    let ok = result.is_ok();
    let message = result.unwrap_or_else(|err| err);
    send_control(
        dc,
        ControlMessage::FeatureActionResult {
            ok,
            feature: feature.into(),
            message,
        },
    )
    .await;
}

/// 执行虚拟屏指令，成功后重新枚举并同步采集和坐标映射。
async fn update_display(
    features: &SessionFeatures,
    live: &watch::Sender<LiveStreamState>,
    agent_hub: &AgentControlHub,
    input: &Mutex<DesktopController>,
    test_pattern: bool,
    command: VirtualDisplayCommand,
) -> Result<String, String> {
    let mut controller = input.lock().await;
    let message = features.with_display(|manager| {
        let is_restore = matches!(command, VirtualDisplayCommand::RestoreAll);
        let result = match command {
            VirtualDisplayCommand::ApplyMode {
                monitor_index,
                width,
                height,
                refresh_hz,
            } => {
                let monitors = enumerate_monitors(test_pattern);
                let monitor = monitors
                    .iter()
                    .find(|monitor| monitor.index == monitor_index)
                    .ok_or_else(|| format!("找不到显示器 {monitor_index}"))?;
                manager.apply_mode(monitor, width, height, refresh_hz)
            }
            VirtualDisplayCommand::CreateVirtualDisplay {
                width,
                height,
                refresh_hz,
            } => {
                let monitors = enumerate_monitors(test_pattern);
                manager.create_virtual_display(&monitors, width, height, refresh_hz)
            }
            VirtualDisplayCommand::RemoveVirtualDisplay { monitor_index } => {
                let monitors = enumerate_monitors(test_pattern);
                manager.remove_virtual_display(&monitors, monitor_index)
            }
            VirtualDisplayCommand::RestoreAll => manager.restore_all(),
            VirtualDisplayCommand::RefreshTopology => Ok("已刷新显示拓扑".into()),
        };
        // 恢复操作可能只成功一部分，仍须同步坐标并使旧观测失效；变更成功时刷新拓扑。
        if result.is_ok() || is_restore {
            let fresh_monitors = enumerate_monitors(test_pattern);
            agent_hub.update_monitors(fresh_monitors.clone());
            replace_monitors(live, &mut controller, fresh_monitors);
        }
        result
    })?;
    Ok(message)
}

/// 同步显示器列表和输入坐标，并使旧拓扑下的观测失效。
fn replace_monitors(
    live: &watch::Sender<LiveStreamState>,
    controller: &mut DesktopController,
    monitors: Vec<MonitorInfo>,
) {
    controller.invalidate_observations();
    live.send_modify(|state| {
        let monitor = select_monitor(&monitors, state.monitor_index);
        state.monitor_index = monitor.index;
        state.monitors = Arc::new(monitors);
        state.generation = state.generation.wrapping_add(1);
        controller.set_active_monitor(monitor);
    });
}

/// 主机端实时遥测共享指标。
struct TelemetryCounters {
    capture_fps_x10: AtomicU32,
    encode_fps_x10: AtomicU32,
    out_width: AtomicU32,
    out_height: AtomicU32,
    monitor_index: AtomicU32,
    bitrate_kbps: AtomicU32,
    audio_active: AtomicBool,
    encoder: SyncMutex<String>,
    capture_pixel_format: SyncMutex<Option<String>>,
}

impl TelemetryCounters {
    /// 使用启动配置初始化遥测，帧率和输出尺寸由管线运行后填报。
    fn new(cfg: &HostConfig) -> Self {
        Self {
            capture_fps_x10: AtomicU32::new(0),
            encode_fps_x10: AtomicU32::new(0),
            out_width: AtomicU32::new(0),
            out_height: AtomicU32::new(0),
            monitor_index: AtomicU32::new(cfg.monitor_index),
            bitrate_kbps: AtomicU32::new(cfg.bitrate_kbps),
            audio_active: AtomicBool::new(false),
            encoder: SyncMutex::new(String::new()),
            capture_pixel_format: SyncMutex::new(None),
        }
    }

    /// 在当前视频管线启动或退出时发布实际选用的编码器标签。
    fn set_encoder(&self, label: String) {
        *self.encoder.lock().unwrap_or_else(|err| err.into_inner()) = label;
    }

    fn encoder(&self) -> String {
        self.encoder
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clone()
    }

    /// 更新当前采集链路像素格式（如 `"nv12_gpu"` / `"bgra"` / `"gdi"`），变化时返回 `true`。
    fn set_capture_pixel_format(&self, label: Option<String>) -> bool {
        let mut guard = self
            .capture_pixel_format
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        if *guard == label {
            return false;
        }
        *guard = label;
        true
    }

    fn capture_pixel_format(&self) -> Option<String> {
        self.capture_pixel_format
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clone()
    }
}

/// 持有单个活跃会话的 PeerConnection、任务停止信号及共享输入状态。
pub struct HostRtcSession {
    cleanup: SessionCleanup,
    /// 信令服务分配的会话标识，用于匹配 SDP、ICE 和结束通知。
    pub session_id: String,
    pc: Arc<RTCPeerConnection>,
    shutdown_tx: watch::Sender<bool>,
    input: Arc<Mutex<DesktopController>>,
    /// 远端描述尚未就绪时暂存的 Trickle ICE 候选。
    pending_remote_ice: SyncMutex<Vec<(String, Option<String>, Option<u16>)>>,
    remote_description_ready: AtomicBool,
}

impl HostRtcSession {
    /// 使用下发的 ICE 服务器和本地配置创建 PeerConnection、H.264 与 Opus 轨道及后台任务。
    /// 注册 ICE 回传和控制通道回调，初始化失败时返回出错阶段，供信令层通知控制端。
    #[allow(clippy::too_many_arguments)]
    pub async fn start(
        session_id: String,
        client_name: String,
        ice_servers: Vec<IceServerConfig>,
        config: HostConfig,
        monitors: Vec<MonitorInfo>,
        resolved_encoder: ResolvedEncoder,
        signaling_tx: mpsc::Sender<SignalingMessage>,
        agent_hub: Arc<AgentControlHub>,
    ) -> Result<Self, String> {
        let ffmpeg_path = config.ffmpeg_path.clone();
        let policy_path = config.codec_policy_path.clone();
        let extra_encoders = config.disabled_encoders.clone();
        let extra_codecs = config.disabled_codecs.clone();
        let (gpu_policy, codec_caps) = tokio::task::spawn_blocking(move || {
            cached_codec_probe(
                &ffmpeg_path,
                policy_path.as_deref(),
                &extra_encoders,
                &extra_codecs,
            )
        })
        .await
        .unwrap_or_default();
        Self::start_with_codec_capabilities(
            session_id,
            client_name,
            ice_servers,
            config,
            monitors,
            resolved_encoder,
            signaling_tx,
            agent_hub,
            codec_caps,
            gpu_policy,
            SessionConsentOptions::default(),
        )
        .await
    }

    /// 使用已探测的编码能力建立会话，避免每次接入时重新启动 FFmpeg 探测进程。
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn start_with_codec_capabilities(
        session_id: String,
        client_name: String,
        ice_servers: Vec<IceServerConfig>,
        config: HostConfig,
        monitors: Vec<MonitorInfo>,
        resolved_encoder: ResolvedEncoder,
        signaling_tx: mpsc::Sender<SignalingMessage>,
        agent_hub: Arc<AgentControlHub>,
        codec_caps: HostCodecCapabilities,
        gpu_policy: EvaluatedCodecPolicy,
        consent: SessionConsentOptions,
    ) -> Result<Self, String> {
        let session_started_at = Instant::now();
        let mut media_engine = MediaEngine::default();

        let video_rtcp_feedback = vec![
            RTCPFeedback {
                typ: "goog-remb".to_owned(),
                parameter: "".to_owned(),
            },
            RTCPFeedback {
                typ: "ccm".to_owned(),
                parameter: "fir".to_owned(),
            },
            RTCPFeedback {
                typ: "nack".to_owned(),
                parameter: "".to_owned(),
            },
            RTCPFeedback {
                typ: "nack".to_owned(),
                parameter: "pli".to_owned(),
            },
        ];

        // Android WebView 可能只在 Offer 中声明部分 H.264 配置。
        for (payload_type, profile) in [
            (102, "42e01f"),
            (106, "42001f"),
            (108, "4d001f"),
            (112, "640c1f"),
        ] {
            media_engine
                .register_codec(
                    RTCRtpCodecParameters {
                        capability: RTCRtpCodecCapability {
                            mime_type: MIME_TYPE_H264.to_owned(),
                            clock_rate: 90000,
                            channels: 0,
                            sdp_fmtp_line: format!("level-asymmetry-allowed=1;packetization-mode=1;profile-level-id={profile}"),
                            rtcp_feedback: video_rtcp_feedback.clone(),
                        },
                        payload_type,
                        ..Default::default()
                    },
                    RTPCodecType::Video,
                )
                .map_err(|e| format!("注册 H.264 编解码器失败: {e}"))?;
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
            .map_err(|e| format!("注册 Opus 编解码器失败: {e}"))?;

        let mut registry = Registry::new();
        registry = register_default_interceptors(registry, &mut media_engine)
            .map_err(|e| format!("注册 WebRTC 拦截器失败: {e}"))?;

        // 过滤 Fake-IP / 虚拟代理网卡候选并启用 IPv4 + IPv6 UDP 收集；不修改系统代理或路由。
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
            .map_err(|e| format!("创建 RTCPeerConnection 失败: {e}"))?,
        );

        let video_track = Arc::new(TrackLocalStaticSample::new(
            RTCRtpCodecCapability {
                mime_type: MIME_TYPE_H264.to_owned(),
                clock_rate: 90000,
                sdp_fmtp_line: String::new(),
                ..Default::default()
            },
            "telekin-video".to_owned(),
            "telekin-stream".to_owned(),
        ));

        let audio_track = Arc::new(TrackLocalStaticSample::new(
            RTCRtpCodecCapability {
                mime_type: MIME_TYPE_OPUS.to_owned(),
                clock_rate: 48000,
                channels: 2,
                sdp_fmtp_line: "minptime=10;useinbandfec=1".to_owned(),
                ..Default::default()
            },
            "telekin-audio".to_owned(),
            "telekin-stream".to_owned(),
        ));

        let video_sender = pc
            .add_track(Arc::clone(&video_track) as Arc<dyn TrackLocal + Send + Sync>)
            .await
            .map_err(|e| format!("挂载视频轨失败: {e}"))?;
        let audio_sender = pc
            .add_track(Arc::clone(&audio_track) as Arc<dyn TrackLocal + Send + Sync>)
            .await
            .map_err(|e| format!("挂载音频轨失败: {e}"))?;

        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let (media_ready_tx, media_ready_rx) = watch::channel(false);
        let initial_monitor = select_monitor(&monitors, config.monitor_index);
        let input = agent_hub.controller();
        let clipboard_bridge = agent_hub.clipboard_bridge();
        let input_backend_name = {
            let mut guard = input.lock().await;
            guard.set_active_monitor(initial_monitor);
            guard.input_backend_name()
        };
        let takeover_signal = agent_hub.takeover_signal();
        let counters = Arc::new(TelemetryCounters::new(&config));
        let control_dc_slot: DataChannelSlot = Arc::new(Mutex::new(None));
        let file_receiver = Arc::new(Mutex::new(FileTransferReceiver::new(
            config.file_receive_dir.clone(),
        )));

        let trusted = {
            let guard = consent.trusted_clients.read().await;
            is_client_trusted(&client_name, &config.trusted_clients, &guard)
        };
        let needs_consent = config.require_consent && !trusted && consent.handler.is_some();
        let consent_approved = Arc::new(AtomicBool::new(!needs_consent));
        let consent_notify = Arc::new(Notify::new());

        let features = Arc::new(SessionFeatures {
            privacy_screen: Arc::new(DwmPrivacyScreen::new()),
            display_manager: Arc::new(SyncMutex::new(DisplayTopologyManager::new())),
            media_dc_slot: Arc::new(Mutex::new(None)),
            media_key_dc_slot: Arc::new(Mutex::new(None)),
            pointer_dc_slot: Arc::new(Mutex::new(None)),
            mic_uplink: Arc::new(SyncMutex::new(None)),
            pointer_slot: Arc::new(SyncMutex::new(PointerSlot::default())),
            pointer_notify: Arc::new(Notify::new()),
            capture: CaptureControl::new(config.fps),
            codec_caps,
            gpu_policy,
            gamepad_manager: Arc::new(SyncMutex::new(GamepadManager::new(config.disable_input))),
            counters: Arc::clone(&counters),
            input_backend_name,
            peer_available: AtomicBool::new(true),
            disable_input: config.disable_input,
        });

        let initial_audio_device_id = config
            .audio_device_id
            .clone()
            .map(|id| id.trim().to_string())
            .filter(|id| !id.is_empty());
        let (stream_cfg_tx, stream_cfg_rx) = watch::channel(LiveStreamState {
            fps: config.fps,
            bitrate_kbps: config.bitrate_kbps,
            last_bitrate_rebuild_at: None,
            max_width: config.max_width,
            quality_tier: None,
            force_speed_preset: false,
            monitor_index: config.monitor_index,
            audio_enabled: config.audio_enabled,
            audio_device_id: initial_audio_device_id,
            audio_processing_mode: AudioProcessingMode::default(),
            mute_host_audio: false,
            audio_generation: 0,
            codec: VideoCodec::H264,
            chroma: ChromaSubsampling::Yuv420,
            color_depth: ColorDepth::Bit8,
            transport_mode: MediaTransportMode::WebRtcRtp,
            monitors: Arc::new(monitors),
            generation: 0,
        });
        let (initial_config_tx, initial_config_rx) = watch::channel(false);

        // 1. 监听 Trickle ICE 本地候选并经信令转发给控制端
        {
            let sid = session_id.clone();
            let sig_tx = signaling_tx.clone();
            pc.on_ice_candidate(Box::new(move |candidate| {
                let sid = sid.clone();
                let sig_tx = sig_tx.clone();
                Box::pin(async move {
                    if let Some(c) = candidate
                        && let Ok(json) = c.to_json()
                    {
                        let _ = sig_tx.try_send(SignalingMessage::RtcIceCandidate {
                            session_id: sid,
                            candidate: json.candidate,
                            sdp_mid: json.sdp_mid,
                            sdp_mline_index: json.sdp_mline_index,
                        });
                    }
                })
            }));
        }

        // 2. 暂时断线时释放人工输入；连接失败或关闭时结束推流并恢复显示设置。
        {
            let sid = session_id.clone();
            let session_started_at_for_pc = session_started_at;
            let sd_tx = shutdown_tx.clone();
            let input_ref = Arc::clone(&input);
            let file_receiver_ref = Arc::clone(&file_receiver);
            let features = Arc::clone(&features);
            let cfg_tx = stream_cfg_tx.clone();
            let signaling_tx_for_pc = signaling_tx.clone();
            let media_ready_tx_for_pc = media_ready_tx.clone();
            pc.on_peer_connection_state_change(Box::new(move |state| {
                let sid = sid.clone();
                let sd_tx = sd_tx.clone();
                let input_ref = Arc::clone(&input_ref);
                let file_receiver_ref = Arc::clone(&file_receiver_ref);
                let features = Arc::clone(&features);
                let cfg_tx = cfg_tx.clone();
                let signaling_tx = signaling_tx_for_pc.clone();
                let media_ready_tx = media_ready_tx_for_pc.clone();
                Box::pin(async move {
                    info!(session_id = %sid, state = ?state, "WebRTC 连接状态变更");
                    match state {
                        RTCPeerConnectionState::Connected => {
                            info!(
                                session_id = %sid,
                                elapsed_ms = session_started_at_for_pc.elapsed().as_millis() as u64,
                                "WebRTC 会话媒体通道已连接"
                            );
                            features.reconnect(&sd_tx);
                            let _ = media_ready_tx.send(true);
                            features.capture.request_keyframe(&cfg_tx, true);
                        }
                        RTCPeerConnectionState::Disconnected => {
                            features
                                .gamepad_manager
                                .lock()
                                .unwrap_or_else(|err| err.into_inner())
                                .release_all();
                            input_ref.lock().await.human_release_all();
                        }
                        RTCPeerConnectionState::Failed | RTCPeerConnectionState::Closed => {
                            let _ = media_ready_tx.send(false);
                            {
                                let mut controller = input_ref.lock().await;
                                features.restore();
                                controller.human_release_all();
                                if !controller.ownership_state().mode.is_agent() {
                                    controller.invalidate_observations();
                                }
                                let _ = sd_tx.send(true);
                            }
                            file_receiver_ref.lock().await.cancel_all();
                            if state == RTCPeerConnectionState::Failed {
                                let close = SignalingMessage::SessionClose {
                                    session_id: sid,
                                    reason: Some("rtc_failed".to_string()),
                                };
                                // 写队列拥塞时异步补发，避免阻塞 PeerConnection 的关闭回调。
                                if let Err(mpsc::error::TrySendError::Full(close)) =
                                    signaling_tx.try_send(close)
                                {
                                    tokio::spawn(async move {
                                        let _ = signaling_tx.send(close).await;
                                    });
                                }
                            }
                        }
                        _ => {}
                    }
                })
            }));
        }

        // 2.5 若开启本机接入确认且该控制端尚未永久信任，则挂起媒体与输入直至用户确认。
        if needs_consent
            && let Some(handler) = consent.handler.clone()
        {
            let sid = session_id.clone();
            let host_name = config.display_name.clone();
            let client_name_for_consent = client_name.clone();
            let trusted_clients = Arc::clone(&consent.trusted_clients);
            let consent_approved = Arc::clone(&consent_approved);
            let consent_notify = Arc::clone(&consent_notify);
            let dc_slot = Arc::clone(&control_dc_slot);
            let features = Arc::clone(&features);
            let cfg_tx = stream_cfg_tx.clone();
            let agent_hub = Arc::clone(&agent_hub);
            let signaling_tx = signaling_tx.clone();
            let sd_tx = shutdown_tx.clone();
            let mut sd_rx = shutdown_rx.clone();

            tokio::spawn(async move {
                let (reply_tx, reply_rx) = oneshot::channel::<HostConsentDecision>();
                handler(sid.clone(), client_name_for_consent.clone(), reply_tx);

                let decision = tokio::select! {
                    biased;
                    changed = sd_rx.changed() => {
                        if changed.is_err() || *sd_rx.borrow() {
                            return;
                        }
                        None
                    }
                    res = tokio::time::timeout(CONSENT_TIMEOUT, reply_rx) => Some(res),
                };
                let Some(decision) = decision else {
                    return;
                };

                match decision {
                    Ok(Ok(HostConsentDecision::Approve))
                    | Ok(Ok(HostConsentDecision::ApproveAndTrust)) => {
                        if matches!(decision, Ok(Ok(HostConsentDecision::ApproveAndTrust))) {
                            let trimmed = client_name_for_consent.trim();
                            if !trimmed.is_empty() {
                                trusted_clients.write().await.insert(trimmed.to_string());
                            }
                        }
                        consent_approved.store(true, Ordering::Release);
                        consent_notify.notify_waiters();

                        let dc = dc_slot.lock().await.clone();
                        if let Some(dc) =
                            dc.filter(|dc| dc.ready_state() == RTCDataChannelState::Open)
                        {
                            send_control(
                                &dc,
                                ControlMessage::SessionConsentState {
                                    status: ConsentStatus::Approved,
                                    host_name,
                                    client_name: client_name_for_consent,
                                    reason: None,
                                },
                            )
                            .await;
                            features.send_snapshot(&dc, &cfg_tx).await;
                            let snapshot = agent_hub.snapshot().await;
                            send_control(&dc, ControlMessage::AgentReportSnapshot(snapshot)).await;
                        }
                    }
                    other => {
                        let reason_text = match other {
                            Ok(Ok(HostConsentDecision::Reject(Some(reason))))
                                if !reason.trim().is_empty() =>
                            {
                                reason
                            }
                            Ok(Ok(HostConsentDecision::Reject(_))) => {
                                "本机用户拒绝了远程控制请求".to_string()
                            }
                            Ok(Err(_)) => "本机确认请求已取消".to_string(),
                            Err(_) => "等待本机用户确认超时（60秒）".to_string(),
                            Ok(Ok(HostConsentDecision::Approve | HostConsentDecision::ApproveAndTrust)) => {
                                unreachable!()
                            }
                        };
                        let dc = dc_slot.lock().await.clone();
                        if let Some(dc) =
                            dc.filter(|dc| dc.ready_state() == RTCDataChannelState::Open)
                        {
                            send_control(
                                &dc,
                                ControlMessage::SessionConsentState {
                                    status: ConsentStatus::Rejected,
                                    host_name,
                                    client_name: client_name_for_consent,
                                    reason: Some(reason_text.clone()),
                                },
                            )
                            .await;
                            tokio::select! {
                                _ = sd_rx.changed() => {}
                                _ = tokio::time::sleep(Duration::from_millis(150)) => {}
                            }
                        }
                        let close = SignalingMessage::SessionClose {
                            session_id: sid,
                            reason: Some(format!("consent_rejected: {reason_text}")),
                        };
                        if let Err(mpsc::error::TrySendError::Full(close)) =
                            signaling_tx.try_send(close)
                        {
                            let _ = signaling_tx.send(close).await;
                        }
                        let _ = sd_tx.send(true);
                    }
                }
            });
        }

        // 3. 对 RTCP PLI/FIR 限频，优先等待自然关键帧，同时处理 REMB
        {
            let capture = features.capture.clone();
            let mut rtcp_shutdown = shutdown_rx.clone();
            let cfg_tx = stream_cfg_tx.clone();
            tokio::spawn(async move {
                let mut tracker = RembTracker::default();
                let mut last_pli: Option<Instant> = None;
                loop {
                    tokio::select! {
                        _ = rtcp_shutdown.changed() => {
                            if *rtcp_shutdown.borrow() { break; }
                        }
                        res = video_sender.read_rtcp() => {
                            let Ok((packets, _)) = res else { break; };
                            for remb in packets.iter().filter_map(|p| p.as_any().downcast_ref::<ReceiverEstimatedMaximumBitrate>()) {
                                let sample=(remb.bitrate/1000.0).round().clamp(300.0,MAX_STREAM_BITRATE_KBPS as f32) as u32;
                                // 会话首帧/首个 IDR 尚未送出前不因 REMB 重建编码器，避免加载阶段抖动。
                                if capture.has_sent_idr() && tracker.observe(sample, &cfg_tx) {
                                    capture.record_encoder_rebuild();
                                }
                            }
                            let needs_idr = packets.iter().any(|p| {
                                p.as_any().downcast_ref::<PictureLossIndication>().is_some()
                                    || p.as_any().downcast_ref::<FullIntraRequest>().is_some()
                            });
                            if needs_idr
                                && last_pli.is_none_or(|at| at.elapsed() >= Duration::from_millis(800))
                            {
                                last_pli = Some(Instant::now());
                                debug!("收到控制端 RTCP PLI/FIR，触发关键帧刷新");
                                capture.request_keyframe(&cfg_tx,false);
                            }
                        }
                    }
                }
            });
        }

        // 消费音频 RTCP 缓冲防止阻塞
        {
            let mut audio_rtcp_shutdown = shutdown_rx.clone();
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        _ = audio_rtcp_shutdown.changed() => {
                            if *audio_rtcp_shutdown.borrow() { break; }
                        }
                        res = audio_sender.read_rtcp() => {
                            if res.is_err() { break; }
                        }
                    }
                }
            });
        }

        // 网络回调只写指针槽并立即通过 Notify 唤醒消费任务，注入期间到达的连续事件在槽内自然合批。
        {
            let input = Arc::clone(&input);
            let hub = Arc::clone(&agent_hub);
            let slot = Arc::clone(&features.pointer_slot);
            let notify = Arc::clone(&features.pointer_notify);
            let gamepad_manager = Arc::clone(&features.gamepad_manager);
            let mut sd_rx = shutdown_rx.clone();
            tokio::spawn(async move {
                loop {
                    if *sd_rx.borrow() {
                        break;
                    }
                    tokio::select! {
                        biased;
                        changed = sd_rx.changed() => {
                            if changed.is_err() || *sd_rx.borrow() {
                                break;
                            }
                        }
                        _ = notify.notified() => {}
                    }
                    loop {
                        if *sd_rx.borrow() {
                            break;
                        }
                        let batch = { slot.lock().unwrap().drain() };
                        let Some(batch) = batch else {
                            break;
                        };
                        let has_pointer_input = batch.abs.is_some()
                            || batch.rel != (0., 0.)
                            || batch.wheel != (0., 0.)
                            || batch.touch_move.is_some();
                        let human_owns = if has_pointer_input {
                            let mut controller = input.lock().await;
                            if let Some((x, y)) = batch.abs {
                                controller.human_move_mouse(x, y);
                            }
                            if batch.rel != (0., 0.) {
                                controller.human_move_mouse_relative(batch.rel.0, batch.rel.1);
                            }
                            if batch.wheel != (0., 0.) {
                                controller.human_mouse_wheel(batch.wheel.0, batch.wheel.1);
                            }
                            if let Some(points) = batch.touch_move {
                                controller.human_touch_event(TouchEventPhase::Move, &points);
                            }
                            controller.ownership_state().mode == ControlOwnershipMode::Human
                        } else {
                            hub.is_human_owned()
                        };
                        if human_owns && !batch.gamepads.is_empty() {
                            let mut gm = gamepad_manager
                                .lock()
                                .unwrap_or_else(|err| err.into_inner());
                            for gp in batch.gamepads {
                                if let Err(err) = gm.update_state(gp) {
                                    debug!(error = %err, "忽略虚拟手柄状态帧");
                                }
                            }
                        }
                    }
                }
            });
        }

        // 入站远端剪贴板写入通过单消费者有界队列 + 单调 seq 纪元严格串行执行，并在写入前原子复核人工控制权。
        let clipboard_inbound_queue = if config.clipboard_enabled && !config.disable_input {
            let queue = InboundClipboardQueue::new();
            let queue_worker = Arc::clone(&queue);
            let clipboard = Arc::clone(&clipboard_bridge);
            let hub = Arc::clone(&agent_hub);
            let mut sd_rx = shutdown_rx.clone();
            tokio::spawn(async move {
                loop {
                    if *sd_rx.borrow() {
                        break;
                    }
                    let next_item = match queue_worker.pop_next() {
                        Some(item) => item,
                        None => {
                            let notified = queue_worker.notify.notified();
                            tokio::pin!(notified);
                            notified.as_mut().enable();
                            if let Some(item) = queue_worker.pop_next() {
                                item
                            } else {
                                tokio::select! {
                                    biased;
                                    changed = sd_rx.changed() => {
                                        if changed.is_err() || *sd_rx.borrow() {
                                            break;
                                        }
                                        continue;
                                    }
                                    _ = notified => {
                                        let Some(item) = queue_worker.pop_next() else {
                                            continue;
                                        };
                                        item
                                    }
                                }
                            }
                        }
                    };
                    if *sd_rx.borrow() {
                        break;
                    }
                    let (seq, payload) = next_item;
                    if queue_worker.is_stale(seq) {
                        continue;
                    }
                    let bridge = Arc::clone(&clipboard);
                    let hub_for_write = Arc::clone(&hub);
                    let queue_for_check = Arc::clone(&queue_worker);
                    match tokio::task::spawn_blocking(move || {
                        bridge.apply_remote_payload_if(&payload, || {
                            hub_for_write.is_human_owned() && !queue_for_check.is_stale(seq)
                        })
                    })
                    .await
                    {
                        Ok(Ok(_)) => {}
                        Ok(Err(err)) => {
                            warn!(error = %err, "写入远程剪贴板失败");
                        }
                        Err(err) => {
                            warn!(error = %err, "远程剪贴板写入任务异常退出");
                        }
                    }
                }
            });
            Some(queue)
        } else {
            None
        };

        // 4. 绑定控制端创建的 输入、媒体与文件传输 DataChannel
        {
            let input_ref = Arc::clone(&input);
            let clipboard_inbound_queue_ref = clipboard_inbound_queue;
            let agent_hub_ref = Arc::clone(&agent_hub);
            let client_name_ref = client_name.clone();
            let host_name_ref = config.display_name.clone();
            let takeover_signal = takeover_signal.clone();
            let cfg_tx = stream_cfg_tx.clone();
            let initial_config_tx = initial_config_tx.clone();
            let session_started_at = session_started_at;
            let features = Arc::clone(&features);
            let test_pattern = config.test_pattern;
            let dc_slot = Arc::clone(&control_dc_slot);
            let file_receiver_ref = Arc::clone(&file_receiver);
            let consent_approved_ref = Arc::clone(&consent_approved);

            pc.on_data_channel(Box::new(move |dc: Arc<RTCDataChannel>| {
                let label = dc.label().to_owned();
                let input_ref = Arc::clone(&input_ref);
                let clipboard_inbound_queue_ref = clipboard_inbound_queue_ref.clone();
                let agent_hub_ref = Arc::clone(&agent_hub_ref);
                let client_name_ref = client_name_ref.clone();
                let host_name_ref = host_name_ref.clone();
                let takeover_signal = takeover_signal.clone();
                let cfg_tx = cfg_tx.clone();
                let initial_config_tx = initial_config_tx.clone();
                let features = Arc::clone(&features);
                let dc_slot = Arc::clone(&dc_slot);
                let file_receiver_ref = Arc::clone(&file_receiver_ref);
                let consent_approved_ref = Arc::clone(&consent_approved_ref);

                Box::pin(async move {
                    info!(
                        channel = %label,
                        elapsed_ms = session_started_at.elapsed().as_millis() as u64,
                        "已接入控制端 DataChannel"
                    );
                    if label == MEDIA_CHANNEL_LABEL {
                        *features.media_dc_slot.lock().await = Some(Arc::clone(&dc));
                        // 仅二进制视频路由需要在媒体通道打开时检查首帧。
                        let capture = features.capture.clone();
                        dc.on_open(Box::new(move || {
                            Box::pin(async move {
                                if cfg_tx.borrow().transport_mode
                                    == MediaTransportMode::WebCodecsDataChannel
                                {
                                    capture.request_keyframe(&cfg_tx, true);
                                }
                            })
                        }));
                    } else if label == MEDIA_KEYFRAME_CHANNEL_LABEL {
                        *features.media_key_dc_slot.lock().await = Some(dc);
                    } else if label == FILE_CHANNEL_LABEL {
                        let file_receiver = Arc::clone(&file_receiver_ref);
                        let dc_slot = Arc::clone(&dc_slot);
                        let consent_approved = Arc::clone(&consent_approved_ref);
                        dc.on_message(Box::new(move |msg: DataChannelMessage| {
                            let file_receiver = Arc::clone(&file_receiver);
                            let dc_slot = Arc::clone(&dc_slot);
                            let consent_approved = Arc::clone(&consent_approved);
                            Box::pin(async move {
                                if !consent_approved.load(Ordering::Acquire) {
                                    return;
                                }
                                let Some((transfer_id, offset, payload)) =
                                    decode_file_chunk(&msg.data)
                                else {
                                    warn!(
                                        len = msg.data.len(),
                                        "忽略格式无效的文件传输二进制分片帧"
                                    );
                                    return;
                                };
                                let outcome = file_receiver
                                    .lock()
                                    .await
                                    .write_chunk(transfer_id, offset, payload);
                                let reply = match outcome {
                                    Ok(Some((saved_path, bytes_written))) => {
                                        Some(ControlMessage::FileTransferComplete {
                                            transfer_id: transfer_id.to_string(),
                                            saved_path,
                                            bytes_written,
                                            skipped: false,
                                        })
                                    }
                                    Ok(None) => None,
                                    Err(reason) => Some(ControlMessage::FileTransferError {
                                        transfer_id: transfer_id.to_string(),
                                        reason,
                                    }),
                                };
                                if let Some(reply) = reply {
                                    let control_dc = dc_slot.lock().await.clone();
                                    if let Some(control_dc) = control_dc {
                                        send_control(&control_dc, reply).await;
                                    }
                                }
                            })
                        }));
                    } else if label == MIC_UPLINK_CHANNEL_LABEL {
                        let mic_uplink = Arc::clone(&features.mic_uplink);
                        let consent_approved = Arc::clone(&consent_approved_ref);
                        dc.on_message(Box::new(move |msg: DataChannelMessage| {
                            let mic_uplink = Arc::clone(&mic_uplink);
                            let consent_approved = Arc::clone(&consent_approved);
                            Box::pin(async move {
                                if !consent_approved.load(Ordering::Acquire) {
                                    return;
                                }
                                let data = &msg.data;
                                if data.is_empty()
                                    || data.len() > MIC_UPLINK_MAX_FRAME_BYTES
                                    || !data.len().is_multiple_of(2)
                                {
                                    return;
                                }
                                let sender = {
                                    let mut guard = mic_uplink
                                        .lock()
                                        .unwrap_or_else(|err| err.into_inner());
                                    if guard.is_none() {
                                        match MicUplinkPlayer::start() {
                                            Ok((player, sender)) => {
                                                *guard = Some((player, sender));
                                            }
                                            Err(error) => {
                                                warn!(%error, "启动麦克风上行播放失败");
                                                return;
                                            }
                                        }
                                    }
                                    guard.as_ref().map(|(_, sender)| sender.clone())
                                };
                                if let Some(sender) = sender {
                                    let _ = sender.try_send(data.to_vec());
                                }
                            })
                        }));
                    } else if label == POINTER_CHANNEL_LABEL {
                        *features.pointer_dc_slot.lock().await = Some(Arc::clone(&dc));
                        let slot = Arc::clone(&features.pointer_slot);
                        let notify = Arc::clone(&features.pointer_notify);
                        let consent_approved = Arc::clone(&consent_approved_ref);
                        dc.on_message(Box::new(move |msg: DataChannelMessage| {
                            let slot = Arc::clone(&slot);
                            let notify = Arc::clone(&notify);
                            let consent_approved = Arc::clone(&consent_approved);
                            Box::pin(async move {
                                if !consent_approved.load(Ordering::Acquire) {
                                    return;
                                }
                                let Ok(parsed) =
                                    serde_json::from_slice::<PointerMessage>(&msg.data)
                                else {
                                    return;
                                };
                                let should_notify = {
                                    let mut slot = slot.lock().unwrap();
                                    match parsed {
                                        PointerMessage::CursorState { .. } => false,
                                        PointerMessage::MouseMove { x, y, seq } => {
                                            slot.push_abs(x, y, seq);
                                            slot.has_pending()
                                        }
                                        PointerMessage::MouseMoveRelative { dx, dy, seq } => {
                                            slot.push_rel(dx, dy, seq);
                                            slot.has_pending()
                                        }
                                        PointerMessage::MouseWheel { delta_x, delta_y } => {
                                            slot.push_wheel(delta_x, delta_y);
                                            slot.has_pending()
                                        }
                                        PointerMessage::TouchMove { seq, points } => {
                                            slot.push_touch_move(points, seq);
                                            slot.has_pending()
                                        }
                                        PointerMessage::GamepadState(state) => {
                                            slot.push_gamepad(state);
                                            slot.has_pending()
                                        }
                                    }
                                };
                                if should_notify {
                                    notify.notify_one();
                                }
                            })
                        }));
                    } else if label == CONTROL_CHANNEL_LABEL {
                        *dc_slot.lock().await = Some(Arc::clone(&dc));
                        let dc_for_reply = Arc::downgrade(&dc);
                        let dc_for_open = dc_for_reply.clone();
                        let features_for_open = Arc::downgrade(&features);
                        let cfg_tx_for_open = cfg_tx.clone();
                        let hub_for_open = Arc::clone(&agent_hub_ref);
                        let consent_approved_for_open = Arc::clone(&consent_approved_ref);
                        let host_name_for_open = host_name_ref.clone();
                        let client_name_for_open = client_name_ref.clone();
                        dc.on_open(Box::new(move || {
                            let host_name_for_open = host_name_for_open.clone();
                            let client_name_for_open = client_name_for_open.clone();
                            Box::pin(async move {
                                if let (Some(dc), Some(features)) =
                                    (dc_for_open.upgrade(), features_for_open.upgrade())
                                {
                                    if !consent_approved_for_open.load(Ordering::Acquire) {
                                        send_control(
                                            &dc,
                                            ControlMessage::SessionConsentState {
                                                status: ConsentStatus::Pending,
                                                host_name: host_name_for_open,
                                                client_name: client_name_for_open,
                                                reason: None,
                                            },
                                        )
                                        .await;
                                        return;
                                    }
                                    if needs_consent {
                                        send_control(
                                            &dc,
                                            ControlMessage::SessionConsentState {
                                                status: ConsentStatus::Approved,
                                                host_name: host_name_for_open,
                                                client_name: client_name_for_open,
                                                reason: None,
                                            },
                                        )
                                        .await;
                                    }
                                    features.send_snapshot(&dc, &cfg_tx_for_open).await;
                                    let snapshot = hub_for_open.snapshot().await;
                                    send_control(
                                        &dc,
                                        ControlMessage::AgentReportSnapshot(snapshot),
                                    )
                                    .await;
                                }
                            })
                        }));
                        let input_for_msg = Arc::clone(&input_ref);
                        let clipboard_inbound_queue_for_msg = clipboard_inbound_queue_ref.clone();
                        let hub_for_msg = Arc::clone(&agent_hub_ref);
                        let client_name_for_msg = client_name_ref.clone();
                        let cfg_tx_for_msg = cfg_tx.clone();
                        let initial_config_tx_for_msg = initial_config_tx.clone();
                        let features_for_msg = Arc::downgrade(&features);
                        let file_receiver_for_msg = Arc::clone(&file_receiver_ref);
                        let consent_approved_for_msg = Arc::clone(&consent_approved_ref);
                        let control_chunk_assembler =
                            Arc::new(SyncMutex::new(ControlChunkAssembler::new()));

                        dc.on_message(Box::new(move |msg: DataChannelMessage| {
                            let dc_for_reply = dc_for_reply.clone();
                            let input_for_msg = Arc::clone(&input_for_msg);
                            let clipboard_inbound_queue_for_msg =
                                clipboard_inbound_queue_for_msg.clone();
                            let hub_for_msg = Arc::clone(&hub_for_msg);
                            let client_name_for_msg = client_name_for_msg.clone();
                            let takeover_signal = takeover_signal.clone();
                            let cfg_tx_for_msg = cfg_tx_for_msg.clone();
                            let initial_config_tx_for_msg = initial_config_tx_for_msg.clone();
                            let features_for_msg = features_for_msg.clone();
                            let file_receiver_for_msg = Arc::clone(&file_receiver_for_msg);
                            let consent_approved_for_msg = Arc::clone(&consent_approved_for_msg);
                            let control_chunk_assembler = Arc::clone(&control_chunk_assembler);

                            Box::pin(async move {
                                let Ok(text) = std::str::from_utf8(&msg.data) else {
                                    return;
                                };
                                let (Some(dc_for_reply), Some(features)) =
                                    (dc_for_reply.upgrade(), features_for_msg.upgrade())
                                else {
                                    return;
                                };
                                let Ok(parsed) = serde_json::from_str::<ControlMessage>(text)
                                else {
                                    return;
                                };
                                let Some(parsed) = control_chunk_assembler
                                    .lock()
                                    .unwrap_or_else(|err| err.into_inner())
                                    .push(parsed)
                                else {
                                    return;
                                };
                                if !consent_approved_for_msg.load(Ordering::Acquire) {
                                    if let ControlMessage::PingControl { ts_ms } = parsed {
                                        send_control(
                                            &dc_for_reply,
                                            ControlMessage::PongControl { ts_ms },
                                        )
                                        .await;
                                    }
                                    return;
                                }
                                match parsed {
                                    ControlMessage::MouseButton {
                                        button,
                                        pressed,
                                        x,
                                        y,
                                        seq,
                                    } => {
                                        let rel = features
                                            .pointer_slot
                                            .lock()
                                            .unwrap()
                                            .accept_button(seq, x.is_some() && y.is_some());
                                        let mut input = input_for_msg.lock().await;
                                        if x.is_none() && rel != (0., 0.) {
                                            input.human_move_mouse_relative(rel.0, rel.1);
                                        }
                                        input.human_mouse_button(button, pressed, x, y);
                                    }
                                    ControlMessage::TouchEvent { seq, phase, points } => {
                                        features
                                            .pointer_slot
                                            .lock()
                                            .unwrap()
                                            .accept_touch_event(seq);
                                        input_for_msg
                                            .lock()
                                            .await
                                            .human_touch_event(phase, &points);
                                    }
                                    ControlMessage::KeyEvent { code, pressed } => {
                                        input_for_msg.lock().await.human_key_event(&code, pressed);
                                    }
                                    ControlMessage::LockKeysSync {
                                        caps_lock,
                                        num_lock,
                                        scroll_lock,
                                    } => {
                                        input_for_msg.lock().await.human_sync_lock_keys(
                                            caps_lock,
                                            num_lock,
                                            scroll_lock,
                                        );
                                    }
                                    ControlMessage::ReleaseAllKeys => {
                                        input_for_msg.lock().await.human_release_all();
                                    }
                                    ControlMessage::Shortcut { codes } => {
                                        input_for_msg.lock().await.human_shortcut(&codes);
                                    }
                                    ControlMessage::TextInput { text } => {
                                        input_for_msg.lock().await.human_type_unicode(&text);
                                    }
                                    ControlMessage::ClipboardSync {
                                        text,
                                        seq,
                                        html,
                                        image_png_base64,
                                        ..
                                    } => {
                                        if let Some(queue) =
                                            clipboard_inbound_queue_for_msg.as_ref()
                                            && hub_for_msg.is_human_owned()
                                        {
                                            queue.push(
                                                seq,
                                                ClipboardPayload {
                                                    text,
                                                    html,
                                                    image_png_base64,
                                                },
                                            );
                                        }
                                    }
                                    ControlMessage::RequestHumanTakeover => {
                                        takeover_signal.request();
                                        let state = hub_for_msg
                                            .request_human_takeover(Some(
                                                client_name_for_msg.clone(),
                                            ))
                                            .await;
                                        send_control(
                                            &dc_for_reply,
                                            ControlMessage::ControlOwnershipChanged(state),
                                        )
                                        .await;
                                    }
                                    ControlMessage::SetExternalAgentAllowed { allowed } => {
                                        let state =
                                            hub_for_msg.set_external_agent_allowed(allowed).await;
                                        send_control(
                                            &dc_for_reply,
                                            ControlMessage::ControlOwnershipChanged(state),
                                        )
                                        .await;
                                    }
                                    ControlMessage::BuiltinAgentStart { request } => {
                                        match start_builtin_agent_task(
                                            Arc::clone(&hub_for_msg),
                                            request,
                                        )
                                        .await
                                        {
                                            Ok((_task_id, state)) => {
                                                send_control(
                                                    &dc_for_reply,
                                                    ControlMessage::ControlOwnershipChanged(state),
                                                )
                                                .await;
                                            }
                                            Err((_code, message)) => {
                                                send_control(
                                                    &dc_for_reply,
                                                    ControlMessage::FeatureActionResult {
                                                        ok: false,
                                                        feature: "builtin_agent".into(),
                                                        message,
                                                    },
                                                )
                                                .await;
                                            }
                                        }
                                    }
                                    ControlMessage::BuiltinAgentCancel { task_id } => {
                                        let _ = hub_for_msg
                                            .cancel_builtin_task(task_id.as_deref())
                                            .await;
                                    }
                                    ControlMessage::RequestAgentSnapshot => {
                                        let snapshot = hub_for_msg.snapshot().await;
                                        send_control(
                                            &dc_for_reply,
                                            ControlMessage::AgentReportSnapshot(snapshot),
                                        )
                                        .await;
                                    }
                                    ControlMessage::AgentAction { request } => {
                                        let drag = matches!(
                                            request.action,
                                            telekin_protocol::AgentAction::Drag { .. }
                                        );
                                        let mut controller = input_for_msg.lock_owned().await;
                                        let execute = tokio::task::spawn_blocking(move || {
                                            controller.execute_agent_request(&request)
                                        });
                                        let reply = async move {
                                            if let Ok(outcome) = execute.await {
                                                send_control(
                                                    &dc_for_reply,
                                                    ControlMessage::AgentActionOutcome(outcome),
                                                )
                                                .await;
                                            }
                                        };
                                        if drag {
                                            // 交还控制通道读循环，让下一条接管消息能中断正在拖拽的动作。
                                            tokio::spawn(reply);
                                        } else {
                                            reply.await;
                                        }
                                    }
                                    ControlMessage::SendSas => {
                                        let result = features.with_display(|_| trigger_send_sas());
                                        send_feature_result(&dc_for_reply, "send_sas", result)
                                            .await;
                                    }
                                    ControlMessage::SetPrivacyScreen { enabled } => {
                                        let result = features
                                            .with_display(|_| {
                                                features.privacy_screen.set_enabled(enabled)
                                            })
                                            .map(|mode| format!("隐私屏幕模式：{mode:?}"));
                                        send_feature_result(
                                            &dc_for_reply,
                                            "privacy_screen",
                                            result,
                                        )
                                        .await;
                                        features
                                            .send_snapshot(&dc_for_reply, &cfg_tx_for_msg)
                                            .await;
                                    }
                                    ControlMessage::VirtualDisplayControl { command } => {
                                        let result = update_display(
                                            &features,
                                            &cfg_tx_for_msg,
                                            &hub_for_msg,
                                            &input_for_msg,
                                            test_pattern,
                                            command,
                                        )
                                        .await;
                                        send_feature_result(
                                            &dc_for_reply,
                                            "virtual_display",
                                            result,
                                        )
                                        .await;
                                        features
                                            .send_snapshot(&dc_for_reply, &cfg_tx_for_msg)
                                            .await;
                                    }
                                    ControlMessage::StreamConfig(StreamConfig {
                                        fps,
                                        bitrate_kbps,
                                        quality_tier,
                                        monitor_index,
                                        audio_enabled,
                                        max_width,
                                        codec,
                                        chroma,
                                        color_depth,
                                        transport_mode,
                                        embed_cursor,
                                        audio_device_id,
                                        audio_processing_mode,
                                        mute_host_audio,
                                    }) => {
                                        let next_fps = fps.clamp(5, MAX_STREAM_FPS);
                                        features
                                            .capture
                                            .live_fps
                                            .store(next_fps, Ordering::Relaxed);
                                        if let Some(embed) = embed_cursor {
                                            features
                                                .capture
                                                .live_embed_cursor
                                                .store(embed, Ordering::Relaxed);
                                            features
                                                .capture
                                                .force_capture_wake
                                                .store(true, Ordering::Relaxed);
                                        }
                                        let next_bitrate =
                                            bitrate_kbps.clamp(300, MAX_STREAM_BITRATE_KBPS);
                                        let mut input = input_for_msg.lock().await;
                                        let mut profile_changed = false;
                                        let mut audio_config_changed = false;
                                        let mut video_rebuilt = false;
                                        cfg_tx_for_msg.send_if_modified(|s| {
                                            let next_monitor = if let Some(index) = monitor_index {
                                                let monitor = select_monitor(&s.monitors, index);
                                                let index = monitor.index;
                                                input.set_active_monitor(monitor);
                                                index
                                            } else {
                                                s.monitor_index
                                            };
                                            let next_width = max_width.unwrap_or(s.max_width);
                                            let next_audio =
                                                audio_enabled.unwrap_or(s.audio_enabled);
                                            let next_audio_device = match &audio_device_id {
                                                Some(raw) if raw.trim().is_empty() => None,
                                                Some(raw) => Some(raw.trim().to_string()),
                                                None => s.audio_device_id.clone(),
                                            };
                                            let next_audio_mode = audio_processing_mode
                                                .unwrap_or(s.audio_processing_mode);
                                            let next_mute_host =
                                                mute_host_audio.unwrap_or(s.mute_host_audio);
                                            let old_profile = s.profile();
                                            let old_transport = s.transport_mode;
                                            s.set_profile(
                                                VideoEncodeProfile {
                                                    codec: codec.unwrap_or(s.codec),
                                                    chroma: chroma.unwrap_or(s.chroma),
                                                    color_depth: color_depth
                                                        .unwrap_or(s.color_depth),
                                                },
                                                transport_mode,
                                            );
                                            profile_changed = old_profile != s.profile()
                                                || old_transport != s.transport_mode;
                                            // 以实际编码码率为基准，避免连续小幅更新掩盖累计变化。
                                            let diff = s.bitrate_kbps.abs_diff(next_bitrate) * 100;
                                            let bitrate_changed = diff >= s.bitrate_kbps * 25
                                                || (diff >= s.bitrate_kbps * 15
                                                    && s.last_bitrate_rebuild_at.is_none_or(|at| {
                                                        at.elapsed() >= Duration::from_secs(4)
                                                    }));
                                            let old_quality = s.effective_quality_level();
                                            if let Some(next_tier) = quality_tier
                                                && s.quality_tier != Some(next_tier)
                                            {
                                                s.quality_tier = Some(next_tier);
                                                s.force_speed_preset = false;
                                            }
                                            let quality_changed =
                                                old_quality != s.effective_quality_level();
                                            let fps_changed = s.fps != next_fps;
                                            let video_changed = profile_changed
                                                || quality_changed
                                                || bitrate_changed
                                                || fps_changed
                                                || s.max_width != next_width
                                                || s.monitor_index != next_monitor;
                                            let audio_opts_changed =
                                                s.audio_device_id != next_audio_device
                                                    || s.audio_processing_mode != next_audio_mode
                                                    || s.mute_host_audio != next_mute_host;
                                            let audio_changed = s.audio_enabled != next_audio
                                                || audio_opts_changed;
                                            audio_config_changed = audio_opts_changed
                                                || (s.audio_enabled != next_audio
                                                    && next_mute_host);
                                            s.fps = next_fps;
                                            s.max_width = next_width;
                                            s.monitor_index = next_monitor;
                                            s.audio_enabled = next_audio;
                                            s.audio_device_id = next_audio_device;
                                            s.audio_processing_mode = next_audio_mode;
                                            s.mute_host_audio = next_mute_host;
                                            if audio_opts_changed {
                                                s.audio_generation =
                                                    s.audio_generation.wrapping_add(1);
                                            }
                                            if video_changed {
                                                if s.bitrate_kbps != next_bitrate {
                                                    s.bitrate_kbps = next_bitrate;
                                                    s.last_bitrate_rebuild_at =
                                                        Some(Instant::now());
                                                }
                                                s.generation = s.generation.wrapping_add(1);
                                                video_rebuilt = true;
                                            }
                                            video_changed || audio_changed || fps_changed
                                        });
                                        drop(input);
                                        let _ = initial_config_tx_for_msg.send(true);
                                        info!(
                                            elapsed_ms = session_started_at.elapsed().as_millis() as u64,
                                            fps = next_fps,
                                            bitrate_kbps = next_bitrate,
                                            rebuilt = video_rebuilt,
                                            "已应用控制端初始串流配置"
                                        );
                                        if video_rebuilt {
                                            features.capture.record_encoder_rebuild();
                                        }
                                        if profile_changed || audio_config_changed {
                                            features
                                                .send_snapshot(&dc_for_reply, &cfg_tx_for_msg)
                                                .await;
                                        }
                                    }
                                    ControlMessage::RequestKeyframe => {
                                        features.capture.request_keyframe(&cfg_tx_for_msg, false);
                                    }
                                    ControlMessage::FileTransferOffer {
                                        transfer_id,
                                        file_name,
                                        file_size,
                                        conflict_policy,
                                    } => {
                                        let reply = match file_receiver_for_msg
                                            .lock()
                                            .await
                                            .begin_offer(
                                                transfer_id.clone(),
                                                &file_name,
                                                file_size,
                                                conflict_policy,
                                            ) {
                                            Ok(FileOfferResult::Accepted {
                                                offset,
                                                resolved_name,
                                                receive_dir,
                                            }) => ControlMessage::FileTransferAccept {
                                                transfer_id,
                                                offset,
                                                resolved_name,
                                                receive_dir,
                                            },
                                            Ok(FileOfferResult::Skipped { saved_path }) => {
                                                ControlMessage::FileTransferComplete {
                                                    transfer_id,
                                                    saved_path,
                                                    bytes_written: 0,
                                                    skipped: true,
                                                }
                                            }
                                            Ok(FileOfferResult::Completed {
                                                saved_path,
                                                bytes_written,
                                            }) => ControlMessage::FileTransferComplete {
                                                transfer_id,
                                                saved_path,
                                                bytes_written,
                                                skipped: false,
                                            },
                                            Err(reason) => ControlMessage::FileTransferError {
                                                transfer_id,
                                                reason,
                                            },
                                        };
                                        send_control(&dc_for_reply, reply).await;
                                    }
                                    ControlMessage::FileTransferCancel { transfer_id } => {
                                        file_receiver_for_msg.lock().await.cancel(&transfer_id);
                                    }
                                    ControlMessage::FileTransferPause { transfer_id } => {
                                        let reply = match file_receiver_for_msg
                                            .lock()
                                            .await
                                            .pause(&transfer_id)
                                        {
                                            Ok(offset) => ControlMessage::FileTransferPaused {
                                                transfer_id,
                                                offset,
                                            },
                                            Err(reason) => ControlMessage::FileTransferError {
                                                transfer_id,
                                                reason,
                                            },
                                        };
                                        send_control(&dc_for_reply, reply).await;
                                    }
                                    ControlMessage::FileTransferResume { transfer_id } => {
                                        let reply = {
                                            let mut receiver = file_receiver_for_msg.lock().await;
                                            let resolved_name = receiver
                                                .resolved_file_name(&transfer_id)
                                                .unwrap_or_default();
                                            let receive_dir = receiver
                                                .receive_dir()
                                                .to_string_lossy()
                                                .into_owned();
                                            match receiver.resume(&transfer_id) {
                                                Ok(offset) => ControlMessage::FileTransferAccept {
                                                    transfer_id,
                                                    offset,
                                                    resolved_name,
                                                    receive_dir,
                                                },
                                                Err(reason) => ControlMessage::FileTransferError {
                                                    transfer_id,
                                                    reason,
                                                },
                                            }
                                        };
                                        send_control(&dc_for_reply, reply).await;
                                    }
                                    ControlMessage::GamepadConnect { slot, connected } => {
                                        let result = features
                                            .gamepad_manager
                                            .lock()
                                            .unwrap_or_else(|err| err.into_inner())
                                            .set_slot_connected(slot, connected);
                                        if let Err(err) = result {
                                            send_feature_result(&dc_for_reply, "gamepad", Err(err))
                                                .await;
                                        }
                                    }
                                    ControlMessage::RefreshAudioDevices => {
                                        features
                                            .send_snapshot(&dc_for_reply, &cfg_tx_for_msg)
                                            .await;
                                    }
                                    ControlMessage::PingControl { ts_ms } => {
                                        if let Ok(raw) =
                                            serde_json::to_string(&ControlMessage::PongControl {
                                                ts_ms,
                                            })
                                        {
                                            let _ = dc_for_reply.send_text(raw).await;
                                        }
                                    }
                                    ControlMessage::HostFeatureState(_)
                                    | ControlMessage::FeatureActionResult { .. }
                                    | ControlMessage::ControlOwnershipChanged(_)
                                    | ControlMessage::AgentActionOutcome(_)
                                    | ControlMessage::AgentTaskUpdate(_)
                                    | ControlMessage::AgentReportSnapshot(_)
                                    | ControlMessage::HostTelemetry { .. }
                                    | ControlMessage::PongControl { .. }
                                    | ControlMessage::CursorShape { .. }
                                    | ControlMessage::FileTransferAccept { .. }
                                    | ControlMessage::FileTransferComplete { .. }
                                    | ControlMessage::FileTransferError { .. }
                                    | ControlMessage::FileTransferPaused { .. }
                                    | ControlMessage::GamepadRumble { .. }
                                    | ControlMessage::SessionConsentState { .. }
                                    | ControlMessage::ControlChunk { .. } => {}
                                }
                            })
                        }));
                    }
                })
            }));
        }

        // 5. 启动采集、编码和视频分发任务
        {
            let cfg_clone = config.clone();
            let features = Arc::clone(&features);
            let control_dc_slot = Arc::clone(&control_dc_slot);
            let cfg_tx = stream_cfg_tx.clone();
            let video_track_clone = Arc::clone(&video_track);
            let counters_clone = Arc::clone(&counters);
            let sd_rx = shutdown_rx.clone();
            let live_rx = stream_cfg_rx.clone();
            let consent_approved = Arc::clone(&consent_approved);
            let consent_notify = Arc::clone(&consent_notify);
            let media_ready_rx = media_ready_rx.clone();
            let initial_config_rx = initial_config_rx.clone();
            tokio::spawn(async move {
                run_video_pipeline(
                    cfg_clone,
                    resolved_encoder,
                    video_track_clone,
                    counters_clone,
                    VideoRouting {
                        features,
                        control_dc_slot,
                        cfg_tx,
                    },
                    live_rx,
                    sd_rx,
                    media_ready_rx,
                    initial_config_rx,
                    consent_approved,
                    consent_notify,
                )
                .await;
            });
        }

        // 6. 启动 WASAPI Loopback + Opus 系统音频推流任务
        {
            let ffmpeg_path = config.ffmpeg_path.clone();
            let audio_track_clone = Arc::clone(&audio_track);
            let counters_clone = Arc::clone(&counters);
            let live_rx = stream_cfg_rx.clone();
            let sd_rx = shutdown_rx.clone();
            let consent_approved = Arc::clone(&consent_approved);
            let consent_notify = Arc::clone(&consent_notify);
            let media_ready_rx = media_ready_rx.clone();
            tokio::spawn(async move {
                run_audio_pipeline(
                    ffmpeg_path,
                    audio_track_clone,
                    counters_clone,
                    live_rx,
                    sd_rx,
                    media_ready_rx,
                    consent_approved,
                    consent_notify,
                )
                .await;
            });
        }

        // 7. 启动本地 Windows 剪贴板监听推送任务（脱离键鼠互斥锁，在阻塞池执行 Win32 剪贴板 I/O）
        if config.clipboard_enabled && !config.disable_input {
            let clipboard = Arc::clone(&clipboard_bridge);
            let hub = Arc::clone(&agent_hub);
            let dc_slot = Arc::clone(&control_dc_slot);
            let mut sd_rx = shutdown_rx.clone();
            let consent_approved = Arc::clone(&consent_approved);
            let consent_notify = Arc::clone(&consent_notify);
            tokio::spawn(async move {
                if !wait_for_consent(&consent_approved, &consent_notify, &mut sd_rx).await {
                    return;
                }
                let mut ticker = tokio::time::interval(Duration::from_millis(250));
                ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                loop {
                    tokio::select! {
                        _ = sd_rx.changed() => {
                            if *sd_rx.borrow() { break; }
                        }
                        _ = ticker.tick() => {
                            if !hub.is_human_owned() {
                                continue;
                            }
                            let dc = dc_slot.lock().await.clone();
                            let Some(dc) = dc else { continue };
                            let bridge = Arc::clone(&clipboard);
                            let change = tokio::task::spawn_blocking(move || {
                                bridge.poll_local_payload_change()
                            })
                            .await
                            .ok()
                            .flatten();
                            if let Some((seq, payload)) = change && hub.is_human_owned() {
                                send_control(&dc, ControlMessage::ClipboardSync {
                                    text: payload.text,
                                    seq,
                                    source: ClipboardSource::Host,
                                    html: payload.html,
                                    image_png_base64: payload.image_png_base64,
                                }).await;
                            }
                        }
                    }
                }
            });
        }

        // 8. 启动每秒主机遥测上报任务
        {
            let dc_slot = Arc::clone(&control_dc_slot);
            let counters_clone = Arc::clone(&counters);
            let mut sd_rx = shutdown_rx.clone();
            tokio::spawn(async move {
                let mut ticker = tokio::time::interval(Duration::from_secs(1));
                loop {
                    tokio::select! {
                        _ = sd_rx.changed() => {
                            if *sd_rx.borrow() { break; }
                        }
                        _ = ticker.tick() => {
                            let dc = dc_slot.lock().await.clone();
                            if let Some(dc) = dc {
                                let msg = ControlMessage::HostTelemetry {
                                    capture_fps: counters_clone.capture_fps_x10.load(Ordering::Relaxed) as f32 / 10.0,
                                    encode_fps: counters_clone.encode_fps_x10.load(Ordering::Relaxed) as f32 / 10.0,
                                    encoder: counters_clone.encoder(),
                                    width: counters_clone.out_width.load(Ordering::Relaxed),
                                    height: counters_clone.out_height.load(Ordering::Relaxed),
                                    monitor_index: counters_clone.monitor_index.load(Ordering::Relaxed),
                                    audio_active: counters_clone.audio_active.load(Ordering::Relaxed),
                                    bitrate_kbps: counters_clone.bitrate_kbps.load(Ordering::Relaxed),
                                };
                                if let Ok(raw) = serde_json::to_string(&msg) {
                                    let _ = dc.send_text(raw).await;
                                }
                            }
                        }
                    }
                }
            });
        }

        // 9. 独立推送光标位置与形状，失败或背压时保留上次成功发送的基准。
        {
            let test_pattern = config.test_pattern;
            let dc_slot = Arc::clone(&control_dc_slot);
            let pointer_dc_slot = Arc::clone(&features.pointer_dc_slot);
            let live_rx = stream_cfg_rx.clone();
            let mut sd_rx = shutdown_rx.clone();
            let consent_approved = Arc::clone(&consent_approved);
            let consent_notify = Arc::clone(&consent_notify);
            tokio::spawn(async move {
                if !wait_for_consent(&consent_approved, &consent_notify, &mut sd_rx).await {
                    return;
                }
                let mut ticker = tokio::time::interval(Duration::from_millis(16));
                ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                let mut last_shape: Option<(CursorShapeKind, Weak<RTCDataChannel>)> = None;
                let mut last_pointer: Option<(HostCursorState, Weak<RTCDataChannel>)> = None;
                // 光标位图按图标句柄去重：形状或主题变化（新句柄）时才重新提取并下发一次。
                let mut last_asset_handle: isize = 0;
                loop {
                    tokio::select! {
                        _=sd_rx.changed()=>break,
                        _=ticker.tick()=>{}
                    }
                    let cursor = if test_pattern {
                        HostCursorState {
                            x: 0.,
                            y: 0.,
                            shape: CursorShapeKind::Default,
                            visible: false,
                            icon_handle: 0,
                        }
                    } else {
                        let state = live_rx.borrow();
                        let monitor = select_monitor(&state.monitors, state.monitor_index);
                        crate::capture::detect_windows_cursor_state(&monitor)
                    };
                    let HostCursorState {
                        x,
                        y,
                        shape,
                        visible,
                        icon_handle,
                    } = cursor;
                    let control = dc_slot.lock().await.clone();
                    if let Some(dc) =
                        control.filter(|dc| dc.ready_state() == RTCDataChannelState::Open)
                    {
                        let shape_changed = last_shape.as_ref().is_none_or(|(old, prev)| {
                            *old != shape || prev.as_ptr() != Arc::as_ptr(&dc)
                        });
                        let asset_due = shape_changed || icon_handle != last_asset_handle;
                        let asset = if asset_due {
                            crate::capture::detect_cursor_asset()
                                .filter(|asset| !asset.bgra.is_empty())
                                .and_then(|asset| {
                                    crate::capture::encode_cursor_png(&asset).map(|png_base64| {
                                        telekin_protocol::CursorAsset {
                                            width: asset.width.min(u16::MAX as u32) as u16,
                                            height: asset.height.min(u16::MAX as u32) as u16,
                                            hotspot_x: asset.hotspot_x.clamp(i16::MIN as i32, i16::MAX as i32)
                                                as i16,
                                            hotspot_y: asset.hotspot_y.clamp(i16::MIN as i32, i16::MAX as i32)
                                                as i16,
                                            png_base64,
                                        }
                                    })
                                })
                        } else {
                            None
                        };
                        if asset_due {
                            let asset_available = asset.is_some();
                            let sent = match serde_json::to_string(&ControlMessage::CursorShape {
                                shape,
                                asset,
                            }) {
                                Ok(raw) => dc.send_text(raw).await.is_ok(),
                                Err(_) => false,
                            };
                            if sent {
                                last_shape = Some((shape, Arc::downgrade(&dc)));
                            }
                            // 位图不可提取（异或/超大光标）时同样记下句柄，避免每帧重复做 GDI 提取。
                            if sent || !asset_available {
                                last_asset_handle = icon_handle;
                            }
                        }
                    }
                    let pointer = pointer_dc_slot.lock().await.clone();
                    if let Some(dc) =
                        pointer.filter(|dc| dc.ready_state() == RTCDataChannelState::Open)
                        && last_pointer.as_ref().is_none_or(|(old, prev)| {
                            old.shape != shape
                                || old.visible != visible
                                || (old.x - x).abs() > 0.0005
                                || (old.y - y).abs() > 0.0005
                                || prev.as_ptr() != Arc::as_ptr(&dc)
                        })
                        && dc.buffered_amount().await < 4096
                        && let Ok(raw) = serde_json::to_string(&PointerMessage::CursorState {
                            x,
                            y,
                            shape,
                            visible,
                        })
                        && dc.send_text(raw).await.is_ok()
                    {
                        last_pointer = Some((cursor, Arc::downgrade(&dc)));
                    }
                }
            });
        }

        // 10. 订阅主机级三方控制权与 Agent 任务进度/总结事件，实时推送给在线人类控制端。
        {
            let mut events_rx = agent_hub.subscribe();
            let hub_for_events = Arc::clone(&agent_hub);
            let dc_slot = Arc::clone(&control_dc_slot);
            let mut sd_rx = shutdown_rx.clone();
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        changed = sd_rx.changed() => {
                            if changed.is_err() || *sd_rx.borrow() { break; }
                        }
                        event = events_rx.recv() => {
                            let msg = match event {
                                Ok(HostAgentEvent::OwnershipChanged(state)) => {
                                    ControlMessage::ControlOwnershipChanged(state)
                                }
                                Ok(HostAgentEvent::TaskUpdated(report)) => {
                                    ControlMessage::AgentTaskUpdate(report)
                                }
                                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                                    ControlMessage::AgentReportSnapshot(
                                        hub_for_events.snapshot().await,
                                    )
                                }
                                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                            };
                            let dc = dc_slot.lock().await.clone();
                            if let Some(dc) = dc.filter(|dc| dc.ready_state() == RTCDataChannelState::Open) {
                                send_control(&dc, msg).await;
                            }
                        }
                    }
                }
            });
        }

        Ok(Self {
            cleanup: SessionCleanup {
                shutdown_tx: shutdown_tx.clone(),
                input: Arc::clone(&input),
                file_receiver,
                features,
            },
            session_id,
            pc,
            shutdown_tx,
            input,
            pending_remote_ice: SyncMutex::new(Vec::new()),
            remote_description_ready: AtomicBool::new(false),
        })
    }

    /// 返回会话关闭信号（Failed/Closed 或 shutdown 后为 true）。
    pub fn subscribe_closed(&self) -> watch::Receiver<bool> {
        self.shutdown_tx.subscribe()
    }

    /// 为嵌入式宿主组件提供与 RTC 人类输入共用的桌面权威入口。
    pub fn desktop_controller(&self) -> Arc<Mutex<DesktopController>> {
        Arc::clone(&self.input)
    }

    /// 设置远端 SDP Offer 并生成、应用本地 SDP Answer，成功后返回用于信令回传的 Answer 文本。
    pub async fn accept_offer(&self, offer_sdp: String) -> Result<String, String> {
        let offer = RTCSessionDescription::offer(offer_sdp)
            .map_err(|e| format!("解析 SDP Offer 失败: {e}"))?;
        self.remote_description_ready.store(false, Ordering::Release);
        self.pending_remote_ice
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clear();
        self.pc
            .set_remote_description(offer)
            .await
            .map_err(|e| format!("设置远端 SDP Offer 失败: {e}"))?;

        let answer = self
            .pc
            .create_answer(None)
            .await
            .map_err(|e| format!("创建 SDP Answer 失败: {e}"))?;
        let answer_sdp = answer.sdp.clone();
        self.pc
            .set_local_description(answer)
            .await
            .map_err(|e| format!("设置本地 SDP Answer 失败: {e}"))?;
        self.remote_description_ready.store(true, Ordering::Release);
        let pending = std::mem::take(
            &mut *self
                .pending_remote_ice
                .lock()
                .unwrap_or_else(|err| err.into_inner()),
        );
        for (candidate, sdp_mid, sdp_mline_index) in pending {
            let _ = self
                .add_ice_candidate(candidate, sdp_mid, sdp_mline_index)
                .await;
        }

        Ok(answer_sdp)
    }

    /// 注入带可选媒体段标识的 Trickle ICE 候选。空候选直接跳过，PeerConnection 拒绝候选时返回错误。
    pub async fn add_ice_candidate(
        &self,
        candidate: String,
        sdp_mid: Option<String>,
        sdp_mline_index: Option<u16>,
    ) -> Result<(), String> {
        if candidate.is_empty() {
            return Ok(());
        }
        if !self.remote_description_ready.load(Ordering::Acquire) {
            self.pending_remote_ice
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .push((candidate, sdp_mid, sdp_mline_index));
            return Ok(());
        }
        self.pc
            .add_ice_candidate(RTCIceCandidateInit {
                candidate,
                sdp_mid,
                sdp_mline_index,
                username_fragment: None,
            })
            .await
            .map_err(|e| format!("添加 ICE 候选失败: {e}"))
    }

    /// 兼容信令层的关闭入口。
    pub async fn shutdown(&self) {
        self.close().await;
    }

    /// 先恢复主机显示和人工输入状态（不破坏仍在运行的 Agent 租约），再关闭连接。
    pub async fn close(&self) {
        let _ = self.shutdown_tx.send(true);
        {
            let mut controller = self.input.lock().await;
            self.cleanup.features.restore();
            controller.human_release_all();
            if !controller.ownership_state().mode.is_agent() {
                controller.invalidate_observations();
            }
        }
        self.cleanup.file_receiver.lock().await.cancel_all();
        let _ = self.pc.close().await;
    }
}

/// 会话字段被部分移动时，仍由此守卫执行同步清理。
struct SessionCleanup {
    shutdown_tx: watch::Sender<bool>,
    input: Arc<Mutex<DesktopController>>,
    file_receiver: Arc<Mutex<FileTransferReceiver>>,
    features: Arc<SessionFeatures>,
}

impl Drop for SessionCleanup {
    /// 即使异步关闭流程未运行，也同步恢复主机显示并通知后台退出。
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(true);
        self.features.restore();
        if let Ok(mut receiver) = self.file_receiver.try_lock() {
            receiver.cancel_all();
        }
        if let Ok(mut input) = self.input.try_lock() {
            input.human_release_all();
            if !input.ownership_state().mode.is_agent() {
                input.invalidate_observations();
            }
        }
    }
}

/// 视频任务共享数据通道、能力与配置回写入口。
struct VideoRouting {
    features: Arc<SessionFeatures>,
    control_dc_slot: DataChannelSlot,
    cfg_tx: watch::Sender<LiveStreamState>,
}

impl VideoRouting {
    /// 仅在失败的配置仍然有效时回退，避免覆盖较新的控制端设置。
    async fn fallback(&self, failed: &LiveStreamState) {
        let updated = self.cfg_tx.send_if_modified(|state| {
            if state.generation != failed.generation {
                return false;
            }
            state.set_profile(
                VideoEncodeProfile::default(),
                Some(MediaTransportMode::WebRtcRtp),
            );
            state.generation = state.generation.wrapping_add(1);
            true
        });
        if updated {
            let dc = self.control_dc_slot.lock().await.clone();
            if let Some(dc) = dc {
                self.features.send_snapshot(&dc, &self.cfg_tx).await;
            }
        }
    }
}

/// 静止桌面最小保活帧率：目标帧率的 1/4，限制在 5~10 FPS。
/// 避免画面静止时每 500ms 仅补 1 帧（2 FPS）造成帧率显示与关键帧恢复大幅抖动。
fn static_keepalive_fps(target_fps: u32) -> u32 {
    (target_fps / 4).clamp(5, 10)
}

/// 将采集器实际像素格式和后端名映射为控制端展示标签。
fn capture_pixel_format_label(format: FramePixelFormat, backend: &str) -> &'static str {
    match format {
        FramePixelFormat::Nv12 => "nv12_gpu",
        FramePixelFormat::Bgra => match backend {
            "gdi" | "gdi-fallback" => "gdi",
            "synthetic" => "synthetic",
            _ => "bgra",
        },
    }
}

enum CaptureCommand {
    PrepareSource {
        monitor: MonitorInfo,
        target_width: u32,
        target_height: u32,
        prefer_nv12: bool,
        reply: oneshot::Sender<Result<(u32, u32, FramePixelFormat, &'static str), String>>,
    },
    AttachEncoder {
        src_width: u32,
        src_height: u32,
        pixel_format: FramePixelFormat,
        pipe: VideoEncoder,
    },
    DetachEncoder,
    Shutdown,
}

/// 在固定 OS 线程维护 COM/D3D11/GDI 句柄，编码器换代时只替换写入管道。
fn run_capture_thread(
    commands: std::sync::mpsc::Receiver<CaptureCommand>,
    control: CaptureControl,
    test_pattern: bool,
    counters: Arc<TelemetryCounters>,
    capture_failed: Arc<AtomicBool>,
    shutdown: watch::Receiver<bool>,
) {
    use std::sync::mpsc::TryRecvError;
    let follow_input_desktop =
        !test_pattern && detect_privilege_level() != PrivilegeLevel::StandardUser;
    let mut capturer: Option<(MonitorInfo, Box<dyn FrameSource>)> = None;
    let mut active_pipe: Option<(u32, u32, FramePixelFormat, VideoEncoder)> = None;
    let mut window_start = Instant::now();
    let mut frames_in_window = 0u32;
    let mut desktop_check = 0u32;
    let mut last_frame_written_at = Instant::now();
    let mut warmup_frames = 0u8;
    let mut wake_burst_until: Option<Instant> = None;
    while !*shutdown.borrow() {
        let command = if active_pipe.is_none() {
            let Ok(command) = commands.recv() else {
                break;
            };
            Some(command)
        } else {
            match commands.try_recv() {
                Ok(command) => Some(command),
                Err(TryRecvError::Disconnected) => break,
                Err(TryRecvError::Empty) => None,
            }
        };
        match command {
            Some(CaptureCommand::Shutdown) => break,
            Some(CaptureCommand::DetachEncoder) => {
                active_pipe = None;
                continue;
            }
            Some(CaptureCommand::PrepareSource {
                monitor,
                target_width,
                target_height,
                prefer_nv12,
                reply,
            }) => {
                capture_failed.store(false, Ordering::Relaxed);
                active_pipe = None;
                if capturer
                    .as_ref()
                    .is_none_or(|(cached, _)| *cached != monitor)
                {
                    capturer = None;
                    if follow_input_desktop {
                        let _ = ensure_thread_on_input_desktop();
                    }
                    match create_frame_source(&monitor, test_pattern) {
                        Ok(source) => capturer = Some((monitor, source)),
                        Err(err) => {
                            capture_failed.store(true, Ordering::Relaxed);
                            warn!(error = %err, "初始化屏幕采集器失败");
                            let _ = reply.send(Err(err));
                            continue;
                        }
                    }
                }
                if let Some((_, source)) = &mut capturer {
                    let (actual_w, actual_h, actual_fmt) =
                        source.configure_output(target_width, target_height, prefer_nv12);
                    let backend = source.backend_name();
                    let _ = reply.send(Ok((actual_w, actual_h, actual_fmt, backend)));
                }
                continue;
            }
            Some(CaptureCommand::AttachEncoder {
                src_width,
                src_height,
                pixel_format,
                pipe,
            }) => {
                if capturer.is_none() {
                    capture_failed.store(true, Ordering::Relaxed);
                    continue;
                }
                active_pipe = Some((src_width, src_height, pixel_format, pipe));
                // 硬件编码器（如 AMF/NVENC）首帧常需 2-4 帧流水线预热，静止桌面也连续补帧加速首屏出图。
                warmup_frames = 4;
                wake_burst_until = None;
                control.force_capture_wake.store(true, Ordering::Relaxed);
                continue;
            }
            None => {}
        }
        let (Some((_, source)), Some((src_w, src_h, expected_fmt, pipe))) =
            (&mut capturer, &mut active_pipe)
        else {
            continue;
        };
        let tick_start = Instant::now();
        let fps = control
            .live_fps
            .load(Ordering::Relaxed)
            .clamp(5, MAX_STREAM_FPS);
        let embed = control.live_embed_cursor.load(Ordering::Relaxed);
        let interval = Duration::from_secs_f64(1.0 / f64::from(fps));
        let idle_interval = Duration::from_secs_f64(1.0 / f64::from(static_keepalive_fps(fps)));
        let wait_ms = (interval.as_millis() as u32).clamp(4, 33);
        desktop_check = desktop_check.wrapping_add(1);
        if follow_input_desktop && desktop_check.is_multiple_of(30) {
            let _ = ensure_thread_on_input_desktop();
        }
        let frame = source.capture_frame_ref(embed, wait_ms);
        let mut format_changed = false;
        let (pixels, fresh) = match frame {
            Ok(CapturedFrameRef::Frame {
                width,
                height,
                bgra,
            }) => {
                if InputPixelFormat::from(*expected_fmt).frame_byte_len(width, height)
                    != Some(bgra.len())
                {
                    format_changed = true;
                    (Ok(None), false)
                } else {
                    (Ok(Some((width, height, bgra))), true)
                }
            }
            Ok(CapturedFrameRef::Unchanged) => {
                let now = Instant::now();
                let wake_requested = control.force_capture_wake.load(Ordering::Relaxed);
                if wake_requested {
                    let deadline = *wake_burst_until
                        .get_or_insert_with(|| now + Duration::from_millis(1200));
                    if now >= deadline {
                        control.force_capture_wake.store(false, Ordering::Relaxed);
                        wake_burst_until = None;
                    }
                } else {
                    wake_burst_until = None;
                }
                let need_repeat = warmup_frames > 0
                    || wake_burst_until.is_some()
                    || last_frame_written_at.elapsed() >= idle_interval;
                if !need_repeat {
                    if source.pixel_format() != *expected_fmt {
                        info!(
                            expected = ?expected_fmt,
                            actual = ?source.pixel_format(),
                            backend = source.backend_name(),
                            "采集像素格式变化，重建编码器管线"
                        );
                        active_pipe = None;
                    }
                    continue;
                }
                (source.repeat_last_frame_ref(embed), false)
            }
            Err(err) => (Err(err), false),
        };
        if format_changed {
            info!(
                expected = ?expected_fmt,
                actual = ?source.pixel_format(),
                backend = source.backend_name(),
                "采集像素格式变化（例如 DXGI 回退或恢复），重建编码器管线"
            );
            active_pipe = None;
            continue;
        }
        match pixels {
            Ok(Some((w, h, bgra)))
                if InputPixelFormat::from(*expected_fmt).frame_byte_len(w, h)
                    != Some(bgra.len()) =>
            {
                info!(
                    expected = ?expected_fmt,
                    actual = ?source.pixel_format(),
                    backend = source.backend_name(),
                    "复用缓存帧像素格式变化，重建编码器管线"
                );
                active_pipe = None;
                continue;
            }
            Ok(Some((w, h, bgra))) if (w, h) == (*src_w, *src_h) => {
                if let Err(err) = pipe.write_frame(bgra) {
                    debug!(error=%err,"编码器输入写入结束");
                    active_pipe = None;
                    continue;
                }
                last_frame_written_at = Instant::now();
                warmup_frames = warmup_frames.saturating_sub(1);
                frames_in_window += 1;
            }
            Ok(None) => continue,
            failure => {
                if let Err(err) = failure {
                    warn!(error=%err,"捕获桌面帧失败");
                } else {
                    warn!("检测到显示器分辨率变化，重建编码器");
                }
                capture_failed.store(true, Ordering::Relaxed);
                capturer = None;
                active_pipe = None;
                continue;
            }
        }
        let elapsed = window_start.elapsed();
        if elapsed >= Duration::from_secs(1) {
            counters.capture_fps_x10.store(
                (f64::from(frames_in_window) * 10. / elapsed.as_secs_f64()) as u32,
                Ordering::Relaxed,
            );
            frames_in_window = 0;
            window_start = Instant::now();
        }
        if fresh || warmup_frames > 0 || wake_burst_until.is_some() {
            std::thread::sleep(interval.saturating_sub(tick_start.elapsed()));
        }
    }
}

/// 独占阻塞线程采集 BGRA / GPU NV12 并写入 FFmpeg，异步分发完整视频访问单元。
/// 结构变化或关键帧恢复超时才重建编码器。启动失败等待一秒再试，关闭时等待采集线程退出。
#[allow(clippy::too_many_arguments)]
async fn run_video_pipeline(
    config: HostConfig,
    resolved_encoder: ResolvedEncoder,
    video_track: Arc<TrackLocalStaticSample>,
    counters: Arc<TelemetryCounters>,
    routing: VideoRouting,
    mut live_rx: watch::Receiver<LiveStreamState>,
    mut shutdown_rx: watch::Receiver<bool>,
    mut media_ready_rx: watch::Receiver<bool>,
    mut initial_config_rx: watch::Receiver<bool>,
    consent_approved: Arc<AtomicBool>,
    consent_notify: Arc<Notify>,
) {
    if !wait_for_consent(&consent_approved, &consent_notify, &mut shutdown_rx).await {
        return;
    }
    if !wait_for_media_ready(&mut media_ready_rx, &mut shutdown_rx).await {
        return;
    }
    if !wait_for_initial_stream_config(
        &mut initial_config_rx,
        Duration::from_millis(500),
        &mut shutdown_rx,
    )
    .await
    {
        return;
    }
    // 首次建连若硬件编码器长时间不出首帧，自动回退 libx264，避免控制端长期停在加载画面。
    let mut active_encoder = preferred_runtime_encoder(resolved_encoder);
    let pipeline_started_at = Instant::now();
    let start = Instant::now();
    let mut frame_id = 0u32;
    let (commands, receiver) = std::sync::mpsc::channel::<CaptureCommand>();
    let capture_failed = Arc::new(AtomicBool::new(false));
    let capture_handle = {
        let control = routing.features.capture.clone();
        let counters = Arc::clone(&counters);
        let failed = Arc::clone(&capture_failed);
        let shutdown = shutdown_rx.clone();
        tokio::task::spawn_blocking(move || {
            run_capture_thread(
                receiver,
                control,
                config.test_pattern,
                counters,
                failed,
                shutdown,
            )
        })
    };
    while !*shutdown_rx.borrow() {
        let state = live_rx.borrow_and_update().clone();
        let monitor = select_monitor(&state.monitors, state.monitor_index);
        let (monitor_w, monitor_h) = (monitor.width, monitor.height);
        let (out_w, out_h) = compute_output_dimensions(monitor_w, monitor_h, state.max_width);

        counters.out_width.store(out_w, Ordering::Relaxed);
        counters.out_height.store(out_h, Ordering::Relaxed);
        counters
            .monitor_index
            .store(monitor.index, Ordering::Relaxed);
        counters
            .bitrate_kbps
            .store(state.bitrate_kbps, Ordering::Relaxed);

        let profile = state.profile();
        let want_nv12 = config.prefer_gpu_nv12 && profile_supports_nv12_input(profile);
        let (prep_tx, prep_rx) = oneshot::channel();
        if commands
            .send(CaptureCommand::PrepareSource {
                monitor,
                target_width: out_w,
                target_height: out_h,
                prefer_nv12: want_nv12,
                reply: prep_tx,
            })
            .is_err()
        {
            break;
        }
        let prep_result = tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() { break; }
                continue;
            }
            res = prep_rx => res,
        };
        let (src_w, src_h, actual_fmt, backend) = match prep_result {
            Ok(Ok(info)) => info,
            Ok(Err(err)) => {
                warn!(error = %err, "准备采集源失败，1 秒后重试");
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            }
            Err(_) => break,
        };
        let input_format = InputPixelFormat::from(actual_fmt);
        let format_label = capture_pixel_format_label(actual_fmt, backend);
        if counters.set_capture_pixel_format(Some(format_label.to_string())) {
            let dc = routing.control_dc_slot.lock().await.clone();
            if let Some(dc) = dc.filter(|dc| dc.ready_state() == RTCDataChannelState::Open) {
                routing.features.send_snapshot(&dc, &routing.cfg_tx).await;
            }
        }

        let params = EncoderParams {
            src_width: src_w,
            src_height: src_h,
            out_width: out_w,
            out_height: out_h,
            fps: state.fps,
            bitrate_kbps: state.bitrate_kbps,
        };

        let quality_level = state.effective_quality_level();
        let (encoder_pipe, mut au_rx) = match VideoEncoder::spawn_with_profile_input_and_quality(
            &config.ffmpeg_path,
            active_encoder,
            params,
            profile,
            &routing.features.codec_caps,
            input_format,
            quality_level,
        ) {
            Ok(pair) => pair,
            Err(err) => {
                if profile != VideoEncodeProfile::default() {
                    warn!(error = %err, ?profile, "高级编码启动失败，回退到 H.264");
                    routing.fallback(&state).await;
                } else if quality_level != EncoderQualityLevel::Speed {
                    warn!(error = %err, ?quality_level, "高画质 H.264 preset 启动失败，回退到速度优先");
                    routing.cfg_tx.send_if_modified(|current| {
                        if current.generation != state.generation || current.force_speed_preset {
                            return false;
                        }
                        current.force_speed_preset = true;
                        current.generation = current.generation.wrapping_add(1);
                        true
                    });
                } else if active_encoder != ResolvedEncoder::X264 {
                    warn!(error = %err, encoder = active_encoder.label(), "编码器启动失败，回退 libx264");
                    active_encoder = ResolvedEncoder::X264;
                    remember_runtime_encoder_fallback(ResolvedEncoder::X264);
                    continue;
                } else {
                    warn!(error = %err, "启动 H.264 编码子管线失败，1 秒后重试");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                continue;
            }
        };

        // 与 spawn_with_profile_input_and_quality 共用编码器选择逻辑，避免单独推测高级配置的标签。
        let (label, _, _) = build_profile_ffmpeg_args_with_quality(
            profile,
            active_encoder,
            &routing.features.codec_caps,
            params.fps,
            params.bitrate_kbps,
            quality_level,
        );
        counters.set_encoder(label);

        if commands
            .send(CaptureCommand::AttachEncoder {
                src_width: src_w,
                src_height: src_h,
                pixel_format: actual_fmt,
                pipe: encoder_pipe,
            })
            .is_err()
        {
            break;
        }
        let mut enc_win_start = Instant::now();
        let mut enc_frames = 0u32;
        let mut encoder_ended = false;
        let mut raw_needs_keyframe = true;
        let mut preset_health = EncoderPresetHealthTracker::default();
        let mut saw_encoded_unit = false;
        let mut logged_first_keyframe = false;
        let mut first_frame_timed_out = false;
        let first_frame_deadline = tokio::time::sleep(ENCODER_FIRST_FRAME_TIMEOUT);
        tokio::pin!(first_frame_deadline);

        loop {
            tokio::select! {
                _ = &mut first_frame_deadline, if !saw_encoded_unit => {
                    first_frame_timed_out = true;
                    break;
                }
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                }
                changed = live_rx.changed() => {
                    // 音频开关共享此通知，只有视频配置代数变化才重建编码器。
                    if changed.is_err() || live_rx.borrow_and_update().generation != state.generation {
                        break;
                    }
                }
                maybe_au = au_rx.recv() => {
                    let Some(unit) = maybe_au else {
                        encoder_ended = true;
                        break;
                    };
                    saw_encoded_unit = true;
                    if !unit.is_keyframe && unit.produced_at.elapsed() > MAX_DELTA_FRAME_AGE {
                        continue;
                    }
                    let use_raw = state.transport_mode == MediaTransportMode::WebCodecsDataChannel;
                    let mut dc=None;
                    if use_raw {
                        if unit.is_keyframe {
                            dc=routing.features.media_key_dc_slot.lock().await.clone().filter(|dc|dc.ready_state()==RTCDataChannelState::Open);
                        }
                        if dc.is_none() {dc=routing.features.media_dc_slot.lock().await.clone();}
                    }
                    let mut sent_keyframe = false;
                    if let Some(dc) = dc.filter(|dc| dc.ready_state() == RTCDataChannelState::Open) {
                        if !raw_needs_keyframe || unit.is_keyframe {
                            let frame = EncodedVideoFrame {
                                data: unit.data, keyframe: unit.is_keyframe, codec: state.codec,
                                chroma: state.chroma, color_depth: state.color_depth, width: out_w,
                                height: out_h, timestamp_us: start.elapsed().as_micros() as u64,
                            };
                            frame_id = frame_id.wrapping_add(1);
                            match send_frame_over_data_channel(&dc, frame_id, &frame).await {
                                Ok(count) => {
                                    raw_needs_keyframe = count == 0;
                                    sent_keyframe = frame.keyframe && count > 0;
                                }
                                Err(err) => {
                                    raw_needs_keyframe = true;
                                    debug!(error = %err, "写入二进制视频通道失败");
                                }
                            }
                        }
                    } else {
                        raw_needs_keyframe = true;
                        let fps=routing.features.capture.live_fps.load(Ordering::Relaxed).clamp(5,MAX_STREAM_FPS);
                        let frame_duration=Duration::from_secs_f64(1./f64::from(fps));
                        let mut wrote_sample = false;
                        if profile == VideoEncodeProfile::default() {
                            if let Err(err) = video_track.write_sample(&Sample {
                                data: unit.data, duration: frame_duration, ..Default::default()
                            }).await
                            {
                                debug!(error = %err, "写入 WebRTC 视频轨失败");
                                break;
                            }
                            wrote_sample = true;
                        }
                        // RTP 路径必须同样记录已发送的关键帧：否则 `last_idr_at` 永远为空，
                        // 控制端后续的关键帧请求只会唤醒采集而不会升级为编码器重建，
                        // 静态桌面就会长期停在“正在加载画面”。
                        sent_keyframe = unit.is_keyframe && wrote_sample;
                    }
                    if unit.is_keyframe && sent_keyframe {
                        debug!(transport = ?state.transport_mode, "已发送关键帧，记录 IDR 时间");
                        routing.features.capture.record_idr();
                        if !logged_first_keyframe {
                            logged_first_keyframe = true;
                            info!(
                                elapsed_ms = pipeline_started_at.elapsed().as_millis() as u64,
                                encoder = active_encoder.label(),
                                transport = ?state.transport_mode,
                                "编码管线已发送首个关键帧"
                            );
                        }
                    }
                    enc_frames += 1;
                    let win_elapsed = enc_win_start.elapsed();
                    if win_elapsed >= Duration::from_secs(1) {
                        let measured = ((enc_frames as f64 / win_elapsed.as_secs_f64()) * 10.0) as u32;
                        counters.encode_fps_x10.store(measured, Ordering::Relaxed);
                        let cap_fps = counters.capture_fps_x10.load(Ordering::Relaxed) as f32 / 10.0;
                        let enc_fps = measured as f32 / 10.0;
                        let live_fps = routing
                            .features
                            .capture
                            .live_fps
                            .load(Ordering::Relaxed)
                            .clamp(5, MAX_STREAM_FPS);
                        if profile == VideoEncodeProfile::default()
                            && preset_health.observe_window(quality_level, live_fps, cap_fps, enc_fps)
                        {
                            warn!(
                                ?quality_level,
                                target_fps = live_fps,
                                capture_fps = cap_fps,
                                encode_fps = enc_fps,
                                "高画质编码 preset 连续 3 秒未能满足帧率预算，自动回退至速度优先 preset"
                            );
                            routing.cfg_tx.send_if_modified(|current| {
                                if current.generation != state.generation
                                    || current.force_speed_preset
                                {
                                    return false;
                                }
                                current.force_speed_preset = true;
                                current.generation = current.generation.wrapping_add(1);
                                true
                            });
                            break;
                        }
                        enc_frames = 0;
                        enc_win_start = Instant::now();
                    }
                }
            }
        }

        let _ = commands.send(CaptureCommand::DetachEncoder);
        drop(au_rx);

        counters.set_encoder(String::new());
        if first_frame_timed_out && !*shutdown_rx.borrow() {
            if profile != VideoEncodeProfile::default() {
                warn!(?profile, "高级编码首帧超时，回退到 H.264");
                routing.fallback(&state).await;
            } else if active_encoder != ResolvedEncoder::X264 {
                warn!(
                    encoder = active_encoder.label(),
                    timeout_ms = ENCODER_FIRST_FRAME_TIMEOUT.as_millis() as u64,
                    "编码器在首帧等待上限内未输出画面，自动回退 libx264（跨会话记忆）"
                );
                active_encoder = ResolvedEncoder::X264;
                remember_runtime_encoder_fallback(ResolvedEncoder::X264);
            } else {
                warn!("libx264 首帧超时，重建编码管线");
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            continue;
        }
        if encoder_ended && !*shutdown_rx.borrow() {
            let failed = capture_failed.load(Ordering::Relaxed);
            if failed {
                let monitors = enumerate_monitors(config.test_pattern);
                routing.cfg_tx.send_if_modified(|current| {
                    if current.generation != state.generation
                        || *current.monitors == monitors
                        || monitors.is_empty()
                    {
                        return false;
                    }
                    current.monitor_index = select_monitor(&monitors, current.monitor_index).index;
                    current.monitors = Arc::new(monitors);
                    current.generation = current.generation.wrapping_add(1);
                    true
                });
            }
            if profile != VideoEncodeProfile::default() && !failed {
                warn!(?profile, "高级编码进程提前退出，回退到 H.264");
                routing.fallback(&state).await;
            } else {
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        }
    }
    let _ = commands.send(CaptureCommand::Shutdown);
    let _ = capture_handle.await;
}

/// 根据运行期音频开关维护 WASAPI/Opus 管线，将 20 毫秒裸包写入 WebRTC 音轨并更新遥测。
/// 管线结束或写轨失败时重查开关和关闭状态，启动返回错误时延迟两秒重试。
async fn run_audio_pipeline(
    ffmpeg_path: String,
    audio_track: Arc<TrackLocalStaticSample>,
    counters: Arc<TelemetryCounters>,
    mut live_rx: watch::Receiver<LiveStreamState>,
    mut shutdown_rx: watch::Receiver<bool>,
    mut media_ready_rx: watch::Receiver<bool>,
    consent_approved: Arc<AtomicBool>,
    consent_notify: Arc<Notify>,
) {
    if !wait_for_consent(&consent_approved, &consent_notify, &mut shutdown_rx).await {
        return;
    }
    if !wait_for_media_ready(&mut media_ready_rx, &mut shutdown_rx).await {
        return;
    }
    while !*shutdown_rx.borrow() {
        let state = live_rx.borrow_and_update().clone();
        if !state.audio_enabled {
            counters.audio_active.store(false, Ordering::Relaxed);
            tokio::select! {
                _ = shutdown_rx.changed() => {}
                _ = live_rx.changed() => {}
            }
            continue;
        }

        let audio_gen = state.audio_generation;
        let (_pipeline, mut opus_rx) =
            match SystemAudioPipeline::start_with_options(ffmpeg_path.clone(), state.audio_options())
            {
                Ok(p) => p,
                Err(err) => {
                    warn!(error = %err, "启动系统音频采集失败");
                    counters.audio_active.store(false, Ordering::Relaxed);
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    continue;
                }
            };
        counters.audio_active.store(true, Ordering::Relaxed);

        let opus_duration = Duration::from_millis(20);
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() { break; }
                }
                _ = live_rx.changed() => {
                    let next = live_rx.borrow();
                    if !next.audio_enabled || next.audio_generation != audio_gen {
                        break;
                    }
                }
                maybe_pkt = opus_rx.recv() => {
                    let Some(pkt) = maybe_pkt else {
                        break;
                    };
                    if let Err(err) = audio_track
                        .write_sample(&Sample {
                            data: pkt,
                            duration: opus_duration,
                            ..Default::default()
                        })
                        .await
                    {
                        debug!(error = %err, "写入 WebRTC 音频轨失败");
                        break;
                    }
                }
            }
        }
        counters.audio_active.store(false, Ordering::Relaxed);
    }
}

/// 根据协议索引选择显示器，索引不存在时使用列表首项，列表为空时提供默认 1280×720 描述。
pub(crate) fn select_monitor(monitors: &[MonitorInfo], index: u32) -> MonitorInfo {
    monitors
        .iter()
        .find(|m| m.index == index)
        .or_else(|| monitors.first())
        .cloned()
        .unwrap_or(MonitorInfo {
            index: 0,
            name: "Default".to_string(),
            width: 1280,
            height: 720,
            left: 0,
            top: 0,
            primary: true,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn static_keepalive_fps_stays_inside_5_to_10_band() {
        assert_eq!(static_keepalive_fps(5), 5);
        assert_eq!(static_keepalive_fps(15), 5);
        assert_eq!(static_keepalive_fps(20), 5);
        assert_eq!(static_keepalive_fps(30), 7);
        assert_eq!(static_keepalive_fps(60), 10);
        assert_eq!(static_keepalive_fps(120), 10);
    }

    #[test]
    fn pointer_coalesces_moves_and_wheel() {
        let mut slot = PointerSlot::default();
        slot.push_abs(0.2, 0.3, 1);
        slot.push_abs(0.4, 0.8, 2);
        slot.push_rel(1.5, -2., 3);
        slot.push_rel(2., 0.5, 4);
        slot.push_wheel(-1., 2.);
        slot.push_wheel(0.25, 3.);
        let batch = slot.drain().unwrap();
        assert_eq!(batch.abs, Some((0.4, 0.8)));
        assert_eq!(batch.rel, (3.5, -1.5));
        assert_eq!(batch.wheel, (-0.75, 5.));
        assert_eq!(slot.last_applied_seq, 4);
        assert!(slot.drain().is_none());
    }

    #[test]
    fn pointer_rejects_stale_moves_across_wrap() {
        let mut slot = PointerSlot::default();
        slot.push_abs(0.5, 0.5, u32::MAX);
        slot.push_abs(0., 0., u32::MAX - 1);
        assert_eq!(slot.drain().unwrap().abs, Some((0.5, 0.5)));
        slot.push_abs(1., 1., 1);
        assert_eq!(slot.drain().unwrap().abs, Some((1., 1.)));
        slot.push_abs(0., 0., u32::MAX);
        slot.push_rel(2., 2., 1);
        assert!(slot.drain().is_none());
    }

    #[test]
    fn click_discards_old_absolute_and_flushes_relative_once() {
        let mut slot = PointerSlot::default();
        slot.push_abs(0.1, 0.2, 10);
        slot.accept_button(Some(11), true);
        slot.push_abs(0.3, 0.4, 10);
        assert!(slot.drain().is_none());
        slot.push_abs(1., 1., 13);
        slot.accept_button(Some(12), true);
        assert_eq!(slot.drain().unwrap().abs, Some((1., 1.)));
        slot.push_abs(0., 0., 0);
        slot.accept_button(None, true);
        slot.push_rel(2., 3., 14);
        slot.push_rel(-1., 4., 15);
        assert_eq!(slot.accept_button(Some(16), false), (1., 7.));
        assert!(slot.drain().is_none());
    }

    #[test]
    fn pointer_coalesces_touch_moves_and_accept_touch_event_drops_stale() {
        let pt = |id, x, y| TouchPoint {
            id,
            x,
            y,
            pressure: None,
            radius_x: None,
            radius_y: None,
        };
        let mut slot = PointerSlot::default();
        slot.push_touch_move(vec![pt(1, 0.1, 0.2)], 5);
        slot.push_touch_move(vec![pt(1, 0.3, 0.4), pt(2, 0.6, 0.7)], 7);
        // Out-of-order older seq is ignored.
        slot.push_touch_move(vec![pt(1, 0.9, 0.9)], 6);
        let batch = slot.drain().unwrap();
        assert_eq!(
            batch.touch_move,
            Some(vec![pt(1, 0.3, 0.4), pt(2, 0.6, 0.7)])
        );
        assert_eq!(slot.last_applied_seq, 7);
        assert!(slot.drain().is_none());

        // accept_touch_event advances seq and discards pending move <= seq.
        slot.push_touch_move(vec![pt(1, 0.5, 0.5)], 10);
        slot.accept_touch_event(11);
        assert!(slot.drain().is_none());
        // Late move with seq <= 11 is dropped.
        slot.push_touch_move(vec![pt(1, 0.2, 0.2)], 11);
        assert!(slot.drain().is_none());

        // Pending move newer than accepted TouchEvent is retained.
        slot.push_touch_move(vec![pt(1, 0.8, 0.8)], 13);
        slot.accept_touch_event(12);
        assert_eq!(slot.drain().unwrap().touch_move, Some(vec![pt(1, 0.8, 0.8)]));

        // Unsequenced (seq = 0) pending move is discarded on TouchEvent.
        slot.push_touch_move(vec![pt(1, 0.4, 0.4)], 0);
        slot.accept_touch_event(0);
        assert!(slot.drain().is_none());
    }

    #[test]
    fn keyframe_request_thresholds() {
        use KeyframeRequestAction::*;
        for (age, cooldown, wake_ms, initial, expected) in [
            // 常规 PLI：500ms 内已有自然 IDR 时直接忽略
            (499, 4000, None, false, IgnoreRecentIdr),
            (500, 4000, None, false, WakeCaptureOnly),
            // 1.5s 内或 4s 重建冷却内优先唤醒采集走自然 1s GOP 恢复
            (1499, 4000, Some(1200), false, WakeCaptureOnly),
            (1500, 3999, Some(1200), false, WakeCaptureOnly),
            // 静止桌面首次 PLI 先唤醒采集，避免未经尝试就直接强杀 FFmpeg
            (5000, 4000, None, false, WakeCaptureOnly),
            (5000, 4000, Some(1099), false, WakeCaptureOnly),
            // 唤醒满 1.1s 仍无自然 IDR 且冷却已过，才重建编码器兜底
            (1500, 4000, Some(1100), false, RebuildEncoder),
            // 首次建连 / 通道打开保持快速首帧出图
            (599, 0, None, true, IgnoreRecentIdr),
            (600, 0, None, true, RebuildEncoder),
        ] {
            assert_eq!(
                decide_keyframe_action(
                    Duration::from_millis(age),
                    Duration::from_millis(cooldown),
                    wake_ms.map(Duration::from_millis),
                    initial
                ),
                expected
            );
        }
    }

    #[test]
    fn capture_control_wakes_before_rebuild_and_resets_on_idr_or_rebuild() {
        let capture = CaptureControl::new(60);
        {
            let state = capture.keyframe_timing.lock().unwrap();
            assert!(state.last_idr_at.is_none());
            assert!(state.last_rebuild_at.is_none());
            assert!(state.wake_started_at.is_none());
        }
        let (tx, _rx) = watch::channel(LiveStreamState {
            fps: 60,
            bitrate_kbps: 4000,
            last_bitrate_rebuild_at: None,
            max_width: 1920,
            quality_tier: None,
            force_speed_preset: false,
            monitor_index: 0,
            audio_enabled: false,
            audio_device_id: None,
            audio_processing_mode: AudioProcessingMode::default(),
            mute_host_audio: false,
            audio_generation: 0,
            codec: VideoCodec::H264,
            chroma: ChromaSubsampling::Yuv420,
            color_depth: ColorDepth::Bit8,
            transport_mode: MediaTransportMode::WebRtcRtp,
            monitors: Arc::new(Vec::new()),
            generation: 0,
        });

        // 首次非建连 PLI 即使尚未收到过 IDR（None -> Duration::MAX），也先唤醒采集而不直接重建编码器。
        capture.request_keyframe(&tx, false);
        assert_eq!(tx.borrow().generation, 0);
        assert!(capture.force_capture_wake.load(Ordering::Relaxed));

        // 模拟自然 IDR 到达后复位唤醒计时与标志。
        capture.record_idr();
        assert!(!capture.force_capture_wake.load(Ordering::Relaxed));
        assert!(capture.keyframe_timing.lock().unwrap().last_idr_at.is_some());
        assert!(capture.keyframe_timing.lock().unwrap().wake_started_at.is_none());

        // 即使 RTP 发送路径尚未记录任何 IDR，唤醒超时也必须升级重建，避免静态桌面永久等待。
        {
            let mut state = capture.keyframe_timing.lock().unwrap();
            state.last_idr_at = None;
            state.last_rebuild_at = None;
            state.wake_started_at = Some(
                Instant::now()
                    .checked_sub(Duration::from_millis(1150))
                    .expect("system uptime >= 1.15s"),
            );
        }
        capture.request_keyframe(&tx, false);
        assert_eq!(tx.borrow().generation, 1);
        assert!(capture.keyframe_timing.lock().unwrap().last_rebuild_at.is_some());

        // 模拟唤醒已持续超 1.1s 且 IDR 过期（None）且无冷却（None） -> 触发重建编码器。
        {
            let mut state = capture.keyframe_timing.lock().unwrap();
            state.last_idr_at = None;
            state.last_rebuild_at = None;
            state.wake_started_at = Some(
                Instant::now()
                    .checked_sub(Duration::from_millis(1150))
                    .expect("system uptime >= 1.15s"),
            );
        }
        capture.request_keyframe(&tx, false);
        assert_eq!(tx.borrow().generation, 2);
        assert!(capture.keyframe_timing.lock().unwrap().last_rebuild_at.is_some());

        // 刚由 REMB/配置变更触发重建后，4s 冷却期内不会二次重建。
        capture.record_encoder_rebuild();
        {
            let mut state = capture.keyframe_timing.lock().unwrap();
            state.last_idr_at = None;
            state.wake_started_at = Some(
                Instant::now()
                    .checked_sub(Duration::from_millis(1200))
                    .expect("system uptime >= 1.2s"),
            );
        }
        capture.request_keyframe(&tx, false);
        assert_eq!(tx.borrow().generation, 2);

        // 首次建连场景（force_initial=true）在初始 None 状态下立即触发重建。
        let fresh = CaptureControl::new(60);
        fresh.request_keyframe(&tx, true);
        assert_eq!(tx.borrow().generation, 3);
    }

    #[tokio::test]
    async fn pointer_notify_wakes_immediately_and_coalesces_burst() {
        let slot = Arc::new(SyncMutex::new(PointerSlot::default()));
        let notify = Arc::new(Notify::new());
        let (ready_tx, ready_rx) = oneshot::channel();
        let (done_tx, done_rx) = oneshot::channel();

        let slot_consumer = Arc::clone(&slot);
        let notify_consumer = Arc::clone(&notify);
        tokio::spawn(async move {
            let notified = notify_consumer.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let _ = ready_tx.send(());
            notified.await;
            let batch = slot_consumer.lock().unwrap().drain().unwrap();
            let _ = done_tx.send(batch);
        });

        ready_rx.await.unwrap();
        {
            let mut guard = slot.lock().unwrap();
            guard.push_abs(0.1, 0.2, 1);
            guard.push_abs(0.7, 0.9, 2);
            guard.push_rel(3.0, -1.0, 3);
            guard.push_rel(2.0, 4.0, 4);
        }
        notify.notify_one();

        let batch = tokio::time::timeout(Duration::from_secs(2), done_rx)
            .await
            .expect("pointer consumer should wake immediately without 8ms polling")
            .unwrap();
        assert_eq!(batch.abs, Some((0.7, 0.9)));
        assert_eq!(batch.rel, (5.0, 3.0));
        assert!(!slot.lock().unwrap().has_pending());
    }

    #[test]
    fn remb_ema_initializes_and_smooths_spikes() {
        assert_eq!(smooth_remb_kbps(0, 4000), 4000);
        assert_eq!(smooth_remb_kbps(4000, 12000), 6000);
        assert_eq!(smooth_remb_kbps(6000, 2000), 5000);
    }

    #[test]
    fn trusted_client_matching_checks_config_and_runtime_sets() {
        let config_trusted = vec![" Work-Laptop ".to_string()];
        let mut runtime_trusted = HashSet::new();
        runtime_trusted.insert("Tablet-Pro".to_string());

        assert!(is_client_trusted("Work-Laptop", &config_trusted, &runtime_trusted));
        assert!(is_client_trusted("Tablet-Pro", &config_trusted, &runtime_trusted));
        assert!(!is_client_trusted("Unknown", &config_trusted, &runtime_trusted));
        assert!(!is_client_trusted("   ", &config_trusted, &runtime_trusted));
    }

    #[tokio::test]
    async fn consent_gate_blocks_until_approved_or_shutdown() {
        // Immediate return when already approved (default unattended mode).
        let approved = Arc::new(AtomicBool::new(true));
        let notify = Arc::new(Notify::new());
        let (_sd_tx, mut sd_rx) = watch::channel(false);
        assert!(wait_for_consent(&approved, &notify, &mut sd_rx).await);

        // Blocks until notified and approved.
        let approved = Arc::new(AtomicBool::new(false));
        let notify = Arc::new(Notify::new());
        let (_sd_tx, mut sd_rx) = watch::channel(false);
        let approved_bg = Arc::clone(&approved);
        let notify_bg = Arc::clone(&notify);
        let waiter = tokio::spawn(async move {
            wait_for_consent(&approved_bg, &notify_bg, &mut sd_rx).await
        });
        tokio::task::yield_now().await;
        assert!(!waiter.is_finished());
        approved.store(true, Ordering::Release);
        notify.notify_waiters();
        assert!(
            tokio::time::timeout(Duration::from_secs(2), waiter)
                .await
                .expect("consent waiter should wake on approval")
                .unwrap()
        );

        // Returns false promptly on shutdown before approval.
        let approved = Arc::new(AtomicBool::new(false));
        let notify = Arc::new(Notify::new());
        let (sd_tx, mut sd_rx) = watch::channel(false);
        let waiter = tokio::spawn(async move {
            wait_for_consent(&approved, &notify, &mut sd_rx).await
        });
        tokio::task::yield_now().await;
        let _ = sd_tx.send(true);
        assert!(
            !tokio::time::timeout(Duration::from_secs(2), waiter)
                .await
                .expect("consent waiter should exit on shutdown")
                .unwrap()
        );
    }

    #[test]
    fn pointer_coalesces_gamepads_per_slot_and_drops_stale_seq() {
        let mut slot = PointerSlot::default();
        slot.push_gamepad(GamepadState {
            slot: 0,
            buttons: 0x1000,
            seq: 10,
            ..Default::default()
        });
        // Out-of-order older seq for slot 0 is dropped.
        slot.push_gamepad(GamepadState {
            slot: 0,
            buttons: 0x2000,
            seq: 9,
            ..Default::default()
        });
        // Newer seq for slot 0 replaces pending frame; slot 1 is tracked independently.
        slot.push_gamepad(GamepadState {
            slot: 0,
            buttons: 0x4000,
            seq: 11,
            ..Default::default()
        });
        slot.push_gamepad(GamepadState {
            slot: 1,
            buttons: 0x8000,
            seq: 1,
            ..Default::default()
        });
        // Out-of-range slot is safely ignored.
        slot.push_gamepad(GamepadState {
            slot: MAX_GAMEPAD_SLOTS,
            buttons: 0xFFFF,
            seq: 1,
            ..Default::default()
        });
        let batch = slot.drain().unwrap();
        assert_eq!(batch.gamepads.len(), 2);
        assert_eq!(batch.gamepads[0].slot, 0);
        assert_eq!(batch.gamepads[0].buttons, 0x4000);
        assert_eq!(batch.gamepads[1].slot, 1);
        assert_eq!(batch.gamepads[1].buttons, 0x8000);
        assert!(slot.drain().is_none());
    }

    #[test]
    fn capture_pixel_format_label_maps_nv12_gdi_synthetic_and_bgra() {
        assert_eq!(
            capture_pixel_format_label(FramePixelFormat::Nv12, "dxgi-nv12"),
            "nv12_gpu"
        );
        assert_eq!(
            capture_pixel_format_label(FramePixelFormat::Bgra, "dxgi-dd"),
            "bgra"
        );
        assert_eq!(
            capture_pixel_format_label(FramePixelFormat::Bgra, "gdi-fallback"),
            "gdi"
        );
        assert_eq!(
            capture_pixel_format_label(FramePixelFormat::Bgra, "synthetic"),
            "synthetic"
        );
    }

    #[test]
    fn inbound_clipboard_queue_rejects_out_of_order_seq_and_coalesces_newer() {
        let queue = InboundClipboardQueue::new();
        let p = |text: &str| ClipboardPayload {
            text: text.to_string(),
            html: None,
            image_png_base64: None,
        };

        assert!(queue.push(2, p("second")));
        // 并发到达的乱序旧序号不得覆盖较新剪贴板。
        assert!(!queue.push(1, p("first-stale")));
        assert!(!queue.push(2, p("second-dup")));
        // 更新序号合并覆盖待写槽，不堆积重复负载。
        assert!(queue.push(3, p("third")));
        assert!(queue.is_stale(2));
        assert!(!queue.is_stale(3));

        let (seq, payload) = queue.pop_next().expect("latest sequenced payload");
        assert_eq!(seq, 3);
        assert_eq!(payload.text, "third");
        assert!(queue.pop_next().is_none());

        // 即使队列已排空，后续迟到的旧序号仍被拒绝。
        assert!(!queue.push(2, p("late-stale")));
        assert!(queue.pop_next().is_none());
    }

    #[test]
    fn inbound_clipboard_queue_caps_unsequenced_legacy_payloads_in_fifo_order() {
        let queue = InboundClipboardQueue::new();
        for idx in 0..(MAX_UNSEQUENCED_CLIPBOARD_QUEUE + 4) {
            assert!(queue.push(
                0,
                ClipboardPayload {
                    text: format!("legacy-{idx}"),
                    html: None,
                    image_png_base64: None,
                },
            ));
        }

        let mut drained = Vec::new();
        while let Some((seq, payload)) = queue.pop_next() {
            assert_eq!(seq, 0);
            assert!(!queue.is_stale(seq));
            drained.push(payload.text);
        }
        assert_eq!(drained.len(), MAX_UNSEQUENCED_CLIPBOARD_QUEUE);
        assert_eq!(drained.first().map(String::as_str), Some("legacy-4"));
        assert_eq!(
            drained.last().map(String::as_str),
            Some("legacy-19")
        );
    }

    #[test]
    fn encoder_preset_health_tracker_falls_back_after_three_slow_active_windows() {
        let mut tracker = EncoderPresetHealthTracker::default();
        // 活动画面采集接近 60fps，但编码持续落后（~42fps < 49.2fps）
        assert!(!tracker.observe_window(EncoderQualityLevel::Balanced, 60, 58.0, 42.0));
        assert!(!tracker.observe_window(EncoderQualityLevel::Balanced, 60, 59.0, 44.0));
        assert!(tracker.observe_window(EncoderQualityLevel::Balanced, 60, 57.5, 41.0));

        // 触发后自动复位计数，恢复达标后不误触发
        assert!(!tracker.observe_window(EncoderQualityLevel::Quality, 60, 59.0, 40.0));
        assert!(!tracker.observe_window(EncoderQualityLevel::Quality, 60, 59.0, 56.0));
        assert!(!tracker.observe_window(EncoderQualityLevel::Quality, 60, 59.0, 40.0));
        tracker.reset();
        assert!(!tracker.observe_window(EncoderQualityLevel::Quality, 60, 59.0, 40.0));
    }

    #[test]
    fn encoder_preset_health_tracker_ignores_idle_static_screen_and_speed_preset() {
        let mut tracker = EncoderPresetHealthTracker::default();
        // 静止桌面采集帧率低（10fps），不得误触发回退。
        for _ in 0..5 {
            assert!(!tracker.observe_window(EncoderQualityLevel::Quality, 60, 10.0, 10.0));
        }
        // 已是 Speed preset 时不再触发回退。
        for _ in 0..5 {
            assert!(!tracker.observe_window(EncoderQualityLevel::Speed, 60, 60.0, 20.0));
        }
    }
}
