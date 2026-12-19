//! Telekin 平台无关控制端内核库 (`telekin-core`)。
//!
//! 职责：
//! - `session`：二维码配对、设备签名挑战、WebRTC 会话与同步门面；
//! - `controller`：基于 `webrtc-rs` 的 Offerer、媒体/文件/Agent 数据通道；
//! - `media`：H.264 RTP 解包、二进制分片重组与 Opus 提取；
//! - `input`：键鼠/触控/文件/画质指令编码；
//! - `types`：领域模型与 `CoreListener` 回调接口。

pub mod controller;
pub mod error;
pub mod input;
pub mod media;
pub mod session;
pub mod types;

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
pub use types::{
    AudioOpusPacket, AuthSession, BoundHost, ClipboardSnapshot, ConsentSnapshot,
    ControllerIdentity, CoreListener, CursorSnapshot, DevicesList, EmailCodeResult,
    FileTransferSnapshot, FileTransferStatus, NoopCoreListener, PairingResult, SessionState,
    SessionStats, SignalingState, StreamOptions, TouchMode, VideoAccessUnit,
    VideoCodecCapability, VideoConfig,
};

pub use telekin_protocol::{
    AgentReportSnapshot, AgentStepRecord, AgentTaskReport, AgentTaskStatus, BuiltinAgentTaskRequest,
    AudioProcessingMode, CONTROL_CHANNEL_LABEL, ChromaSubsampling, ClientDeviceInfo,
    ClientDeviceSummary, ColorDepth, ConsentStatus, ControlOwnershipMode, ControlOwnershipState,
    CursorShapeKind, DeviceKind, DeviceOs, ErrorCode, FILE_CHANNEL_LABEL, FileConflictPolicy,
    HostCapabilities, HostFeatureState, HostSummary, IceServerConfig, MEDIA_CHANNEL_LABEL,
    MEDIA_KEYFRAME_CHANNEL_LABEL, MediaTransportMode, MonitorInfo, MouseButtonKind,
    POINTER_CHANNEL_LABEL, PrivacyScreenMode, QualityTier, SignalingMessage, StreamConfig,
    TouchEventPhase, TouchPoint, UserProfile, VideoCodec, effective_bitrate_kbps,
    quality_fps_factor,
};
