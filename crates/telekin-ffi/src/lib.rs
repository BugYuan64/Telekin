//! Telekin Android/Kotlin UniFFI FFI 绑定层 (`libtelekin_core.so`)。
//!
//! 职责：
//! - 将 `telekin-core` 的配对/会话/输入/媒体回调安全导出至 Kotlin/JVM；
//! - 所有入口与回调均使用 `catch_unwind` 防护，避免 panic 跨 FFI 边界。

use std::any::Any;
use std::panic::{self, AssertUnwindSafe};
use std::sync::Arc;

use telekin_core_impl::{
    AgentReportSnapshot, AgentStepRecord, AgentTaskReport, AudioOpusPacket, AudioProcessingMode,
    BoundHost, BuiltinAgentTaskRequest, ChromaSubsampling, ClipboardSnapshot, ColorDepth,
    ConsentSnapshot, ConsentStatus, ControlOwnershipMode, ControlOwnershipState, CoreError,
    CoreListener, CoreResult, CursorAsset, CursorShapeKind, CursorSnapshot, FileTransferSnapshot,
    FileTransferStatus, HostFeatureState, HostSummary, MediaTransportMode, MonitorInfo,
    MouseButtonKind, PairingResult, PrivacyScreenMode, QualityTier, SessionState, SessionStats,
    SignalingState, StreamOptions, TelekinCoreClient, TouchMode, VideoAccessUnit, VideoCodec,
    VideoCodecCapability, VideoConfig, effective_bitrate_kbps,
    normalize_touch_mode as core_normalize_touch_mode,
};
use telekin_protocol::{generate_ed25519_keypair, public_key_fingerprint};

uniffi::setup_scaffolding!();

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
            tracing::error!(op, reason = %reason, "FFI entry panicked");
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
            tracing::error!(op, reason = %reason, "Infallible FFI entry panicked");
            fallback
        }
    }
}

/// Ed25519 设备密钥对（Base64URL 无填充）。
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiDeviceKeypair {
    pub public_key: String,
    pub private_key: String,
}

/// 跨 FFI 边界统一错误枚举。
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiSignalingState {
    Disconnected,
    Connecting,
    Authenticated,
    Reconnecting,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiSessionState {
    Idle,
    Connecting,
    Authenticating,
    PendingConsent,
    Negotiating,
    Connected,
    Failed,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiTouchMode {
    Immersive,
    Trackpad,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiMouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiQualityTier {
    Smooth,
    Hd,
    Qhd,
    Native,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiVideoCodec { H264, H265, Av1 }
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiChromaSubsampling { Yuv420, Yuv444 }
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiColorDepth { Bit8, Bit10Hdr10 }
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiAudioProcessingMode { RawStereo, VoiceAec, NightNormalize }
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiConsentStatus { Pending, Approved, Rejected, TimedOut }
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiFileTransferStatus { Offering, Transferring, Paused, Completed, Skipped, Cancelled, Error }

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

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiPairingResult {
    pub host_id: String,
    pub host_name: String,
    pub signaling_url: String,
    pub host_public_key: String,
    pub host_public_key_fingerprint: String,
    pub monitors: Vec<FfiMonitorInfo>,
    pub video_codecs: Vec<String>,
    pub audio_supported: bool,
    pub clipboard_supported: bool,
    pub max_fps: u32,
}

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

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiVideoAu {
    pub data: Vec<u8>,
    pub pts_us: u64,
    pub keyframe: bool,
    pub codec: FfiVideoCodec,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiAudioOpus {
    pub data: Vec<u8>,
    pub pts_us: u64,
    pub sample_rate: u32,
    pub channels: u8,
}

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

#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct FfiCursorState {
    pub x: f64,
    pub y: f64,
    pub shape: FfiCursorShape,
    pub visible: bool,
}

/// 被控端真实光标位图：Kotlin 侧解码 PNG 后按热点与视频缩放绘制。
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiCursorAsset {
    pub width: u16,
    pub height: u16,
    pub hotspot_x: i16,
    pub hotspot_y: i16,
    pub png: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiClipboardPayload {
    pub text: String,
    pub html: Option<String>,
    pub image_png_base64: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiConsentState {
    pub status: FfiConsentStatus,
    pub host_name: String,
    pub client_name: String,
    pub reason: Option<String>,
}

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

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiFileTransferSnapshot {
    pub transfer_id: String,
    pub file_name: String,
    pub file_size: u64,
    pub bytes_sent: u64,
    pub status: FfiFileTransferStatus,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiControlOwnershipState {
    pub mode: String,
    pub epoch: u64,
    pub agent_paused: bool,
    pub external_agent_allowed: bool,
    pub active_actor: Option<String>,
    pub active_task_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiAgentStepRecord {
    pub step_index: u32,
    pub timestamp_ms: u64,
    pub channel: String,
    pub action_kind: String,
    pub action_summary: String,
    pub status: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiAgentTaskReport {
    pub task_id: String,
    pub source: String,
    pub actor: String,
    pub goal: String,
    pub status: String,
    pub started_at_ms: u64,
    pub updated_at_ms: u64,
    pub finished_at_ms: Option<u64>,
    pub current_step: u32,
    pub max_steps: u32,
    pub progress_percent: u8,
    pub current_phase: String,
    pub ui_tree_actions: u32,
    pub vision_actions: u32,
    pub steps: Vec<FfiAgentStepRecord>,
    pub summary: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiAgentReportSnapshot {
    pub ownership: FfiControlOwnershipState,
    pub active_task: Option<FfiAgentTaskReport>,
    pub recent_tasks: Vec<FfiAgentTaskReport>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiBuiltinAgentRequest {
    pub goal: String,
    pub monitor_index: u32,
    pub observe_mode: String,
    pub max_steps: u32,
    pub dry_run: bool,
    pub api_base_url: Option<String>,
    pub model: Option<String>,
    pub api_key: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct FfiTouchPoint {
    pub id: u32,
    pub x: f64,
    pub y: f64,
    pub pressure: Option<f32>,
    pub radius_x: Option<f32>,
    pub radius_y: Option<f32>,
}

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
            monitors: host
                .monitors
                .into_iter()
                .map(FfiMonitorInfo::from)
                .collect(),
            video_codecs: host.capabilities.video_codecs,
            audio_supported: host.capabilities.audio,
            clipboard_supported: host.capabilities.clipboard,
            max_fps: host.capabilities.max_fps,
            bound_at_ms: 0,
            last_seen_ms: 0,
            active_session: host.active_session,
            active_client_name: host.active_client_name,
        }
    }
}

impl From<PairingResult> for FfiPairingResult {
    fn from(result: PairingResult) -> Self {
        Self {
            host_id: result.host_id,
            host_name: result.host_name,
            signaling_url: result.signaling_url,
            host_public_key: result.host_public_key,
            host_public_key_fingerprint: result.host_public_key_fingerprint,
            monitors: result
                .monitors
                .into_iter()
                .map(FfiMonitorInfo::from)
                .collect(),
            video_codecs: result.capabilities.video_codecs,
            audio_supported: result.capabilities.audio,
            clipboard_supported: result.capabilities.clipboard,
            max_fps: result.capabilities.max_fps,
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

impl From<VideoCodec> for FfiVideoCodec {
    fn from(codec: VideoCodec) -> Self {
        match codec { VideoCodec::H264 => Self::H264, VideoCodec::H265 => Self::H265, VideoCodec::Av1 => Self::Av1 }
    }
}
impl From<FfiVideoCodec> for VideoCodec {
    fn from(codec: FfiVideoCodec) -> Self {
        match codec { FfiVideoCodec::H264 => Self::H264, FfiVideoCodec::H265 => Self::H265, FfiVideoCodec::Av1 => Self::Av1 }
    }
}
impl From<ChromaSubsampling> for FfiChromaSubsampling {
    fn from(chroma: ChromaSubsampling) -> Self {
        match chroma { ChromaSubsampling::Yuv420 => Self::Yuv420, ChromaSubsampling::Yuv444 => Self::Yuv444 }
    }
}
impl From<FfiChromaSubsampling> for ChromaSubsampling {
    fn from(chroma: FfiChromaSubsampling) -> Self {
        match chroma { FfiChromaSubsampling::Yuv420 => Self::Yuv420, FfiChromaSubsampling::Yuv444 => Self::Yuv444 }
    }
}
impl From<ColorDepth> for FfiColorDepth {
    fn from(depth: ColorDepth) -> Self {
        match depth { ColorDepth::Bit8 => Self::Bit8, ColorDepth::Bit10Hdr10 => Self::Bit10Hdr10 }
    }
}
impl From<FfiColorDepth> for ColorDepth {
    fn from(depth: FfiColorDepth) -> Self {
        match depth { FfiColorDepth::Bit8 => Self::Bit8, FfiColorDepth::Bit10Hdr10 => Self::Bit10Hdr10 }
    }
}
impl From<AudioProcessingMode> for FfiAudioProcessingMode {
    fn from(mode: AudioProcessingMode) -> Self {
        match mode { AudioProcessingMode::RawStereo => Self::RawStereo, AudioProcessingMode::VoiceAec => Self::VoiceAec, AudioProcessingMode::NightNormalize => Self::NightNormalize }
    }
}
impl From<FfiAudioProcessingMode> for AudioProcessingMode {
    fn from(mode: FfiAudioProcessingMode) -> Self {
        match mode { FfiAudioProcessingMode::RawStereo => Self::RawStereo, FfiAudioProcessingMode::VoiceAec => Self::VoiceAec, FfiAudioProcessingMode::NightNormalize => Self::NightNormalize }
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
                if is_timeout { FfiConsentStatus::TimedOut } else { FfiConsentStatus::Rejected }
            }
        };
        Self { status, host_name: consent.host_name, client_name: consent.client_name, reason: consent.reason }
    }
}
impl From<HostFeatureState> for FfiHostFeatureState {
    fn from(state: HostFeatureState) -> Self {
        let privacy_screen = match state.privacy_screen {
            PrivacyScreenMode::Off => "off",
            PrivacyScreenMode::DwmCurtain => "dwm_curtain",
            PrivacyScreenMode::VirtualDisplayOnly => "virtual_display_only",
        }.to_string();
        let active_transport = match state.active_transport {
            MediaTransportMode::WebRtcRtp => "webrtc_rtp",
            MediaTransportMode::WebCodecsDataChannel => "webcodecs_dc",
        }.to_string();
        Self {
            privacy_screen,
            privacy_supported: state.virtual_display_driver.is_some(),
            sas_supported: state.can_send_sas,
            active_transport,
            capture_pixel_format: state.capture_pixel_format,
            input_backend: state.input_backend,
            primary_gpu: state.gpu_adapter,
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
impl From<FileTransferSnapshot> for FfiFileTransferSnapshot {
    fn from(snap: FileTransferSnapshot) -> Self {
        Self { transfer_id: snap.transfer_id, file_name: snap.file_name, file_size: snap.file_size, bytes_sent: snap.bytes_sent, status: snap.status.into(), error: snap.error }
    }
}

impl From<FfiCursorShape> for CursorShapeKind {
    fn from(shape: FfiCursorShape) -> Self {
        match shape {
            FfiCursorShape::Default => Self::Default,
            FfiCursorShape::Pointer => Self::Pointer,
            FfiCursorShape::Text => Self::Text,
            FfiCursorShape::Move => Self::Move,
            FfiCursorShape::Crosshair => Self::Crosshair,
            FfiCursorShape::NsResize => Self::NsResize,
            FfiCursorShape::EwResize => Self::EwResize,
            FfiCursorShape::NwseResize => Self::NwseResize,
            FfiCursorShape::NeswResize => Self::NeswResize,
            FfiCursorShape::Hidden => Self::Hidden,
        }
    }
}

impl From<CursorShapeKind> for FfiCursorShape {
    fn from(shape: CursorShapeKind) -> Self {
        match shape {
            CursorShapeKind::Default => Self::Default,
            CursorShapeKind::Text => Self::Text,
            CursorShapeKind::Pointer => Self::Pointer,
            CursorShapeKind::Move => Self::Move,
            CursorShapeKind::Crosshair => Self::Crosshair,
            CursorShapeKind::EwResize => Self::EwResize,
            CursorShapeKind::NsResize => Self::NsResize,
            CursorShapeKind::NwseResize => Self::NwseResize,
            CursorShapeKind::NeswResize => Self::NeswResize,
            CursorShapeKind::Hidden => Self::Hidden,
            CursorShapeKind::Wait
            | CursorShapeKind::Progress
            | CursorShapeKind::NotAllowed => Self::Default,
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

impl From<VideoConfig> for FfiVideoConfig {
    fn from(cfg: VideoConfig) -> Self {
        Self { codec: cfg.codec.into(), width: cfg.width, height: cfg.height, sps: cfg.sps, pps: cfg.pps, hdr10: cfg.hdr10, yuv444: cfg.yuv444 }
    }
}

impl From<VideoAccessUnit> for FfiVideoAu {
    fn from(au: VideoAccessUnit) -> Self {
        Self { data: au.data, pts_us: au.pts_us, keyframe: au.keyframe, codec: au.codec.into(), width: au.width, height: au.height }
    }
}

impl From<AudioOpusPacket> for FfiAudioOpus {
    fn from(packet: AudioOpusPacket) -> Self {
        Self {
            data: packet.data,
            pts_us: packet.pts_us,
            sample_rate: packet.sample_rate,
            channels: packet.channels,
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

impl From<CursorAsset> for FfiCursorAsset {
    fn from(asset: CursorAsset) -> Self {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        Self {
            width: asset.width,
            height: asset.height,
            hotspot_x: asset.hotspot_x,
            hotspot_y: asset.hotspot_y,
            // 非法 base64 视为空位图，Kotlin 侧会退回内置形状绘制而不是崩溃。
            png: STANDARD.decode(asset.png_base64.as_bytes()).unwrap_or_default(),
        }
    }
}

impl From<ClipboardSnapshot> for FfiClipboardPayload {
    fn from(clipboard: ClipboardSnapshot) -> Self {
        Self {
            text: clipboard.text,
            html: clipboard.html,
            image_png_base64: clipboard.image_png_base64,
        }
    }
}

impl From<ControlOwnershipState> for FfiControlOwnershipState {
    fn from(state: ControlOwnershipState) -> Self {
        Self {
            mode: state.mode.label().to_string(),
            epoch: state.epoch,
            agent_paused: state.agent_paused,
            external_agent_allowed: state.external_agent_allowed,
            active_actor: state.active_actor,
            active_task_id: state.active_task_id,
        }
    }
}

fn agent_mode_label(mode: ControlOwnershipMode) -> String {
    match mode {
        ControlOwnershipMode::Unowned => "unowned",
        ControlOwnershipMode::Human => "human",
        ControlOwnershipMode::BuiltinAgent => "builtin_agent",
        ControlOwnershipMode::ExternalAgent => "external_agent",
    }
    .to_string()
}

impl From<AgentStepRecord> for FfiAgentStepRecord {
    fn from(step: AgentStepRecord) -> Self {
        let channel = serde_json::to_string(&step.channel)
            .unwrap_or_else(|_| "\"auto\"".to_string())
            .trim_matches('"')
            .to_string();
        Self {
            step_index: step.step_index,
            timestamp_ms: step.timestamp_ms,
            channel,
            action_kind: step.action_kind,
            action_summary: step.action_summary,
            status: step.status,
            detail: step.detail,
        }
    }
}

impl From<AgentTaskReport> for FfiAgentTaskReport {
    fn from(report: AgentTaskReport) -> Self {
        let status = serde_json::to_string(&report.status)
            .unwrap_or_else(|_| "\"idle\"".to_string())
            .trim_matches('"')
            .to_string();
        Self {
            task_id: report.task_id,
            source: agent_mode_label(report.source),
            actor: report.actor,
            goal: report.goal,
            status,
            started_at_ms: report.started_at_ms,
            updated_at_ms: report.updated_at_ms,
            finished_at_ms: report.finished_at_ms,
            current_step: report.current_step,
            max_steps: report.max_steps,
            progress_percent: report.progress_percent,
            current_phase: report.current_phase,
            ui_tree_actions: report.ui_tree_actions,
            vision_actions: report.vision_actions,
            steps: report.steps.into_iter().map(FfiAgentStepRecord::from).collect(),
            summary: report.summary,
            last_error: report.last_error,
        }
    }
}

impl From<AgentReportSnapshot> for FfiAgentReportSnapshot {
    fn from(snapshot: AgentReportSnapshot) -> Self {
        Self {
            ownership: snapshot.ownership.into(),
            active_task: snapshot.active_task.map(FfiAgentTaskReport::from),
            recent_tasks: snapshot.recent_tasks.into_iter().map(FfiAgentTaskReport::from).collect(),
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

fn convert_signaling_state(state: SignalingState) -> (FfiSignalingState, Option<String>) {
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
            SessionState::Connecting => Self::Connecting,
            SessionState::Authenticating => Self::Authenticating,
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

/// Kotlin 事件回调接口。
#[uniffi::export(callback_interface)]
pub trait TelekinListener: Send + Sync {
    fn on_signaling_state(&self, state: FfiSignalingState, detail: Option<String>);
    fn on_session_state(&self, state: FfiSessionState, host_id: Option<String>, detail: Option<String>);
    fn on_host_info(&self, host: FfiHostSummary);
    fn on_consent_state(&self, state: FfiConsentState);
    fn on_video_config(&self, config: FfiVideoConfig);
    fn on_video_au(&self, au: FfiVideoAu);
    fn on_audio_opus(&self, packet: FfiAudioOpus);
    fn on_cursor(&self, cursor: FfiCursorState);
    fn on_cursor_asset(&self, asset: FfiCursorAsset);
    fn on_clipboard(&self, payload: FfiClipboardPayload);
    fn on_feature_state(&self, state: FfiHostFeatureState);
    fn on_file_transfer(&self, snapshot: FfiFileTransferSnapshot);
    fn on_control_ownership(&self, state: FfiControlOwnershipState);
    fn on_agent_task_update(&self, report: FfiAgentTaskReport);
    fn on_agent_report_snapshot(&self, snapshot: FfiAgentReportSnapshot);
    fn on_stats(&self, stats: FfiSessionStats);
    fn on_error(&self, code: String, message: String);
}

struct FfiListenerAdapter {
    listener: Box<dyn TelekinListener>,
}

impl FfiListenerAdapter {
    fn new(listener: Box<dyn TelekinListener>) -> Self {
        Self { listener }
    }

    fn dispatch<F: FnOnce()>(&self, op: &'static str, f: F) {
        if let Err(payload) = panic::catch_unwind(AssertUnwindSafe(f)) {
            let reason = panic_payload_to_string(payload);
            tracing::error!(op, reason = %reason, "Kotlin listener callback panicked");
        }
    }
}

impl CoreListener for FfiListenerAdapter {
    fn on_signaling_state(&self, state: SignalingState) {
        let (state, detail) = convert_signaling_state(state);
        self.dispatch("on_signaling_state", || {
            self.listener.on_signaling_state(state, detail);
        });
    }

    fn on_session_state(
        &self,
        state: SessionState,
        host_id: Option<String>,
        reason: Option<String>,
    ) {
        let state = FfiSessionState::from(state);
        self.dispatch("on_session_state", || {
            self.listener.on_session_state(state, host_id, reason);
        });
    }

    fn on_host_info(&self, host: HostSummary) {
        let host = FfiHostSummary::from(host);
        self.dispatch("on_host_info", || self.listener.on_host_info(host));
    }

    fn on_consent_state(&self, consent: ConsentSnapshot) {
        let state = FfiConsentState::from(consent);
        self.dispatch("on_consent_state", || self.listener.on_consent_state(state));
    }

    fn on_feature_state(&self, state: HostFeatureState) {
        let state = FfiHostFeatureState::from(state);
        self.dispatch("on_feature_state", || self.listener.on_feature_state(state));
    }

    fn on_file_transfer(&self, transfer: FileTransferSnapshot) {
        let snapshot = FfiFileTransferSnapshot::from(transfer);
        self.dispatch("on_file_transfer", || self.listener.on_file_transfer(snapshot));
    }

    fn on_control_ownership(&self, state: ControlOwnershipState) {
        let state = FfiControlOwnershipState::from(state);
        self.dispatch("on_control_ownership", || self.listener.on_control_ownership(state));
    }

    fn on_agent_task_update(&self, report: AgentTaskReport) {
        let report = FfiAgentTaskReport::from(report);
        self.dispatch("on_agent_task_update", || self.listener.on_agent_task_update(report));
    }

    fn on_agent_report_snapshot(&self, snapshot: AgentReportSnapshot) {
        let snapshot = FfiAgentReportSnapshot::from(snapshot);
        self.dispatch("on_agent_report_snapshot", || self.listener.on_agent_report_snapshot(snapshot));
    }

    fn on_video_config(&self, config: VideoConfig) {
        let config = FfiVideoConfig::from(config);
        self.dispatch("on_video_config", || self.listener.on_video_config(config));
    }

    fn on_video_au(&self, au: VideoAccessUnit) {
        let au = FfiVideoAu::from(au);
        self.dispatch("on_video_au", || self.listener.on_video_au(au));
    }

    fn on_audio_opus(&self, packet: AudioOpusPacket) {
        let packet = FfiAudioOpus::from(packet);
        self.dispatch("on_audio_opus", || self.listener.on_audio_opus(packet));
    }

    fn on_cursor(&self, cursor: CursorSnapshot) {
        let cursor = FfiCursorState::from(cursor);
        self.dispatch("on_cursor", || self.listener.on_cursor(cursor));
    }

    fn on_cursor_asset(&self, asset: CursorAsset) {
        let asset = FfiCursorAsset::from(asset);
        self.dispatch("on_cursor_asset", || self.listener.on_cursor_asset(asset));
    }

    fn on_clipboard(&self, clipboard: ClipboardSnapshot) {
        let payload = FfiClipboardPayload::from(clipboard);
        self.dispatch("on_clipboard", || self.listener.on_clipboard(payload));
    }

    fn on_stats(&self, stats: SessionStats) {
        let stats = FfiSessionStats::from(stats);
        self.dispatch("on_stats", || self.listener.on_stats(stats));
    }

    fn on_error(&self, code: String, message: String) {
        self.dispatch("on_error", || self.listener.on_error(code, message));
    }
}

/// 面向 Android/Kotlin 的线程安全 Telekin 控制端客户端门面。
#[derive(uniffi::Object)]
pub struct TelekinClient {
    inner: Arc<TelekinCoreClient>,
}

#[uniffi::export]
impl TelekinClient {
    #[uniffi::constructor]
    pub fn new(listener: Box<dyn TelekinListener>) -> Result<Arc<Self>, FfiError> {
        guard_ffi_result("TelekinClient::new", || {
            let adapter = Arc::new(FfiListenerAdapter::new(listener));
            let core = TelekinCoreClient::new(adapter).map_err(FfiError::from)?;
            Ok(Arc::new(Self {
                inner: Arc::new(core),
            }))
        })
    }

    pub fn configure(&self, base_url: String) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::configure", || self.inner.configure(base_url))
    }

    pub fn set_identity(
        &self,
        controller_id: String,
        controller_name: String,
        controller_public_key: String,
        controller_private_key: String,
    ) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::set_identity", || {
            self.inner.set_identity(
                controller_id,
                controller_name,
                controller_public_key,
                controller_private_key,
            )
        })
    }

    pub fn pair_with_qr(&self, qr_uri: String) -> Result<FfiPairingResult, FfiError> {
        guard_core_result("TelekinClient::pair_with_qr", || {
            self.inner.pair_with_qr(&qr_uri).map(FfiPairingResult::from)
        })
    }

    pub fn connect_bound_host(
        &self,
        host_id: String,
        host_name: String,
        signaling_url: String,
        host_public_key: String,
        opts: FfiStreamOptions,
    ) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::connect_bound_host", || {
            self.inner.connect_bound_host(
                BoundHost {
                    host_id,
                    host_name,
                    signaling_url,
                    host_public_key,
                },
                opts.into(),
            )
        })
    }

    pub fn disconnect(&self) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::disconnect", || self.inner.disconnect())
    }

    pub fn notify_network_changed(&self) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::notify_network_changed", || {
            self.inner.notify_network_changed()
        })
    }

    pub fn unbind_remote(&self, host_id: String, signaling_url: String) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::unbind_remote", || {
            self.inner.unbind_remote(&host_id, &signaling_url)
        })
    }

    pub fn report_codec_caps(&self, caps: Vec<FfiVideoCodecCap>) {
        guard_ffi_value("TelekinClient::report_codec_caps", (), || {
            self.inner
                .report_codec_caps(caps.into_iter().map(VideoCodecCapability::from).collect());
        });
    }

    pub fn send_mic_frame(&self, data: Vec<u8>) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::send_mic_frame", || {
            self.inner.send_mic_frame(data)
        })
    }

    pub fn send_pointer_move(&self, x: f64, y: f64) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::send_pointer_move", || {
            self.inner.send_mouse_move(x, y)
        })
    }

    pub fn send_pointer_relative(&self, dx: f64, dy: f64) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::send_pointer_relative", || {
            self.inner.send_mouse_move_relative(dx, dy)
        })
    }

    pub fn send_mouse_button(
        &self,
        button: FfiMouseButton,
        pressed: bool,
        x: Option<f64>,
        y: Option<f64>,
    ) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::send_mouse_button", || {
            self.inner
                .send_mouse_button(button.into(), pressed, x, y)
        })
    }

    pub fn send_mouse_wheel(&self, delta_x: f64, delta_y: f64) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::send_mouse_wheel", || {
            self.inner.send_mouse_wheel(delta_x, delta_y)
        })
    }

    pub fn send_key(&self, code: String, pressed: bool) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::send_key", || {
            self.inner.send_key_event(code, pressed)
        })
    }

    pub fn send_shortcut(&self, codes: Vec<String>) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::send_shortcut", || {
            self.inner.send_shortcut(codes)
        })
    }

    pub fn send_text(&self, text: String) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::send_text", || self.inner.send_text_input(text))
    }

    pub fn release_all_keys(&self) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::release_all_keys", || {
            self.inner.release_all_keys()
        })
    }

    pub fn send_clipboard_text(&self, text: String) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::send_clipboard_text", || {
            self.inner.send_clipboard_text(text)
        })
    }

    pub fn set_stream_config(&self, opts: FfiStreamOptions) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::set_stream_config", || {
            self.inner.set_stream_config(opts.into())
        })
    }

    pub fn select_monitor(&self, index: u32) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::select_monitor", || {
            self.inner.select_monitor(index)
        })
    }

    pub fn request_keyframe(&self) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::request_keyframe", || {
            self.inner.request_keyframe()
        })
    }

    pub fn set_privacy_screen(&self, enabled: bool) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::set_privacy_screen", || self.inner.set_privacy_screen(enabled))
    }

    pub fn send_sas(&self) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::send_sas", || self.inner.send_sas())
    }

    pub fn send_file(&self, path: String) -> Result<String, FfiError> {
        guard_core_result("TelekinClient::send_file", || self.inner.send_file(path))
    }

    pub fn cancel_file_transfer(&self, transfer_id: String) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::cancel_file_transfer", || self.inner.cancel_file_transfer(transfer_id))
    }

    pub fn send_touch_event(&self, phase: String, points: Vec<FfiTouchPoint>) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::send_touch_event", || {
            let phase = match phase.trim().to_ascii_lowercase().as_str() {
                "down" => telekin_protocol::TouchEventPhase::Down,
                "move" => telekin_protocol::TouchEventPhase::Move,
                "up" => telekin_protocol::TouchEventPhase::Up,
                _ => telekin_protocol::TouchEventPhase::Cancel,
            };
            let points = points.into_iter().map(|p| telekin_protocol::TouchPoint {
                id: p.id, x: p.x, y: p.y, pressure: p.pressure, radius_x: p.radius_x, radius_y: p.radius_y,
            }).collect();
            self.inner.send_touch_event(phase, points)
        })
    }

    pub fn request_human_takeover(&self) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::request_human_takeover", || self.inner.request_human_takeover())
    }

    pub fn set_external_agent_allowed(&self, allowed: bool) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::set_external_agent_allowed", || self.inner.set_external_agent_allowed(allowed))
    }

    pub fn start_builtin_agent(&self, request: FfiBuiltinAgentRequest) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::start_builtin_agent", || {
            let observe_mode = match request.observe_mode.trim().to_ascii_lowercase().as_str() {
                "hybrid" => telekin_protocol::ObserveMode::Hybrid,
                "ui_tree_only" => telekin_protocol::ObserveMode::UiTreeOnly,
                "vision_only" => telekin_protocol::ObserveMode::VisionOnly,
                _ => telekin_protocol::ObserveMode::Auto,
            };
            self.inner.start_builtin_agent(BuiltinAgentTaskRequest {
                goal: request.goal,
                monitor_index: request.monitor_index,
                observe_mode,
                max_steps: request.max_steps.clamp(1, 50),
                api_base_url: request.api_base_url.filter(|v| !v.trim().is_empty()),
                api_key: request.api_key.filter(|v| !v.trim().is_empty()),
                model: request.model.filter(|v| !v.trim().is_empty()),
                dry_run: request.dry_run,
            })
        })
    }

    pub fn cancel_builtin_agent(&self, task_id: Option<String>) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::cancel_builtin_agent", || self.inner.cancel_builtin_agent(task_id))
    }

    pub fn request_agent_snapshot(&self) -> Result<(), FfiError> {
        guard_core_result("TelekinClient::request_agent_snapshot", || self.inner.request_agent_snapshot())
    }

    pub fn effective_stream_options(&self, opts: FfiStreamOptions) -> FfiStreamOptions {
        guard_ffi_value(
            "TelekinClient::effective_stream_options",
            FfiStreamOptions::from(StreamOptions::default()),
            || FfiStreamOptions::from(self.inner.effective_stream_options(&opts.into())),
        )
    }

    pub fn default_mobile_stream_options(&self) -> FfiStreamOptions {
        FfiStreamOptions::from(StreamOptions::default())
    }

    pub fn shutdown(&self) {
        guard_ffi_value("TelekinClient::shutdown", (), || self.inner.shutdown());
    }
}

/// 生成新的 Ed25519 设备密钥对（用于 Android 本机控制端身份）。
#[uniffi::export]
pub fn generate_device_keypair() -> FfiDeviceKeypair {
    let (public_key, private_key) = generate_ed25519_keypair();
    FfiDeviceKeypair {
        public_key,
        private_key,
    }
}

/// 计算设备公钥指纹（末尾 8 位十六进制）。
#[uniffi::export]
pub fn device_key_fingerprint(public_key: String) -> String {
    public_key_fingerprint(&public_key).unwrap_or_default()
}

#[uniffi::export]
pub fn normalize_touch_mode(raw: String) -> FfiTouchMode {
    FfiTouchMode::from(core_normalize_touch_mode(&raw))
}

#[uniffi::export]
pub fn compute_effective_bitrate_kbps(
    tier: FfiQualityTier,
    fps: u32,
    custom_bitrate_kbps: Option<u32>,
) -> u32 {
    effective_bitrate_kbps(tier.into(), fps, custom_bitrate_kbps)
}
