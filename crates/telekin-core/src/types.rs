//! 平台无关的 Telekin 控制器核心领域模型与回调监听器契约。
//!
//! 职责：
//! - 定义信令连接态、远程会话状态机、仅包含 `Immersive`/`Trackpad` 的触控模式与移动端低延迟默认串流参数；
//! - 定义解包后的视频配置（SPS/PPS）、视频访问单元（Annex-B AU）、Opus 音频包、硬件解码能力与实时统计快照；
//! - 定义 `CoreListener` 回调接口，供 `telekin-ffi`（UniFFI）与测试无缝对接。

use serde::{Deserialize, Serialize};
use telekin_protocol::{
    AgentReportSnapshot, AgentTaskReport, AudioProcessingMode, ChromaSubsampling,
    ClientDeviceSummary, ColorDepth, ConsentStatus, ControlOwnershipState, CursorShapeKind,
    HostCapabilities, HostFeatureState, HostSummary, MediaTransportMode, MonitorInfo, QualityTier,
    StreamConfig, UserProfile, VideoCodec, effective_bitrate_kbps,
};

/// WebSocket 信令连接状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignalingState {
    Disconnected,
    Connecting,
    Authenticated,
    Reconnecting,
    Error(String),
}

/// 远程控制会话状态机。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SessionState {
    #[default]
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
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TouchMode {
    /// 沉浸式触控模式（屏幕位置直接对应远端鼠标/手势操作）。
    Immersive,
    /// 触控板相对光标模式（默认模式）。
    #[default]
    Trackpad,
}

/// 移动端/跨端串流参数配置，默认采用高清 1080p (1920) @60fps（有效码率 7300 kbps）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StreamOptions {
    pub fps: u32,
    pub bitrate_kbps: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality_tier: Option<QualityTier>,
    pub max_width: Option<u32>,
    pub monitor_index: Option<u32>,
    pub audio_enabled: Option<bool>,
    pub codec: Option<VideoCodec>,
    pub chroma: Option<ChromaSubsampling>,
    pub color_depth: Option<ColorDepth>,
    pub transport_mode: Option<MediaTransportMode>,
    pub embed_cursor: Option<bool>,
    pub audio_device_id: Option<String>,
    pub audio_processing_mode: Option<AudioProcessingMode>,
    pub mute_host_audio: Option<bool>,
}

impl Default for StreamOptions {
    fn default() -> Self {
        let tier = QualityTier::Hd;
        let fps = 60;
        Self {
            fps,
            bitrate_kbps: effective_bitrate_kbps(tier, fps, None),
            quality_tier: Some(tier),
            max_width: Some(tier.max_width()),
            monitor_index: None,
            audio_enabled: Some(true),
            codec: Some(VideoCodec::H264),
            chroma: Some(ChromaSubsampling::Yuv420),
            color_depth: Some(ColorDepth::Bit8),
            transport_mode: Some(MediaTransportMode::WebRtcRtp),
            embed_cursor: Some(false),
            audio_device_id: None,
            audio_processing_mode: None,
            mute_host_audio: None,
        }
    }
}

impl From<&StreamOptions> for StreamConfig {
    fn from(opts: &StreamOptions) -> Self {
        Self {
            fps: opts.fps.clamp(5, 120),
            bitrate_kbps: opts.bitrate_kbps.clamp(300, 50_000),
            quality_tier: opts.quality_tier,
            monitor_index: opts.monitor_index,
            audio_enabled: opts.audio_enabled,
            max_width: opts.max_width,
            codec: opts.codec,
            chroma: opts.chroma,
            color_depth: opts.color_depth,
            transport_mode: opts.transport_mode,
            embed_cursor: opts.embed_cursor,
            audio_device_id: opts.audio_device_id.clone(),
            audio_processing_mode: opts.audio_processing_mode,
            mute_host_audio: opts.mute_host_audio,
        }
    }
}

impl From<StreamOptions> for StreamConfig {
    fn from(opts: StreamOptions) -> Self {
        Self::from(&opts)
    }
}

/// 视频解码器初始化参数快照（H.264 携带最新原始 SPS/PPS NALU 字节）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoConfig {
    pub codec: VideoCodec,
    pub width: u32,
    pub height: u32,
    /// 原始 SPS NALU 载荷（不含 Annex-B 起始码，供原生解码器按需封装为 `csd-0`）。
    pub sps: Vec<u8>,
    /// 原始 PPS NALU 载荷（不含 Annex-B 起始码，供原生解码器按需封装为 `csd-1`）。
    pub pps: Vec<u8>,
    pub hdr10: bool,
    pub yuv444: bool,
}

impl VideoConfig {
    /// 返回带 4 字节 Annex-B 起始码 (`00 00 00 01`) 的 SPS（用于 Android `MediaFormat` `csd-0`）。
    pub fn sps_annex_b(&self) -> Vec<u8> {
        if self.sps.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(4 + self.sps.len());
        out.extend_from_slice(&[0x00, 0x00, 0x00, 0x01]);
        out.extend_from_slice(&self.sps);
        out
    }

    /// 返回带 4 字节 Annex-B 起始码 (`00 00 00 01`) 的 PPS（用于 Android `MediaFormat` `csd-1`）。
    pub fn pps_annex_b(&self) -> Vec<u8> {
        if self.pps.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(4 + self.pps.len());
        out.extend_from_slice(&[0x00, 0x00, 0x00, 0x01]);
        out.extend_from_slice(&self.pps);
        out
    }
}

/// 完整的 Annex-B 视频访问单元（Access Unit），直接送交平台硬解器（如 Android `MediaCodec`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoAccessUnit {
    pub data: Vec<u8>,
    pub pts_us: u64,
    pub keyframe: bool,
    pub codec: VideoCodec,
    pub width: u32,
    pub height: u32,
}

/// 从 RTP 音轨提取的单个原始 Opus 音频包。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioOpusPacket {
    pub data: Vec<u8>,
    pub pts_us: u64,
    pub sample_rate: u32,
    pub channels: u8,
}

/// 客户端本地视频解码器能力描述（由 Android `MediaCodecList` 上报给 core）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VideoCodecCapability {
    pub mime_type: String,
    pub decoder_name: String,
    pub max_width: u32,
    pub max_height: u32,
    pub max_fps: u32,
    /// 1080p (1920x1080) 分辨率下实测支持的最高帧率（`0` 表示未知，回退至 `max_fps`）。
    #[serde(default)]
    pub max_fps_1080p: u32,
    /// 2K (2560x1440) 分辨率下实测支持的最高帧率（`0` 表示未知，回退至 `max_fps`）。
    #[serde(default)]
    pub max_fps_2k: u32,
    /// 4K (3840x2160) 分辨率下实测支持的最高帧率（`0` 表示未知，回退至 `max_fps`）。
    #[serde(default)]
    pub max_fps_4k: u32,
    pub hardware_accelerated: bool,
    pub supports_low_latency: bool,
    pub supports_10bit: bool,
}

impl VideoCodecCapability {
    /// 返回目标宽度（`0` 表示原画/最高 4K）对应的帧率上限；未细分上报时回退全局 `max_fps`。
    pub fn max_fps_for_width(&self, target_width: u32) -> u32 {
        let tier_cap = if target_width == 0 || target_width >= 3840 {
            self.max_fps_4k
        } else if target_width >= 2560 {
            self.max_fps_2k
        } else if target_width >= 1920 {
            self.max_fps_1080p
        } else {
            0
        };
        if tier_cap > 0 {
            if self.max_fps > 0 {
                tier_cap.min(self.max_fps)
            } else {
                tier_cap
            }
        } else {
            self.max_fps
        }
    }
}

/// 实时连接与媒体质量统计快照（每秒刷新）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SessionStats {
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

/// 远端系统光标归一化位置、形态与可见性快照。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct CursorSnapshot {
    pub x: f64,
    pub y: f64,
    pub shape: CursorShapeKind,
    pub visible: bool,
}

/// 被控端发来的剪贴板同步内容快照。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClipboardSnapshot {
    pub text: String,
    pub seq: u64,
    pub html: Option<String>,
    pub image_png_base64: Option<String>,
}

/// 被控端本机接入同意状态快照。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConsentSnapshot {
    pub status: ConsentStatus,
    pub host_name: String,
    pub client_name: String,
    pub reason: Option<String>,
}

/// 文件传输任务状态枚举。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FileTransferStatus {
    Offering,
    Transferring,
    Paused,
    Completed,
    Skipped,
    Cancelled,
    Error,
}

/// 单个文件传输任务的进度快照。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FileTransferSnapshot {
    pub transfer_id: String,
    pub file_name: String,
    pub file_size: u64,
    pub bytes_sent: u64,
    pub status: FileTransferStatus,
    pub error: Option<String>,
}

/// 账号登录/注册成功后的会话令牌与资料。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuthSession {
    pub access_token: String,
    pub user: UserProfile,
}

/// 邮箱验证码申请响应（冷却秒数与有效期秒数）。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct EmailCodeResult {
    pub cooldown_secs: u64,
    pub expires_in_secs: u64,
}

/// HTTP `/api/devices` 返回的设备摘要集合。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DevicesList {
    pub hosts: Vec<HostSummary>,
    pub client_devices: Vec<ClientDeviceSummary>,
    pub active_host_id: Option<String>,
}

/// 本机控制端设备身份（Ed25519，由 Android Keystore 加密保存后传入内核）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControllerIdentity {
    pub controller_id: String,
    pub controller_name: String,
    pub controller_public_key: String,
    pub controller_private_key: String,
}

/// Android 本地保存的一台已绑定电脑。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundHost {
    pub host_id: String,
    pub host_name: String,
    pub signaling_url: String,
    pub host_public_key: String,
}

/// 首次扫码配对成功后返回的主机信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingResult {
    pub host_id: String,
    pub host_name: String,
    pub signaling_url: String,
    pub host_public_key: String,
    pub host_public_key_fingerprint: String,
    pub monitors: Vec<MonitorInfo>,
    pub capabilities: HostCapabilities,
}

/// `telekin-core` 向上层（FFI / UI / 测试）推送异步事件的统一监听器接口。
pub trait CoreListener: Send + Sync + 'static {
    fn on_signaling_state(&self, _state: SignalingState) {}

    fn on_auth(&self, _user: Option<UserProfile>, _hosts: Vec<HostSummary>, _error: Option<String>) {
    }

    fn on_hosts_updated(
        &self,
        _hosts: Vec<HostSummary>,
        _active_host_id: Option<String>,
        _client_devices: Vec<ClientDeviceSummary>,
    ) {
    }

    fn on_session_state(
        &self,
        _state: SessionState,
        _host_id: Option<String>,
        _reason: Option<String>,
    ) {
    }

    fn on_consent_state(&self, _consent: ConsentSnapshot) {}

    fn on_video_config(&self, _config: VideoConfig) {}

    fn on_video_au(&self, _au: VideoAccessUnit) {}

    fn on_audio_opus(&self, _packet: AudioOpusPacket) {}

    fn on_cursor(&self, _cursor: CursorSnapshot) {}

    fn on_clipboard(&self, _clipboard: ClipboardSnapshot) {}

    fn on_feature_state(&self, _state: HostFeatureState) {}

    fn on_file_transfer(&self, _transfer: FileTransferSnapshot) {}

    fn on_host_info(&self, _host: HostSummary) {}

    fn on_control_ownership(&self, _state: ControlOwnershipState) {}

    fn on_agent_task_update(&self, _report: AgentTaskReport) {}

    fn on_agent_report_snapshot(&self, _snapshot: AgentReportSnapshot) {}

    fn on_stats(&self, _stats: SessionStats) {}

    fn on_error(&self, _code: String, _message: String) {}
}

/// 空实现监听器，供无头场景或单元测试占位使用。
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopCoreListener;

impl CoreListener for NoopCoreListener {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_options_defaults_to_mobile_low_latency() {
        let opts = StreamOptions::default();
        assert_eq!(opts.fps, 60);
        assert_eq!(opts.bitrate_kbps, 7300);
        assert_eq!(opts.quality_tier, Some(QualityTier::Hd));
        assert_eq!(opts.max_width, Some(1920));
        assert_eq!(opts.codec, Some(VideoCodec::H264));
        assert_eq!(opts.transport_mode, Some(MediaTransportMode::WebRtcRtp));
        assert_eq!(opts.embed_cursor, Some(false));

        let cfg = StreamConfig::from(&opts);
        assert_eq!(cfg.fps, 60);
        assert_eq!(cfg.bitrate_kbps, 7300);
        assert_eq!(cfg.quality_tier, Some(QualityTier::Hd));
        assert_eq!(cfg.max_width, Some(1920));
    }

    #[test]
    fn video_config_annex_b_helpers_prepend_start_codes() {
        let cfg = VideoConfig {
            codec: VideoCodec::H264,
            width: 1280,
            height: 720,
            sps: vec![0x67, 0x42, 0xE0, 0x1F],
            pps: vec![0x68, 0xCE, 0x3C, 0x80],
            hdr10: false,
            yuv444: false,
        };
        assert_eq!(
            cfg.sps_annex_b(),
            vec![0x00, 0x00, 0x00, 0x01, 0x67, 0x42, 0xE0, 0x1F]
        );
        assert_eq!(
            cfg.pps_annex_b(),
            vec![0x00, 0x00, 0x00, 0x01, 0x68, 0xCE, 0x3C, 0x80]
        );
    }
}
