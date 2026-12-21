//! ICE (STUN / TURN) 服务器配置模型。
//!
//! 职责：
//! - 与浏览器 `RTCIceServer` 与 `webrtc-rs` `RTCIceServer` 对齐的序列化结构；
//! - 提供默认公共 STUN 配置与日志安全脱敏视图，避免在日志中泄露 TURN 凭据。

use serde::{Deserialize, Serialize};

/// 单个 ICE 服务器条目（STUN 或 TURN）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IceServerConfig {
    /// STUN/TURN URI 列表，例如 `stun:<STUN_HOST>:3478` 或 `turn:<TURN_HOST>:3478?transport=udp`。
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
/// 信令配置里显式配置了 `ice_servers` 时不会使用此列表；生产部署建议优先使用自建 STUN/TURN。
/// 默认只保留少量可达性较好的公共 STUN：全部 STUN URL 会并发探测，任何不可达的 URL 都会让
/// 候选收集等待约 5 秒超时，因此不堆叠大量备用地址。
pub fn default_ice_servers() -> Vec<IceServerConfig> {
    vec![
        IceServerConfig {
            urls: vec!["stun:stun.miwifi.com:3478".to_string()],
            username: None,
            credential: None,
        },
        IceServerConfig {
            urls: vec!["stun:stun.cloudflare.com:3478".to_string()],
            username: None,
            credential: None,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_stun_servers_are_stun_only_and_have_no_credentials() {
        let servers = default_ice_servers();
        assert!(!servers.is_empty());
        assert!(servers.iter().all(|server| server.username.is_none() && server.credential.is_none()));
        assert!(servers
            .iter()
            .flat_map(|server| server.urls.iter())
            .all(|url| url.starts_with("stun:")));
    }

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
