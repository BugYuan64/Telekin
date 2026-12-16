//! 统一错误类型与机器可读错误码映射。
//!
//! 职责：
//! - 封装认证、网络、信令、WebRTC、状态机、协议与 I/O 错误；
//! - 为 FFI 边界与移动端 UI 提供稳定的 `code()` 错误码字符串与可读描述。

use telekin_protocol::ErrorCode;
use thiserror::Error;

/// `telekin-core` 统一结果类型别名。
pub type CoreResult<T> = Result<T, CoreError>;

/// 将 `telekin-protocol` 的标准 `ErrorCode` 转换为稳定的 `snake_case` 字符串。
pub fn error_code_str(code: ErrorCode) -> &'static str {
    match code {
        ErrorCode::InvalidPayload => "invalid_payload",
        ErrorCode::InvalidHostId => "invalid_host_id",
        ErrorCode::InvalidEmail => "invalid_email",
        ErrorCode::InvalidPassword => "invalid_password",
        ErrorCode::EmailAlreadyExists => "email_already_exists",
        ErrorCode::AuthRequired => "auth_required",
        ErrorCode::AuthFailed => "auth_failed",
        ErrorCode::HostNotFound => "host_not_found",
        ErrorCode::HostIdTaken => "host_id_taken",
        ErrorCode::AlreadyControlling => "already_controlling",
        ErrorCode::HostBusy => "host_busy",
        ErrorCode::RateLimited => "rate_limited",
        ErrorCode::SessionNotFound => "session_not_found",
        ErrorCode::Unauthorized => "unauthorized",
        ErrorCode::InternalError => "internal_error",
    }
}

/// Telekin 控制器核心错误枚举。
#[derive(Debug, Error)]
pub enum CoreError {
    /// 账号注册、登录、令牌校验或鉴权失败。
    #[error("认证错误: {message}")]
    Auth {
        code: Option<ErrorCode>,
        message: String,
    },

    /// HTTP/WebSocket 网络连接或超时错误。
    #[error("网络错误: {0}")]
    Network(String),

    /// 信令连接、会话申请或服务端信令帧错误。
    #[error("信令错误: {message}")]
    Signaling {
        code: Option<ErrorCode>,
        message: String,
    },

    /// WebRTC PeerConnection、SDP/ICE 或 DataChannel 错误。
    #[error("WebRTC 错误: {0}")]
    WebRtc(String),

    /// 当前客户端或会话状态不允许执行该操作。
    #[error("状态无效: {0}")]
    InvalidState(String),

    /// 协议编解码、字段校验或远端报文格式错误。
    #[error("协议错误: {0}")]
    Protocol(String),

    /// 本地文件读写或系统 I/O 错误。
    #[error("I/O 错误: {0}")]
    Io(#[from] std::io::Error),

    /// 操作被调用方主动取消或因关闭而中止。
    #[error("操作已取消: {0}")]
    Cancelled(String),
}

impl CoreError {
    /// 构造认证错误。
    pub fn auth(code: Option<ErrorCode>, message: impl Into<String>) -> Self {
        Self::Auth {
            code,
            message: message.into(),
        }
    }

    /// 构造信令错误。
    pub fn signaling(code: Option<ErrorCode>, message: impl Into<String>) -> Self {
        Self::Signaling {
            code,
            message: message.into(),
        }
    }

    /// 返回面向 FFI 与上层 UI 的稳定机器可读错误码。
    pub fn code(&self) -> &'static str {
        match self {
            Self::Auth {
                code: Some(code), ..
            } => error_code_str(*code),
            Self::Auth { code: None, .. } => "auth_error",
            Self::Network(_) => "network_error",
            Self::Signaling {
                code: Some(code), ..
            } => error_code_str(*code),
            Self::Signaling { code: None, .. } => "signaling_error",
            Self::WebRtc(_) => "webrtc_error",
            Self::InvalidState(_) => "invalid_state",
            Self::Protocol(_) => "protocol_error",
            Self::Io(_) => "io_error",
            Self::Cancelled(_) => "cancelled",
        }
    }

    /// 提取底层协议 `ErrorCode`（若存在）。
    pub fn protocol_code(&self) -> Option<ErrorCode> {
        match self {
            Self::Auth { code, .. } | Self::Signaling { code, .. } => *code,
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_protocol_and_core_error_codes() {
        let auth_err = CoreError::auth(Some(ErrorCode::AuthFailed), "邮箱或密码错误");
        assert_eq!(auth_err.code(), "auth_failed");
        assert_eq!(auth_err.protocol_code(), Some(ErrorCode::AuthFailed));
        assert!(auth_err.to_string().contains("邮箱或密码错误"));

        let sig_err = CoreError::signaling(Some(ErrorCode::AlreadyControlling), "已在控制其他设备");
        assert_eq!(sig_err.code(), "already_controlling");

        assert_eq!(CoreError::Network("timeout".into()).code(), "network_error");
        assert_eq!(CoreError::WebRtc("ice failed".into()).code(), "webrtc_error");
        assert_eq!(
            CoreError::InvalidState("not connected".into()).code(),
            "invalid_state"
        );
        assert_eq!(
            CoreError::Protocol("bad json".into()).code(),
            "protocol_error"
        );
        assert_eq!(
            CoreError::Cancelled("user cancelled".into()).code(),
            "cancelled"
        );
        let io_err: CoreError = std::io::Error::new(std::io::ErrorKind::NotFound, "missing").into();
        assert_eq!(io_err.code(), "io_error");
    }
}
