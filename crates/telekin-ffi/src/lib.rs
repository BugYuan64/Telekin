//! Telekin Android/Kotlin UniFFI FFI 绑定层 (`libtelekin_core.so`)。
//!
//! 职责：
//! - 使用 UniFFI 0.28 Proc-Macro API 将 `telekin-core` 的全部领域模型、回调监听器与
//!   `TelekinCoreClient` 同步门面安全导出至 Kotlin/JVM；
//! - 为所有 FFI 入口方法与跨语言回调套上 `std::panic::catch_unwind(AssertUnwindSafe(...))`，
//!   确保 Rust panic 或 Kotlin 异常绝不跨 FFI 边界展开；
//! - 严格限定移动端触控模式枚举仅包含 `Immersive` 与 `Trackpad`。

use std::any::Any;
use std::panic::{self, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use telekin_core_impl::{
    AudioOpusPacket, AudioProcessingMode, ChromaSubsampling, ClientDeviceInfo, ClientDeviceSummary,
    ClipboardSnapshot, ColorDepth, ConsentSnapshot, ConsentStatus, CoreError, CoreListener,
    CoreResult, CursorShapeKind, CursorSnapshot, DeviceKind, DeviceOs, DevicesList,
    EmailCodeResult, FileConflictPolicy, FileTransferSnapshot, FileTransferStatus,
    HostFeatureState, HostSummary, MediaTransportMode, MonitorInfo, MouseButtonKind, QualityTier,
    SessionState, SessionStats, SignalingState, StreamOptions, TelekinCoreClient, TouchMode,
    UserProfile, VideoAccessUnit, VideoCodec, VideoCodecCapability, VideoConfig,
    effective_bitrate_kbps, load_cached_session,
};
use telekin_protocol::PrivacyScreenMode;

uniffi::setup_scaffolding!();

// ============================================================================
// Panic-Safe FFI Boundary Helpers
// ============================================================================

fn panic_payload_to_string(payload: Box<dyn Any + Send>) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic payload".to_string()
    }
}

fn guard_ffi_result<T, F>(op: &'static str, f: F) -> Result<T, FfiError>
where
    F: FnOnce() -> Result<T, FfiError>,
{
    match panic::catch_unwind(AssertUnwindSafe(f)) {
        Ok(res) => res,
        Err(payload) => {
            let reason = panic_payload_to_string(payload);
            tracing::error!(
                op,
                reason = %reason,
                "FFI entry panicked; converted into FfiError::Failed"
            );
            Err(FfiError::Failed {
                code: "internal_panic".to_string(),
                detail: format!("{op} panicked: {reason}"),
            })
        }
    }
}

fn guard_core_result<T, F>(op: &'static str, f: F) -> Result<T, FfiError>
where
    F: FnOnce() -> CoreResult<T>,
{
    guard_ffi_result(op, || f().map_err(FfiError::from))
}

fn guard_ffi_value<T, F>(op: &'static str, fallback: T, f: F) -> T
where
    F: FnOnce() -> T,
{
    match panic::catch_unwind(AssertUnwindSafe(f)) {
        Ok(value) => value,
        Err(payload) => {
            let reason = panic_payload_to_string(payload);
            tracing::error!(
                op,
                reason = %reason,
                "Infallible FFI entry panicked; returning safe fallback"
            );
            fallback
        }
    }
}

// ============================================================================
// FFI Error Model
// ============================================================================

/// 跨 FFI 边界统一错误枚举，始终携带稳定机器可读 `code` 与可读描述 `detail`。
///
/// 注：字段命名为 `detail` 而非 `message`，以规避 UniFFI 0.28 Kotlin 绑定生成
/// `override val message` 时与构造器字段同名冲突的问题。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum FfiError {
    #[error("[{code}] {detail}")]
    Failed { code: String, detail: String },
}

impl From<CoreError> for FfiError {
    fn from(err: CoreError) -> Self {
        Self::Failed {
            code: err.code().to_string(),
            detail: err.to_string(),
        }
    }
}

// ============================================================================
// FFI Enum DTOs
// ============================================================================

/// WebSocket 信令连接状态枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiSignalingState {
    Disconnected,
    Connecting,
    Authenticated,
    Reconnecting,
    Error,
}

/// 远程控制会话状态机枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiSessionState {
    Idle,
    Authenticating,
    Connecting,
    PendingConsent,
    Negotiating,
    Connected,
    Failed,
    Closed,
}

/// 移动端触控交互模式（严格仅保留沉浸直点与触控板两种模式）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiTouchMode {
    Immersive,
    Trackpad,
}

/// 远端鼠标按键枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiMouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

/// 远端系统光标形态枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiCursorShape {
    Default,
    Pointer,
    Text,
    Move,
    Crosshair,
    NsResize,
    EwResize,
    NwseResize,
    NeswResize,
    Hidden,
}

/// 视频画质档位枚举（仅决定分辨率上限、基准码率与主机编码质量分级）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiQualityTier {
    Smooth,
    Hd,
    Qhd,
    Native,
}

/// 视频编解码器枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiVideoCodec {
    H264,
    H265,
    Av1,
}

/// 视频色度采样格式枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiChromaSubsampling {
    Yuv420,
    Yuv444,
}

/// 视频色彩位深与 HDR 模式枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiColorDepth {
    Bit8,
    Bit10Hdr10,
}

/// 远端音频回采与回声/响度处理模式枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiAudioProcessingMode {
    RawStereo,
    VoiceAec,
    NightNormalize,
}

/// 被控端本机接入同意状态枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiConsentStatus {
    Pending,
    Approved,
    Rejected,
    TimedOut,
}

/// 文件传输任务状态枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiFileTransferStatus {
    Offering,
    Transferring,
    Paused,
    Completed,
    Skipped,
    Cancelled,
    Error,
}

// ============================================================================
// FFI Record DTOs
// ============================================================================

/// 对外展示的用户账号资料。
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiUserProfile {
    pub user_id: String,
    pub email: String,
    pub display_name: String,
    pub created_at_ms: u64,
}

/// 被控端单个物理或虚拟显示器信息。
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiMonitorInfo {
    pub index: u32,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub left: i32,
    pub top: i32,
    pub primary: bool,
}

/// 绑定在当前账号下的被控端主机摘要。
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiHostSummary {
    pub host_id: String,
    pub display_name: String,
    pub online: bool,
    pub monitors: Vec<FfiMonitorInfo>,
    pub video_codecs: Vec<String>,
    pub audio_supported: bool,
    pub clipboard_supported: bool,
    pub max_fps: u32,
    pub bound_at_ms: u64,
    pub last_seen_ms: u64,
    pub active_session: bool,
    pub active_client_name: Option<String>,
}

/// 绑定在当前账号下的控制端设备摘要。
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiClientDeviceInfo {
    pub device_id: String,
    pub display_name: String,
    pub device_kind: String,
    pub os: String,
    pub online: bool,
    pub bound_at_ms: u64,
    pub last_seen_ms: u64,
    pub linked_host_id: Option<String>,
}

/// 登录或注册成功后的认证会话快照。
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiAuthSession {
    pub access_token: String,
    pub user: FfiUserProfile,
}

/// 邮箱验证码申请响应。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct FfiEmailCodeResult {
    pub cooldown_secs: u64,
    pub expires_in_secs: u64,
}

/// 当前账号下绑定的主机与控制端列表快照。
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiDevicesList {
    pub hosts: Vec<FfiHostSummary>,
    pub client_devices: Vec<FfiClientDeviceInfo>,
    pub active_host_id: Option<String>,
}

/// 移动端低延迟串流参数配置。
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiStreamOptions {
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub quality_tier: Option<FfiQualityTier>,
    pub max_width: Option<u32>,
    pub monitor_index: Option<u32>,
    pub audio_enabled: bool,
    pub codec: FfiVideoCodec,
    pub chroma: FfiChromaSubsampling,
    pub color_depth: FfiColorDepth,
    pub embed_cursor: bool,
    pub audio_processing_mode: FfiAudioProcessingMode,
    pub mute_host_audio: bool,
}

/// 视频硬解初始化参数快照（含最新原始 SPS/PPS NALU 字节）。
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiVideoConfig {
    pub codec: FfiVideoCodec,
    pub width: u32,
    pub height: u32,
    pub sps: Vec<u8>,
    pub pps: Vec<u8>,
    pub hdr10: bool,
    pub yuv444: bool,
}

/// 完整的 Annex-B 视频访问单元（Access Unit）。
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiVideoAu {
    pub data: Vec<u8>,
    pub pts_us: u64,
    pub keyframe: bool,
    pub codec: FfiVideoCodec,
    pub width: u32,
    pub height: u32,
}

/// 从 RTP 音轨提取的单个原始 Opus 音频包。
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiAudioOpus {
    pub data: Vec<u8>,
    pub pts_us: u64,
    pub sample_rate: u32,
    pub channels: u8,
}

/// Android `MediaCodecList` 探测上报的本地视频解码器能力描述。
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiVideoCodecCap {
    pub mime_type: String,
    pub decoder_name: String,
    pub max_width: u32,
    pub max_height: u32,
    pub max_fps: u32,
    pub max_fps_1080p: u32,
    pub max_fps_2k: u32,
    pub max_fps_4k: u32,
    pub hardware_accelerated: bool,
    pub supports_low_latency: bool,
    pub supports_10bit: bool,
}

/// 远端系统光标归一化位置、形态与可见性快照。
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct FfiCursorState {
    pub x: f64,
    pub y: f64,
    pub shape: FfiCursorShape,
    pub visible: bool,
}

/// 被控端发来的剪贴板同步内容。
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiClipboardPayload {
    pub text: String,
    pub html: Option<String>,
    pub image_png_base64: Option<String>,
}

/// 被控端本机接入同意状态快照。
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiConsentState {
    pub status: FfiConsentStatus,
    pub host_name: String,
    pub client_name: String,
    pub reason: Option<String>,
}

/// 被控端高级能力与实时运行状态快照。
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiHostFeatureState {
    pub privacy_screen: String,
    pub privacy_supported: bool,
    pub sas_supported: bool,
    pub active_transport: String,
    pub capture_pixel_format: Option<String>,
    pub input_backend: Option<String>,
    pub primary_gpu: Option<String>,
}

/// 单个文件传输任务进度快照。
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiFileTransferSnapshot {
    pub transfer_id: String,
    pub file_name: String,
    pub file_size: u64,
    pub bytes_sent: u64,
    pub status: FfiFileTransferStatus,
    pub error: Option<String>,
}

/// 实时连接与媒体质量统计快照。
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiSessionStats {
    pub rtt_ms: Option<u32>,
    pub video_fps: u32,
    pub video_width: u32,
    pub video_height: u32,
    pub bitrate_kbps: u32,
    pub packets_lost: u64,
    pub ice_path: String,
    pub capture_fps: f32,
    pub encode_fps: f32,
    pub encoder: String,
    pub audio_active: bool,
}

// ============================================================================
// Domain <-> FFI Conversions
// ============================================================================

fn split_signaling_state(state: SignalingState) -> (FfiSignalingState, Option<String>) {
    match state {
        SignalingState::Disconnected => (FfiSignalingState::Disconnected, None),
        SignalingState::Connecting => (FfiSignalingState::Connecting, None),
        SignalingState::Authenticated => (FfiSignalingState::Authenticated, None),
        SignalingState::Reconnecting => (FfiSignalingState::Reconnecting, None),
        SignalingState::Error(detail) => (FfiSignalingState::Error, Some(detail)),
    }
}

impl From<SessionState> for FfiSessionState {
    fn from(state: SessionState) -> Self {
        match state {
            SessionState::Idle => Self::Idle,
            SessionState::Authenticating => Self::Authenticating,
            SessionState::Connecting => Self::Connecting,
            SessionState::PendingConsent => Self::PendingConsent,
            SessionState::Negotiating => Self::Negotiating,
            SessionState::Connected => Self::Connected,
            SessionState::Failed => Self::Failed,
            SessionState::Closed => Self::Closed,
        }
    }
}

impl From<TouchMode> for FfiTouchMode {
    fn from(mode: TouchMode) -> Self {
        match mode {
            TouchMode::Immersive => Self::Immersive,
            TouchMode::Trackpad => Self::Trackpad,
        }
    }
}

impl From<FfiTouchMode> for TouchMode {
    fn from(mode: FfiTouchMode) -> Self {
        match mode {
            FfiTouchMode::Immersive => Self::Immersive,
            FfiTouchMode::Trackpad => Self::Trackpad,
        }
    }
}

impl From<FfiMouseButton> for MouseButtonKind {
    fn from(button: FfiMouseButton) -> Self {
        match button {
            FfiMouseButton::Left => Self::Left,
            FfiMouseButton::Right => Self::Right,
            FfiMouseButton::Middle => Self::Middle,
            FfiMouseButton::Back => Self::Back,
            FfiMouseButton::Forward => Self::Forward,
        }
    }
}

impl From<MouseButtonKind> for FfiMouseButton {
    fn from(button: MouseButtonKind) -> Self {
        match button {
            MouseButtonKind::Left => Self::Left,
            MouseButtonKind::Right => Self::Right,
            MouseButtonKind::Middle => Self::Middle,
            MouseButtonKind::Back => Self::Back,
            MouseButtonKind::Forward => Self::Forward,
        }
    }
}

impl From<CursorShapeKind> for FfiCursorShape {
    fn from(shape: CursorShapeKind) -> Self {
        match shape {
            CursorShapeKind::Default => Self::Default,
            CursorShapeKind::Pointer => Self::Pointer,
            CursorShapeKind::Text => Self::Text,
            CursorShapeKind::Move => Self::Move,
            CursorShapeKind::Crosshair => Self::Crosshair,
            CursorShapeKind::NsResize => Self::NsResize,
            CursorShapeKind::EwResize => Self::EwResize,
            CursorShapeKind::NwseResize => Self::NwseResize,
            CursorShapeKind::NeswResize => Self::NeswResize,
            CursorShapeKind::Hidden => Self::Hidden,
            CursorShapeKind::Wait | CursorShapeKind::Progress | CursorShapeKind::NotAllowed => {
                Self::Default
            }
        }
    }
}

impl From<QualityTier> for FfiQualityTier {
    fn from(tier: QualityTier) -> Self {
        match tier {
            QualityTier::Smooth => Self::Smooth,
            QualityTier::Hd => Self::Hd,
            QualityTier::Qhd => Self::Qhd,
            QualityTier::Native => Self::Native,
        }
    }
}

impl From<FfiQualityTier> for QualityTier {
    fn from(tier: FfiQualityTier) -> Self {
        match tier {
            FfiQualityTier::Smooth => Self::Smooth,
            FfiQualityTier::Hd => Self::Hd,
            FfiQualityTier::Qhd => Self::Qhd,
            FfiQualityTier::Native => Self::Native,
        }
    }
}

impl From<VideoCodec> for FfiVideoCodec {
    fn from(codec: VideoCodec) -> Self {
        match codec {
            VideoCodec::H264 => Self::H264,
            VideoCodec::H265 => Self::H265,
            VideoCodec::Av1 => Self::Av1,
        }
    }
}

impl From<FfiVideoCodec> for VideoCodec {
    fn from(codec: FfiVideoCodec) -> Self {
        match codec {
            FfiVideoCodec::H264 => Self::H264,
            FfiVideoCodec::H265 => Self::H265,
            FfiVideoCodec::Av1 => Self::Av1,
        }
    }
}

impl From<ChromaSubsampling> for FfiChromaSubsampling {
    fn from(chroma: ChromaSubsampling) -> Self {
        match chroma {
            ChromaSubsampling::Yuv420 => Self::Yuv420,
            ChromaSubsampling::Yuv444 => Self::Yuv444,
        }
    }
}

impl From<FfiChromaSubsampling> for ChromaSubsampling {
    fn from(chroma: FfiChromaSubsampling) -> Self {
        match chroma {
            FfiChromaSubsampling::Yuv420 => Self::Yuv420,
            FfiChromaSubsampling::Yuv444 => Self::Yuv444,
        }
    }
}

impl From<ColorDepth> for FfiColorDepth {
    fn from(depth: ColorDepth) -> Self {
        match depth {
            ColorDepth::Bit8 => Self::Bit8,
            ColorDepth::Bit10Hdr10 => Self::Bit10Hdr10,
        }
    }
}

impl From<FfiColorDepth> for ColorDepth {
    fn from(depth: FfiColorDepth) -> Self {
        match depth {
            FfiColorDepth::Bit8 => Self::Bit8,
            FfiColorDepth::Bit10Hdr10 => Self::Bit10Hdr10,
        }
    }
}

impl From<AudioProcessingMode> for FfiAudioProcessingMode {
    fn from(mode: AudioProcessingMode) -> Self {
        match mode {
            AudioProcessingMode::RawStereo => Self::RawStereo,
            AudioProcessingMode::VoiceAec => Self::VoiceAec,
            AudioProcessingMode::NightNormalize => Self::NightNormalize,
        }
    }
}

impl From<FfiAudioProcessingMode> for AudioProcessingMode {
    fn from(mode: FfiAudioProcessingMode) -> Self {
        match mode {
            FfiAudioProcessingMode::RawStereo => Self::RawStereo,
            FfiAudioProcessingMode::VoiceAec => Self::VoiceAec,
            FfiAudioProcessingMode::NightNormalize => Self::NightNormalize,
        }
    }
}

impl From<FileTransferStatus> for FfiFileTransferStatus {
    fn from(status: FileTransferStatus) -> Self {
        match status {
            FileTransferStatus::Offering => Self::Offering,
            FileTransferStatus::Transferring => Self::Transferring,
            FileTransferStatus::Paused => Self::Paused,
            FileTransferStatus::Completed => Self::Completed,
            FileTransferStatus::Skipped => Self::Skipped,
            FileTransferStatus::Cancelled => Self::Cancelled,
            FileTransferStatus::Error => Self::Error,
        }
    }
}

impl From<UserProfile> for FfiUserProfile {
    fn from(user: UserProfile) -> Self {
        Self {
            user_id: user.user_id,
            email: user.email,
            display_name: user.display_name,
            created_at_ms: user.created_at_ms,
        }
    }
}

impl From<MonitorInfo> for FfiMonitorInfo {
    fn from(mon: MonitorInfo) -> Self {
        Self {
            index: mon.index,
            name: mon.name,
            width: mon.width,
            height: mon.height,
            left: mon.left,
            top: mon.top,
            primary: mon.primary,
        }
    }
}

impl From<HostSummary> for FfiHostSummary {
    fn from(host: HostSummary) -> Self {
        Self {
            host_id: host.host_id,
            display_name: host.display_name,
            online: host.online,
            monitors: host.monitors.into_iter().map(FfiMonitorInfo::from).collect(),
            video_codecs: host.capabilities.video_codecs,
            audio_supported: host.capabilities.audio,
            clipboard_supported: host.capabilities.clipboard,
            max_fps: host.capabilities.max_fps,
            bound_at_ms: host.bound_at_ms,
            last_seen_ms: host.last_seen_ms,
            active_session: host.active_session,
            active_client_name: host.active_client_name,
        }
    }
}

fn device_kind_str(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Desktop => "desktop",
        DeviceKind::Mobile => "mobile",
        DeviceKind::Tablet => "tablet",
    }
}

fn device_os_str(os: DeviceOs) -> &'static str {
    match os {
        DeviceOs::Windows => "windows",
        DeviceOs::Macos => "macos",
        DeviceOs::Linux => "linux",
        DeviceOs::Android => "android",
        DeviceOs::Ios => "ios",
        DeviceOs::Web => "web",
    }
}

impl From<ClientDeviceSummary> for FfiClientDeviceInfo {
    fn from(dev: ClientDeviceSummary) -> Self {
        Self {
            device_id: dev.device_id,
            display_name: dev.display_name,
            device_kind: device_kind_str(dev.device_kind).to_string(),
            os: device_os_str(dev.os).to_string(),
            online: dev.online,
            bound_at_ms: dev.bound_at_ms,
            last_seen_ms: dev.last_seen_ms,
            linked_host_id: dev.linked_host_id,
        }
    }
}

impl From<EmailCodeResult> for FfiEmailCodeResult {
    fn from(res: EmailCodeResult) -> Self {
        Self {
            cooldown_secs: res.cooldown_secs,
            expires_in_secs: res.expires_in_secs,
        }
    }
}

impl From<DevicesList> for FfiDevicesList {
    fn from(list: DevicesList) -> Self {
        Self {
            hosts: list.hosts.into_iter().map(FfiHostSummary::from).collect(),
            client_devices: list
                .client_devices
                .into_iter()
                .map(FfiClientDeviceInfo::from)
                .collect(),
            active_host_id: list.active_host_id,
        }
    }
}

impl From<StreamOptions> for FfiStreamOptions {
    fn from(opts: StreamOptions) -> Self {
        Self {
            fps: opts.fps,
            bitrate_kbps: opts.bitrate_kbps,
            quality_tier: opts.quality_tier.map(FfiQualityTier::from),
            max_width: opts.max_width,
            monitor_index: opts.monitor_index,
            audio_enabled: opts.audio_enabled.unwrap_or(true),
            codec: opts.codec.unwrap_or(VideoCodec::H264).into(),
            chroma: opts.chroma.unwrap_or(ChromaSubsampling::Yuv420).into(),
            color_depth: opts.color_depth.unwrap_or(ColorDepth::Bit8).into(),
            embed_cursor: opts.embed_cursor.unwrap_or(false),
            audio_processing_mode: opts
                .audio_processing_mode
                .unwrap_or(AudioProcessingMode::RawStereo)
                .into(),
            mute_host_audio: opts.mute_host_audio.unwrap_or(false),
        }
    }
}

impl From<FfiStreamOptions> for StreamOptions {
    fn from(opts: FfiStreamOptions) -> Self {
        let codec: VideoCodec = opts.codec.into();
        let chroma: ChromaSubsampling = opts.chroma.into();
        let color_depth: ColorDepth = opts.color_depth.into();
        let transport_mode = if codec != VideoCodec::H264
            || chroma == ChromaSubsampling::Yuv444
            || color_depth == ColorDepth::Bit10Hdr10
        {
            MediaTransportMode::WebCodecsDataChannel
        } else {
            MediaTransportMode::WebRtcRtp
        };
        Self {
            fps: opts.fps,
            bitrate_kbps: opts.bitrate_kbps,
            quality_tier: opts.quality_tier.map(QualityTier::from),
            max_width: opts.max_width,
            monitor_index: opts.monitor_index,
            audio_enabled: Some(opts.audio_enabled),
            codec: Some(codec),
            chroma: Some(chroma),
            color_depth: Some(color_depth),
            transport_mode: Some(transport_mode),
            embed_cursor: Some(opts.embed_cursor),
            audio_device_id: None,
            audio_processing_mode: Some(opts.audio_processing_mode.into()),
            mute_host_audio: Some(opts.mute_host_audio),
        }
    }
}

impl From<VideoConfig> for FfiVideoConfig {
    fn from(cfg: VideoConfig) -> Self {
        Self {
            codec: cfg.codec.into(),
            width: cfg.width,
            height: cfg.height,
            sps: cfg.sps,
            pps: cfg.pps,
            hdr10: cfg.hdr10,
            yuv444: cfg.yuv444,
        }
    }
}

impl From<VideoAccessUnit> for FfiVideoAu {
    fn from(au: VideoAccessUnit) -> Self {
        Self {
            data: au.data,
            pts_us: au.pts_us,
            keyframe: au.keyframe,
            codec: au.codec.into(),
            width: au.width,
            height: au.height,
        }
    }
}

impl From<AudioOpusPacket> for FfiAudioOpus {
    fn from(pkt: AudioOpusPacket) -> Self {
        Self {
            data: pkt.data,
            pts_us: pkt.pts_us,
            sample_rate: pkt.sample_rate,
            channels: pkt.channels,
        }
    }
}

impl From<FfiVideoCodecCap> for VideoCodecCapability {
    fn from(cap: FfiVideoCodecCap) -> Self {
        Self {
            mime_type: cap.mime_type,
            decoder_name: cap.decoder_name,
            max_width: cap.max_width,
            max_height: cap.max_height,
            max_fps: cap.max_fps,
            max_fps_1080p: cap.max_fps_1080p,
            max_fps_2k: cap.max_fps_2k,
            max_fps_4k: cap.max_fps_4k,
            hardware_accelerated: cap.hardware_accelerated,
            supports_low_latency: cap.supports_low_latency,
            supports_10bit: cap.supports_10bit,
        }
    }
}

impl From<CursorSnapshot> for FfiCursorState {
    fn from(cursor: CursorSnapshot) -> Self {
        Self {
            x: cursor.x,
            y: cursor.y,
            shape: cursor.shape.into(),
            visible: cursor.visible,
        }
    }
}

impl From<ClipboardSnapshot> for FfiClipboardPayload {
    fn from(clip: ClipboardSnapshot) -> Self {
        Self {
            text: clip.text,
            html: clip.html,
            image_png_base64: clip.image_png_base64,
        }
    }
}

impl From<ConsentSnapshot> for FfiConsentState {
    fn from(consent: ConsentSnapshot) -> Self {
        let status = match consent.status {
            ConsentStatus::Pending => FfiConsentStatus::Pending,
            ConsentStatus::Approved => FfiConsentStatus::Approved,
            ConsentStatus::Rejected => {
                let is_timeout = consent.reason.as_deref().is_some_and(|r| {
                    let lower = r.to_ascii_lowercase();
                    lower.contains("timeout") || lower.contains("timed_out")
                });
                if is_timeout {
                    FfiConsentStatus::TimedOut
                } else {
                    FfiConsentStatus::Rejected
                }
            }
        };
        Self {
            status,
            host_name: consent.host_name,
            client_name: consent.client_name,
            reason: consent.reason,
        }
    }
}

fn privacy_screen_str(mode: PrivacyScreenMode) -> &'static str {
    match mode {
        PrivacyScreenMode::Off => "off",
        PrivacyScreenMode::DwmCurtain => "dwm_curtain",
        PrivacyScreenMode::VirtualDisplayOnly => "virtual_display_only",
    }
}

fn transport_mode_str(mode: MediaTransportMode) -> &'static str {
    match mode {
        MediaTransportMode::WebRtcRtp => "webrtc_rtp",
        MediaTransportMode::WebCodecsDataChannel => "webcodecs_dc",
    }
}

impl From<HostFeatureState> for FfiHostFeatureState {
    fn from(state: HostFeatureState) -> Self {
        Self {
            privacy_screen: privacy_screen_str(state.privacy_screen).to_string(),
            privacy_supported: true,
            sas_supported: state.can_send_sas,
            active_transport: transport_mode_str(state.active_transport).to_string(),
            capture_pixel_format: state.capture_pixel_format,
            input_backend: state.input_backend,
            primary_gpu: state.gpu_adapter,
        }
    }
}

impl From<FileTransferSnapshot> for FfiFileTransferSnapshot {
    fn from(snap: FileTransferSnapshot) -> Self {
        Self {
            transfer_id: snap.transfer_id,
            file_name: snap.file_name,
            file_size: snap.file_size,
            bytes_sent: snap.bytes_sent,
            status: snap.status.into(),
            error: snap.error,
        }
    }
}

impl From<SessionStats> for FfiSessionStats {
    fn from(stats: SessionStats) -> Self {
        Self {
            rtt_ms: stats.rtt_ms,
            video_fps: stats.video_fps,
            video_width: stats.video_width,
            video_height: stats.video_height,
            bitrate_kbps: stats.bitrate_kbps,
            packets_lost: stats.packets_lost,
            ice_path: stats.ice_path,
            capture_fps: stats.capture_fps,
            encode_fps: stats.encode_fps,
            encoder: stats.encoder,
            audio_active: stats.audio_active,
        }
    }
}

// ============================================================================
// Callback Interface & Panic-Guarded CoreListener Adapter
// ============================================================================

/// Kotlin/Android 侧实现的事件回调监听器接口。
#[uniffi::export(callback_interface)]
pub trait TelekinListener: Send + Sync {
    fn on_signaling_state(&self, state: FfiSignalingState, detail: Option<String>);
    fn on_auth(
        &self,
        user: Option<FfiUserProfile>,
        hosts: Vec<FfiHostSummary>,
        error: Option<String>,
    );
    fn on_hosts_updated(&self, hosts: Vec<FfiHostSummary>, active_host_id: Option<String>);
    fn on_session_state(
        &self,
        state: FfiSessionState,
        host_id: Option<String>,
        detail: Option<String>,
    );
    fn on_consent_state(&self, state: FfiConsentState);
    fn on_video_config(&self, cfg: FfiVideoConfig);
    fn on_video_au(&self, au: FfiVideoAu);
    fn on_audio_opus(&self, packet: FfiAudioOpus);
    fn on_cursor(&self, cursor: FfiCursorState);
    fn on_clipboard(&self, payload: FfiClipboardPayload);
    fn on_feature_state(&self, state: FfiHostFeatureState);
    fn on_file_transfer(&self, snapshot: FfiFileTransferSnapshot);
    fn on_stats(&self, stats: FfiSessionStats);
    fn on_error(&self, code: String, message: String);
}

struct FfiListenerAdapter {
    inner: Box<dyn TelekinListener>,
}

impl FfiListenerAdapter {
    fn new(inner: Box<dyn TelekinListener>) -> Self {
        Self { inner }
    }

    fn dispatch<F>(&self, callback: &'static str, f: F)
    where
        F: FnOnce(&dyn TelekinListener),
    {
        if let Err(payload) = panic::catch_unwind(AssertUnwindSafe(|| {
            f(self.inner.as_ref());
        })) {
            let reason = panic_payload_to_string(payload);
            tracing::error!(
                callback,
                reason = %reason,
                "TelekinListener callback panicked; suppressed across FFI boundary"
            );
        }
    }
}

impl CoreListener for FfiListenerAdapter {
    fn on_signaling_state(&self, state: SignalingState) {
        self.dispatch("on_signaling_state", |listener| {
            let (ffi_state, detail) = split_signaling_state(state);
            listener.on_signaling_state(ffi_state, detail);
        });
    }

    fn on_auth(&self, user: Option<UserProfile>, hosts: Vec<HostSummary>, error: Option<String>) {
        self.dispatch("on_auth", |listener| {
            let ffi_user = user.map(FfiUserProfile::from);
            let ffi_hosts = hosts.into_iter().map(FfiHostSummary::from).collect();
            listener.on_auth(ffi_user, ffi_hosts, error);
        });
    }

    fn on_hosts_updated(
        &self,
        hosts: Vec<HostSummary>,
        active_host_id: Option<String>,
        _client_devices: Vec<ClientDeviceSummary>,
    ) {
        self.dispatch("on_hosts_updated", |listener| {
            let ffi_hosts = hosts.into_iter().map(FfiHostSummary::from).collect();
            listener.on_hosts_updated(ffi_hosts, active_host_id);
        });
    }

    fn on_session_state(
        &self,
        state: SessionState,
        host_id: Option<String>,
        reason: Option<String>,
    ) {
        self.dispatch("on_session_state", |listener| {
            listener.on_session_state(state.into(), host_id, reason);
        });
    }

    fn on_consent_state(&self, consent: ConsentSnapshot) {
        self.dispatch("on_consent_state", |listener| {
            listener.on_consent_state(consent.into());
        });
    }

    fn on_video_config(&self, config: VideoConfig) {
        self.dispatch("on_video_config", |listener| {
            listener.on_video_config(config.into());
        });
    }

    fn on_video_au(&self, au: VideoAccessUnit) {
        self.dispatch("on_video_au", |listener| {
            listener.on_video_au(au.into());
        });
    }

    fn on_audio_opus(&self, packet: AudioOpusPacket) {
        self.dispatch("on_audio_opus", |listener| {
            listener.on_audio_opus(packet.into());
        });
    }

    fn on_cursor(&self, cursor: CursorSnapshot) {
        self.dispatch("on_cursor", |listener| {
            listener.on_cursor(cursor.into());
        });
    }

    fn on_clipboard(&self, clipboard: ClipboardSnapshot) {
        self.dispatch("on_clipboard", |listener| {
            listener.on_clipboard(clipboard.into());
        });
    }

    fn on_feature_state(&self, state: HostFeatureState) {
        self.dispatch("on_feature_state", |listener| {
            listener.on_feature_state(state.into());
        });
    }

    fn on_file_transfer(&self, transfer: FileTransferSnapshot) {
        self.dispatch("on_file_transfer", |listener| {
            listener.on_file_transfer(transfer.into());
        });
    }

    fn on_stats(&self, stats: SessionStats) {
        self.dispatch("on_stats", |listener| {
            listener.on_stats(stats.into());
        });
    }

    fn on_error(&self, code: String, message: String) {
        self.dispatch("on_error", |listener| {
            listener.on_error(code, message);
        });
    }
}

// ============================================================================
// Top-Level Utility Exports
// ============================================================================

/// 规范化持久化触控模式字符串，严格仅返回 `Immersive` 或 `Trackpad`。
#[uniffi::export]
pub fn normalize_touch_mode(raw: String) -> FfiTouchMode {
    guard_ffi_value("normalize_touch_mode", FfiTouchMode::Trackpad, || {
        telekin_core_impl::normalize_touch_mode(&raw).into()
    })
}

// ============================================================================
// TelekinClient UniFFI Object
// ============================================================================

/// 面向 Android/Kotlin 的线程安全 Telekin 控制端客户端门面。
#[derive(uniffi::Object)]
pub struct TelekinClient {
    inner: Arc<TelekinCoreClient>,
    token_dir: Mutex<Option<PathBuf>>,
}

impl TelekinClient {
    fn read_cached_access_token(&self) -> String {
        let dir = self
            .token_dir
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        dir.and_then(|d| load_cached_session(&d))
            .map(|cached| cached.access_token)
            .unwrap_or_default()
    }
}

#[uniffi::export]
impl TelekinClient {
    /// 创建 `TelekinClient` 实例，初始化内部 Tokio 运行时并绑定 Kotlin 事件监听器。
    #[uniffi::constructor]
    pub fn new(listener: Box<dyn TelekinListener>) -> Result<Arc<Self>, FfiError> {
        guard_ffi_result("TelekinClient::new", || {
            let adapter = Arc::new(FfiListenerAdapter::new(listener));
            let core = TelekinCoreClient::new(adapter).map_err(FfiError::from)?;
            Ok(Arc::new(Self {
                inner: Arc::new(core),
                token_dir: Mutex::new(None),
            }))
        })
    }

    /// 配置信令服务端地址（支持 `http(s)://` 或 `ws(s)://`）及本地令牌缓存目录。
    pub fn configure(&self, base_url: String, token_dir: String) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::configure", || {
            let trimmed_dir = token_dir.trim();
            let path = if trimmed_dir.is_empty() {
                None
            } else {
                Some(PathBuf::from(trimmed_dir))
            };
            self.inner
                .configure(base_url, path.clone().unwrap_or_default())?;
            *self.token_dir.lock().unwrap_or_else(|e| e.into_inner()) = path;
            Ok(())
        })
    }

    /// 上报当前 Android 设备标识、展示名称及平板形态（用于登录与 WebSocket 鉴权）。
    pub fn set_device_info(&self, device_id: String, display_name: String, is_tablet: bool) {
        guard_ffi_value("TelekinClient::set_device_info", (), || {
            let trimmed_id = device_id.trim().to_string();
            let trimmed_name = display_name.trim().to_string();
            let effective_name = if trimmed_name.is_empty() {
                "Telekin Android".to_string()
            } else {
                trimmed_name
            };
            self.inner.set_client_name(effective_name.clone());
            if trimmed_id.is_empty() {
                self.inner.set_device_info(None);
            } else {
                self.inner.set_device_info(Some(ClientDeviceInfo {
                    device_id: trimmed_id,
                    display_name: effective_name,
                    device_kind: if is_tablet {
                        DeviceKind::Tablet
                    } else {
                        DeviceKind::Mobile
                    },
                    os: DeviceOs::Android,
                    linked_host_id: None,
                }));
            }
        });
    }

    /// 尝试从 `<token_dir>/session.json` 恢复登录态并校验令牌，有效时自动连接信令 WebSocket。
    pub fn restore_session(&self) -> Result<Option<FfiUserProfile>, FfiError> {
        guard_core_result("TelekinClient::restore_session", || {
            Ok(self.inner.restore_session()?.map(FfiUserProfile::from))
        })
    }

    /// 使用调用方安全托管的访问令牌校验登录态（`/api/auth/me`）并启动 WebSocket 信令，不读写本地 `session.json`。
    pub fn restore_session_with_token(
        &self,
        access_token: String,
    ) -> Result<Option<FfiUserProfile>, FfiError> {
        guard_core_result("TelekinClient::restore_session_with_token", || {
            Ok(self
                .inner
                .restore_session_with_token(access_token)?
                .map(FfiUserProfile::from))
        })
    }

    /// 申请发送 6 位注册邮箱验证码。
    pub fn request_register_code(&self, email: String) -> Result<FfiEmailCodeResult, FfiError> {
        guard_core_result("TelekinClient::request_register_code", || {
            Ok(self.inner.request_register_code(email)?.into())
        })
    }

    /// 注册新账号、持久化令牌并自动连接信令 WebSocket。
    pub fn register(
        &self,
        email: String,
        password: String,
        display_name: Option<String>,
        code: Option<String>,
    ) -> Result<FfiAuthSession, FfiError> {
        guard_core_result("TelekinClient::register", || {
            let user = self.inner.register(email, password, display_name, code)?;
            let access_token = self
                .inner
                .current_access_token()
                .unwrap_or_else(|| self.read_cached_access_token());
            Ok(FfiAuthSession {
                access_token,
                user: user.into(),
            })
        })
    }

    /// 使用邮箱密码登录、持久化令牌并自动连接信令 WebSocket。
    pub fn login(&self, email: String, password: String) -> Result<FfiAuthSession, FfiError> {
        guard_core_result("TelekinClient::login", || {
            let user = self.inner.login(email, password)?;
            let access_token = self
                .inner
                .current_access_token()
                .unwrap_or_else(|| self.read_cached_access_token());
            Ok(FfiAuthSession {
                access_token,
                user: user.into(),
            })
        })
    }

    /// 申请发送 6 位密码重置邮箱验证码。
    pub fn request_password_reset(&self, email: String) -> Result<FfiEmailCodeResult, FfiError> {
        guard_core_result("TelekinClient::request_password_reset", || {
            Ok(self.inner.request_password_reset(email)?.into())
        })
    }

    /// 提交 6 位邮箱验证码与新密码重置账号密码。
    pub fn confirm_password_reset(
        &self,
        email: String,
        code: String,
        new_password: String,
    ) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::confirm_password_reset", || {
            self.inner.confirm_password_reset(email, code, new_password)
        })
    }

    /// 登出当前账号并清理本地与远端会话状态。
    pub fn logout(&self) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::logout", || self.inner.logout())
    }

    /// 通过 HTTP 拉取当前账号名下的主机与控制端列表。
    pub fn list_devices(&self) -> Result<FfiDevicesList, FfiError> {
        guard_core_result("TelekinClient::list_devices", || {
            Ok(self.inner.list_devices()?.into())
        })
    }

    /// 经 WebSocket 主动请求服务端刷新主机列表。
    pub fn refresh_hosts(&self) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::refresh_hosts", || {
            self.inner.refresh_hosts_ws()
        })
    }

    /// 解绑当前账号下指定的被控端主机。
    pub fn unbind_host(&self, host_id: String) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::unbind_host", || {
            self.inner.unbind_device(host_id)
        })
    }

    /// 上报 Android `MediaCodecList` 探测到的视频硬解能力。
    pub fn report_codec_caps(&self, caps: Vec<FfiVideoCodecCap>) {
        guard_ffi_value("TelekinClient::report_codec_caps", (), || {
            let converted: Vec<VideoCodecCapability> =
                caps.into_iter().map(VideoCodecCapability::from).collect();
            let _ = self.inner.report_codec_caps(converted);
        });
    }

    /// 发起对指定在线主机的远程控制请求（不强制踢掉其他设备会话）。
    pub fn request_control(
        &self,
        host_id: String,
        opts: FfiStreamOptions,
    ) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::request_control", || {
            self.inner.request_control(host_id, opts.into(), false)
        })
    }

    /// 强制切换并控制指定在线主机（关闭同账号下旧活跃会话后接入目标主机）。
    pub fn request_control_force(
        &self,
        host_id: String,
        opts: FfiStreamOptions,
    ) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::request_control_force", || {
            self.inner.request_control(host_id, opts.into(), true)
        })
    }

    /// 取消正在协商/等待接入确认中的控制申请。
    pub fn cancel_control(&self) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::cancel_control", || {
            self.inner.cancel_control()
        })
    }

    /// 主动断开当前远程控制会话（保持登录态与信令在线）。
    pub fn disconnect(&self) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::disconnect", || self.inner.disconnect())
    }

    /// 网络切换（如 Wi-Fi ↔ 5G）时触发当前会话 ICE Restart。
    pub fn notify_network_changed(&self) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::notify_network_changed", || {
            self.inner.notify_network_changed()
        })
    }

    /// 非阻塞发送归一化绝对光标移动 (`0.0..=1.0`)。
    pub fn send_pointer_move(&self, x: f64, y: f64) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::send_pointer_move", || {
            self.inner.send_mouse_move(x, y)
        })
    }

    /// 非阻塞发送相对光标位移增量。
    pub fn send_pointer_relative(&self, dx: f64, dy: f64) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::send_pointer_relative", || {
            self.inner.send_mouse_move_relative(dx, dy)
        })
    }

    /// 非阻塞发送鼠标按键按下/抬起事件。
    pub fn send_mouse_button(
        &self,
        button: FfiMouseButton,
        pressed: bool,
        x: Option<f64>,
        y: Option<f64>,
    ) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::send_mouse_button", || {
            self.inner.send_mouse_button(button.into(), pressed, x, y)
        })
    }

    /// 非阻塞发送鼠标二维滚轮增量。
    pub fn send_mouse_wheel(&self, delta_x: f64, delta_y: f64) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::send_mouse_wheel", || {
            self.inner.send_mouse_wheel(delta_x, delta_y)
        })
    }

    /// 非阻塞发送单个物理按键事件（Web `KeyboardEvent.code` 键名）。
    pub fn send_key(&self, code: String, pressed: bool) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::send_key", || {
            self.inner.send_key_event(code, pressed)
        })
    }

    /// 非阻塞发送组合快捷键（如 `["ControlLeft", "KeyC"]`）。
    pub fn send_shortcut(&self, codes: Vec<String>) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::send_shortcut", || {
            self.inner.send_shortcut(codes)
        })
    }

    /// 非阻塞发送 Unicode 文本直输（不覆盖远端剪贴板）。
    pub fn send_text(&self, text: String) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::send_text", || {
            self.inner.send_text_input(text)
        })
    }

    /// 释放全部按住按键（防切后台或失焦卡键）。
    pub fn release_all_keys(&self) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::release_all_keys", || {
            self.inner.release_all_keys()
        })
    }

    /// 向被控端同步纯文本剪贴板。
    pub fn send_clipboard_text(&self, text: String) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::send_clipboard_text", || {
            self.inner.send_clipboard_text(text)
        })
    }

    /// 运行时动态更新串流画质与音频参数。
    pub fn set_stream_config(&self, opts: FfiStreamOptions) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::set_stream_config", || {
            self.inner.set_stream_config(opts.into())
        })
    }

    /// 切换被控端目标显示器索引。
    pub fn select_monitor(&self, index: u32) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::select_monitor", || {
            self.inner.select_monitor(index)
        })
    }

    /// 主动请求被控端立即发送关键帧（Control 指令 + RTCP PLI）。
    pub fn request_keyframe(&self) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::request_keyframe", || {
            self.inner.request_keyframe()
        })
    }

    /// 启停被控端本地物理屏幕隐私黑屏。
    pub fn set_privacy_screen(&self, enabled: bool) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::set_privacy_screen", || {
            self.inner.set_privacy_screen(enabled)
        })
    }

    /// 向被控端发送 `Ctrl+Alt+Del` 安全注意序列（SAS）。
    pub fn send_sas(&self) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::send_sas", || self.inner.send_sas())
    }

    /// 发送本地文件到被控端，返回传输 ID（默认同名自动重命名策略）。
    pub fn send_file(&self, path: String) -> Result<String, FfiError> {
        guard_core_result("TelekinClient::send_file", || {
            self.inner.send_file(path, FileConflictPolicy::Rename)
        })
    }

    /// 取消正在进行的文件传输任务。
    pub fn cancel_file_transfer(&self, transfer_id: String) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::cancel_file_transfer", || {
            self.inner.cancel_file_transfer(transfer_id)
        })
    }

    /// 根据已上报的解码器能力计算裁剪后的有效串流参数（供 UI 回显 clamp 提示）。
    pub fn effective_stream_options(&self, opts: FfiStreamOptions) -> FfiStreamOptions {
        let fallback = opts.clone();
        guard_ffi_value(
            "TelekinClient::effective_stream_options",
            fallback,
            || {
                let core_opts = StreamOptions::from(opts);
                FfiStreamOptions::from(self.inner.effective_stream_options(&core_opts))
            },
        )
    }

    /// 返回移动端默认串流参数（HD 1080p / 60fps / 7300kbps / H.264 / 4:2:0 / 8-bit / RawStereo）。
    pub fn default_mobile_stream_options(&self) -> FfiStreamOptions {
        guard_ffi_value(
            "TelekinClient::default_mobile_stream_options",
            FfiStreamOptions {
                fps: 60,
                bitrate_kbps: 7300,
                quality_tier: Some(FfiQualityTier::Hd),
                max_width: Some(1920),
                monitor_index: None,
                audio_enabled: true,
                codec: FfiVideoCodec::H264,
                chroma: FfiChromaSubsampling::Yuv420,
                color_depth: FfiColorDepth::Bit8,
                embed_cursor: false,
                audio_processing_mode: FfiAudioProcessingMode::RawStereo,
                mute_host_audio: false,
            },
            || FfiStreamOptions::from(StreamOptions::default()),
        )
    }

    /// 幂等关闭会话与信令后台循环，释放全部网络与运行时资源。
    pub fn shutdown(&self) {
        guard_ffi_value("TelekinClient::shutdown", (), || {
            self.inner.shutdown();
        });
    }
}

/// 根据跨端统一公式计算画质档位、帧率与可选手动码率覆盖下的有效目标码率（kbps）。
#[uniffi::export]
pub fn compute_effective_bitrate_kbps(
    tier: FfiQualityTier,
    fps: u32,
    custom_bitrate_kbps: Option<u32>,
) -> u32 {
    guard_ffi_value("compute_effective_bitrate_kbps", 4500, || {
        effective_bitrate_kbps(tier.into(), fps, custom_bitrate_kbps)
    })
}

// ============================================================================
// Unit Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use telekin_core_impl::{ErrorCode, HostCapabilities};
    use telekin_protocol::PrivilegeLevel;

    struct RecordingListener {
        signaling_events: Arc<Mutex<Vec<(FfiSignalingState, Option<String>)>>>,
        session_events: Arc<Mutex<Vec<(FfiSessionState, Option<String>, Option<String>)>>>,
        consent_events: Arc<Mutex<Vec<FfiConsentState>>>,
        feature_events: Arc<Mutex<Vec<FfiHostFeatureState>>>,
        error_events: Arc<Mutex<Vec<(String, String)>>>,
        callback_count: Arc<AtomicUsize>,
    }

    impl RecordingListener {
        fn new() -> (Self, Arc<AtomicUsize>) {
            let count = Arc::new(AtomicUsize::new(0));
            (
                Self {
                    signaling_events: Arc::new(Mutex::new(Vec::new())),
                    session_events: Arc::new(Mutex::new(Vec::new())),
                    consent_events: Arc::new(Mutex::new(Vec::new())),
                    feature_events: Arc::new(Mutex::new(Vec::new())),
                    error_events: Arc::new(Mutex::new(Vec::new())),
                    callback_count: Arc::clone(&count),
                },
                count,
            )
        }
    }

    impl TelekinListener for RecordingListener {
        fn on_signaling_state(&self, state: FfiSignalingState, detail: Option<String>) {
            self.callback_count.fetch_add(1, Ordering::Relaxed);
            self.signaling_events.lock().unwrap().push((state, detail));
        }

        fn on_auth(
            &self,
            _user: Option<FfiUserProfile>,
            _hosts: Vec<FfiHostSummary>,
            _error: Option<String>,
        ) {
            self.callback_count.fetch_add(1, Ordering::Relaxed);
        }

        fn on_hosts_updated(&self, _hosts: Vec<FfiHostSummary>, _active_host_id: Option<String>) {
            self.callback_count.fetch_add(1, Ordering::Relaxed);
        }

        fn on_session_state(
            &self,
            state: FfiSessionState,
            host_id: Option<String>,
            detail: Option<String>,
        ) {
            self.callback_count.fetch_add(1, Ordering::Relaxed);
            self.session_events
                .lock()
                .unwrap()
                .push((state, host_id, detail));
        }

        fn on_consent_state(&self, state: FfiConsentState) {
            self.callback_count.fetch_add(1, Ordering::Relaxed);
            self.consent_events.lock().unwrap().push(state);
        }

        fn on_video_config(&self, _cfg: FfiVideoConfig) {
            self.callback_count.fetch_add(1, Ordering::Relaxed);
        }

        fn on_video_au(&self, _au: FfiVideoAu) {
            self.callback_count.fetch_add(1, Ordering::Relaxed);
        }

        fn on_audio_opus(&self, _packet: FfiAudioOpus) {
            self.callback_count.fetch_add(1, Ordering::Relaxed);
        }

        fn on_cursor(&self, _cursor: FfiCursorState) {
            self.callback_count.fetch_add(1, Ordering::Relaxed);
        }

        fn on_clipboard(&self, _payload: FfiClipboardPayload) {
            self.callback_count.fetch_add(1, Ordering::Relaxed);
        }

        fn on_feature_state(&self, state: FfiHostFeatureState) {
            self.callback_count.fetch_add(1, Ordering::Relaxed);
            self.feature_events.lock().unwrap().push(state);
        }

        fn on_file_transfer(&self, _snapshot: FfiFileTransferSnapshot) {
            self.callback_count.fetch_add(1, Ordering::Relaxed);
        }

        fn on_stats(&self, _stats: FfiSessionStats) {
            self.callback_count.fetch_add(1, Ordering::Relaxed);
        }

        fn on_error(&self, code: String, message: String) {
            self.callback_count.fetch_add(1, Ordering::Relaxed);
            self.error_events.lock().unwrap().push((code, message));
        }
    }

    struct PanickingListener;

    impl TelekinListener for PanickingListener {
        fn on_signaling_state(&self, _state: FfiSignalingState, _detail: Option<String>) {
            panic!("simulated Kotlin callback crash in on_signaling_state");
        }
        fn on_auth(
            &self,
            _user: Option<FfiUserProfile>,
            _hosts: Vec<FfiHostSummary>,
            _error: Option<String>,
        ) {
            panic!("simulated crash in on_auth");
        }
        fn on_hosts_updated(&self, _hosts: Vec<FfiHostSummary>, _active_host_id: Option<String>) {
            panic!("simulated crash in on_hosts_updated");
        }
        fn on_session_state(
            &self,
            _state: FfiSessionState,
            _host_id: Option<String>,
            _detail: Option<String>,
        ) {
            panic!("simulated crash in on_session_state");
        }
        fn on_consent_state(&self, _state: FfiConsentState) {
            panic!("simulated crash in on_consent_state");
        }
        fn on_video_config(&self, _cfg: FfiVideoConfig) {
            panic!("simulated crash in on_video_config");
        }
        fn on_video_au(&self, _au: FfiVideoAu) {
            panic!("simulated crash in on_video_au");
        }
        fn on_audio_opus(&self, _packet: FfiAudioOpus) {
            panic!("simulated crash in on_audio_opus");
        }
        fn on_cursor(&self, _cursor: FfiCursorState) {
            panic!("simulated crash in on_cursor");
        }
        fn on_clipboard(&self, _payload: FfiClipboardPayload) {
            panic!("simulated crash in on_clipboard");
        }
        fn on_feature_state(&self, _state: FfiHostFeatureState) {
            panic!("simulated crash in on_feature_state");
        }
        fn on_file_transfer(&self, _snapshot: FfiFileTransferSnapshot) {
            panic!("simulated crash in on_file_transfer");
        }
        fn on_stats(&self, _stats: FfiSessionStats) {
            panic!("simulated crash in on_stats");
        }
        fn on_error(&self, _code: String, _message: String) {
            panic!("simulated crash in on_error");
        }
    }

    #[test]
    fn dto_conversions_preserve_fields_and_mobile_defaults() {
        let default_opts = FfiStreamOptions::from(StreamOptions::default());
        assert_eq!(default_opts.fps, 60);
        assert_eq!(default_opts.bitrate_kbps, 7300);
        assert_eq!(default_opts.quality_tier, Some(FfiQualityTier::Hd));
        assert_eq!(default_opts.max_width, Some(1920));
        assert_eq!(default_opts.codec, FfiVideoCodec::H264);
        assert_eq!(
            compute_effective_bitrate_kbps(FfiQualityTier::Hd, 60, None),
            7300
        );
        assert_eq!(
            compute_effective_bitrate_kbps(FfiQualityTier::Native, 60, None),
            26_000
        );
        assert_eq!(default_opts.chroma, FfiChromaSubsampling::Yuv420);
        assert_eq!(default_opts.color_depth, FfiColorDepth::Bit8);
        assert!(default_opts.audio_enabled);
        assert!(!default_opts.embed_cursor);
        assert_eq!(
            default_opts.audio_processing_mode,
            FfiAudioProcessingMode::RawStereo
        );
        assert!(!default_opts.mute_host_audio);

        let core_h264: StreamOptions = default_opts.clone().into();
        assert_eq!(core_h264.transport_mode, Some(MediaTransportMode::WebRtcRtp));
        assert_eq!(core_h264.chroma, Some(ChromaSubsampling::Yuv420));
        assert_eq!(core_h264.color_depth, Some(ColorDepth::Bit8));

        let h264_444_opts = FfiStreamOptions {
            chroma: FfiChromaSubsampling::Yuv444,
            ..default_opts.clone()
        };
        let core_h264_444: StreamOptions = h264_444_opts.into();
        assert_eq!(core_h264_444.chroma, Some(ChromaSubsampling::Yuv444));
        assert_eq!(
            core_h264_444.transport_mode,
            Some(MediaTransportMode::WebCodecsDataChannel)
        );

        let hevc_opts = FfiStreamOptions {
            codec: FfiVideoCodec::H265,
            chroma: FfiChromaSubsampling::Yuv444,
            color_depth: FfiColorDepth::Bit10Hdr10,
            audio_processing_mode: FfiAudioProcessingMode::VoiceAec,
            mute_host_audio: true,
            ..default_opts
        };
        let core_hevc: StreamOptions = hevc_opts.clone().into();
        assert_eq!(core_hevc.codec, Some(VideoCodec::H265));
        assert_eq!(core_hevc.chroma, Some(ChromaSubsampling::Yuv444));
        assert_eq!(core_hevc.color_depth, Some(ColorDepth::Bit10Hdr10));
        assert_eq!(
            core_hevc.transport_mode,
            Some(MediaTransportMode::WebCodecsDataChannel)
        );
        assert_eq!(
            core_hevc.audio_processing_mode,
            Some(AudioProcessingMode::VoiceAec)
        );
        assert_eq!(core_hevc.mute_host_audio, Some(true));
        let roundtrip = FfiStreamOptions::from(core_hevc);
        assert_eq!(roundtrip, hevc_opts);

        // 触控模式严格仅支持 Immersive 与 Trackpad，旧值回退 Trackpad
        assert_eq!(
            normalize_touch_mode("immersive".into()),
            FfiTouchMode::Immersive
        );
        assert_eq!(
            normalize_touch_mode("trackpad".into()),
            FfiTouchMode::Trackpad
        );
        assert_eq!(normalize_touch_mode("direct".into()), FfiTouchMode::Trackpad);
        assert_eq!(
            normalize_touch_mode("tablet_touch".into()),
            FfiTouchMode::Trackpad
        );

        // 同意状态超时映射
        let timed_out = FfiConsentState::from(ConsentSnapshot {
            status: ConsentStatus::Rejected,
            host_name: "Office-PC".into(),
            client_name: "Pixel".into(),
            reason: Some("consent_timeout".into()),
        });
        assert_eq!(timed_out.status, FfiConsentStatus::TimedOut);

        let rejected = FfiConsentState::from(ConsentSnapshot {
            status: ConsentStatus::Rejected,
            host_name: "Office-PC".into(),
            client_name: "Pixel".into(),
            reason: Some("denied_by_user".into()),
        });
        assert_eq!(rejected.status, FfiConsentStatus::Rejected);

        // 主机摘要与能力转换
        let host = FfiHostSummary::from(HostSummary {
            host_id: "host-01".into(),
            display_name: "Workstation".into(),
            online: true,
            monitors: vec![MonitorInfo {
                index: 0,
                name: "Primary".into(),
                width: 2560,
                height: 1440,
                left: 0,
                top: 0,
                primary: true,
            }],
            capabilities: HostCapabilities {
                video_codecs: vec!["H264".into(), "H265".into()],
                audio: true,
                clipboard: true,
                max_fps: 120,
            },
            bound_at_ms: 100,
            last_seen_ms: 200,
            active_session: false,
            active_client_name: None,
        });
        assert_eq!(host.host_id, "host-01");
        assert_eq!(host.monitors.len(), 1);
        assert_eq!(host.max_fps, 120);
        assert!(host.audio_supported);
        assert!(host.clipboard_supported);

        // 主机特性状态转换
        let feat = FfiHostFeatureState::from(HostFeatureState {
            privilege_level: PrivilegeLevel::SystemService,
            can_send_sas: true,
            privacy_screen: PrivacyScreenMode::DwmCurtain,
            virtual_display_driver: None,
            virtual_monitor_count: 0,
            max_virtual_monitors: 4,
            auto_restore_display_on_disconnect: true,
            active_codec: VideoCodec::H264,
            active_chroma: ChromaSubsampling::Yuv420,
            active_color_depth: ColorDepth::Bit8,
            active_transport: MediaTransportMode::WebRtcRtp,
            supported_codecs: vec![VideoCodec::H264],
            supports_yuv444: false,
            supports_hdr10: false,
            supports_multi_touch: false,
            max_touch_points: 0,
            capture_pixel_format: Some("nv12_gpu".into()),
            input_backend: Some("sendinput".into()),
            gpu_adapter: Some("NVIDIA RTX".into()),
            codec_policy_notes: Vec::new(),
            supports_gamepad: false,
            max_gamepads: 0,
            gamepad_driver: None,
            audio_devices: Vec::new(),
            active_audio_device_id: None,
            audio_processing_mode: AudioProcessingMode::RawStereo,
            host_audio_muted: false,
        });
        assert_eq!(feat.privacy_screen, "dwm_curtain");
        assert!(feat.privacy_supported);
        assert!(feat.sas_supported);
        assert_eq!(feat.active_transport, "webrtc_rtp");
        assert_eq!(feat.primary_gpu.as_deref(), Some("NVIDIA RTX"));

        // 错误码转换
        let ffi_err = FfiError::from(CoreError::auth(
            Some(ErrorCode::AuthFailed),
            "invalid credentials",
        ));
        assert_eq!(
            ffi_err,
            FfiError::Failed {
                code: "auth_failed".into(),
                detail: "认证错误: invalid credentials".into(),
            }
        );

        // 光标形态兜底映射
        assert_eq!(
            FfiCursorShape::from(CursorShapeKind::Wait),
            FfiCursorShape::Default
        );
        assert_eq!(
            FfiCursorShape::from(CursorShapeKind::Hidden),
            FfiCursorShape::Hidden
        );
    }

    #[test]
    fn panic_guards_catch_panics_across_ffi_and_callbacks() {
        // FFI Result 守卫
        let err: Result<(), FfiError> = guard_ffi_result("test_op", || {
            panic!("boom");
        });
        match err {
            Err(FfiError::Failed { code, detail }) => {
                assert_eq!(code, "internal_panic");
                assert!(detail.contains("boom"));
            }
            Ok(()) => panic!("expected Err(FfiError::Failed)"),
        }

        // FFI Value 守卫
        let fallback = guard_ffi_value("test_val", 42u32, || {
            panic!("boom value");
        });
        assert_eq!(fallback, 42);

        // 监听器回调 panic 守卫：每个回调绝不向外传播 panic
        let adapter = FfiListenerAdapter::new(Box::new(PanickingListener));
        adapter.on_signaling_state(SignalingState::Error("net".into()));
        adapter.on_auth(None, Vec::new(), Some("err".into()));
        adapter.on_hosts_updated(Vec::new(), None, Vec::new());
        adapter.on_session_state(SessionState::Failed, Some("h1".into()), Some("r".into()));
        adapter.on_consent_state(ConsentSnapshot {
            status: ConsentStatus::Pending,
            host_name: "PC".into(),
            client_name: "Phone".into(),
            reason: None,
        });
        adapter.on_video_config(VideoConfig {
            codec: VideoCodec::H264,
            width: 1280,
            height: 720,
            sps: vec![0x67],
            pps: vec![0x68],
            hdr10: false,
            yuv444: false,
        });
        adapter.on_video_au(VideoAccessUnit {
            data: vec![0, 0, 0, 1, 0x65],
            pts_us: 1000,
            keyframe: true,
            codec: VideoCodec::H264,
            width: 1280,
            height: 720,
        });
        adapter.on_audio_opus(AudioOpusPacket {
            data: vec![0xF8],
            pts_us: 2000,
            sample_rate: 48_000,
            channels: 2,
        });
        adapter.on_cursor(CursorSnapshot {
            x: 0.5,
            y: 0.5,
            shape: CursorShapeKind::Pointer,
            visible: true,
        });
        adapter.on_clipboard(ClipboardSnapshot {
            text: "hi".into(),
            seq: 1,
            html: None,
            image_png_base64: None,
        });
        adapter.on_feature_state(HostFeatureState {
            privilege_level: PrivilegeLevel::StandardUser,
            can_send_sas: false,
            privacy_screen: PrivacyScreenMode::Off,
            virtual_display_driver: None,
            virtual_monitor_count: 0,
            max_virtual_monitors: 4,
            auto_restore_display_on_disconnect: false,
            active_codec: VideoCodec::H264,
            active_chroma: ChromaSubsampling::Yuv420,
            active_color_depth: ColorDepth::Bit8,
            active_transport: MediaTransportMode::WebRtcRtp,
            supported_codecs: vec![VideoCodec::H264],
            supports_yuv444: false,
            supports_hdr10: false,
            supports_multi_touch: false,
            max_touch_points: 0,
            capture_pixel_format: None,
            input_backend: None,
            gpu_adapter: None,
            codec_policy_notes: Vec::new(),
            supports_gamepad: false,
            max_gamepads: 0,
            gamepad_driver: None,
            audio_devices: Vec::new(),
            active_audio_device_id: None,
            audio_processing_mode: AudioProcessingMode::RawStereo,
            host_audio_muted: false,
        });
        adapter.on_file_transfer(FileTransferSnapshot {
            transfer_id: "t1".into(),
            file_name: "a.bin".into(),
            file_size: 10,
            bytes_sent: 5,
            status: FileTransferStatus::Transferring,
            error: None,
        });
        adapter.on_stats(SessionStats::default());
        adapter.on_error("internal_error".into(), "boom".into());
    }

    #[test]
    fn telekin_client_lifecycle_smoke_test() {
        let (listener, _count) = RecordingListener::new();
        let client = TelekinClient::new(Box::new(listener)).expect("create client");

        // 非法地址应返回 FfiError::Failed
        let bad_cfg = client.configure("ftp://invalid.example.com".into(), String::new());
        assert!(matches!(bad_cfg, Err(FfiError::Failed { .. })));

        // 合法地址配置与设备信息设置
        client
            .configure("wss://remote.example.com/ws".into(), String::new())
            .expect("configure valid url");
        client.set_device_info("android-test-01".into(), "Pixel 9".into(), false);
        client.report_codec_caps(vec![FfiVideoCodecCap {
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
            supports_10bit: false,
        }]);

        // 默认移动端串流参数
        let defaults = client.default_mobile_stream_options();
        assert_eq!(defaults.fps, 60);
        assert_eq!(defaults.bitrate_kbps, 7300);
        assert_eq!(defaults.quality_tier, Some(FfiQualityTier::Hd));
        assert_eq!(defaults.max_width, Some(1920));
        assert_eq!(defaults.codec, FfiVideoCodec::H264);
        assert_eq!(defaults.chroma, FfiChromaSubsampling::Yuv420);
        assert_eq!(defaults.color_depth, FfiColorDepth::Bit8);

        // 无本地目录时 restore_session 返回 None；空令牌调用 restore_session_with_token 返回 None
        assert_eq!(client.restore_session().expect("restore"), None);
        assert_eq!(
            client
                .restore_session_with_token("   ".into())
                .expect("empty token restore"),
            None
        );

        // 非阻塞输入在无活跃会话时安全返回
        client.send_pointer_move(0.5, 0.5).expect("move");
        client.send_pointer_relative(2.0, -1.0).expect("rel move");
        client.send_mouse_wheel(0.0, 12.0).expect("wheel");
        client.release_all_keys().expect("release keys");
        client.request_keyframe().expect("request keyframe");

        // 无活跃会话时点击/发送按键返回 invalid_state 错误
        let click_err = client.send_mouse_button(FfiMouseButton::Left, true, Some(0.5), Some(0.5));
        assert!(matches!(
            click_err,
            Err(FfiError::Failed { ref code, .. }) if code == "invalid_state"
        ));

        // 幂等关闭
        client.shutdown();
        client.shutdown();
    }

    #[test]
    fn ffi_login_without_token_dir_returns_token_and_restore_with_token_works() {
        use std::io::{Read, Write};
        use std::net::{TcpListener, TcpStream};
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::time::Duration;

        let tcp = TcpListener::bind("127.0.0.1:0").expect("bind mock http");
        let addr = tcp.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);

        // 持续处理 HTTP 请求直至显式关闭，避免后台信令 WS 探测 (`GET /ws`) 提前耗尽循环次数。
        let server = std::thread::spawn(move || {
            while !stop_bg.load(Ordering::Acquire) {
                let Ok((mut stream, _)) = tcp.accept() else {
                    break;
                };
                if stop_bg.load(Ordering::Acquire) {
                    break;
                }
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let mut raw = Vec::with_capacity(1024);
                let mut chunk = [0u8; 1024];
                let mut header_end: Option<usize> = None;
                let mut content_len: usize = 0;
                loop {
                    match stream.read(&mut chunk) {
                        Ok(0) => break,
                        Ok(n) => {
                            raw.extend_from_slice(&chunk[..n]);
                            if header_end.is_none() {
                                if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                                    let end = pos + 4;
                                    header_end = Some(end);
                                    let headers = String::from_utf8_lossy(&raw[..end]);
                                    content_len = headers
                                        .lines()
                                        .find_map(|line| {
                                            let (k, v) = line.split_once(':')?;
                                            k.trim()
                                                .eq_ignore_ascii_case("content-length")
                                                .then(|| v.trim().parse::<usize>().ok())
                                                .flatten()
                                        })
                                        .unwrap_or(0);
                                }
                            }
                            if let Some(end) = header_end {
                                if raw.len() >= end + content_len {
                                    break;
                                }
                            }
                            if raw.len() >= 16_384 {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
                let req = String::from_utf8_lossy(&raw);
                let first_line = req.lines().next().unwrap_or("");
                let resp = if first_line.starts_with("POST /api/auth/login") {
                    let body = r#"{"access_token":"tok-in-memory","user":{"user_id":"u1","email":"a@b.com","display_name":"Alice","created_at_ms":100}}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    )
                } else if first_line.starts_with("GET /api/auth/me") {
                    let has_bearer = req
                        .lines()
                        .any(|line| line.eq_ignore_ascii_case("authorization: bearer tok-in-memory"));
                    if has_bearer {
                        let body = r#"{"user":{"user_id":"u1","email":"a@b.com","display_name":"Alice","created_at_ms":100}}"#;
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        )
                    } else {
                        let body = r#"{"code":"auth_required","message":"missing token"}"#;
                        format!(
                            "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        )
                    }
                } else {
                    // 后台 WS 重连或其他探针直接返回 503，不中断 mock 服务循环。
                    "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string()
                };
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
            }
        });

        let (listener, _count) = RecordingListener::new();
        let client = TelekinClient::new(Box::new(listener)).expect("create client");
        client
            .configure(format!("http://{addr}"), String::new())
            .expect("configure without token_dir");

        // token_dir 为空时 login 依然返回真实 access_token（来自内存而非 session.json）。
        let session = client
            .login("a@b.com".into(), "secret123".into())
            .expect("login");
        assert_eq!(session.access_token, "tok-in-memory");
        assert_eq!(session.user.user_id, "u1");

        // 切换服务器地址必须立即清空内存令牌并强制重新登录。
        client
            .configure("https://other-server.example.com".into(), String::new())
            .expect("switch server");
        let after_switch = client.list_devices();
        assert!(matches!(
            after_switch,
            Err(FfiError::Failed { ref code, .. }) if code == "auth_required"
        ));
        client.shutdown();

        // restore_session_with_token 校验令牌成功且不触碰 session.json。
        let (listener2, _count2) = RecordingListener::new();
        let client2 = TelekinClient::new(Box::new(listener2)).expect("create client2");
        client2
            .configure(format!("http://{addr}"), String::new())
            .expect("configure client2");
        let user = client2
            .restore_session_with_token("tok-in-memory".into())
            .expect("restore_session_with_token")
            .expect("user");
        assert_eq!(user.user_id, "u1");
        assert_eq!(user.email, "a@b.com");
        client2.shutdown();

        stop.store(true, Ordering::Release);
        let _ = TcpStream::connect(addr);
        let _ = server.join();
    }
}
