//! Telekin 共享协议层 (`telekin-protocol`)。
//!
//! 本 crate 统一定义信令服务、Windows 被控端、外部 MCP 适配层与网页/跨端控制端共享的数据契约，
//! 涵盖：
//! - `auth`：邮箱、密码与设备标识格式校验，及令牌摘要辅助函数；
//! - `ice`：ICE (STUN/TURN) 服务器配置与日志脱敏；
//! - `signaling`：基于账号认证的 WebSocket 信令消息、绑定设备视图与错误码；
//! - `control`：WebRTC DataChannel 键鼠、触控、剪贴板、画质与 Agent 进度汇报消息；
//! - `agent`：二合一观测（压缩图像 + Windows UIA 控件树）、三方互斥控制权与任务总结契约；
//! - `ipc`：`telekin-host` 与 `telekin-mcp` 之间的本机 IPC 通信契约。
//!
//! 边界约束：本 crate 仅包含纯数据结构、校验和确定性纯函数，不引入网络 I/O 或平台依赖。

pub mod agent;
pub mod auth;
pub mod control;
pub mod ice;
pub mod ipc;
pub mod media_frame;
pub mod quality;
pub mod signaling;

/// 当前协议主版本号（v2：邮箱账号登录、自动绑定设备、同账号单会话控制）。
pub const PROTOCOL_VERSION: u32 = 2;

pub use agent::{
    AgentAction, AgentActionOutcome, AgentActionRequest, AgentActionStatus, AgentErrorCode,
    AgentPoint, AgentReportSnapshot, AgentStepRecord, AgentTaskReport, AgentTaskStatus,
    BuiltinAgentTaskRequest, ControlOwnershipMode, ControlOwnershipState,
    DEFAULT_BUILTIN_AGENT_MAX_STEPS, EncodedObservationImage, HybridObservation,
    HybridObserveOptions, MAX_AGENT_DRAG_DURATION_MS, MAX_AGENT_ELEMENT_ID_LEN,
    MAX_AGENT_REPORT_STEPS, MAX_AGENT_REQUEST_ID_LEN, MAX_AGENT_SHORTCUT_KEYS,
    MAX_AGENT_TEXT_UTF16_UNITS, MAX_BUILTIN_AGENT_STEPS, ObservationChannelHint,
    ObservationCoordSpace, ObservationImageFormat, ObservationSnapshotMeta, ObserveMode,
    UiElementNode, UiElementRect, UiTreeSnapshot, UiTreeStatus, action_is_element_targeted,
    action_requires_observation, map_observation_point_to_native, recommend_observation_channel,
    validate_agent_request, validate_builtin_task_request, validate_point_in_bounds,
};
pub use auth::{
    AuthValidationError, hash_token_digest, normalize_email, validate_email, validate_host_id,
    validate_password,
};
pub use control::{
    AudioDeviceInfo, AudioProcessingMode, CONTROL_CHANNEL_LABEL, ChromaSubsampling,
    ClipboardSource, ColorDepth, ConsentStatus, ControlMessage, CursorShapeKind,
    FILE_CHANNEL_LABEL, FileConflictPolicy, GamepadState, HostFeatureState,
    MAX_CLIPBOARD_HTML_BYTES, MAX_CLIPBOARD_IMAGE_BASE64_BYTES, MAX_GAMEPAD_SLOTS,
    MAX_TOUCH_POINTS, MAX_VIRTUAL_MONITORS, MEDIA_CHANNEL_LABEL, MEDIA_KEYFRAME_CHANNEL_LABEL,
    MediaTransportMode, MouseButtonKind, POINTER_CHANNEL_LABEL, PointerMessage, PrivacyScreenMode,
    PrivilegeLevel, StreamConfig, TouchEventPhase, TouchPoint, VideoCodec, VirtualDisplayCommand,
    clamp_normalized_coord, sanitize_touch_points,
};
pub use ice::{IceServerConfig, default_ice_servers};
pub use ipc::{DEFAULT_WINDOWS_IPC_PIPE, HostIpcRequest, HostIpcResponse, MAX_IPC_LINE_BYTES};
pub use media_frame::{
    DEFAULT_MEDIA_CHUNK_PAYLOAD, MEDIA_FLAG_HDR10, MEDIA_FLAG_KEYFRAME, MEDIA_FLAG_YUV444,
    MEDIA_FRAME_HEADER_LEN, MEDIA_FRAME_MAGIC, MediaChunkHeader, decode_media_chunk,
    encode_media_frame_chunks,
};
pub use quality::{
    QUALITY_BITRATE_MAX_KBPS, QUALITY_BITRATE_MIN_KBPS, QUALITY_BITRATE_ROUND_STEP_KBPS,
    QUALITY_FPS_EXPONENT, QUALITY_FPS_MAX, QUALITY_FPS_MIN, QUALITY_FPS_STEP, QUALITY_HIGH_FPS_MAX,
    QUALITY_MAX_FACTOR, QUALITY_MIN_FACTOR, QUALITY_PRESETS_JSON, QUALITY_PROTOCOL_FPS_MAX,
    QUALITY_PROTOCOL_FPS_MIN, QUALITY_REFERENCE_FPS, QUALITY_SCHEMA_VERSION, QualityTier,
    effective_bitrate_kbps, quality_fps_factor,
};
pub use signaling::{
    ClientDeviceInfo, ClientDeviceSummary, DeviceKind, DeviceOs, ErrorCode, HostCapabilities,
    HostSummary, MonitorInfo, SignalingMessage, UserProfile,
};
