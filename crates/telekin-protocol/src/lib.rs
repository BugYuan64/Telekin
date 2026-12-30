//! Telekin 共享协议层 (`telekin-protocol`)。
//!
//! 统一定义信令服务、Windows 被控端、Android 控制端、AI Agent 观测/控制共享的数据契约：
//! - `pairing`：设备身份、二维码载荷、Ed25519 签名与公钥指纹（v3 无账号配对）；
//! - `signaling`：v3 二维码配对与设备签名信令消息；
//! - `control`：WebRTC DataChannel 键鼠/触控/剪贴板/画质/文件/手柄/Agent 汇报消息；
//! - `agent`：二合一观测、三方控制权与任务总结契约；
//! - `ipc`：`telekin-host` 与 `telekin-mcp` 之间的本机 IPC 通信契约；
//! - `media_frame`：4:4:4 / HDR10 / HEVC / AV1 二进制分片帧格式；
//! - `quality` / `ice` / `net`：画质策略、ICE 配置与候选过滤。

pub mod agent;
pub mod control;
pub mod ice;
pub mod ipc;
pub mod media_frame;
pub mod net;
pub mod pairing;
pub mod quality;
pub mod signaling;

/// 当前协议主版本号（v3：二维码配对、设备签名鉴权、无账号）。
pub const PROTOCOL_VERSION: u32 = 3;

pub use agent::{
    AgentAction, AgentActionOutcome, AgentActionRequest, AgentActionStatus, AgentErrorCode,
    AgentPoint, AgentReportSnapshot, AgentStepRecord, AgentTaskReport, AgentTaskStatus,
    BuiltinAgentTaskRequest, ControlOwnershipMode, ControlOwnershipState,
    DEFAULT_BUILTIN_AGENT_MAX_STEPS, EncodedObservationImage, HybridObservation,
    HybridObserveOptions, MAX_AGENT_DRAG_DURATION_MS, MAX_AGENT_ELEMENT_ID_LEN,
    MAX_AGENT_REPORT_STEPS, MAX_AGENT_REQUEST_ID_LEN, MAX_AGENT_SHORTCUT_KEYS,
    MAX_AGENT_TEXT_UTF16_UNITS, MAX_AGENT_WAIT_DURATION_MS, MAX_BUILTIN_AGENT_STEPS, ObservationChannelHint,
    ObservationCoordSpace, ObservationImageFormat, ObservationSnapshotMeta, ObserveMode,
    UiElementNode, UiElementRect, UiTreeSnapshot, UiTreeStatus, action_channel_hint,
    action_is_element_targeted, action_labels, action_status_label,
    action_requires_observation, map_observation_point_to_native, recommend_observation_channel,
    validate_agent_request, validate_builtin_task_request, validate_point_in_bounds,
};
pub use control::{
    AudioDeviceInfo, AudioProcessingMode, CONTROL_CHANNEL_LABEL, CONTROL_CHUNK_MAX_BYTES,
    ControlChunkAssembler, ChromaSubsampling, encode_control_message_frames,
    ClipboardSource, ColorDepth, ConsentStatus, ControlMessage, CursorAsset, CursorShapeKind,
    FILE_CHANNEL_LABEL, FileConflictPolicy, GamepadState, HostFeatureState,
    MAX_CLIPBOARD_HTML_BYTES, MAX_CLIPBOARD_IMAGE_BASE64_BYTES, MAX_GAMEPAD_SLOTS,
    MAX_TOUCH_POINTS, MAX_VIRTUAL_MONITORS, MEDIA_CHANNEL_LABEL, MEDIA_KEYFRAME_CHANNEL_LABEL,
    MIC_UPLINK_BITS_PER_SAMPLE, MIC_UPLINK_CHANNEL_LABEL, MIC_UPLINK_CHANNELS,
    MIC_UPLINK_FRAME_BYTES, MIC_UPLINK_FRAME_MS, MIC_UPLINK_MAX_FRAME_BYTES,
    MIC_UPLINK_SAMPLE_RATE,
    MediaTransportMode, MouseButtonKind, POINTER_CHANNEL_LABEL, PointerMessage, PrivacyScreenMode,
    PrivilegeLevel, StreamConfig, TouchEventPhase, TouchPoint, VideoCodec, VirtualDisplayCommand,
    clamp_normalized_coord, sanitize_touch_points,
};
pub use ice::{IceServerConfig, default_ice_servers};
pub use net::{is_proxy_or_tunnel_interface, is_usable_interface, is_usable_ip};
pub use ipc::{DEFAULT_WINDOWS_IPC_PIPE, HostIpcRequest, HostIpcResponse, MAX_IPC_LINE_BYTES};
pub use media_frame::{
    DEFAULT_MEDIA_CHUNK_PAYLOAD, MEDIA_FLAG_HDR10, MEDIA_FLAG_KEYFRAME, MEDIA_FLAG_YUV444,
    MEDIA_FRAME_HEADER_LEN, MEDIA_FRAME_MAGIC, MediaChunkHeader, decode_media_chunk,
    encode_media_frame_chunks,
};
pub use pairing::{
    AUTHORIZED_SIG_PREFIX, AUTH_SIG_PREFIX, HOST_HELLO_SIG_PREFIX, PAIR_SIG_PREFIX,
    PAIR_URI_PREFIX, PairingQrPayload, PairingValidationError, QR_PAYLOAD_VERSION,
    auth_proof_sig_message, ed25519_public_key_from_private, ed25519_sign, ed25519_verify,
    generate_ed25519_keypair, host_authorized_sig_message, host_hello_sig_message, now_unix_ms,
    pair_accepted_sig_message, public_key_fingerprint, random_token_b64, sha256_hex,
    validate_device_id, validate_host_id, validate_public_key_b64, validate_signaling_url,
};
pub use quality::{
    QUALITY_BITRATE_MAX_KBPS, QUALITY_BITRATE_MIN_KBPS, QUALITY_BITRATE_ROUND_STEP_KBPS,
    QUALITY_FPS_EXPONENT, QUALITY_FPS_MAX, QUALITY_FPS_MIN, QUALITY_FPS_STEP, QUALITY_HIGH_FPS_MAX,
    QUALITY_MAX_FACTOR, QUALITY_MIN_FACTOR, QUALITY_PRESETS_JSON, QUALITY_PROTOCOL_FPS_MAX,
    QUALITY_PROTOCOL_FPS_MIN, QUALITY_REFERENCE_FPS, QUALITY_SCHEMA_VERSION,
    STATIC_INTERACTION_TAIL_MS, QualityTier, capture_wait_timeout_ms, effective_bitrate_kbps,
    idle_repeat_fps, quality_fps_factor, static_keepalive_fps,
};
pub use signaling::{
    ErrorCode, HostCapabilities, HostSummary, MonitorInfo, SignalingMessage,
    sdp_answer_sig_message, sdp_offer_sig_message,
};
