//! ICE (STUN / TURN) 服务器配置模型。
//!
//! 职责：
//! - 与浏览器 `RTCIceServer` 与 `webrtc-rs` `RTCIceServer` 对齐的序列化结构；
//! - 提供默认公共 STUN 配置与日志安全脱敏视图，避免在日志中泄露 TURN 凭据。

use serde::{Deserialize, Serialize};

/// 单个 ICE 服务器条目（STUN 或 TURN）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IceServerConfig {
    /// STUN/TURN URI 列表，例如 `stun:stun.l.google.com:19302` 或 `turn:<TURN_HOST>:3478`。
    pub urls: Vec<String>,
    /// TURN 服务器用户名（STUN 留空）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// TURN 服务器凭据（STUN 留空）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential: Option<String>,
}

impl IceServerConfig {
    /// 返回隐藏凭据内容的摘要文本，供日志安全输出。
    pub fn redacted_summary(&self) -> String {
        let auth_tag = if self.username.is_some() || self.credential.is_some() {
            " (auth=configured)"
        } else {
            ""
        };
        format!("[{}]{}", self.urls.join(", "), auth_tag)
    }
}

/// 生成默认公共 STUN 配置列表。
///
/// 仅用于常规 NAT 穿透；若需在对称型 NAT / 蜂窝网络下稳定连通，应在配置中追加自建 TURN 服务器。
pub fn default_ice_servers() -> Vec<IceServerConfig> {
    vec![
        IceServerConfig {
            urls: vec![
                "stun:stun.miwifi.com:3478".to_string(),
                "stun:stun.chat.bilibili.com:3478".to_string(),
                "stun:stun.hitv.com:3478".to_string(),
            ],
            username: None,
            credential: None,
        },
        IceServerConfig {
            urls: vec![
                "stun:stun.cloudflare.com:3478".to_string(),
                "stun:stun.l.google.com:19302".to_string(),
            ],
            username: None,
            credential: None,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacted_summary_never_exposes_credential() {
        let turn = IceServerConfig {
            urls: vec!["turn:relay.example.com:3478".to_string()],
            username: Some("demo-user".to_string()),
            credential: Some("super-secret-value".to_string()),
        };
        let summary = turn.redacted_summary();
        assert!(summary.contains("relay.example.com"));
        assert!(summary.contains("auth=configured"));
        assert!(!summary.contains("super-secret-value"));
    }
}
