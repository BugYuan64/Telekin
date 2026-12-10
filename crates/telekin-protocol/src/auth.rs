//! 邮箱账号、密码与设备标识校验模块。
//!
//! 职责：
//! - 规范化与校验邮箱地址、密码强度及被控端 `host_id` 格式；
//! - 提供会话令牌的 SHA-256 摘要函数，确保服务端持久化存储不保留明文 Bearer Token。

use sha2::{Digest, Sha256};
use thiserror::Error;

/// 会话令牌哈希领域分离前缀。
const TOKEN_HASH_DOMAIN: &str = "telekin:session-token:v2";

/// 账号或设备标识格式校验错误。
#[derive(Debug, Error, PartialEq, Eq)]
pub enum AuthValidationError {
    /// 主机 ID 长度越界或包含非法字符。
    #[error("host_id 必须为 3~64 位字母、数字、连字符或下划线")]
    InvalidHostId,
    /// 邮箱格式不合法。
    #[error("请输入有效的邮箱地址")]
    InvalidEmail,
    /// 密码长度不满足最低安全要求。
    #[error("密码长度必须为 8~128 个字符")]
    InvalidPassword,
}

/// 校验主机 ID 合法性（3~64 位 ASCII 字母、数字、`-` 或 `_`）。
pub fn validate_host_id(host_id: &str) -> Result<(), AuthValidationError> {
    let len = host_id.len();
    if !(3..=64).contains(&len) {
        return Err(AuthValidationError::InvalidHostId);
    }
    if !host_id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(AuthValidationError::InvalidHostId);
    }
    Ok(())
}

/// 规范化邮箱地址（去除首尾空白并转为小写）。
pub fn normalize_email(raw: &str) -> String {
    raw.trim().to_ascii_lowercase()
}

/// 校验邮箱格式边界，返回规范化后的小写邮箱。
pub fn validate_email(raw: &str) -> Result<String, AuthValidationError> {
    let email = normalize_email(raw);
    if email.len() < 5 || email.len() > 254 || email.chars().any(char::is_whitespace) {
        return Err(AuthValidationError::InvalidEmail);
    }
    let Some((local, domain)) = email.split_once('@') else {
        return Err(AuthValidationError::InvalidEmail);
    };
    if local.is_empty()
        || local.len() > 64
        || domain.len() < 3
        || domain.contains('@')
        || !domain.contains('.')
        || domain.starts_with('.')
        || domain.ends_with('.')
        || domain.contains("..")
    {
        return Err(AuthValidationError::InvalidEmail);
    }
    if !local
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"._%+-".contains(&b))
    {
        return Err(AuthValidationError::InvalidEmail);
    }
    if !domain
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
    {
        return Err(AuthValidationError::InvalidEmail);
    }
    Ok(email)
}

/// 校验账号密码长度（8~128 字符且非纯空白）。
pub fn validate_password(password: &str) -> Result<(), AuthValidationError> {
    let count = password.chars().count();
    if !(8..=128).contains(&count) || password.trim().is_empty() {
        return Err(AuthValidationError::InvalidPassword);
    }
    Ok(())
}

/// 计算会话令牌的十六进制 SHA-256 摘要，避免持久化文件中落盘明文令牌。
pub fn hash_token_digest(token: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(TOKEN_HASH_DOMAIN.as_bytes());
    hasher.update(b":");
    hasher.update(token.as_bytes());
    hex::encode(hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_host_id_email_and_password() {
        assert!(validate_host_id("win-desktop_01").is_ok());
        assert_eq!(validate_host_id("ab"), Err(AuthValidationError::InvalidHostId));

        assert_eq!(
            validate_email("  Alice.Test+1@Example.COM "),
            Ok("alice.test+1@example.com".to_string())
        );
        assert_eq!(validate_email("invalid-email"), Err(AuthValidationError::InvalidEmail));
        assert_eq!(validate_email("a@b"), Err(AuthValidationError::InvalidEmail));
        assert_eq!(validate_email("a@b..com"), Err(AuthValidationError::InvalidEmail));

        assert!(validate_password("StrongPass123").is_ok());
        assert_eq!(validate_password("short"), Err(AuthValidationError::InvalidPassword));
        assert_eq!(
            validate_password("        "),
            Err(AuthValidationError::InvalidPassword)
        );
    }

    #[test]
    fn token_digest_is_stable_and_hides_plaintext() {
        let digest = hash_token_digest("raw-secret-token-value");
        assert_eq!(digest.len(), 64);
        assert_eq!(digest, hash_token_digest("raw-secret-token-value"));
        assert_ne!(digest, hash_token_digest("another-token"));
        assert!(!digest.contains("raw-secret"));
    }
}
