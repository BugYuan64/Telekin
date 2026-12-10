//! Telekin 共享协议层 (`telekin-protocol`)。
//!
//! 本 crate 统一定义信令服务、Windows 被控端与网页/跨端控制端共享的数据契约，
//! 涵盖：
//! - `auth`：邮箱、密码与设备标识格式校验，及令牌摘要辅助函数；
//! - `ice`：ICE (STUN/TURN) 服务器配置与日志脱敏；
//! - `signaling`：基于账号认证的 WebSocket 信令消息、绑定设备视图与错误码；
//! - `control`：WebRTC DataChannel 键鼠、触控、剪贴板与画质控制消息。
//!
//! 边界约束：本 crate 仅包含纯数据结构、校验和确定性纯函数，不引入网络 I/O 或平台依赖。

pub mod auth;
pub mod control;
pub mod ice;
pub mod signaling;

/// 当前协议主版本号（v2：邮箱账号登录、自动绑定设备、同账号单会话控制）。
pub const PROTOCOL_VERSION: u32 = 2;

pub use auth::{
    AuthValidationError, hash_token_digest, normalize_email, validate_email, validate_host_id,
    validate_password,
};
pub use control::{
    CONTROL_CHANNEL_LABEL, ClipboardSource, ControlMessage, CursorShapeKind, MouseButtonKind,
    POINTER_CHANNEL_LABEL, PointerMessage, StreamConfig, clamp_normalized_coord,
};
pub use ice::{IceServerConfig, default_ice_servers};
pub use signaling::{
    ErrorCode, HostCapabilities, HostSummary, MonitorInfo, SignalingMessage, UserProfile,
};
