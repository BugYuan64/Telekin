//! Telekin 平台无关控制端核心库 (`telekin-core`)。
//!
//! 本 crate 面向原生 Android（Kotlin/Compose + UniFFI）与跨端控制客户端，提供：
//! - `error`：统一错误模型与稳定机器可读错误码；
//! - `types`：领域模型、移动端低延迟串流默认值与 `CoreListener` 回调接口；
//! - `auth_http`：邮箱注册/登录/重置密码/设备管理 REST 客户端及本地令牌缓存；
//! - `signaling_ws`：带 20s 心跳与指数退避重连的异步 WebSocket 信令客户端；
//! - `media`：RFC 6184 H.264 RTP 解包器、二进制分片重组器与 Opus RTP 音频提取器；
//! - `input`：单调序号输入事件编码器、文件分片封包与严格触控模式归一化；
//! - `controller`：基于 `webrtc-rs` 0.12 的 Offerer `ControllerPeer`；
//! - `session`：管理单内部 Tokio 运行时的 `TelekinCoreClient` 顶层门面。

pub mod auth_http;
pub mod controller;
pub mod error;
pub mod input;
pub mod media;
pub mod session;
pub mod signaling_ws;
pub mod types;

pub use auth_http::{
    AUTH_REQUEST_TIMEOUT_MS, AuthHttpClient, CachedClientSession, SESSION_CACHE_FILE,
    clear_cached_session, http_base_to_signaling_ws, load_cached_session, save_cached_session,
    session_cache_path, signaling_url_to_http_base,
};
pub use controller::{ControllerPeer, PeerInternalEvent};
pub use error::{CoreError, CoreResult, error_code_str};
pub use input::{
    InputEncoder, MAX_FILE_TRANSFER_ID_LEN, encode_file_chunk_packet, normalize_touch_mode,
};
pub use media::assembler::{CHUNK_OVERHEAD_BYTES, FRAME_OVERHEAD_BYTES, MAX_CHUNKS_PER_FRAME};
pub use media::h264::{
    MAX_AU_NALUS, MAX_AU_TOTAL_BYTES, MAX_PARAMETER_SET_BYTES, MAX_SINGLE_NALU_BYTES,
};
pub use media::{
    ANNEX_B_START_CODE, AssembledFrame, DepacketizeOutput, H264RtpDepacketizer,
    MAX_PENDING_FRAMES, MAX_PENDING_MEDIA_BYTES, MediaFrameAssembler, OPUS_CHANNELS,
    OPUS_SAMPLE_RATE, OpusRtpState, PENDING_FRAME_TIMEOUT, STALE_NON_KEYFRAME_THRESHOLD,
    extract_opus_payload, extract_opus_rtp_packet, parse_h264_sps_dimensions,
};
pub use session::{TelekinCoreClient, filter_stream_options_with_caps};
pub use signaling_ws::{
    HEARTBEAT_INTERVAL, HEARTBEAT_TIMEOUT, RECONNECT_BASE_DELAY, RECONNECT_MAX_DELAY,
    SignalingClientConfig, SignalingEvent, SignalingHandle, compute_reconnect_backoff,
    spawn_signaling_client,
};
pub use types::{
    AudioOpusPacket, AuthSession, ClipboardSnapshot, ConsentSnapshot, CoreListener, CursorSnapshot,
    DevicesList, EmailCodeResult, FileTransferSnapshot, FileTransferStatus, NoopCoreListener,
    SessionState, SessionStats, SignalingState, StreamOptions, TouchMode, VideoAccessUnit,
    VideoCodecCapability, VideoConfig,
};

// 按需重导出核心协议基础类型，便于 `telekin-ffi` 与上层调用方直接引用。
pub use telekin_protocol::{
    AudioProcessingMode, CONTROL_CHANNEL_LABEL, ChromaSubsampling, ClientDeviceInfo,
    ClientDeviceSummary, ColorDepth, ConsentStatus, CursorShapeKind, DeviceKind, DeviceOs,
    ErrorCode, FILE_CHANNEL_LABEL, FileConflictPolicy, HostCapabilities, HostFeatureState,
    HostSummary, IceServerConfig, MEDIA_CHANNEL_LABEL, MEDIA_KEYFRAME_CHANNEL_LABEL,
    MediaTransportMode, MonitorInfo, MouseButtonKind, POINTER_CHANNEL_LABEL, QualityTier,
    SignalingMessage, StreamConfig, TouchEventPhase, TouchPoint, UserProfile, VideoCodec,
    effective_bitrate_kbps, quality_fps_factor,
};
