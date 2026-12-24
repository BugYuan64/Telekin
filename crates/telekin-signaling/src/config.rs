//! Telekin 信令服务端配置（零持久化）。
//!
//! 仅包含监听地址与 ICE (STUN/TURN) 服务器列表；不包含账号、数据库、邮件、静态前端或数据目录配置。

use std::path::PathBuf;

use clap::Parser;
use serde::{Deserialize, Serialize};
use telekin_protocol::{IceServerConfig, default_ice_servers};

/// 命令行参数（可配合 `--config` 加载 TOML）。
#[derive(Debug, Clone, Parser)]
#[command(name = "telekin-signaling", about = "Telekin 零持久化配对与信令服务")]
pub struct SignalingCli {
    /// TOML 配置文件路径。
    #[arg(long, env = "TELEKIN_SIGNALING_CONFIG")]
    pub config: Option<PathBuf>,
    /// 监听地址，例如 `0.0.0.0:9000`。
    #[arg(long, env = "TELEKIN_SIGNALING_LISTEN")]
    pub listen: Option<String>,
}

/// 服务端运行配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignalingConfig {
    #[serde(default = "default_listen_addr")]
    pub listen_addr: String,
    #[serde(default)]
    pub ice_servers: Vec<IceServerConfig>,
}

fn default_listen_addr() -> String {
    "0.0.0.0:9000".to_string()
}

impl Default for SignalingConfig {
    fn default() -> Self {
        Self {
            listen_addr: default_listen_addr(),
            ice_servers: Vec::new(),
        }
    }
}

impl SignalingConfig {
    /// 加载配置：TOML 文件（可选）→ CLI 覆盖 → 空 ICE 列表回退公共 STUN。
    pub fn load(cli: &SignalingCli) -> Result<Self, String> {
        let mut config = if let Some(path) = cli.config.as_deref() {
            let raw = std::fs::read_to_string(path)
                .map_err(|err| format!("读取配置文件 {} 失败: {err}", path.display()))?;
            toml::from_str::<Self>(&raw)
                .map_err(|err| format!("解析配置文件 {} 失败: {err}", path.display()))?
        } else {
            Self::default()
        };
        if let Some(listen) = cli.listen.as_deref()
            && !listen.trim().is_empty()
        {
            config.listen_addr = listen.trim().to_string();
        }
        if config.listen_addr.trim().is_empty() {
            config.listen_addr = default_listen_addr();
        }
        if config.ice_servers.is_empty() {
            config.ice_servers = default_ice_servers();
        }
        for server in &config.ice_servers {
            for url in &server.urls {
                let lower = url.trim().to_ascii_lowercase();
                if !lower.starts_with("stun:") && !lower.starts_with("turn:") {
                    return Err(format!("不支持的 ICE URL 方案: {url}"));
                }
                // webrtc-ice 0.12 仅实现 TURN over UDP，显式拒绝 TCP/TLS 以免静默失效。
                if lower.starts_with("turns:")
                    || lower.contains("transport=tcp")
                {
                    return Err(format!(
                        "当前客户端仅支持 TURN/UDP，不支持 TURN/TCP 或 TURN/TLS: {url}"
                    ));
                }
                if lower.starts_with("turn:")
                    && (server.username.as_deref().unwrap_or("").is_empty()
                        || server.credential.as_deref().unwrap_or("").is_empty())
                {
                    return Err(format!("TURN 服务器缺少用户名或凭据: {url}"));
                }
            }
        }
        Ok(config)
    }
}
