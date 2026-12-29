//! `TelekinCoreClient` 顶层会话门面（二维码配对 + 设备签名鉴权 + WebRTC 会话）。
//!
//! 职责：
//! - 维护本机控制端身份（由 Android Keystore 加密保存后传入）与信令地址；
//! - `pair_with_qr`：解析二维码、发起 `PairRequest`、验证主机签名并返回主机信息；
//! - `connect_bound_host`：`ControllerHello` → 挑战签名 → `SessionRequest` → 创建 Offerer；
//! - 提供输入、流参数、显示器切换、关键帧与断开等同步门面接口。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as SyncMutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use telekin_protocol::{
    BuiltinAgentTaskRequest, ChromaSubsampling, ColorDepth, ErrorCode, FileConflictPolicy,
    MediaTransportMode, MouseButtonKind, PairingQrPayload, SignalingMessage, TouchEventPhase,
    TouchPoint, VideoCodec, auth_proof_sig_message, ed25519_sign, ed25519_verify,
    host_authorized_sig_message, pair_accepted_sig_message, public_key_fingerprint,
    sdp_answer_sig_message, sdp_offer_sig_message, validate_device_id, validate_host_id,
    validate_public_key_b64, validate_signaling_url,
};
use tokio::runtime::{Builder as RuntimeBuilder, Runtime};
use tokio::sync::{Mutex as AsyncMutex, mpsc, watch};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;
use tracing::debug;

use crate::controller::{ControllerPeer, PeerInternalEvent};
use crate::error::{CoreError, CoreResult, error_code_str};
use crate::types::{
    BoundHost, ControllerIdentity, CoreListener, PairingResult, SessionState, SignalingState,
    StreamOptions, VideoCodecCapability,
};

/// `telekin-core` 客户端配置。
#[derive(Debug, Clone, Default)]
struct ClientConfig {
    signaling_ws_url: Option<String>,
    identity: Option<ControllerIdentity>,
}

/// 活跃会话（信令通道与会话级停止信号）。
struct ActiveSession {
    session_id: String,
    host_id: String,
    peer: Arc<ControllerPeer>,
    signaling_tx: mpsc::Sender<SignalingMessage>,
    shutdown_tx: watch::Sender<bool>,
    /// 会话建立时刻（用于忽略启动初期的伪网络变化回调）。
    created_at: std::time::Instant,
    /// 上一次发起 ICE Restart 的时刻（用于抑制连续网络回调造成的反复 ICE 重启）。
    last_ice_restart_at: Option<std::time::Instant>,
}

struct ClientInner {
    listener: Arc<dyn CoreListener>,
    config: SyncMutex<ClientConfig>,
    signaling_state: SyncMutex<SignalingState>,
    session_state: SyncMutex<SessionState>,
    codec_caps: SyncMutex<Vec<VideoCodecCapability>>,
    current_stream_opts: SyncMutex<StreamOptions>,
    active_peer: SyncMutex<Option<Arc<ControllerPeer>>>,
    session: AsyncMutex<Option<ActiveSession>>,
    shutdown_flag: AtomicBool,
    /// 进行中的连接握手取消标记，`disconnect` 置位以阻止迟到握手安装会话。
    cancel_connect: AtomicBool,
}

impl ClientInner {
    fn set_signaling_state(&self, next: SignalingState) {
        let changed = {
            let mut guard = self
                .signaling_state
                .lock()
                .unwrap_or_else(|err| err.into_inner());
            if *guard == next {
                false
            } else {
                *guard = next.clone();
                true
            }
        };
        if changed {
            self.listener.on_signaling_state(next);
        }
    }

    fn set_session_state(
        &self,
        next: SessionState,
        host_id: Option<String>,
        reason: Option<String>,
    ) {
        *self
            .session_state
            .lock()
            .unwrap_or_else(|err| err.into_inner()) = next;
        self.listener.on_session_state(next, host_id, reason);
    }

    fn filter_stream_options(&self, requested: &StreamOptions) -> StreamOptions {
        let caps = self
            .codec_caps
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clone();
        filter_stream_options_with_caps(requested, &caps)
    }
}

/// 根据设备解码能力表（Android `MediaCodecList`）裁剪请求串流参数，避免协商不可解码的高规格流。
pub fn filter_stream_options_with_caps(
    requested: &StreamOptions,
    caps: &[VideoCodecCapability],
) -> StreamOptions {
    let mut effective = requested.clone();
    effective.fps = effective.fps.clamp(5, 120);
    effective.bitrate_kbps = effective.bitrate_kbps.clamp(300, 50_000);

    let sync_transport_mode = |opts: &mut StreamOptions| {
        let codec = opts.codec.unwrap_or(VideoCodec::H264);
        let use_data_channel = codec != VideoCodec::H264
            || opts.chroma == Some(ChromaSubsampling::Yuv444)
            || opts.color_depth == Some(ColorDepth::Bit10Hdr10);
        opts.transport_mode = Some(if use_data_channel {
            MediaTransportMode::WebCodecsDataChannel
        } else {
            MediaTransportMode::WebRtcRtp
        });
    };

    if caps.is_empty() {
        if effective.color_depth == Some(ColorDepth::Bit10Hdr10)
            && effective.codec.unwrap_or(VideoCodec::H264) == VideoCodec::H264
        {
            effective.color_depth = Some(ColorDepth::Bit8);
        }
        sync_transport_mode(&mut effective);
        return effective;
    }

    let wanted_codec = effective.codec.unwrap_or(VideoCodec::H264);
    let wanted_mime = codec_to_mime(wanted_codec);
    let matched = select_best_decoder(caps, wanted_mime);

    let active_decoder = match matched {
        Some(cap) => cap,
        None => {
            // 请求的编解码器无可用解码器时安全回退至 H.264 8-bit 4:2:0 WebRTC RTP。
            effective.codec = Some(VideoCodec::H264);
            effective.color_depth = Some(ColorDepth::Bit8);
            effective.chroma = Some(ChromaSubsampling::Yuv420);
            effective.transport_mode = Some(MediaTransportMode::WebRtcRtp);
            match select_best_decoder(caps, "video/avc") {
                Some(h264) => h264,
                None => {
                    sync_transport_mode(&mut effective);
                    return effective;
                }
            }
        }
    };

    if active_decoder.max_width > 0 {
        let capped_w = match effective.max_width {
            Some(w) if w > 0 => w.min(active_decoder.max_width),
            _ => active_decoder.max_width,
        };
        effective.max_width = Some(capped_w);
    }
    let width_for_fps_cap = match effective.max_width {
        Some(w) if w > 0 => w,
        _ => active_decoder.max_width,
    };
    let fps_cap = active_decoder.max_fps_for_width(width_for_fps_cap);
    if fps_cap > 0 && effective.fps > fps_cap {
        effective.fps = fps_cap.max(5);
    }
    if effective.color_depth == Some(ColorDepth::Bit10Hdr10)
        && (effective.codec.unwrap_or(VideoCodec::H264) == VideoCodec::H264
            || !active_decoder.supports_10bit)
    {
        effective.color_depth = Some(ColorDepth::Bit8);
    }
    sync_transport_mode(&mut effective);
    effective
}

fn codec_to_mime(codec: VideoCodec) -> &'static str {
    match codec {
        VideoCodec::H264 => "video/avc",
        VideoCodec::H265 => "video/hevc",
        VideoCodec::Av1 => "video/av01",
    }
}

fn select_best_decoder<'a>(
    caps: &'a [VideoCodecCapability],
    mime: &str,
) -> Option<&'a VideoCodecCapability> {
    caps.iter()
        .filter(|cap| cap.mime_type.eq_ignore_ascii_case(mime))
        .max_by_key(|cap| {
            let pixels = u64::from(cap.max_width) * u64::from(cap.max_height);
            (
                cap.hardware_accelerated,
                cap.supports_low_latency,
                pixels,
                cap.max_fps,
            )
        })
}

/// 顶层同步门面，供 Android UniFFI 调用。
pub struct TelekinCoreClient {
    inner: Arc<ClientInner>,
    runtime: Runtime,
}

impl TelekinCoreClient {
    pub fn new(listener: Arc<dyn CoreListener>) -> CoreResult<Self> {
        // WebRTC（ICE/DTLS/SRTP/SCTP）、信令、音视频 RTP 读取与 DataChannel 回调并发运行；
        // 2 个 worker 线程在连接建立与首帧阶段容易互相饿死，这里按设备核心数提升到 4–8 线程。
        let workers = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .clamp(4, 8);
        Self::new_with_worker_threads(listener, workers)
    }

    pub fn new_with_worker_threads(listener: Arc<dyn CoreListener>, worker_threads: usize) -> CoreResult<Self> {
        let runtime = RuntimeBuilder::new_multi_thread()
            .worker_threads(worker_threads.max(1))
            .enable_all()
            .build()
            .map_err(|err| CoreError::InvalidState(format!("创建 Tokio 运行时失败: {err}")))?;
        Ok(Self {
            inner: Arc::new(ClientInner {
                listener,
                config: SyncMutex::new(ClientConfig::default()),
                signaling_state: SyncMutex::new(SignalingState::Disconnected),
                session_state: SyncMutex::new(SessionState::Idle),
                codec_caps: SyncMutex::new(Vec::new()),
                current_stream_opts: SyncMutex::new(StreamOptions::default()),
                active_peer: SyncMutex::new(None),
                session: AsyncMutex::new(None),
                shutdown_flag: AtomicBool::new(false),
                cancel_connect: AtomicBool::new(false),
            }),
            runtime,
        })
    }

    /// 设置信令 WebSocket 地址（配对时由二维码覆盖）。
    pub fn configure(&self, ws_url: impl Into<String>) -> CoreResult<()> {
        let url = ws_url.into();
        let trimmed = url.trim().to_string();
        validate_signaling_url(&trimmed)
            .map_err(|_| CoreError::Protocol("信令地址必须为 wss://（本地开发允许 ws://127.0.0.1）".into()))?;
        self.inner
            .config
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .signaling_ws_url = Some(trimmed);
        Ok(())
    }

    /// 设置本机控制端设备身份（controller_id、展示名、Ed25519 公钥/私钥）。
    pub fn set_identity(
        &self,
        controller_id: impl Into<String>,
        controller_name: impl Into<String>,
        controller_public_key: impl Into<String>,
        controller_private_key: impl Into<String>,
    ) -> CoreResult<()> {
        let controller_id = controller_id.into();
        let controller_public_key = controller_public_key.into();
        let controller_private_key = controller_private_key.into();
        validate_device_id(&controller_id)
            .map_err(|err| CoreError::Protocol(err.to_string()))?;
        validate_public_key_b64(&controller_public_key)
            .map_err(|err| CoreError::Protocol(format!("控制端公钥无效: {err}")))?;
        let derived = telekin_protocol::ed25519_public_key_from_private(&controller_private_key)
            .map_err(|err| CoreError::Protocol(format!("控制端私钥无效: {err}")))?;
        if derived != controller_public_key {
            return Err(CoreError::Protocol("控制端公钥与私钥不匹配".into()));
        }
        self.inner
            .config
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .identity = Some(ControllerIdentity {
            controller_id,
            controller_name: controller_name.into(),
            controller_public_key,
            controller_private_key,
        });
        Ok(())
    }

    pub fn set_client_name(&self, name: impl Into<String>) {
        let mut config = self
            .inner
            .config
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        if let Some(identity) = config.identity.as_mut() {
            identity.controller_name = name.into();
        }
    }

    pub fn report_codec_caps(&self, caps: Vec<VideoCodecCapability>) {
        *self
            .inner
            .codec_caps
            .lock()
            .unwrap_or_else(|err| err.into_inner()) = caps;
    }

    pub fn effective_stream_options(&self, requested: &StreamOptions) -> StreamOptions {
        self.inner.filter_stream_options(requested)
    }

    /// 解析二维码并执行首次扫码配对，返回主机信息（主机签名已用二维码公钥验证）。
    pub fn pair_with_qr(&self, qr_uri: &str) -> CoreResult<PairingResult> {
        let qr = PairingQrPayload::parse_uri(qr_uri)
            .map_err(|err| CoreError::Protocol(err.to_string()))?;
        if qr.expires_at_ms <= telekin_protocol::now_unix_ms() {
            return Err(CoreError::Protocol(
                "配对二维码已过期，请在电脑端刷新后重新扫描".into(),
            ));
        }
        let inner = Arc::clone(&self.inner);
        self.runtime.block_on(async move {
            let identity = inner
                .config
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .identity
                .clone()
                .ok_or_else(|| CoreError::InvalidState("未配置控制端设备身份".into()))?;
            inner
                .config
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .signaling_ws_url = Some(qr.signaling_url.clone());
            inner.set_signaling_state(SignalingState::Connecting);
            let result = pair_handshake(&inner, &identity, &qr).await;
            match result {
                Ok(pairing) => {
                    inner.set_signaling_state(SignalingState::Disconnected);
                    Ok(pairing)
                }
                Err(err) => {
                    inner.set_signaling_state(SignalingState::Error(err.to_string()));
                    Err(err)
                }
            }
        })
    }

    /// 使用 Android 本地保存的绑定信息连接主机并建立 WebRTC 会话。
    pub fn connect_bound_host(
        &self,
        host: BoundHost,
        opts: StreamOptions,
    ) -> CoreResult<()> {
        let inner = Arc::clone(&self.inner);
        self.runtime
            .block_on(async move { connect_and_start(&inner, host, opts).await })
    }

    /// 断开当前会话与信令连接。
    pub fn disconnect(&self) -> CoreResult<()> {
        self.inner.cancel_connect.store(true, Ordering::Release);
        let inner = Arc::clone(&self.inner);
        self.runtime.block_on(async move {
            clear_session(
                &inner,
                None,
                SessionState::Closed,
                Some("已断开".into()),
                true,
            )
            .await;
            inner.set_signaling_state(SignalingState::Disconnected);
        });
        Ok(())
    }

    /// 网络切换时触发 ICE Restart 并发送新的 Offer。
    pub fn notify_network_changed(&self) -> CoreResult<()> {
        let inner = Arc::clone(&self.inner);
        self.runtime.block_on(async move {
            let now = std::time::Instant::now();
            let session = {
                let mut guard = inner.session.lock().await;
                match guard.as_mut() {
                    Some(session) => {
                        // 会话刚建立 5s 内不响应初始网络注册回调；两次 ICE Restart 至少间隔 8s。
                        if now.saturating_duration_since(session.created_at) < Duration::from_secs(5)
                            || session
                                .last_ice_restart_at
                                .is_some_and(|prev| now.saturating_duration_since(prev) < Duration::from_secs(8))
                        {
                            debug!("忽略过于频繁或启动初期的 ICE Restart 请求");
                            return Ok(());
                        }
                        session.last_ice_restart_at = Some(now);
                        Some((
                            session.session_id.clone(),
                            Arc::clone(&session.peer),
                            session.signaling_tx.clone(),
                        ))
                    }
                    None => None,
                }
            };
            let Some((session_id, peer, signaling_tx)) = session else {
                return Ok(());
            };
            let mut attempt = 0;
            let sdp = loop {
                match peer.request_ice_restart().await {
                    Ok(sdp) => break sdp,
                    Err(err) => {
                        attempt += 1;
                        let retryable = err.to_string().contains("Gathering") && attempt < 3;
                        if !retryable {
                            return Err(err);
                        }
                        tokio::time::sleep(Duration::from_millis(300)).await;
                    }
                }
            };
            let identity = inner
                .config
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .identity
                .clone();
            let Some(identity) = identity else {
                peer.take_restart_candidates();
                return Err(CoreError::InvalidState("未配置控制端设备身份".into()));
            };
            let signature = ed25519_sign(
                &identity.controller_private_key,
                &sdp_offer_sig_message(&session_id, &sdp),
            )
            .map_err(|err| {
                peer.take_restart_candidates();
                CoreError::Protocol(format!("SDP Offer 签名失败: {err}"))
            })?;
            let offer_sent = signaling_tx
                .send(SignalingMessage::RtcOffer {
                    session_id: session_id.clone(),
                    sdp,
                    signature: Some(signature),
                })
                .await
                .is_ok();
            let candidates = peer.take_restart_candidates();
            if !offer_sent {
                return Err(CoreError::Network("发送 ICE Restart Offer 失败".into()));
            }
            for (candidate, sdp_mid, sdp_mline_index) in candidates {
                signaling_tx
                    .send(SignalingMessage::RtcIceCandidate {
                        session_id: session_id.clone(),
                        candidate,
                        sdp_mid,
                        sdp_mline_index,
                    })
                    .await
                    .map_err(|_| CoreError::Network("发送 ICE Restart 候选失败".into()))?;
            }
            Ok(())
        })
    }

    /// 尽力通知在线主机移除本机信任（失败不影响本机删除绑定）。
    pub fn unbind_remote(&self, host_id: &str, signaling_url: &str) -> CoreResult<()> {
        let inner = Arc::clone(&self.inner);
        let host_id = host_id.to_string();
        let signaling_url = signaling_url.to_string();
        self.runtime.block_on(async move {
            let identity = match inner
                .config
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .identity
                .clone()
            {
                Some(identity) => identity,
                None => return Ok(()),
            };
            let Ok(Ok((mut ws, _))) = tokio::time::timeout(
                Duration::from_secs(3),
                connect_async(&signaling_url),
            )
            .await
            else {
                return Ok(());
            };
            let hello = SignalingMessage::ControllerHello {
                host_id: host_id.clone(),
                controller_id: identity.controller_id.clone(),
                controller_name: identity.controller_name.clone(),
                controller_public_key: identity.controller_public_key.clone(),
            };
            if let Ok(text) = serde_json::to_string(&hello) {
                let _ = ws.send(Message::Text(text.into())).await;
            }
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            let mut authorized = false;
            while !authorized {
                let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                if remaining.is_zero() {
                    break;
                }
                let Ok(Some(Ok(frame))) = tokio::time::timeout(remaining, ws.next()).await else {
                    break;
                };
                let Message::Text(text) = frame else {
                    continue;
                };
                let Ok(message) = serde_json::from_str::<SignalingMessage>(&text) else {
                    continue;
                };
                match message {
                    SignalingMessage::AuthChallenge {
                        host_id: challenge_host,
                        controller_id,
                        nonce,
                    } if challenge_host == host_id
                        && controller_id == identity.controller_id =>
                    {
                        if let Ok(signature) = ed25519_sign(
                            &identity.controller_private_key,
                            &auth_proof_sig_message(&host_id, &controller_id, &nonce),
                        ) {
                            let proof = SignalingMessage::AuthProof {
                                host_id: host_id.clone(),
                                controller_id,
                                signature,
                            };
                            if let Ok(text) = serde_json::to_string(&proof) {
                                let _ = ws.send(Message::Text(text.into())).await;
                            }
                        }
                    }
                    SignalingMessage::ControllerAuthorized {
                        host_id: auth_host,
                        controller_id,
                        ..
                    } if auth_host == host_id && controller_id == identity.controller_id => {
                        authorized = true;
                    }
                    SignalingMessage::PairRejected { .. } | SignalingMessage::Error { .. } => {
                        break;
                    }
                    _ => {}
                }
            }
            if authorized {
                let message = SignalingMessage::ControllerUnbind {
                    host_id,
                    controller_id: identity.controller_id,
                };
                if let Ok(text) = serde_json::to_string(&message) {
                    let _ = ws.send(Message::Text(text.into())).await;
                }
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
            let _ = ws.close(None).await;
            Ok(())
        })
    }

    fn with_peer<F>(&self, action: F) -> CoreResult<()>
    where
        F: FnOnce(&ControllerPeer) -> CoreResult<()>,
    {
        let peer = self
            .inner
            .active_peer
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clone();
        if let Some(peer) = peer {
            action(&peer)
        } else {
            Ok(())
        }
    }

    /// 非阻塞发送一帧麦克风 PCM 音频到当前会话的 `mic_up` 通道。
    pub fn send_mic_frame(&self, data: Vec<u8>) -> CoreResult<()> {
        let peer = self
            .inner
            .active_peer
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clone()
            .ok_or_else(|| CoreError::InvalidState("当前没有活跃会话".into()))?;
        self.runtime.spawn(async move {
            if let Err(err) = peer.send_mic_frame(data).await {
                debug!(error = %err, "发送麦克风音频帧失败");
            }
        });
        Ok(())
    }

    pub fn send_mouse_move(&self, x: f64, y: f64) -> CoreResult<()> {
        self.with_peer(|peer| peer.enqueue_mouse_move(x, y))
    }

    pub fn send_mouse_move_relative(&self, dx: f64, dy: f64) -> CoreResult<()> {
        self.with_peer(|peer| peer.enqueue_mouse_move_relative(dx, dy))
    }

    pub fn send_mouse_wheel(&self, dx: f64, dy: f64) -> CoreResult<()> {
        self.with_peer(|peer| peer.enqueue_mouse_wheel(dx, dy))
    }

    pub fn send_mouse_button(
        &self,
        button: MouseButtonKind,
        pressed: bool,
        x: Option<f64>,
        y: Option<f64>,
    ) -> CoreResult<()> {
        self.with_peer(|peer| peer.enqueue_mouse_button(button, pressed, x, y))
    }

    pub fn send_key_event(&self, code: impl Into<String>, pressed: bool) -> CoreResult<()> {
        let code = code.into();
        self.with_peer(|peer| peer.enqueue_key_event(code, pressed))
    }

    pub fn send_shortcut(&self, codes: Vec<String>) -> CoreResult<()> {
        self.with_peer(|peer| peer.enqueue_shortcut(codes))
    }

    pub fn send_text_input(&self, text: impl Into<String>) -> CoreResult<()> {
        let text = text.into();
        self.with_peer(|peer| peer.enqueue_text_input(text))
    }

    pub fn release_all_keys(&self) -> CoreResult<()> {
        self.with_peer(|peer| peer.enqueue_release_all_keys())
    }

    pub fn send_lock_keys_sync(
        &self,
        caps_lock: bool,
        num_lock: bool,
        scroll_lock: bool,
    ) -> CoreResult<()> {
        self.with_peer(|peer| peer.enqueue_lock_keys_sync(caps_lock, num_lock, scroll_lock))
    }

    pub fn send_clipboard_text(&self, text: impl Into<String>) -> CoreResult<()> {
        let text = text.into();
        self.with_peer(|peer| peer.enqueue_clipboard_text(text))
    }

    pub fn send_touch_event(
        &self,
        phase: TouchEventPhase,
        points: Vec<TouchPoint>,
    ) -> CoreResult<()> {
        self.with_peer(|peer| peer.enqueue_touch_event(phase, &points))
    }

    pub fn set_privacy_screen(&self, enabled: bool) -> CoreResult<()> {
        self.with_peer(|peer| peer.enqueue_privacy_screen(enabled))
    }

    pub fn send_sas(&self) -> CoreResult<()> {
        self.with_peer(|peer| peer.enqueue_sas())
    }

    pub fn send_file(&self, path: String) -> CoreResult<String> {
        let peer = self
            .inner
            .active_peer
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clone()
            .ok_or_else(|| CoreError::InvalidState("当前没有活跃会话".into()))?;
        self.runtime
            .block_on(async move { peer.send_file(path, FileConflictPolicy::Rename).await })
    }

    pub fn cancel_file_transfer(&self, transfer_id: String) -> CoreResult<()> {
        let peer = self
            .inner
            .active_peer
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clone()
            .ok_or_else(|| CoreError::InvalidState("当前没有活跃会话".into()))?;
        self.runtime
            .block_on(async move { peer.cancel_file_transfer(&transfer_id).await })
    }

    pub fn request_human_takeover(&self) -> CoreResult<()> {
        self.with_peer(|peer| peer.enqueue_human_takeover())
    }

    pub fn set_external_agent_allowed(&self, allowed: bool) -> CoreResult<()> {
        self.with_peer(|peer| peer.enqueue_external_agent_allowed(allowed))
    }

    pub fn start_builtin_agent(&self, request: BuiltinAgentTaskRequest) -> CoreResult<()> {
        self.with_peer(|peer| peer.enqueue_builtin_agent_start(request))
    }

    pub fn cancel_builtin_agent(&self, task_id: Option<String>) -> CoreResult<()> {
        self.with_peer(|peer| peer.enqueue_builtin_agent_cancel(task_id))
    }

    pub fn request_agent_snapshot(&self) -> CoreResult<()> {
        self.with_peer(|peer| peer.enqueue_agent_snapshot_request())
    }

    pub fn set_stream_config(&self, opts: StreamOptions) -> CoreResult<()> {
        let effective = self.inner.filter_stream_options(&opts);
        *self
            .inner
            .current_stream_opts
            .lock()
            .unwrap_or_else(|err| err.into_inner()) = effective.clone();
        self.with_peer(|peer| peer.enqueue_stream_config(&effective))
    }

    pub fn select_monitor(&self, monitor_index: u32) -> CoreResult<()> {
        let mut opts = self
            .inner
            .current_stream_opts
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clone();
        opts.monitor_index = Some(monitor_index);
        self.set_stream_config(opts)
    }

    pub fn request_keyframe(&self) -> CoreResult<()> {
        self.with_peer(|peer| peer.enqueue_request_keyframe())
    }

    pub fn signaling_state(&self) -> SignalingState {
        self.inner
            .signaling_state
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clone()
    }

    pub fn session_state(&self) -> SessionState {
        *self
            .inner
            .session_state
            .lock()
            .unwrap_or_else(|err| err.into_inner())
    }

    pub fn shutdown(&self) {
        self.inner.shutdown_flag.store(true, Ordering::Release);
        let _ = self.disconnect();
    }
}

fn map_signaling_error(code: ErrorCode, message: String) -> CoreError {
    let friendly = match code {
        ErrorCode::HostNotFound => {
            if message.trim().is_empty() {
                "电脑未上线，请确认电脑端已启动".to_string()
            } else {
                message
            }
        }
        ErrorCode::Unauthorized | ErrorCode::InvalidSignature => {
            if message.trim().is_empty() {
                "主机拒绝了连接，请在电脑端确认或重新扫码绑定".to_string()
            } else {
                message
            }
        }
        _ => message,
    };
    CoreError::Signaling {
        code: Some(code),
        message: friendly,
    }
}

async fn pair_handshake(
    inner: &Arc<ClientInner>,
    identity: &ControllerIdentity,
    qr: &PairingQrPayload,
) -> CoreResult<PairingResult> {
    validate_signaling_url(&qr.signaling_url)
        .map_err(|err| CoreError::Protocol(err.to_string()))?;
    let (ws_stream, _) = tokio::time::timeout(
        Duration::from_secs(15),
        connect_async(&qr.signaling_url),
    )
    .await
    .map_err(|_| CoreError::Network("连接信令服务超时".into()))?
    .map_err(|err| CoreError::Network(format!("连接信令服务失败: {err}")))?;
    let (mut ws_sink, mut ws_stream) = ws_stream.split();
    let (out_tx, mut out_rx) = mpsc::channel::<SignalingMessage>(32);
    let writer = tokio::spawn(async move {
        while let Some(message) = out_rx.recv().await {
            let Ok(text) = serde_json::to_string(&message) else {
                continue;
            };
            if ws_sink.send(Message::Text(text.into())).await.is_err() {
                break;
            }
        }
    });
    let send = |message: SignalingMessage| {
        let out_tx = out_tx.clone();
        async move {
            out_tx
                .send(message)
                .await
                .map_err(|_| CoreError::Network("发送配对请求失败".into()))
        }
    };
    send(SignalingMessage::PairRequest {
        host_id: qr.host_id.clone(),
        pair_nonce: qr.pair_nonce.clone(),
        controller_id: identity.controller_id.clone(),
        controller_name: identity.controller_name.clone(),
        controller_public_key: identity.controller_public_key.clone(),
    })
    .await?;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(100);
    let result = loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            break Err(CoreError::Network("等待电脑端确认配对超时".into()));
        }
        let frame = match tokio::time::timeout(remaining, ws_stream.next()).await {
            Ok(Some(Ok(frame))) => frame,
            Ok(Some(Err(err))) => {
                break Err(CoreError::Network(format!("读取信令帧失败: {err}")));
            }
            Ok(None) => break Err(CoreError::Network("信令连接已关闭".into())),
            Err(_) => break Err(CoreError::Network("等待电脑端确认配对超时".into())),
        };
        let Message::Text(text) = frame else {
            if matches!(frame, Message::Close(_)) {
                break Err(CoreError::Network("信令连接已关闭".into()));
            }
            continue;
        };
        let Ok(message) = serde_json::from_str::<SignalingMessage>(&text) else {
            continue;
        };
        match message {
            SignalingMessage::PairAccepted {
                host_id,
                controller_id,
                host_signature,
                timestamp_ms,
                monitors,
                capabilities,
                ..
            } => {
                if host_id != qr.host_id || controller_id != identity.controller_id {
                    break Err(CoreError::Protocol("主机配对响应标识不匹配".into()));
                }
                let message = pair_accepted_sig_message(
                    &host_id,
                    &controller_id,
                    &identity.controller_public_key,
                    timestamp_ms,
                );
                if let Err(err) =
                    ed25519_verify(&qr.host_public_key, &message, &host_signature)
                {
                    break Err(CoreError::Protocol(format!("主机签名校验失败: {err}")));
                }
                let fingerprint =
                    public_key_fingerprint(&qr.host_public_key).unwrap_or_default();
                break Ok(PairingResult {
                    host_id,
                    host_name: qr.host_name.clone(),
                    signaling_url: qr.signaling_url.clone(),
                    host_public_key: qr.host_public_key.clone(),
                    host_public_key_fingerprint: fingerprint,
                    monitors,
                    capabilities,
                });
            }
            SignalingMessage::PairRejected {
                host_id,
                controller_id,
                code,
                reason,
            } => {
                if host_id == qr.host_id
                    && (controller_id == identity.controller_id || controller_id.is_empty())
                {
                    break Err(map_signaling_error(code, reason));
                }
            }
            SignalingMessage::Error { code, message } => {
                break Err(map_signaling_error(code, message));
            }
            SignalingMessage::Ping { ts_ms } => {
                let _ = out_tx.try_send(SignalingMessage::Pong { ts_ms });
            }
            _ => {}
        }
    };
    writer.abort();
    let _ = inner;
    result
}

async fn connect_and_start(
    inner: &Arc<ClientInner>,
    target: BoundHost,
    opts: StreamOptions,
) -> CoreResult<()> {
    validate_host_id(&target.host_id).map_err(|err| CoreError::Protocol(err.to_string()))?;
    validate_signaling_url(&target.signaling_url)
        .map_err(|err| CoreError::Protocol(err.to_string()))?;
    validate_public_key_b64(&target.host_public_key)
        .map_err(|err| CoreError::Protocol(format!("主机公钥无效: {err}")))?;
    let identity = inner
        .config
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .identity
        .clone()
        .ok_or_else(|| CoreError::InvalidState("未配置控制端设备身份".into()))?;
    let stream_opts = inner.filter_stream_options(&opts);
    *inner
        .current_stream_opts
        .lock()
        .unwrap_or_else(|err| err.into_inner()) = stream_opts.clone();
    inner.cancel_connect.store(false, Ordering::Release);

    let has_active_session = inner.session.lock().await.is_some();
    if has_active_session {
        clear_session(
            inner,
            None,
            SessionState::Closed,
            Some("重新连接".into()),
            true,
        )
        .await;
    }
    if inner.cancel_connect.load(Ordering::Acquire) {
        return Err(CoreError::Network("连接已取消".into()));
    }
    inner.set_signaling_state(SignalingState::Connecting);
    inner.set_session_state(SessionState::Connecting, Some(target.host_id.clone()), None);

    let connect_result = run_connect_handshake(inner, &identity, &target, stream_opts).await;
    if let Err(err) = connect_result {
        if inner.cancel_connect.load(Ordering::Acquire) {
            return Err(CoreError::Network("连接已取消".into()));
        }
        inner.set_signaling_state(SignalingState::Error(err.to_string()));
        inner.set_session_state(
            SessionState::Failed,
            Some(target.host_id.clone()),
            Some(err.to_string()),
        );
        inner.listener.on_error(
            err.code().to_string(),
            err.to_string(),
        );
        return Err(err);
    }
    Ok(())
}

async fn run_connect_handshake(
    inner: &Arc<ClientInner>,
    identity: &ControllerIdentity,
    target: &BoundHost,
    stream_opts: StreamOptions,
) -> CoreResult<()> {
    if inner.cancel_connect.load(Ordering::Acquire) {
        return Err(CoreError::Network("连接已取消".into()));
    }
    let (ws_stream, _) = tokio::time::timeout(
        Duration::from_secs(15),
        connect_async(&target.signaling_url),
    )
    .await
    .map_err(|_| CoreError::Network("连接信令服务超时".into()))?
    .map_err(|err| CoreError::Network(format!("连接信令服务失败: {err}")))?;
    let (mut ws_sink, mut ws_stream) = ws_stream.split();
    let (out_tx, mut out_rx) = mpsc::channel::<SignalingMessage>(256);
    let writer = tokio::spawn(async move {
        while let Some(message) = out_rx.recv().await {
            let Ok(text) = serde_json::to_string(&message) else {
                continue;
            };
            if ws_sink.send(Message::Text(text.into())).await.is_err() {
                break;
            }
        }
    });

    out_tx
        .send(SignalingMessage::ControllerHello {
            host_id: target.host_id.clone(),
            controller_id: identity.controller_id.clone(),
            controller_name: identity.controller_name.clone(),
            controller_public_key: identity.controller_public_key.clone(),
        })
        .await
        .map_err(|_| CoreError::Network("发送连接请求失败".into()))?;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(35);
    let mut challenge_nonce: Option<String> = None;
    let accepted = loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            writer.abort();
            return Err(CoreError::Network("连接主机超时".into()));
        }
        let frame = loop {
            if inner.cancel_connect.load(Ordering::Acquire) {
                writer.abort();
                return Err(CoreError::Network("连接已取消".into()));
            }
            let slice = remaining.min(Duration::from_millis(200));
            match tokio::time::timeout(slice, ws_stream.next()).await {
                Ok(Some(Ok(frame))) => break frame,
                Ok(Some(Err(err))) => {
                    writer.abort();
                    return Err(CoreError::Network(format!("读取信令帧失败: {err}")));
                }
                Ok(None) => {
                    writer.abort();
                    return Err(CoreError::Network("信令连接已关闭".into()));
                }
                Err(_) => continue,
            }
        };
        let Message::Text(text) = frame else {
            if matches!(frame, Message::Close(_)) {
                writer.abort();
                return Err(CoreError::Network("信令连接已关闭".into()));
            }
            continue;
        };
        let Ok(message) = serde_json::from_str::<SignalingMessage>(&text) else {
            continue;
        };
        match message {
            SignalingMessage::AuthChallenge {
                host_id,
                controller_id,
                nonce,
            } if host_id == target.host_id && controller_id == identity.controller_id => {
                let signature = ed25519_sign(
                    &identity.controller_private_key,
                    &auth_proof_sig_message(&host_id, &controller_id, &nonce),
                )
                .map_err(|err| CoreError::Protocol(format!("挑战签名失败: {err}")))?;
                challenge_nonce = Some(nonce);
                out_tx
                    .send(SignalingMessage::AuthProof {
                        host_id,
                        controller_id,
                        signature,
                    })
                    .await
                    .map_err(|_| CoreError::Network("发送挑战签名失败".into()))?;
            }
            SignalingMessage::ControllerAuthorized {
                host_id,
                controller_id,
                host_signature,
                ..
            } if host_id == target.host_id && controller_id == identity.controller_id => {
                let Some(nonce) = challenge_nonce.as_deref() else {
                    continue;
                };
                ed25519_verify(
                    &target.host_public_key,
                    &host_authorized_sig_message(&host_id, &controller_id, nonce),
                    &host_signature,
                )
                .map_err(|err| CoreError::Protocol(format!("主机认证签名校验失败: {err}")))?;
                out_tx
                    .send(SignalingMessage::SessionRequest {
                        host_id: target.host_id.clone(),
                    })
                    .await
                    .map_err(|_| CoreError::Network("发送会话请求失败".into()))?;
            }
            SignalingMessage::SessionAccepted {
                session_id,
                host,
                ice_servers,
            } => break (session_id, host, ice_servers),
            SignalingMessage::SessionRejected {
                host_id,
                code,
                reason,
            } if host_id == target.host_id => {
                writer.abort();
                return Err(map_signaling_error(code, reason));
            }
            SignalingMessage::PairRejected {
                host_id,
                controller_id,
                code,
                reason,
            } if host_id == target.host_id
                && (controller_id == identity.controller_id || controller_id.is_empty()) =>
            {
                writer.abort();
                return Err(map_signaling_error(code, reason));
            }
            SignalingMessage::Error { code, message } => {
                writer.abort();
                return Err(map_signaling_error(code, message));
            }
            SignalingMessage::Ping { ts_ms } => {
                let _ = out_tx.try_send(SignalingMessage::Pong { ts_ms });
            }
            _ => {}
        }
    };

    let (session_id, host_summary, ice_servers) = accepted;
    if inner.cancel_connect.load(Ordering::Acquire) {
        writer.abort();
        return Err(CoreError::Network("连接已取消".into()));
    }
    let (peer_events_tx, mut peer_events_rx) = mpsc::unbounded_channel();
    let peer = Arc::new(
        ControllerPeer::new(
            session_id.clone(),
            ice_servers.clone(),
            Arc::clone(&inner.listener),
            peer_events_tx,
        )
        .await?,
    );
    let offer_sdp = peer.create_offer().await?;
    let offer_signature = ed25519_sign(
        &identity.controller_private_key,
        &sdp_offer_sig_message(&session_id, &offer_sdp),
    )
    .map_err(|err| CoreError::Protocol(format!("SDP Offer 签名失败: {err}")))?;
    out_tx
        .send(SignalingMessage::RtcOffer {
            session_id: session_id.clone(),
            sdp: offer_sdp,
            signature: Some(offer_signature),
        })
        .await
        .map_err(|_| CoreError::Network("发送 SDP Offer 失败".into()))?;

    if inner.cancel_connect.load(Ordering::Acquire) {
        peer.close().await;
        writer.abort();
        return Err(CoreError::Network("连接已取消".into()));
    }
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    {
        let mut guard = inner.session.lock().await;
        *guard = Some(ActiveSession {
            session_id: session_id.clone(),
            host_id: target.host_id.clone(),
            peer: Arc::clone(&peer),
            signaling_tx: out_tx.clone(),
            shutdown_tx: shutdown_tx.clone(),
            created_at: std::time::Instant::now(),
            last_ice_restart_at: None,
        });
    }
    *inner
        .active_peer
        .lock()
        .unwrap_or_else(|err| err.into_inner()) = Some(Arc::clone(&peer));
    inner.set_signaling_state(SignalingState::Authenticated);
    inner.set_session_state(SessionState::Negotiating, Some(target.host_id.clone()), None);
    inner.listener.on_host_info(host_summary);

    // Peer 事件任务：本地 ICE / 连接状态 / DataChannel 就绪
    {
        let inner_task = Arc::clone(inner);
        let sid = session_id.clone();
        let host_id = target.host_id.clone();
        let peer_task = Arc::clone(&peer);
        let out_tx_task = out_tx.clone();
        let opts_task = stream_opts.clone();
        let mut sd_rx = shutdown_rx.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    biased;
                    _ = sd_rx.changed() => {
                        if *sd_rx.borrow() { break; }
                    }
                    event = peer_events_rx.recv() => {
                        let Some(event) = event else { break };
                        match event {
                            PeerInternalEvent::LocalIceCandidate { session_id, candidate, sdp_mid, sdp_mline_index } => {
                                let _ = out_tx_task.try_send(SignalingMessage::RtcIceCandidate {
                                    session_id,
                                    candidate,
                                    sdp_mid,
                                    sdp_mline_index,
                                });
                            }
                            PeerInternalEvent::DataChannelReady => {
                                let _ = peer_task.enqueue_stream_config(&opts_task);
                                let _ = peer_task.enqueue_request_keyframe();
                                inner_task.set_session_state(SessionState::Connected, Some(host_id.clone()), None);
                            }
                            PeerInternalEvent::ConsentStateChanged(snapshot) => {
                                inner_task.listener.on_consent_state(snapshot);
                            }
                            PeerInternalEvent::ConnectionStateChanged(state) => {
                                match state {
                                    webrtc::peer_connection::peer_connection_state::RTCPeerConnectionState::Connected => {
                                        inner_task.set_session_state(SessionState::Connected, Some(host_id.clone()), None);
                                    }
                                    webrtc::peer_connection::peer_connection_state::RTCPeerConnectionState::Failed
                                    | webrtc::peer_connection::peer_connection_state::RTCPeerConnectionState::Closed => {
                                        clear_session(&inner_task, Some(&sid), SessionState::Failed, Some("无法建立媒体连接，请确认电脑端在线且网络畅通后重试".into()), false).await;
                                        break;
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
            }
        });
    }

    // 信令读取任务：Answer / ICE / 关闭 / 心跳
    {
        let inner_task = Arc::clone(inner);
        let sid = session_id.clone();
        let host_public_key = target.host_public_key.clone();
        let peer_task = Arc::clone(&peer);
        let out_tx_task = out_tx;
        let listener_task = Arc::clone(&inner.listener);
        let mut sd_rx = shutdown_rx;
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    biased;
                    _ = sd_rx.changed() => {
                        if *sd_rx.borrow() { break; }
                    }
                    frame = ws_stream.next() => {
                        match frame {
                            Some(Ok(Message::Text(text))) => {
                                let Ok(message) = serde_json::from_str::<SignalingMessage>(&text) else {
                                    continue;
                                };
                                match message {
                                    SignalingMessage::RtcAnswer {
                                        session_id,
                                        sdp,
                                        signature,
                                    } if session_id == sid => {
                                        let verified = signature.as_deref().is_some_and(|sig| {
                                            ed25519_verify(
                                                &host_public_key,
                                                &sdp_answer_sig_message(&session_id, &sdp),
                                                sig,
                                            )
                                            .is_ok()
                                        });
                                        if !verified {
                                            listener_task.on_error(
                                                "protocol".into(),
                                                "主机 SDP Answer 签名校验失败".into(),
                                            );
                                            clear_session(
                                                &inner_task,
                                                Some(&sid),
                                                SessionState::Failed,
                                                Some("主机 SDP Answer 签名校验失败".into()),
                                                true,
                                            )
                                            .await;
                                            break;
                                        }
                                        if let Err(err) = peer_task.apply_remote_answer(sdp).await {
                                            listener_task.on_error("webrtc".into(), err.to_string());
                                        }
                                    }
                                    SignalingMessage::RtcIceCandidate { session_id, candidate, sdp_mid, sdp_mline_index } if session_id == sid => {
                                        let _ = peer_task.add_remote_ice_candidate(candidate, sdp_mid, sdp_mline_index).await;
                                    }
                                    SignalingMessage::SessionClose { session_id, reason } if session_id == sid => {
                                        let detail = reason.unwrap_or_else(|| "电脑端结束了会话".into());
                                        clear_session(&inner_task, Some(&sid), SessionState::Closed, Some(detail.clone()), false).await;
                                        listener_task.on_error("session_closed".into(), detail);
                                        break;
                                    }
                                    SignalingMessage::Ping { ts_ms } => {
                                        let _ = out_tx_task.try_send(SignalingMessage::Pong { ts_ms });
                                    }
                                    SignalingMessage::Error { code, message } => {
                                        listener_task.on_error(error_code_str(code).into(), message);
                                    }
                                    _ => {}
                                }
                            }
                            Some(Ok(Message::Close(_))) | None => {
                                clear_session(&inner_task, Some(&sid), SessionState::Failed, Some("信令连接已断开".into()), false).await;
                                break;
                            }
                            _ => {}
                        }
                    }
                }
            }
        });
    }
    debug!(%session_id, host_id = %target.host_id, "会话已建立，等待 WebRTC 协商");
    Ok(())
}

async fn clear_session(
    inner: &Arc<ClientInner>,
    expected_session_id: Option<&str>,
    next_state: SessionState,
    reason: Option<String>,
    send_close: bool,
) {
    let taken = {
        let mut guard = inner.session.lock().await;
        let matches = guard.as_ref().is_some_and(|session| {
            expected_session_id.is_none_or(|id| session.session_id == id)
        });
        if matches { guard.take() } else { None }
    };
    if let Some(session) = taken {
        *inner
            .active_peer
            .lock()
            .unwrap_or_else(|err| err.into_inner()) = None;
        if send_close {
            let _ = session.signaling_tx.try_send(SignalingMessage::SessionClose {
                session_id: session.session_id.clone(),
                reason: reason.clone(),
            });
        }
        let _ = session.shutdown_tx.send(true);
        session.peer.close().await;
        inner.set_signaling_state(SignalingState::Disconnected);
        inner.set_session_state(next_state, Some(session.host_id), reason);
    } else if expected_session_id.is_none() && matches!(next_state, SessionState::Closed) {
        inner.set_session_state(next_state, None, reason);
    }
}
