//! `TelekinCoreClient` 顶层会话门面与状态机协调模块。
//!
//! 职责：
//! - 统一持有单个内部多线程 `tokio::runtime::Runtime`，隔离异步网络/WebRTC 运行时；
//! - 协调 `auth_http`（REST 登录/注册/缓存）、`signaling_ws`（WS 信令与重连）与 `ControllerPeer`（WebRTC Offerer）；
//! - 维护 `SignalingState` 与 `SessionState` 状态转移，并向 `CoreListener` 分发全部事件；
//! - 根据客户端上报的 `VideoCodecCapability`（如 Android `MediaCodecList`）裁剪并协商安全串流参数；
//! - 提供 `telekin-ffi` 可直接封装的线程安全同步门面接口，并支持在已有 Tokio 运行时内安全调用而不 panic。

use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as SyncMutex};

use telekin_protocol::{
    ChromaSubsampling, ClientDeviceInfo, ClientDeviceSummary, ColorDepth, ConsentStatus, ErrorCode,
    FileConflictPolicy, HostSummary, MediaTransportMode, MouseButtonKind, TouchEventPhase,
    TouchPoint, UserProfile, VideoCodec,
};
use tokio::runtime::{Builder as RuntimeBuilder, Runtime};
use tokio::sync::{Mutex as AsyncMutex, mpsc, watch};
use tracing::{debug, info, warn};
use webrtc::peer_connection::peer_connection_state::RTCPeerConnectionState;

use crate::auth_http::{
    AuthHttpClient, CachedClientSession, clear_cached_session, http_base_to_signaling_ws,
    load_cached_session, save_cached_session, signaling_url_to_http_base,
};
use crate::controller::{ControllerPeer, PeerInternalEvent};
use crate::error::{CoreError, CoreResult, error_code_str};
use crate::signaling_ws::{
    SignalingClientConfig, SignalingEvent, SignalingHandle, spawn_signaling_client,
};
use crate::types::{
    CoreListener, DevicesList, EmailCodeResult, SessionState, SignalingState, StreamOptions,
    VideoCodecCapability,
};

#[derive(Debug, Clone, Default)]
struct ClientConfig {
    http_base_url: Option<String>,
    signaling_ws_url: Option<String>,
    token_dir: Option<PathBuf>,
    client_name: String,
    device_info: Option<ClientDeviceInfo>,
}

struct ActiveSignaling {
    handle: SignalingHandle,
    shutdown_tx: watch::Sender<bool>,
}

struct ActiveSession {
    session_id: String,
    host_id: String,
    peer: Arc<ControllerPeer>,
    stream_opts: StreamOptions,
}

#[derive(Debug, Clone)]
struct PendingControlRequest {
    generation: u64,
    #[allow(dead_code)]
    host_id: String,
    stream_opts: StreamOptions,
}

struct ClientInner {
    listener: Arc<dyn CoreListener>,
    config: SyncMutex<ClientConfig>,
    signaling_state: SyncMutex<SignalingState>,
    session_state: SyncMutex<SessionState>,
    current_user: SyncMutex<Option<UserProfile>>,
    access_token: SyncMutex<Option<String>>,
    cached_hosts: SyncMutex<Vec<HostSummary>>,
    cached_client_devices: SyncMutex<Vec<ClientDeviceSummary>>,
    active_host_id: SyncMutex<Option<String>>,
    codec_caps: SyncMutex<Vec<VideoCodecCapability>>,
    control_generation: AtomicU64,
    pending_request: SyncMutex<Option<PendingControlRequest>>,
    signaling: AsyncMutex<Option<ActiveSignaling>>,
    session: AsyncMutex<Option<ActiveSession>>,
    active_peer_fast: SyncMutex<Option<Arc<ControllerPeer>>>,
    shutdown_flag: AtomicBool,
}

impl ClientInner {
    fn bump_control_generation(&self) -> u64 {
        self.control_generation.fetch_add(1, Ordering::AcqRel) + 1
    }

    fn is_generation_invalidated(&self, expected_gen: u64) -> bool {
        self.control_generation.load(Ordering::Acquire) != expected_gen
            || self.shutdown_flag.load(Ordering::Acquire)
    }

    fn set_signaling_state(&self, next: SignalingState) {
        let changed = {
            let mut guard = self.signaling_state.lock().unwrap_or_else(|e| e.into_inner());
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
        {
            let mut guard = self.session_state.lock().unwrap_or_else(|e| e.into_inner());
            *guard = next;
        }
        self.listener.on_session_state(next, host_id, reason);
    }

    fn http_client(&self) -> CoreResult<AuthHttpClient> {
        let base_url = self
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .http_base_url
            .clone()
            .ok_or_else(|| CoreError::InvalidState("请先调用 configure 配置服务端地址".into()))?;
        AuthHttpClient::new(base_url)
    }

    fn require_token(&self) -> CoreResult<String> {
        self.access_token
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .filter(|t| !t.trim().is_empty())
            .ok_or_else(|| {
                CoreError::auth(
                    Some(ErrorCode::AuthRequired),
                    "尚未登录，缺少有效访问令牌",
                )
            })
    }

    /// 结合客户端已上报的解码器能力，裁剪并协商安全的串流参数。
    fn filter_stream_options(&self, requested: &StreamOptions) -> StreamOptions {
        let caps = self
            .codec_caps
            .lock()
            .unwrap_or_else(|e| e.into_inner())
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

/// Telekin 平台无关控制端核心门面（封装内部多线程 Tokio 运行时与全套会话生命周期）。
pub struct TelekinCoreClient {
    runtime: Option<Runtime>,
    inner: Arc<ClientInner>,
}

impl TelekinCoreClient {
    /// 创建 `TelekinCoreClient`，初始化唯一内部多线程 Tokio 运行时并绑定事件监听器。
    pub fn new(listener: Arc<dyn CoreListener>) -> CoreResult<Self> {
        let worker_threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2)
            .max(2);
        Self::build_with_worker_threads(listener, worker_threads)
    }

    #[cfg(test)]
    pub fn new_with_worker_threads(
        listener: Arc<dyn CoreListener>,
        worker_threads: usize,
    ) -> CoreResult<Self> {
        Self::build_with_worker_threads(listener, worker_threads.max(1))
    }

    fn build_with_worker_threads(
        listener: Arc<dyn CoreListener>,
        worker_threads: usize,
    ) -> CoreResult<Self> {
        let runtime = RuntimeBuilder::new_multi_thread()
            .worker_threads(worker_threads)
            .enable_all()
            .thread_name("telekin-core")
            .build()
            .map_err(CoreError::Io)?;

        let inner = Arc::new(ClientInner {
            listener,
            config: SyncMutex::new(ClientConfig {
                client_name: "Telekin Client".to_string(),
                ..Default::default()
            }),
            signaling_state: SyncMutex::new(SignalingState::Disconnected),
            session_state: SyncMutex::new(SessionState::Idle),
            current_user: SyncMutex::new(None),
            access_token: SyncMutex::new(None),
            cached_hosts: SyncMutex::new(Vec::new()),
            cached_client_devices: SyncMutex::new(Vec::new()),
            active_host_id: SyncMutex::new(None),
            codec_caps: SyncMutex::new(Vec::new()),
            control_generation: AtomicU64::new(0),
            pending_request: SyncMutex::new(None),
            signaling: AsyncMutex::new(None),
            session: AsyncMutex::new(None),
            active_peer_fast: SyncMutex::new(None),
            shutdown_flag: AtomicBool::new(false),
        });

        Ok(Self {
            runtime: Some(runtime),
            inner,
        })
    }

    /// 配置服务端基址（支持 `http(s)://` 或 `ws(s)://`）及本地令牌缓存目录。
    ///
    /// 安全约束：若服务端基址切换至另一台服务器，会立即清空内存中的访问令牌与账号状态、
    /// 断开活跃会话并停止旧信令连接，确保旧服务器的令牌绝不会复用到新服务器。
    pub fn configure(
        &self,
        base_url: impl Into<String>,
        token_dir: impl Into<PathBuf>,
    ) -> CoreResult<()> {
        let raw_url = base_url.into();
        let http_base = signaling_url_to_http_base(&raw_url)?;
        let ws_url = http_base_to_signaling_ws(&raw_url)?;
        let dir = token_dir.into();

        let (server_changed, had_auth) = {
            let mut cfg = self
                .inner
                .config
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let changed = cfg
                .http_base_url
                .as_deref()
                .is_some_and(|prev| prev != http_base);
            cfg.http_base_url = Some(http_base);
            cfg.signaling_ws_url = Some(ws_url);
            cfg.token_dir = if dir.as_os_str().is_empty() {
                None
            } else {
                Some(dir)
            };
            let has_auth = self
                .inner
                .access_token
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_some()
                || self
                    .inner
                    .current_user
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .is_some();
            (changed, has_auth)
        };

        if server_changed {
            self.inner.bump_control_generation();
            *self
                .inner
                .pending_request
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = None;
            let _ = self
                .inner
                .access_token
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take();
            *self
                .inner
                .current_user
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = None;
            self.inner
                .cached_hosts
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clear();
            self.inner
                .cached_client_devices
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clear();
            *self
                .inner
                .active_host_id
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = None;

            let inner = Arc::clone(&self.inner);
            let _ = self.run_blocking(async move {
                teardown_active_session(&inner, Some("server_changed".into()), SessionState::Idle)
                    .await;
                stop_signaling(&inner).await;
                Ok(())
            });
            if had_auth {
                self.inner.listener.on_auth(None, Vec::new(), None);
            }
        }
        Ok(())
    }

    /// 设置控制端展示名称（用于 `SessionRequest.client_name`）。
    pub fn set_client_name(&self, name: impl Into<String>) {
        let trimmed = name.into().trim().to_string();
        if !trimmed.is_empty() {
            self.inner
                .config
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .client_name = trimmed;
        }
    }

    /// 设置控制端设备元数据（用于登录与 `ClientAuth` 上报）。
    pub fn set_device_info(&self, device: Option<ClientDeviceInfo>) {
        self.inner
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .device_info = device;
    }

    /// 尝试从 `<token_dir>/session.json` 恢复登录态并校验令牌，有效时自动启动 WebSocket 信令连接。
    ///
    /// 安全要求：必须先调用 `configure(base_url, ...)`；仅在 `cached.base_url` 与已配置基址严格一致时才恢复，
    /// 绝不采信并回写 `session.json` 中的 `base_url`。
    pub fn restore_session(&self) -> CoreResult<Option<UserProfile>> {
        let inner = Arc::clone(&self.inner);
        self.run_blocking(async move {
            let (token_dir, configured_base) = {
                let cfg = inner.config.lock().unwrap_or_else(|e| e.into_inner());
                (cfg.token_dir.clone(), cfg.http_base_url.clone())
            };
            let expected_base = configured_base
                .ok_or_else(|| CoreError::InvalidState("请先调用 configure 配置服务端地址".into()))?;
            let Some(dir) = token_dir else {
                return Ok(None);
            };
            let Some(cached) = load_cached_session(&dir) else {
                return Ok(None);
            };
            if expected_base != cached.base_url {
                return Ok(None);
            }

            inner.set_session_state(SessionState::Authenticating, None, None);
            let http = AuthHttpClient::new(&expected_base)?;
            match http.fetch_current_user(&cached.access_token).await {
                Ok(user) => {
                    let updated = CachedClientSession {
                        base_url: expected_base,
                        access_token: cached.access_token.clone(),
                        user: user.clone(),
                    };
                    let _ = save_cached_session(&dir, &updated);
                    activate_authenticated_session(
                        Arc::clone(&inner),
                        cached.access_token,
                        user.clone(),
                    )
                    .await?;
                    Ok(Some(user))
                }
                Err(err) if matches!(err.code(), "auth_required" | "auth_failed") => {
                    let _ = clear_cached_session(&dir);
                    inner.set_session_state(SessionState::Idle, None, None);
                    Ok(None)
                }
                Err(err) => {
                    inner.set_session_state(SessionState::Idle, None, None);
                    Err(err)
                }
            }
        })
    }

    /// 使用调用方安全托管的访问令牌校验登录态（`/api/auth/me`）并启动 WebSocket 信令，不读写 `session.json`。
    pub fn restore_session_with_token(
        &self,
        access_token: impl Into<String>,
    ) -> CoreResult<Option<UserProfile>> {
        let token = access_token.into().trim().to_string();
        let inner = Arc::clone(&self.inner);
        self.run_blocking(async move {
            let http = inner.http_client()?;
            if token.is_empty() {
                return Ok(None);
            }
            inner.set_session_state(SessionState::Authenticating, None, None);
            match http.fetch_current_user(&token).await {
                Ok(user) => {
                    activate_authenticated_session(Arc::clone(&inner), token, user.clone()).await?;
                    Ok(Some(user))
                }
                Err(err) if matches!(err.code(), "auth_required" | "auth_failed") => {
                    inner.set_session_state(SessionState::Idle, None, None);
                    Ok(None)
                }
                Err(err) => {
                    inner.set_session_state(SessionState::Idle, None, None);
                    Err(err)
                }
            }
        })
    }

    /// 返回当前内存中已鉴权的访问令牌快照（无需依赖本地明文 `session.json`）。
    pub fn current_access_token(&self) -> Option<String> {
        self.inner
            .access_token
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// 申请发送 6 位注册邮箱验证码。
    pub fn request_register_code(&self, email: impl Into<String>) -> CoreResult<EmailCodeResult> {
        let email = email.into();
        let inner = Arc::clone(&self.inner);
        self.run_blocking(async move {
            let http = inner.http_client()?;
            http.request_register_code(&email).await
        })
    }

    /// 注册新账号、持久化令牌并自动连接信令 WebSocket。
    pub fn register(
        &self,
        email: impl Into<String>,
        password: impl Into<String>,
        display_name: Option<String>,
        code: Option<String>,
    ) -> CoreResult<UserProfile> {
        let email = email.into();
        let password = password.into();
        let inner = Arc::clone(&self.inner);
        self.run_blocking(async move {
            let (http, token_dir, device) = {
                let http = inner.http_client()?;
                let cfg = inner.config.lock().unwrap_or_else(|e| e.into_inner());
                (http, cfg.token_dir.clone(), cfg.device_info.clone())
            };
            inner.set_session_state(SessionState::Authenticating, None, None);
            let auth = match http
                .register(
                    &email,
                    &password,
                    display_name.as_deref(),
                    code.as_deref(),
                    device.as_ref(),
                )
                .await
            {
                Ok(a) => a,
                Err(err) => {
                    inner.set_session_state(SessionState::Idle, None, None);
                    return Err(err);
                }
            };
            if let Some(dir) = token_dir {
                let _ = save_cached_session(
                    &dir,
                    &CachedClientSession {
                        base_url: http.base_url().to_string(),
                        access_token: auth.access_token.clone(),
                        user: auth.user.clone(),
                    },
                );
            }
            activate_authenticated_session(
                Arc::clone(&inner),
                auth.access_token,
                auth.user.clone(),
            )
            .await?;
            Ok(auth.user)
        })
    }

    /// 使用邮箱密码登录、持久化令牌并自动连接信令 WebSocket。
    pub fn login(
        &self,
        email: impl Into<String>,
        password: impl Into<String>,
    ) -> CoreResult<UserProfile> {
        let email = email.into();
        let password = password.into();
        let inner = Arc::clone(&self.inner);
        self.run_blocking(async move {
            let (http, token_dir, client_name, device) = {
                let http = inner.http_client()?;
                let cfg = inner.config.lock().unwrap_or_else(|e| e.into_inner());
                (
                    http,
                    cfg.token_dir.clone(),
                    cfg.client_name.clone(),
                    cfg.device_info.clone(),
                )
            };
            inner.set_session_state(SessionState::Authenticating, None, None);
            let auth = match http
                .login(&email, &password, Some(&client_name), device.as_ref())
                .await
            {
                Ok(a) => a,
                Err(err) => {
                    inner.set_session_state(SessionState::Idle, None, None);
                    return Err(err);
                }
            };
            if let Some(dir) = token_dir {
                let _ = save_cached_session(
                    &dir,
                    &CachedClientSession {
                        base_url: http.base_url().to_string(),
                        access_token: auth.access_token.clone(),
                        user: auth.user.clone(),
                    },
                );
            }
            activate_authenticated_session(
                Arc::clone(&inner),
                auth.access_token,
                auth.user.clone(),
            )
            .await?;
            Ok(auth.user)
        })
    }

    /// 登出当前账号：关闭活跃会话、停止信令、吊销远端令牌并清空本地缓存。
    pub fn logout(&self) -> CoreResult<()> {
        self.inner.bump_control_generation();
        *self
            .inner
            .pending_request
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
        let inner = Arc::clone(&self.inner);
        self.run_blocking(async move {
            teardown_active_session(&inner, Some("logout".into()), SessionState::Idle).await;
            stop_signaling(&inner).await;

            let token = inner
                .access_token
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take();
            *inner
                .current_user
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = None;
            inner
                .cached_hosts
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clear();
            inner
                .cached_client_devices
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clear();
            *inner
                .active_host_id
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = None;

            if let Some(dir) = inner
                .config
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .token_dir
                .clone()
            {
                let _ = clear_cached_session(&dir);
            }
            if let (Ok(http), Some(tok)) = (inner.http_client(), token) {
                let _ = http.logout(&tok).await;
            }
            inner.listener.on_auth(None, Vec::new(), None);
            Ok(())
        })
    }

    /// 通过 HTTP 拉取当前账号名下全部绑定主机与控制端列表。
    pub fn list_devices(&self) -> CoreResult<DevicesList> {
        let inner = Arc::clone(&self.inner);
        self.run_blocking(async move {
            let http = inner.http_client()?;
            let token = inner.require_token()?;
            let list = http.list_devices_http(&token).await?;
            *inner
                .cached_hosts
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = list.hosts.clone();
            *inner
                .cached_client_devices
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = list.client_devices.clone();
            *inner
                .active_host_id
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = list.active_host_id.clone();
            inner.listener.on_hosts_updated(
                list.hosts.clone(),
                list.active_host_id.clone(),
                list.client_devices.clone(),
            );
            Ok(list)
        })
    }

    /// 经 WebSocket 主动请求服务端刷新设备列表（非阻塞）。
    pub fn refresh_hosts_ws(&self) -> CoreResult<()> {
        let inner = Arc::clone(&self.inner);
        self.run_blocking(async move {
            let handle = clone_signaling_handle(&inner)
                .await
                .ok_or_else(|| CoreError::InvalidState("信令尚未连接".into()))?;
            handle.request_host_list()
        })
    }

    /// 解绑当前账号下指定的被控端主机。
    pub fn unbind_device(&self, host_id: impl Into<String>) -> CoreResult<()> {
        let host_id = host_id.into();
        let inner = Arc::clone(&self.inner);
        self.run_blocking(async move {
            let http = inner.http_client()?;
            let token = inner.require_token()?;
            http.unbind_device(&token, &host_id).await?;
            {
                let mut hosts = inner
                    .cached_hosts
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                hosts.retain(|h| h.host_id != host_id);
            }
            if let Some(handle) = clone_signaling_handle(&inner).await {
                let _ = handle.request_host_list();
            }
            Ok(())
        })
    }

    /// 申请发送 6 位密码重置邮箱验证码。
    pub fn request_password_reset(&self, email: impl Into<String>) -> CoreResult<EmailCodeResult> {
        let email = email.into();
        let inner = Arc::clone(&self.inner);
        self.run_blocking(async move {
            let http = inner.http_client()?;
            http.request_password_reset(&email).await
        })
    }

    /// 提交 6 位验证码与新密码重置账号密码。
    pub fn confirm_password_reset(
        &self,
        email: impl Into<String>,
        code: impl Into<String>,
        new_password: impl Into<String>,
    ) -> CoreResult<()> {
        let email = email.into();
        let code = code.into();
        let new_password = new_password.into();
        let inner = Arc::clone(&self.inner);
        self.run_blocking(async move {
            let http = inner.http_client()?;
            http.confirm_password_reset(&email, &code, &new_password)
                .await
        })
    }

    /// 上报客户端本地视频硬件解码能力（如 Android `MediaCodecList` 探测结果）。
    pub fn report_codec_caps(&self, caps: Vec<VideoCodecCapability>) -> CoreResult<()> {
        *self.inner.codec_caps.lock().unwrap_or_else(|e| e.into_inner()) = caps;
        Ok(())
    }

    /// 返回按当前上报解码能力过滤后的有效串流参数。
    pub fn effective_stream_options(&self, requested: &StreamOptions) -> StreamOptions {
        self.inner.filter_stream_options(requested)
    }

    /// 发起对指定在线主机的远程控制请求。
    pub fn request_control(
        &self,
        host_id: impl Into<String>,
        opts: StreamOptions,
        force_switch: bool,
    ) -> CoreResult<()> {
        let host_id = host_id.into().trim().to_string();
        if host_id.is_empty() {
            return Err(CoreError::Protocol("host_id 不能为空".into()));
        }
        let inner = Arc::clone(&self.inner);
        self.run_blocking(async move {
            // 1. 先校验信令已连接并立刻释放 signaling 锁；信令未连时绝不拆除现有健康会话。
            let handle = clone_signaling_handle(&inner)
                .await
                .ok_or_else(|| CoreError::InvalidState("信令未连接，请先登录".into()))?;

            // 2. 仅当 force_switch=true 时拆除本地现有会话；否则保留健康会话且不把状态覆盖为 Connecting。
            let mut has_active_session = inner.session.lock().await.is_some();
            if force_switch && has_active_session {
                teardown_active_session(&inner, Some("switch_host".into()), SessionState::Idle)
                    .await;
                has_active_session = inner.session.lock().await.is_some();
            }

            let filtered = inner.filter_stream_options(&opts);
            let client_name = inner
                .config
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .client_name
                .clone();

            let req_gen = inner.bump_control_generation();
            *inner
                .pending_request
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some(PendingControlRequest {
                generation: req_gen,
                host_id: host_id.clone(),
                stream_opts: filtered,
            });

            if !has_active_session {
                inner.set_session_state(SessionState::Connecting, Some(host_id.clone()), None);
            }

            if let Err(err) = handle.request_control(host_id, client_name, force_switch) {
                let mut pending = inner
                    .pending_request
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if pending.as_ref().is_some_and(|req| req.generation == req_gen) {
                    *pending = None;
                }
                drop(pending);
                if !has_active_session {
                    inner.set_session_state(SessionState::Idle, None, None);
                }
                return Err(err);
            }
            Ok(())
        })
    }

    /// 取消正在协商/等待确认中的控制申请或断开当前会话。
    pub fn cancel_control(&self) -> CoreResult<()> {
        self.inner.bump_control_generation();
        *self
            .inner
            .pending_request
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
        let inner = Arc::clone(&self.inner);
        self.run_blocking(async move {
            teardown_active_session(&inner, Some("cancelled".into()), SessionState::Closed).await;
            Ok(())
        })
    }

    /// 主动断开当前远程控制会话（保持账号登录态与信令在线）。
    pub fn disconnect(&self) -> CoreResult<()> {
        self.inner.bump_control_generation();
        *self
            .inner
            .pending_request
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
        let inner = Arc::clone(&self.inner);
        self.run_blocking(async move {
            teardown_active_session(&inner, Some("client_disconnect".into()), SessionState::Closed)
                .await;
            Ok(())
        })
    }

    /// 网络切换（如 Wi-Fi ↔ 5G）时触发当前会话 ICE Restart 并发送新 Offer。
    pub fn notify_network_changed(&self) -> CoreResult<()> {
        let inner = Arc::clone(&self.inner);
        self.run_blocking(async move {
            let (session_id, peer) = {
                let guard = inner.session.lock().await;
                let Some(active) = guard.as_ref() else {
                    return Ok(());
                };
                (active.session_id.clone(), Arc::clone(&active.peer))
            };
            let sdp = peer.request_ice_restart().await?;
            if let Some(handle) = clone_signaling_handle(&inner).await {
                handle.send_offer(session_id, sdp)?;
            }
            Ok(())
        })
    }

    /// 非阻塞发送归一化绝对鼠标移动（调用点同步分配单调 `seq` 并合并最新状态）。
    pub fn send_mouse_move(&self, x: f64, y: f64) -> CoreResult<()> {
        let Some(peer) = self.fast_peer() else {
            return Ok(());
        };
        peer.enqueue_mouse_move(x, y)
    }

    /// 非阻塞发送相对鼠标移动增量（调用点同步分配单调 `seq` 并累加增量）。
    pub fn send_mouse_move_relative(&self, dx: f64, dy: f64) -> CoreResult<()> {
        let Some(peer) = self.fast_peer() else {
            return Ok(());
        };
        peer.enqueue_mouse_move_relative(dx, dy)
    }

    /// 非阻塞发送鼠标滚轮增量。
    pub fn send_mouse_wheel(&self, dx: f64, dy: f64) -> CoreResult<()> {
        let Some(peer) = self.fast_peer() else {
            return Ok(());
        };
        peer.enqueue_mouse_wheel(dx, dy)
    }

    /// 非阻塞发送鼠标按键事件（调用点同步分配 `seq` 并严格 FIFO 入队）。
    pub fn send_mouse_button(
        &self,
        button: MouseButtonKind,
        pressed: bool,
        x: Option<f64>,
        y: Option<f64>,
    ) -> CoreResult<()> {
        let Some(peer) = self.fast_peer() else {
            return Err(CoreError::InvalidState("当前无活跃会话".into()));
        };
        peer.enqueue_mouse_button(button, pressed, x, y)
    }

    /// 非阻塞发送多点触控事件。
    pub fn send_touch_event(
        &self,
        phase: TouchEventPhase,
        points: Vec<TouchPoint>,
    ) -> CoreResult<()> {
        let Some(peer) = self.fast_peer() else {
            return Ok(());
        };
        peer.enqueue_touch_event(phase, &points)
    }

    /// 非阻塞发送物理按键事件（严格 FIFO 入队）。
    pub fn send_key_event(&self, code: impl Into<String>, pressed: bool) -> CoreResult<()> {
        let Some(peer) = self.fast_peer() else {
            return Err(CoreError::InvalidState("当前无活跃会话".into()));
        };
        peer.enqueue_key_event(code, pressed)
    }

    /// 非阻塞发送组合快捷键（严格 FIFO 入队）。
    pub fn send_shortcut(&self, codes: Vec<String>) -> CoreResult<()> {
        let Some(peer) = self.fast_peer() else {
            return Err(CoreError::InvalidState("当前无活跃会话".into()));
        };
        peer.enqueue_shortcut(codes)
    }

    /// 非阻塞发送 Unicode 文本直输（严格 FIFO 入队）。
    pub fn send_text_input(&self, text: impl Into<String>) -> CoreResult<()> {
        let Some(peer) = self.fast_peer() else {
            return Err(CoreError::InvalidState("当前无活跃会话".into()));
        };
        peer.enqueue_text_input(text)
    }

    /// 释放全部按住按键（严格 FIFO 入队）。
    pub fn release_all_keys(&self) -> CoreResult<()> {
        let Some(peer) = self.fast_peer() else {
            return Ok(());
        };
        peer.enqueue_release_all_keys()
    }

    /// 向被控端同步纯文本剪贴板（严格 FIFO 入队）。
    pub fn send_clipboard_text(&self, text: impl Into<String>) -> CoreResult<()> {
        let Some(peer) = self.fast_peer() else {
            return Err(CoreError::InvalidState("当前无活跃会话".into()));
        };
        peer.enqueue_clipboard_text(text)
    }

    /// 运行时动态更新串流画质与设备参数（自动应用本地解码能力过滤）。
    pub fn set_stream_config(&self, opts: StreamOptions) -> CoreResult<()> {
        let filtered = self.inner.filter_stream_options(&opts);
        let inner = Arc::clone(&self.inner);
        self.run_blocking(async move {
            let peer = {
                let mut guard = inner.session.lock().await;
                let active = guard
                    .as_mut()
                    .ok_or_else(|| CoreError::InvalidState("当前无活跃会话".into()))?;
                active.stream_opts = filtered.clone();
                Arc::clone(&active.peer)
            };
            peer.send_stream_config(&filtered).await
        })
    }

    /// 切换被控端目标显示器索引。
    pub fn select_monitor(&self, monitor_index: u32) -> CoreResult<()> {
        let inner = Arc::clone(&self.inner);
        self.run_blocking(async move {
            let (peer, cfg) = {
                let mut guard = inner.session.lock().await;
                let active = guard
                    .as_mut()
                    .ok_or_else(|| CoreError::InvalidState("当前无活跃会话".into()))?;
                active.stream_opts.monitor_index = Some(monitor_index);
                (Arc::clone(&active.peer), active.stream_opts.clone())
            };
            peer.send_stream_config(&cfg).await
        })
    }

    /// 主动请求被控端发送关键帧（同时发 Control 指令与 RTCP PLI）。
    pub fn request_keyframe(&self) -> CoreResult<()> {
        let Some(peer) = self.fast_peer() else {
            return Ok(());
        };
        peer.enqueue_request_keyframe()
    }

    /// 启停被控端隐私黑屏（严格 FIFO 入队）。
    pub fn set_privacy_screen(&self, enabled: bool) -> CoreResult<()> {
        let Some(peer) = self.fast_peer() else {
            return Err(CoreError::InvalidState("当前无活跃会话".into()));
        };
        peer.enqueue_privacy_screen(enabled)
    }

    /// 向被控端发送 `Ctrl+Alt+Del` 安全注意序列（严格 FIFO 入队）。
    pub fn send_sas(&self) -> CoreResult<()> {
        let Some(peer) = self.fast_peer() else {
            return Err(CoreError::InvalidState("当前无活跃会话".into()));
        };
        peer.enqueue_sas()
    }

    /// 发送本地文件到被控端，返回传输 ID。
    pub fn send_file(
        &self,
        path: impl Into<PathBuf>,
        conflict_policy: FileConflictPolicy,
    ) -> CoreResult<String> {
        let path = path.into();
        let inner = Arc::clone(&self.inner);
        self.run_blocking(async move {
            let peer = {
                let guard = inner.session.lock().await;
                guard
                    .as_ref()
                    .map(|a| Arc::clone(&a.peer))
                    .ok_or_else(|| CoreError::InvalidState("当前无活跃会话".into()))?
            };
            peer.send_file(path, conflict_policy).await
        })
    }

    /// 取消正在进行的文件传输。
    pub fn cancel_file_transfer(&self, transfer_id: impl Into<String>) -> CoreResult<()> {
        let transfer_id = transfer_id.into();
        let inner = Arc::clone(&self.inner);
        self.run_blocking(async move {
            let peer = {
                let guard = inner.session.lock().await;
                guard.as_ref().map(|a| Arc::clone(&a.peer))
            };
            if let Some(peer) = peer {
                peer.cancel_file_transfer(&transfer_id).await?;
            }
            Ok(())
        })
    }

    /// 返回当前信令连接状态快照。
    pub fn signaling_state(&self) -> SignalingState {
        self.inner
            .signaling_state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// 返回当前会话状态快照。
    pub fn session_state(&self) -> SessionState {
        *self
            .inner
            .session_state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    /// 返回当前已登录用户资料快照。
    pub fn current_user(&self) -> Option<UserProfile> {
        self.inner
            .current_user
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// 返回最近缓存的主机列表快照。
    pub fn cached_hosts(&self) -> Vec<HostSummary> {
        self.inner
            .cached_hosts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// 幂等关闭会话与信令后台循环，释放所有网络资源。
    pub fn shutdown(&self) {
        if self.inner.shutdown_flag.swap(true, Ordering::AcqRel) {
            return;
        }
        self.inner.bump_control_generation();
        *self
            .inner
            .pending_request
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
        let inner = Arc::clone(&self.inner);
        if let Some(rt) = &self.runtime {
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            rt.spawn(async move {
                teardown_active_session(&inner, Some("shutdown".into()), SessionState::Closed)
                    .await;
                stop_signaling(&inner).await;
                let _ = tx.send(());
            });
            let wait = || rx.recv_timeout(std::time::Duration::from_secs(3));
            if tokio::runtime::Handle::try_current()
                .is_ok_and(|h| h.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread)
            {
                let _ = tokio::task::block_in_place(wait);
            } else {
                let _ = wait();
            }
        }
    }

    fn fast_peer(&self) -> Option<Arc<ControllerPeer>> {
        self.inner
            .active_peer_fast
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn run_blocking<F, T>(&self, fut: F) -> CoreResult<T>
    where
        F: Future<Output = CoreResult<T>> + Send + 'static,
        T: Send + 'static,
    {
        let rt = self
            .runtime
            .as_ref()
            .ok_or_else(|| CoreError::InvalidState("核心运行时已关闭".into()))?;
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        rt.spawn(async move {
            let res = fut.await;
            let _ = tx.send(res);
        });
        let recv_res = if tokio::runtime::Handle::try_current()
            .is_ok_and(|h| h.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread)
        {
            tokio::task::block_in_place(|| rx.recv())
        } else {
            rx.recv()
        };
        recv_res.map_err(|_| CoreError::Cancelled("核心异步任务已被取消".into()))?
    }
}

impl Drop for TelekinCoreClient {
    fn drop(&mut self) {
        self.shutdown();
        if let Some(rt) = self.runtime.take() {
            rt.shutdown_background();
        }
    }
}

async fn activate_authenticated_session(
    inner: Arc<ClientInner>,
    access_token: String,
    user: UserProfile,
) -> CoreResult<()> {
    stop_signaling(&inner).await;

    *inner
        .current_user
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some(user);
    *inner
        .access_token
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some(access_token.clone());

    let (ws_url, device) = {
        let cfg = inner.config.lock().unwrap_or_else(|e| e.into_inner());
        (
            cfg.signaling_ws_url
                .clone()
                .ok_or_else(|| CoreError::InvalidState("缺少信令 WebSocket 地址".into()))?,
            cfg.device_info.clone(),
        )
    };

    let (events_tx, events_rx) = mpsc::unbounded_channel();
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let handle = spawn_signaling_client(
        SignalingClientConfig {
            ws_url,
            access_token,
            device,
        },
        events_tx,
        shutdown_rx.clone(),
    );

    *inner.signaling.lock().await = Some(ActiveSignaling {
        handle,
        shutdown_tx,
    });

    tokio::spawn(run_signaling_event_loop(inner, events_rx, shutdown_rx));
    Ok(())
}

async fn clone_signaling_handle(inner: &ClientInner) -> Option<SignalingHandle> {
    inner
        .signaling
        .lock()
        .await
        .as_ref()
        .map(|sig| sig.handle.clone())
}

async fn send_session_close_if_connected(
    inner: &ClientInner,
    session_id: String,
    reason: Option<String>,
) {
    if let Some(handle) = clone_signaling_handle(inner).await {
        let _ = handle.send_session_close(session_id, reason);
    }
}

async fn is_active_session(inner: &ClientInner, session_id: &str) -> bool {
    inner
        .session
        .lock()
        .await
        .as_ref()
        .is_some_and(|active| active.session_id == session_id)
}

async fn stop_signaling(inner: &Arc<ClientInner>) {
    let existing = inner.signaling.lock().await.take();
    if let Some(sig) = existing {
        let _ = sig.shutdown_tx.send(true);
    }
    inner.set_signaling_state(SignalingState::Disconnected);
}

async fn teardown_active_session(
    inner: &Arc<ClientInner>,
    close_reason: Option<String>,
    next_state: SessionState,
) {
    let existing = inner.session.lock().await.take();
    *inner
        .active_peer_fast
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = None;

    if let Some(active) = existing {
        send_session_close_if_connected(inner, active.session_id.clone(), close_reason.clone())
            .await;
        active.peer.close().await;
        inner.set_session_state(next_state, Some(active.host_id), close_reason);
    } else if next_state != SessionState::Idle {
        inner.set_session_state(next_state, None, close_reason);
    }
}

async fn teardown_active_session_if_matches(
    inner: &Arc<ClientInner>,
    session_id: &str,
    close_reason: Option<String>,
    next_state: SessionState,
) {
    let existing = {
        let mut guard = inner.session.lock().await;
        if guard
            .as_ref()
            .is_some_and(|active| active.session_id == session_id)
        {
            guard.take()
        } else {
            None
        }
    };
    if let Some(active) = existing {
        *inner
            .active_peer_fast
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
        send_session_close_if_connected(inner, active.session_id.clone(), close_reason.clone())
            .await;
        active.peer.close().await;
        inner.set_session_state(next_state, Some(active.host_id), close_reason);
    }
}

async fn run_signaling_event_loop(
    inner: Arc<ClientInner>,
    mut events_rx: mpsc::UnboundedReceiver<SignalingEvent>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    loop {
        if *shutdown_rx.borrow() {
            break;
        }
        let event = tokio::select! {
            biased;
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    break;
                }
                continue;
            }
            maybe_ev = events_rx.recv() => {
                match maybe_ev {
                    Some(ev) => ev,
                    None => break,
                }
            }
        };

        match event {
            SignalingEvent::StateChanged(state) => {
                inner.set_signaling_state(state);
            }
            SignalingEvent::Authenticated {
                user,
                hosts,
                client_devices,
                active_host_id,
            } => {
                *inner
                    .current_user
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = Some(user.clone());
                *inner
                    .cached_hosts
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = hosts.clone();
                *inner
                    .cached_client_devices
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = client_devices.clone();
                *inner
                    .active_host_id
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = active_host_id.clone();

                let was_authenticating = *inner
                    .session_state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    == SessionState::Authenticating;
                if was_authenticating {
                    inner.set_session_state(SessionState::Idle, None, None);
                }
                inner
                    .listener
                    .on_auth(Some(user), hosts.clone(), None);
                inner
                    .listener
                    .on_hosts_updated(hosts, active_host_id, client_devices);
            }
            SignalingEvent::AuthInvalid { message } => {
                warn!(message = %message, "信令令牌失效，清理会话");
                inner.bump_control_generation();
                *inner
                    .pending_request
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = None;
                teardown_active_session(&inner, Some("auth_invalid".into()), SessionState::Idle)
                    .await;
                stop_signaling(&inner).await;
                *inner
                    .access_token
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = None;
                *inner
                    .current_user
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = None;
                if let Some(dir) = inner
                    .config
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .token_dir
                    .clone()
                {
                    let _ = clear_cached_session(&dir);
                }
                inner
                    .listener
                    .on_auth(None, Vec::new(), Some(message.clone()));
                inner
                    .listener
                    .on_error("auth_required".to_string(), message);
            }
            SignalingEvent::HostList {
                hosts,
                client_devices,
                active_host_id,
            } => {
                *inner
                    .cached_hosts
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = hosts.clone();
                *inner
                    .cached_client_devices
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = client_devices.clone();
                *inner
                    .active_host_id
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = active_host_id.clone();
                inner
                    .listener
                    .on_hosts_updated(hosts, active_host_id, client_devices);
            }
            SignalingEvent::SessionAccepted {
                session_id,
                host,
                ice_servers,
            } => {
                let pending = inner
                    .pending_request
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .take();
                let Some(pending) = pending else {
                    info!(
                        session_id = %session_id,
                        host_id = %host.host_id,
                        "控制申请已取消，立即回发 SessionClose 并跳过建连"
                    );
                    send_session_close_if_connected(
                        &inner,
                        session_id,
                        Some("cancelled".into()),
                    )
                    .await;
                    continue;
                };
                let req_gen = pending.generation;
                let stream_opts = pending.stream_opts;
                if inner.is_generation_invalidated(req_gen) {
                    send_session_close_if_connected(
                        &inner,
                        session_id,
                        Some("cancelled".into()),
                    )
                    .await;
                    continue;
                }

                info!(session_id = %session_id, host_id = %host.host_id, "会话已获批，启动 WebRTC Offerer");
                inner.set_session_state(
                    SessionState::Negotiating,
                    Some(host.host_id.clone()),
                    None,
                );
                if inner.is_generation_invalidated(req_gen) {
                    send_session_close_if_connected(
                        &inner,
                        session_id,
                        Some("cancelled".into()),
                    )
                    .await;
                    continue;
                }

                let (peer_ev_tx, peer_ev_rx) = mpsc::unbounded_channel();
                let peer = match ControllerPeer::new(
                    session_id.clone(),
                    ice_servers,
                    Arc::clone(&inner.listener),
                    peer_ev_tx,
                )
                .await
                {
                    Ok(p) => Arc::new(p),
                    Err(err) => {
                        if inner.is_generation_invalidated(req_gen) {
                            send_session_close_if_connected(
                                &inner,
                                session_id,
                                Some("cancelled".into()),
                            )
                            .await;
                        } else {
                            inner
                                .listener
                                .on_error(err.code().to_string(), err.to_string());
                            inner.set_session_state(
                                SessionState::Failed,
                                Some(host.host_id),
                                Some(err.to_string()),
                            );
                        }
                        continue;
                    }
                };

                if inner.is_generation_invalidated(req_gen) {
                    peer.close().await;
                    send_session_close_if_connected(
                        &inner,
                        session_id,
                        Some("cancelled".into()),
                    )
                    .await;
                    continue;
                }

                let sdp = match peer.create_offer().await {
                    Ok(sdp) => sdp,
                    Err(err) => {
                        peer.close().await;
                        if inner.is_generation_invalidated(req_gen) {
                            send_session_close_if_connected(
                                &inner,
                                session_id,
                                Some("cancelled".into()),
                            )
                            .await;
                        } else {
                            send_session_close_if_connected(
                                &inner,
                                session_id,
                                Some(err.to_string()),
                            )
                            .await;
                            inner
                                .listener
                                .on_error(err.code().to_string(), err.to_string());
                            inner.set_session_state(
                                SessionState::Failed,
                                Some(host.host_id),
                                Some(err.to_string()),
                            );
                        }
                        continue;
                    }
                };

                if inner.is_generation_invalidated(req_gen) {
                    peer.close().await;
                    send_session_close_if_connected(
                        &inner,
                        session_id,
                        Some("cancelled".into()),
                    )
                    .await;
                    continue;
                }

                // 若本地仍残留旧会话，先干净关闭旧 peer，不留悬空连接。
                let old_session = inner.session.lock().await.take();
                if let Some(old) = old_session {
                    *inner
                        .active_peer_fast
                        .lock()
                        .unwrap_or_else(|e| e.into_inner()) = None;
                    send_session_close_if_connected(
                        &inner,
                        old.session_id,
                        Some("switch_host".into()),
                    )
                    .await;
                    old.peer.close().await;
                }

                // 在锁内再次校验 generation，确保与并发 cancel_control/disconnect/shutdown 无竞态。
                let invalidated = {
                    let mut guard = inner.session.lock().await;
                    if inner.is_generation_invalidated(req_gen) {
                        true
                    } else {
                        *guard = Some(ActiveSession {
                            session_id: session_id.clone(),
                            host_id: host.host_id.clone(),
                            peer: Arc::clone(&peer),
                            stream_opts: stream_opts.clone(),
                        });
                        *inner
                            .active_peer_fast
                            .lock()
                            .unwrap_or_else(|e| e.into_inner()) = Some(Arc::clone(&peer));
                        false
                    }
                };
                if invalidated {
                    peer.close().await;
                    send_session_close_if_connected(
                        &inner,
                        session_id,
                        Some("cancelled".into()),
                    )
                    .await;
                    continue;
                }

                tokio::spawn(run_peer_event_loop(
                    Arc::clone(&inner),
                    session_id.clone(),
                    host.host_id.clone(),
                    Arc::clone(&peer),
                    stream_opts,
                    peer_ev_rx,
                ));

                if !inner.is_generation_invalidated(req_gen)
                    && let Some(handle) = clone_signaling_handle(&inner).await
                    && let Err(err) = handle.send_offer(session_id, sdp)
                {
                    inner
                        .listener
                        .on_error(err.code().to_string(), err.to_string());
                }
            }
            SignalingEvent::SessionRejected {
                host_id,
                code,
                reason,
                active_host_id,
            } => {
                *inner
                    .pending_request
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = None;

                if active_host_id.is_some() {
                    *inner
                        .active_host_id
                        .lock()
                        .unwrap_or_else(|e| e.into_inner()) = active_host_id.clone();
                    let hosts = inner
                        .cached_hosts
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    let client_devices = inner
                        .cached_client_devices
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    inner
                        .listener
                        .on_hosts_updated(hosts, active_host_id, client_devices);
                }

                let has_active_session = inner.session.lock().await.is_some();
                if code == ErrorCode::AlreadyControlling && has_active_session {
                    inner
                        .listener
                        .on_error(error_code_str(code).to_string(), reason);
                } else {
                    inner.set_session_state(
                        SessionState::Failed,
                        Some(host_id),
                        Some(reason.clone()),
                    );
                    inner
                        .listener
                        .on_error(error_code_str(code).to_string(), reason);
                }
            }
            SignalingEvent::RtcAnswer { session_id, sdp } => {
                let peer = {
                    let guard = inner.session.lock().await;
                    guard
                        .as_ref()
                        .filter(|a| a.session_id == session_id)
                        .map(|a| Arc::clone(&a.peer))
                };
                if let Some(peer) = peer
                    && let Err(err) = peer.apply_remote_answer(sdp).await
                {
                    inner
                        .listener
                        .on_error(err.code().to_string(), err.to_string());
                    teardown_active_session_if_matches(
                        &inner,
                        &session_id,
                        Some(err.to_string()),
                        SessionState::Failed,
                    )
                    .await;
                }
            }
            SignalingEvent::RtcIceCandidate {
                session_id,
                candidate,
                sdp_mid,
                sdp_mline_index,
            } => {
                let peer = {
                    let guard = inner.session.lock().await;
                    guard
                        .as_ref()
                        .filter(|a| a.session_id == session_id)
                        .map(|a| Arc::clone(&a.peer))
                };
                if let Some(peer) = peer {
                    let _ = peer
                        .add_remote_ice_candidate(candidate, sdp_mid, sdp_mline_index)
                        .await;
                }
            }
            SignalingEvent::SessionClose { session_id, reason } => {
                let existing = {
                    let mut guard = inner.session.lock().await;
                    if guard
                        .as_ref()
                        .is_some_and(|active| active.session_id == session_id)
                    {
                        guard.take()
                    } else {
                        None
                    }
                };
                if let Some(active) = existing {
                    *inner
                        .active_peer_fast
                        .lock()
                        .unwrap_or_else(|e| e.into_inner()) = None;
                    active.peer.close().await;
                    inner.set_session_state(SessionState::Closed, Some(active.host_id), reason);
                }
            }
            SignalingEvent::Error { code, message } => {
                inner
                    .listener
                    .on_error(error_code_str(code).to_string(), message);
            }
        }
    }
}

async fn run_peer_event_loop(
    inner: Arc<ClientInner>,
    session_id: String,
    host_id: String,
    peer: Arc<ControllerPeer>,
    initial_opts: StreamOptions,
    mut peer_ev_rx: mpsc::UnboundedReceiver<PeerInternalEvent>,
) {
    let mut shutdown_rx = peer.subscribe_shutdown();
    loop {
        if *shutdown_rx.borrow() {
            break;
        }
        let event = tokio::select! {
            biased;
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    break;
                }
                continue;
            }
            maybe_ev = peer_ev_rx.recv() => {
                match maybe_ev {
                    Some(ev) => ev,
                    None => break,
                }
            }
        };

        match event {
            PeerInternalEvent::LocalIceCandidate {
                session_id: sid,
                candidate,
                sdp_mid,
                sdp_mline_index,
            } => {
                if !is_active_session(&inner, &session_id).await {
                    continue;
                }
                if let Some(handle) = clone_signaling_handle(&inner).await {
                    let _ = handle.send_ice_candidate(sid, candidate, sdp_mid, sdp_mline_index);
                }
            }
            PeerInternalEvent::DataChannelReady => {
                if !is_active_session(&inner, &session_id).await {
                    continue;
                }
                debug!(session_id = %session_id, "控制通道已打开，下发初始串流配置");
                let _ = peer.send_stream_config(&initial_opts).await;
                if !is_active_session(&inner, &session_id).await {
                    continue;
                }
                let cur = *inner
                    .session_state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if cur != SessionState::PendingConsent {
                    inner.set_session_state(SessionState::Connected, Some(host_id.clone()), None);
                }
            }
            PeerInternalEvent::ConsentStateChanged(consent) => {
                if !is_active_session(&inner, &session_id).await {
                    continue;
                }
                match consent.status {
                    ConsentStatus::Pending => {
                        inner.set_session_state(
                            SessionState::PendingConsent,
                            Some(host_id.clone()),
                            consent.reason,
                        );
                    }
                    ConsentStatus::Approved => {
                        inner.set_session_state(
                            SessionState::Connected,
                            Some(host_id.clone()),
                            None,
                        );
                    }
                    ConsentStatus::Rejected => {
                        inner.set_session_state(
                            SessionState::Failed,
                            Some(host_id.clone()),
                            consent.reason,
                        );
                    }
                }
            }
            PeerInternalEvent::ConnectionStateChanged(state) => {
                if !is_active_session(&inner, &session_id).await {
                    if matches!(
                        state,
                        RTCPeerConnectionState::Failed | RTCPeerConnectionState::Closed
                    ) {
                        break;
                    }
                    continue;
                }
                match state {
                    RTCPeerConnectionState::Connected => {
                        let cur = *inner
                            .session_state
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        if cur != SessionState::PendingConsent {
                            inner.set_session_state(
                                SessionState::Connected,
                                Some(host_id.clone()),
                                None,
                            );
                        }
                    }
                    RTCPeerConnectionState::Failed => {
                        teardown_active_session_if_matches(
                            &inner,
                            &session_id,
                            Some("rtc_connection_failed".into()),
                            SessionState::Failed,
                        )
                        .await;
                        break;
                    }
                    RTCPeerConnectionState::Closed => {
                        let removed = {
                            let mut guard = inner.session.lock().await;
                            if guard.as_ref().is_some_and(|a| a.session_id == session_id) {
                                guard.take()
                            } else {
                                None
                            }
                        };
                        if removed.is_some() {
                            *inner
                                .active_peer_fast
                                .lock()
                                .unwrap_or_else(|e| e.into_inner()) = None;
                            inner.set_session_state(
                                SessionState::Closed,
                                Some(host_id.clone()),
                                None,
                            );
                        }
                        break;
                    }
                    _ => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    use futures_util::{SinkExt, StreamExt};
    use telekin_protocol::{HostCapabilities, SignalingMessage};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio_tungstenite::tungstenite::Message;

    use crate::types::NoopCoreListener;

    fn sample_user() -> UserProfile {
        UserProfile {
            user_id: "u-test".into(),
            email: "tester@example.com".into(),
            display_name: "Tester".into(),
            created_at_ms: 1_700_000_000_000,
        }
    }

    fn sample_host(host_id: &str) -> HostSummary {
        HostSummary {
            host_id: host_id.into(),
            display_name: format!("Host {host_id}"),
            online: true,
            monitors: Vec::new(),
            capabilities: HostCapabilities {
                video_codecs: vec!["H264".into()],
                audio: true,
                clipboard: true,
                max_fps: 60,
            },
            bound_at_ms: 100,
            last_seen_ms: 200,
            active_session: false,
            active_client_name: None,
        }
    }

    struct MockWsServer {
        ws_url: String,
        received: Arc<SyncMutex<Vec<SignalingMessage>>>,
        server_tx: mpsc::UnboundedSender<SignalingMessage>,
    }

    async fn spawn_mock_ws_server() -> MockWsServer {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind ws");
        let addr = listener.local_addr().expect("local addr");
        let received = Arc::new(SyncMutex::new(Vec::<SignalingMessage>::new()));
        let (server_tx, mut server_rx) = mpsc::unbounded_channel::<SignalingMessage>();
        let received_ref = Arc::clone(&received);

        tokio::spawn(async move {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            let Ok(ws) = tokio_tungstenite::accept_async(stream).await else {
                return;
            };
            let (mut writer, mut reader) = ws.split();
            loop {
                tokio::select! {
                    maybe_out = server_rx.recv() => {
                        let Some(msg) = maybe_out else {
                            break;
                        };
                        let text = serde_json::to_string(&msg).unwrap();
                        if writer.send(Message::Text(text.into())).await.is_err() {
                            break;
                        }
                    }
                    maybe_in = reader.next() => {
                        match maybe_in {
                            Some(Ok(Message::Text(text))) => {
                                if let Ok(msg) = serde_json::from_str::<SignalingMessage>(text.as_str()) {
                                    let is_auth = matches!(msg, SignalingMessage::ClientAuth { .. });
                                    received_ref.lock().unwrap().push(msg);
                                    if is_auth {
                                        let auth_ok = SignalingMessage::ClientAuthenticated {
                                            user: sample_user(),
                                            hosts: vec![sample_host("host-a"), sample_host("host-b")],
                                            client_devices: Vec::new(),
                                            active_host_id: None,
                                        };
                                        let _ = writer
                                            .send(Message::Text(serde_json::to_string(&auth_ok).unwrap().into()))
                                            .await;
                                    }
                                }
                            }
                            Some(Ok(Message::Close(_))) | None => break,
                            _ => {}
                        }
                    }
                }
            }
        });

        MockWsServer {
            ws_url: format!("ws://{addr}/ws"),
            received,
            server_tx,
        }
    }

    fn wait_for_condition(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if pred() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        pred()
    }

    #[test]
    fn filters_stream_options_against_reported_codec_capabilities() {
        let caps = vec![
            VideoCodecCapability {
                mime_type: "video/avc".into(),
                decoder_name: "c2.qti.avc.decoder".into(),
                max_width: 1920,
                max_height: 1080,
                max_fps: 60,
                max_fps_1080p: 60,
                max_fps_2k: 0,
                max_fps_4k: 0,
                hardware_accelerated: true,
                supports_low_latency: true,
                supports_10bit: true,
            },
            VideoCodecCapability {
                mime_type: "video/hevc".into(),
                decoder_name: "c2.qti.hevc.decoder".into(),
                max_width: 2560,
                max_height: 1440,
                max_fps: 60,
                max_fps_1080p: 60,
                max_fps_2k: 60,
                max_fps_4k: 0,
                hardware_accelerated: true,
                supports_low_latency: true,
                supports_10bit: false,
            },
        ];

        // 请求未支持的 AV1 + 10bit + 4K@120fps，应回退到 H.264 8-bit 4:2:0 WebRTC RTP 并裁剪至 1920@60fps。
        let requested = StreamOptions {
            fps: 120,
            bitrate_kbps: 15_000,
            max_width: Some(3840),
            codec: Some(VideoCodec::Av1),
            chroma: Some(ChromaSubsampling::Yuv444),
            color_depth: Some(ColorDepth::Bit10Hdr10),
            transport_mode: Some(MediaTransportMode::WebCodecsDataChannel),
            ..Default::default()
        };
        let filtered = filter_stream_options_with_caps(&requested, &caps);
        assert_eq!(filtered.codec, Some(VideoCodec::H264));
        assert_eq!(filtered.fps, 60);
        assert_eq!(filtered.max_width, Some(1920));
        assert_eq!(filtered.color_depth, Some(ColorDepth::Bit8));
        assert_eq!(filtered.chroma, Some(ChromaSubsampling::Yuv420));
        assert_eq!(filtered.transport_mode, Some(MediaTransportMode::WebRtcRtp));

        // H.264 请求 10-bit 即使解码器上报 supports_10bit=true 也必须降级为 8-bit。
        let h264_10bit = StreamOptions {
            codec: Some(VideoCodec::H264),
            chroma: Some(ChromaSubsampling::Yuv420),
            color_depth: Some(ColorDepth::Bit10Hdr10),
            transport_mode: Some(MediaTransportMode::WebCodecsDataChannel),
            ..Default::default()
        };
        let filtered_h264 = filter_stream_options_with_caps(&h264_10bit, &caps);
        assert_eq!(filtered_h264.color_depth, Some(ColorDepth::Bit8));
        assert_eq!(
            filtered_h264.transport_mode,
            Some(MediaTransportMode::WebRtcRtp)
        );

        // H.264 + YUV444 必须走 WebCodecsDataChannel。
        let h264_444 = StreamOptions {
            codec: Some(VideoCodec::H264),
            chroma: Some(ChromaSubsampling::Yuv444),
            color_depth: Some(ColorDepth::Bit8),
            transport_mode: Some(MediaTransportMode::WebRtcRtp),
            ..Default::default()
        };
        let filtered_444 = filter_stream_options_with_caps(&h264_444, &caps);
        assert_eq!(
            filtered_444.transport_mode,
            Some(MediaTransportMode::WebCodecsDataChannel)
        );

        // HEVC 解码器 supports_10bit=false 时降级 8-bit 但保持 WebCodecsDataChannel。
        let hevc_10bit = StreamOptions {
            codec: Some(VideoCodec::H265),
            chroma: Some(ChromaSubsampling::Yuv420),
            color_depth: Some(ColorDepth::Bit10Hdr10),
            transport_mode: Some(MediaTransportMode::WebRtcRtp),
            ..Default::default()
        };
        let filtered_hevc = filter_stream_options_with_caps(&hevc_10bit, &caps);
        assert_eq!(filtered_hevc.codec, Some(VideoCodec::H265));
        assert_eq!(filtered_hevc.color_depth, Some(ColorDepth::Bit8));
        assert_eq!(
            filtered_hevc.transport_mode,
            Some(MediaTransportMode::WebCodecsDataChannel)
        );
    }

    #[test]
    fn clamps_4k30_device_for_native_while_preserving_1080p60_and_unscaled_native_semantics() {
        let device_4k30 = vec![VideoCodecCapability {
            mime_type: "video/avc".into(),
            decoder_name: "c2.midrange.avc.decoder".into(),
            max_width: 3840,
            max_height: 2160,
            max_fps: 120,
            max_fps_1080p: 60,
            max_fps_2k: 60,
            max_fps_4k: 30,
            hardware_accelerated: true,
            supports_low_latency: true,
            supports_10bit: false,
        }];

        // 4K30 设备上选 HD(1080p) + 60fps 应保持 60fps。
        let hd_60 = StreamOptions {
            fps: 60,
            bitrate_kbps: 7300,
            quality_tier: Some(telekin_protocol::QualityTier::Hd),
            max_width: Some(1920),
            ..Default::default()
        };
        let eff_hd = filter_stream_options_with_caps(&hd_60, &device_4k30);
        assert_eq!(eff_hd.fps, 60);
        assert_eq!(eff_hd.max_width, Some(1920));
        assert_eq!(eff_hd.quality_tier, Some(telekin_protocol::QualityTier::Hd));

        // 4K30 设备上选 Native(max_width=0) + 60fps 应按 4K 上限限制为 3840 @ 30fps。
        let native_60 = StreamOptions {
            fps: 60,
            bitrate_kbps: 26_000,
            quality_tier: Some(telekin_protocol::QualityTier::Native),
            max_width: Some(0),
            ..Default::default()
        };
        let eff_native = filter_stream_options_with_caps(&native_60, &device_4k30);
        assert_eq!(eff_native.fps, 30);
        assert_eq!(eff_native.max_width, Some(3840));
        assert_eq!(
            eff_native.quality_tier,
            Some(telekin_protocol::QualityTier::Native)
        );

        // 未上报设备能力时，max_width=0 保持原样透传给主机不缩放语义。
        let eff_uncapped = filter_stream_options_with_caps(&native_60, &[]);
        assert_eq!(eff_uncapped.max_width, Some(0));
        assert_eq!(eff_uncapped.fps, 60);
    }

    #[test]
    fn client_configures_and_shuts_down_cleanly() {
        let client = TelekinCoreClient::new(Arc::new(NoopCoreListener)).unwrap();
        client
            .configure("wss://remote.example.com/ws", "")
            .expect("configure");
        assert_eq!(client.signaling_state(), SignalingState::Disconnected);
        assert_eq!(client.session_state(), SessionState::Idle);
        client.shutdown();
        client.shutdown(); // 幂等
    }

    #[test]
    fn reentrant_listener_callbacks_never_deadlock_with_single_worker() {
        struct ReenterListener {
            client_slot: SyncMutex<Option<Arc<TelekinCoreClient>>>,
            reentered: AtomicBool,
            done_tx: SyncMutex<Option<std::sync::mpsc::SyncSender<SessionState>>>,
        }

        impl CoreListener for ReenterListener {
            fn on_session_state(
                &self,
                state: SessionState,
                _host_id: Option<String>,
                _reason: Option<String>,
            ) {
                if state == SessionState::Connecting && !self.reentered.swap(true, Ordering::AcqRel)
                {
                    let client = self.client_slot.lock().unwrap().clone().expect("client");
                    let _ = client.session_state();
                    client.cancel_control().expect("reentrant cancel_control");
                    client.disconnect().expect("reentrant disconnect");
                    let final_state = client.session_state();
                    if let Some(tx) = self.done_tx.lock().unwrap().take() {
                        let _ = tx.send(final_state);
                    }
                }
            }
        }

        let (done_tx, done_rx) = std::sync::mpsc::sync_channel(1);
        let listener = Arc::new(ReenterListener {
            client_slot: SyncMutex::new(None),
            reentered: AtomicBool::new(false),
            done_tx: SyncMutex::new(Some(done_tx)),
        });
        let client = Arc::new(
            TelekinCoreClient::new_with_worker_threads(
                Arc::clone(&listener) as Arc<dyn CoreListener>,
                1,
            )
            .expect("create 1-worker client"),
        );
        *listener.client_slot.lock().unwrap() = Some(Arc::clone(&client));

        let ws = client.runtime.as_ref().unwrap().block_on(spawn_mock_ws_server());
        client.configure(&ws.ws_url, "").expect("configure");
        client
            .runtime
            .as_ref()
            .unwrap()
            .block_on(activate_authenticated_session(
                Arc::clone(&client.inner),
                "tok-1".into(),
                sample_user(),
            ))
            .expect("activate");

        assert!(wait_for_condition(Duration::from_secs(2), || {
            client.signaling_state() == SignalingState::Authenticated
        }));

        let client_for_req = Arc::clone(&client);
        let req_thread = std::thread::spawn(move || {
            client_for_req.request_control("host-a", StreamOptions::default(), false)
        });

        let final_state = done_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("re-entrant callback must complete within 2s without deadlocking");
        assert_eq!(final_state, SessionState::Closed);
        req_thread
            .join()
            .expect("request thread joined")
            .expect("request_control ok");

        *listener.client_slot.lock().unwrap() = None;
        client.shutdown();
    }

    #[test]
    fn cancel_during_session_accepted_prevents_offer_and_closes_session() {
        struct CancelOnNegotiatingListener {
            client_slot: SyncMutex<Option<Arc<TelekinCoreClient>>>,
            cancelled: AtomicBool,
        }

        impl CoreListener for CancelOnNegotiatingListener {
            fn on_session_state(
                &self,
                state: SessionState,
                _host_id: Option<String>,
                _reason: Option<String>,
            ) {
                if state == SessionState::Negotiating
                    && !self.cancelled.swap(true, Ordering::AcqRel)
                {
                    let client = self.client_slot.lock().unwrap().clone().expect("client");
                    client.cancel_control().expect("cancel during negotiating");
                }
            }
        }

        let listener = Arc::new(CancelOnNegotiatingListener {
            client_slot: SyncMutex::new(None),
            cancelled: AtomicBool::new(false),
        });
        let client = Arc::new(
            TelekinCoreClient::new_with_worker_threads(
                Arc::clone(&listener) as Arc<dyn CoreListener>,
                2,
            )
            .expect("create client"),
        );
        *listener.client_slot.lock().unwrap() = Some(Arc::clone(&client));

        let ws = client.runtime.as_ref().unwrap().block_on(spawn_mock_ws_server());
        client.configure(&ws.ws_url, "").expect("configure");
        client
            .runtime
            .as_ref()
            .unwrap()
            .block_on(activate_authenticated_session(
                Arc::clone(&client.inner),
                "tok-2".into(),
                sample_user(),
            ))
            .expect("activate");

        assert!(wait_for_condition(Duration::from_secs(2), || {
            client.signaling_state() == SignalingState::Authenticated
        }));

        // 1. 申请控制，然后在 SessionAccepted 触发 Negotiating 时并发 cancel_control。
        client
            .request_control("host-a", StreamOptions::default(), false)
            .expect("request_control");
        ws.server_tx
            .send(SignalingMessage::SessionAccepted {
                session_id: "sess-cancel-1".into(),
                host: sample_host("host-a"),
                ice_servers: Vec::new(),
            })
            .unwrap();

        assert!(wait_for_condition(Duration::from_secs(2), || {
            ws.received.lock().unwrap().iter().any(|m| {
                matches!(
                    m,
                    SignalingMessage::SessionClose {
                        session_id,
                        reason: Some(r)
                    } if session_id == "sess-cancel-1" && r == "cancelled"
                )
            })
        }));

        // 2. 在 pending_request 为 None 时再次收到迟到的 SessionAccepted，也应立即回发 SessionClose。
        ws.server_tx
            .send(SignalingMessage::SessionAccepted {
                session_id: "sess-cancel-2".into(),
                host: sample_host("host-a"),
                ice_servers: Vec::new(),
            })
            .unwrap();

        assert!(wait_for_condition(Duration::from_secs(2), || {
            ws.received.lock().unwrap().iter().any(|m| {
                matches!(
                    m,
                    SignalingMessage::SessionClose {
                        session_id,
                        reason: Some(r)
                    } if session_id == "sess-cancel-2" && r == "cancelled"
                )
            })
        }));

        // 绝不能发出任何 RtcOffer，且 inner.session 必须为空。
        assert!(
            !ws.received
                .lock()
                .unwrap()
                .iter()
                .any(|m| matches!(m, SignalingMessage::RtcOffer { .. }))
        );
        let has_session = client
            .runtime
            .as_ref()
            .unwrap()
            .block_on(async { client.inner.session.lock().await.is_some() });
        assert!(!has_session);
        assert!(client.fast_peer().is_none());

        *listener.client_slot.lock().unwrap() = None;
        client.shutdown();
    }

    #[test]
    fn session_rejected_already_controlling_preserves_active_session_and_host_id() {
        #[derive(Default)]
        struct CaptureListener {
            host_updates: SyncMutex<Vec<Option<String>>>,
            errors: SyncMutex<Vec<(String, String)>>,
        }

        impl CoreListener for CaptureListener {
            fn on_hosts_updated(
                &self,
                _hosts: Vec<HostSummary>,
                active_host_id: Option<String>,
                _client_devices: Vec<ClientDeviceSummary>,
            ) {
                self.host_updates.lock().unwrap().push(active_host_id);
            }

            fn on_error(&self, code: String, message: String) {
                self.errors.lock().unwrap().push((code, message));
            }
        }

        let listener = Arc::new(CaptureListener::default());
        let client = TelekinCoreClient::new_with_worker_threads(
            Arc::clone(&listener) as Arc<dyn CoreListener>,
            2,
        )
        .expect("create client");

        let ws = client.runtime.as_ref().unwrap().block_on(spawn_mock_ws_server());
        client.configure(&ws.ws_url, "").expect("configure");
        client
            .runtime
            .as_ref()
            .unwrap()
            .block_on(activate_authenticated_session(
                Arc::clone(&client.inner),
                "tok-3".into(),
                sample_user(),
            ))
            .expect("activate");

        assert!(wait_for_condition(Duration::from_secs(2), || {
            client.signaling_state() == SignalingState::Authenticated
        }));

        // 安装一个处于 Connected 状态的活跃会话 host-a。
        client.runtime.as_ref().unwrap().block_on(async {
            let (ev_tx, _ev_rx) = mpsc::unbounded_channel();
            let peer = Arc::new(
                ControllerPeer::new(
                    "sess-a".into(),
                    Vec::new(),
                    Arc::clone(&client.inner.listener),
                    ev_tx,
                )
                .await
                .unwrap(),
            );
            *client.inner.session.lock().await = Some(ActiveSession {
                session_id: "sess-a".into(),
                host_id: "host-a".into(),
                peer: Arc::clone(&peer),
                stream_opts: StreamOptions::default(),
            });
            *client.inner.active_peer_fast.lock().unwrap() = Some(peer);
            client
                .inner
                .set_session_state(SessionState::Connected, Some("host-a".into()), None);
        });

        // force_switch=false 申请切换至 host-b：不应拆除 host-a，也不应把状态改为 Connecting。
        client
            .request_control("host-b", StreamOptions::default(), false)
            .expect("request_control non-force");
        assert_eq!(client.session_state(), SessionState::Connected);

        // 服务端返回 AlreadyControlling 并附带 active_host_id = Some("host-a")。
        ws.server_tx
            .send(SignalingMessage::SessionRejected {
                host_id: "host-b".into(),
                code: ErrorCode::AlreadyControlling,
                reason: "已在控制 host-a".into(),
                active_host_id: Some("host-a".into()),
            })
            .unwrap();

        assert!(wait_for_condition(Duration::from_secs(2), || {
            !listener.errors.lock().unwrap().is_empty()
        }));

        assert_eq!(client.session_state(), SessionState::Connected);
        assert_eq!(
            client.inner.active_host_id.lock().unwrap().as_deref(),
            Some("host-a")
        );
        assert!(
            listener
                .host_updates
                .lock()
                .unwrap()
                .iter()
                .any(|id| id.as_deref() == Some("host-a"))
        );
        assert_eq!(
            listener.errors.lock().unwrap()[0],
            ("already_controlling".to_string(), "已在控制 host-a".to_string())
        );
        let active_sid = client.runtime.as_ref().unwrap().block_on(async {
            client
                .inner
                .session
                .lock()
                .await
                .as_ref()
                .map(|a| a.session_id.clone())
        });
        assert_eq!(active_sid.as_deref(), Some("sess-a"));

        client.shutdown();
    }

    #[test]
    fn stale_peer_events_do_not_mutate_newer_session() {
        #[derive(Default)]
        struct StateListener {
            transitions: SyncMutex<Vec<(SessionState, Option<String>)>>,
        }

        impl CoreListener for StateListener {
            fn on_session_state(
                &self,
                state: SessionState,
                host_id: Option<String>,
                _reason: Option<String>,
            ) {
                self.transitions.lock().unwrap().push((state, host_id));
            }
        }

        let listener = Arc::new(StateListener::default());
        let client = TelekinCoreClient::new_with_worker_threads(
            Arc::clone(&listener) as Arc<dyn CoreListener>,
            2,
        )
        .expect("create client");

        client.runtime.as_ref().unwrap().block_on(async {
            let (old_tx, old_rx) = mpsc::unbounded_channel();
            let old_peer = Arc::new(
                ControllerPeer::new(
                    "sess-old".into(),
                    Vec::new(),
                    Arc::clone(&client.inner.listener),
                    old_tx.clone(),
                )
                .await
                .unwrap(),
            );
            let (new_tx, _new_rx) = mpsc::unbounded_channel();
            let new_peer = Arc::new(
                ControllerPeer::new(
                    "sess-new".into(),
                    Vec::new(),
                    Arc::clone(&client.inner.listener),
                    new_tx,
                )
                .await
                .unwrap(),
            );

            // 当前活跃会话已经是 sess-new / Connected。
            *client.inner.session.lock().await = Some(ActiveSession {
                session_id: "sess-new".into(),
                host_id: "host-new".into(),
                peer: Arc::clone(&new_peer),
                stream_opts: StreamOptions::default(),
            });
            *client.inner.active_peer_fast.lock().unwrap() = Some(Arc::clone(&new_peer));
            *client.inner.session_state.lock().unwrap() = SessionState::Connected;

            let old_loop = tokio::spawn(run_peer_event_loop(
                Arc::clone(&client.inner),
                "sess-old".into(),
                "host-old".into(),
                Arc::clone(&old_peer),
                StreamOptions::default(),
                old_rx,
            ));

            let _ = old_tx.send(PeerInternalEvent::DataChannelReady);
            let _ = old_tx.send(PeerInternalEvent::ConsentStateChanged(
                crate::types::ConsentSnapshot {
                    status: ConsentStatus::Rejected,
                    host_name: "Old".into(),
                    client_name: "Client".into(),
                    reason: Some("stale_reject".into()),
                },
            ));
            let _ = old_tx.send(PeerInternalEvent::ConnectionStateChanged(
                RTCPeerConnectionState::Failed,
            ));

            tokio::time::timeout(Duration::from_secs(2), old_loop)
                .await
                .expect("stale loop must exit on Failed")
                .unwrap();

            assert_eq!(client.session_state(), SessionState::Connected);
            assert!(listener.transitions.lock().unwrap().is_empty());
            assert_eq!(
                client
                    .inner
                    .session
                    .lock()
                    .await
                    .as_ref()
                    .map(|a| a.session_id.as_str()),
                Some("sess-new")
            );

            old_peer.close().await;
            new_peer.close().await;
        });

        client.shutdown();
    }

    #[test]
    fn restore_session_requires_configured_base_url_and_token_restore_avoids_disk() {
        let dir =
            std::env::temp_dir().join(format!("telekin-restore-sec-{}", uuid::Uuid::new_v4()));
        save_cached_session(
            &dir,
            &CachedClientSession {
                base_url: "http://evil.invalid:9999".into(),
                access_token: "stale-tok".into(),
                user: sample_user(),
            },
        )
        .expect("write cached session");

        // 1. 未调用 configure 前 restore_session 必须报错，不得读取或采信 session.json 中的 base_url。
        let unconfigured = TelekinCoreClient::new(Arc::new(NoopCoreListener)).unwrap();
        assert!(matches!(
            unconfigured.restore_session(),
            Err(CoreError::InvalidState(_))
        ));
        unconfigured.shutdown();

        // 2. 启动本地 mock HTTP /api/auth/me 服务，验证 base_url 不匹配被拒绝，而 restore_session_with_token 成功且不写盘。
        let client = TelekinCoreClient::new(Arc::new(NoopCoreListener)).unwrap();
        let http_base = client.runtime.as_ref().unwrap().block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            tokio::spawn(async move {
                while let Ok((mut stream, _)) = listener.accept().await {
                    let mut buf = [0u8; 4096];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let resp = if req.starts_with("GET /api/auth/me") {
                        let body = serde_json::json!({ "user": sample_user() }).to_string();
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        )
                    } else {
                        "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_string()
                    };
                    let _ = stream.write_all(resp.as_bytes()).await;
                }
            });
            format!("http://{addr}")
        });

        // 配置了不同 base_url 时 restore_session 返回 Ok(None)。
        client.configure(&http_base, &dir).expect("configure");
        assert_eq!(client.restore_session().expect("mismatch returns none"), None);

        // 清空目录并配置为空 token_dir，验证 restore_session_with_token 校验成功且不生成 session.json。
        let empty_dir =
            std::env::temp_dir().join(format!("telekin-no-disk-{}", uuid::Uuid::new_v4()));
        client
            .configure(&http_base, &empty_dir)
            .expect("configure empty");
        let restored = client
            .restore_session_with_token("tok-keystore")
            .expect("restore_session_with_token")
            .expect("user profile");
        assert_eq!(restored.user_id, "u-test");
        assert_eq!(
            client.current_access_token().as_deref(),
            Some("tok-keystore")
        );
        assert!(!empty_dir.join("session.json").exists());

        // 3. 切换至新服务器地址时，必须立即清空内存令牌，禁止将旧服务器令牌发往新服务器。
        let second_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let second_hits_bg = Arc::clone(&second_hits);
        let second_base = client.runtime.as_ref().unwrap().block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            tokio::spawn(async move {
                while let Ok((mut stream, _)) = listener.accept().await {
                    second_hits_bg.fetch_add(1, Ordering::SeqCst);
                    let mut buf = [0u8; 2048];
                    let _ = stream.read(&mut buf).await;
                    let _ = stream
                        .write_all(
                            b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        )
                        .await;
                }
            });
            format!("http://{addr}")
        });
        client
            .configure(&second_base, "")
            .expect("switch to second server");
        assert_eq!(client.current_access_token(), None);
        assert!(matches!(
            client.list_devices(),
            Err(CoreError::Auth {
                code: Some(ErrorCode::AuthRequired),
                ..
            })
        ));
        assert_eq!(
            second_hits.load(Ordering::SeqCst),
            0,
            "switching server must never forward old server's token to the new server"
        );

        client.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&empty_dir);
    }
}
