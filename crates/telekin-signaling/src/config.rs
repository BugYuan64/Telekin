//! 信令服务端配置模块。
//!
//! 通过 Clap 解析环境变量和命令行覆盖项，通过 Serde 和 TOML 加载文件配置。
//! 统一提供监听地址、持久化目录、静态前端路径、认证限流与令牌有效期，并复用
//! `telekin-protocol` 的默认 ICE 列表。服务启动和配置执行由调用方负责。

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use clap::Parser;
use serde::{Deserialize, Serialize};
use telekin_protocol::{IceServerConfig, default_ice_servers};

/// 命令行启动参数。
#[derive(Debug, Parser)]
#[command(name = "telekin-signaling", about = "Telekin WebRTC 账号信令与设备管理服务")]
pub struct SignalingCli {
    /// 可选 TOML 配置文件路径。
    #[arg(short, long, env = "TELEKIN_SIGNALING_CONFIG")]
    pub config: Option<PathBuf>,
    /// 覆盖监听地址（例如 `0.0.0.0:9000`）。
    #[arg(short, long, env = "TELEKIN_SIGNALING_LISTEN")]
    pub listen: Option<SocketAddr>,
    /// 持久化数据目录（存放账号、令牌摘要与绑定设备记录）。
    #[arg(long, env = "TELEKIN_DATA_DIR")]
    pub data_dir: Option<PathBuf>,
    /// 可选 PostgreSQL 连接串（配置后使用 PostgreSQL 持久化，首次空库自动导入 accounts.json）。
    #[arg(long, env = "TELEKIN_DATABASE_URL")]
    pub database_url: Option<String>,
    /// 可选前端构建产物目录（存在时由信令服务一并托管）。
    #[arg(long, env = "TELEKIN_STATIC_DIR")]
    pub static_dir: Option<PathBuf>,
}

/// 可选邮件发送配置（用于登录页邮箱验证码找回密码）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MailConfig {
    /// 发件人邮箱地址（例如 `noreply@example.com` 或 QQ 邮箱地址）。
    #[serde(default)]
    pub from_email: String,
    /// 发件人展示名称（默认 `Telekin`）。
    #[serde(default = "default_mail_from_name")]
    pub from_name: String,
    /// SMTP 服务器主机名（例如 `smtp.qq.com`、`smtp.163.com`、`smtp.gmail.com`）。
    #[serde(default)]
    pub smtp_host: Option<String>,
    /// SMTP 端口（默认 `465` 走隐式 TLS；`587` 建议配合 `smtp_security = "starttls"`）。
    #[serde(default = "default_smtp_port")]
    pub smtp_port: u16,
    /// SMTP 安全模式：`tls`（465 隐式 TLS，默认）、`starttls`（587 STARTTLS）或 `none`。
    #[serde(default = "default_smtp_security")]
    pub smtp_security: String,
    /// SMTP 登录用户名（留空默认复用 `from_email`）。
    #[serde(default)]
    pub smtp_username: Option<String>,
    /// SMTP 登录密码或邮箱授权码（严禁入库或输出至日志）。
    #[serde(default)]
    pub smtp_password: Option<String>,
    /// 可选 Resend API Key（配置后若未设置 `smtp_host` 则走 Resend HTTPS 发信）。
    #[serde(default)]
    pub resend_api_key: Option<String>,
}

fn default_mail_from_name() -> String {
    "Telekin".to_string()
}

fn default_smtp_port() -> u16 {
    465
}

fn default_smtp_security() -> String {
    "tls".to_string()
}

/// TOML 配置文件结构。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignalingConfig {
    /// HTTP / WebSocket 监听地址。
    #[serde(default = "default_listen_addr")]
    pub listen_addr: SocketAddr,
    /// 账号与绑定设备持久化目录；测试时可置为 `None` 使用纯内存模式。
    #[serde(default = "default_data_dir")]
    pub data_dir: Option<PathBuf>,
    /// 可选 PostgreSQL 连接串；设置时优先使用 PostgreSQL 持久化存储。
    #[serde(default)]
    pub database_url: Option<String>,
    /// 可选前端静态资源目录（通常指向 `apps/web/dist` 或 `/app/web`）。
    #[serde(default)]
    pub static_dir: Option<PathBuf>,
    /// 下发给已认证控制端与被控端的 ICE (STUN / TURN) 服务器列表。
    #[serde(default = "default_ice_servers")]
    pub ice_servers: Vec<IceServerConfig>,
    /// 单个邮箱在限流时间窗内允许的最大连续登录失败次数。
    #[serde(default = "default_auth_max_failures")]
    pub auth_max_failures: usize,
    /// 认证失败限流滑动窗口（秒）。
    #[serde(default = "default_auth_window_secs")]
    pub auth_window_secs: u64,
    /// 令牌有效期（天），默认 30 天。
    #[serde(default = "default_token_ttl_days")]
    pub token_ttl_days: u64,
    /// 可选邮件发信配置（用于找回密码邮箱验证码）。
    #[serde(default)]
    pub mail: Option<MailConfig>,
}

fn default_listen_addr() -> SocketAddr {
    "0.0.0.0:9000".parse().expect("valid default socket addr")
}

fn default_data_dir() -> Option<PathBuf> {
    Some(PathBuf::from("data"))
}

fn default_auth_max_failures() -> usize {
    5
}

fn default_auth_window_secs() -> u64 {
    60
}

fn default_token_ttl_days() -> u64 {
    30
}

impl Default for SignalingConfig {
    /// 提供服务默认监听地址、数据目录、ICE 列表和认证参数。
    fn default() -> Self {
        Self {
            listen_addr: default_listen_addr(),
            data_dir: default_data_dir(),
            database_url: None,
            static_dir: None,
            ice_servers: default_ice_servers(),
            auth_max_failures: default_auth_max_failures(),
            auth_window_secs: default_auth_window_secs(),
            token_ttl_days: default_token_ttl_days(),
            mail: None,
        }
    }
}

impl SignalingConfig {
    /// 加载 TOML 或默认配置，应用 Clap 已解析的覆盖项，并补齐空 ICE 列表与为零的认证参数。
    /// 文件读取或解析失败时返回带路径的错误。
    pub fn load(cli: &SignalingCli) -> Result<Self, String> {
        let mut cfg = if let Some(path) = &cli.config {
            Self::from_file(path)?
        } else {
            Self::default()
        };

        if let Some(listen) = cli.listen {
            cfg.listen_addr = listen;
        }
        if let Some(data_dir) = &cli.data_dir {
            cfg.data_dir = Some(data_dir.clone());
        }
        if let Some(db_url) = &cli.database_url {
            let trimmed = db_url.trim();
            cfg.database_url = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            };
        }
        if let Some(static_dir) = &cli.static_dir {
            cfg.static_dir = Some(static_dir.clone());
        }
        if cfg.ice_servers.is_empty() {
            cfg.ice_servers = default_ice_servers();
        }
        if cfg.auth_max_failures == 0 {
            cfg.auth_max_failures = default_auth_max_failures();
        }
        if cfg.auth_window_secs == 0 {
            cfg.auth_window_secs = default_auth_window_secs();
        }
        if cfg.token_ttl_days == 0 {
            cfg.token_ttl_days = default_token_ttl_days();
        }
        Ok(cfg)
    }

    /// 读取指定路径并反序列化 TOML，读取或解析失败时返回带路径的错误。
    pub fn from_file(path: &Path) -> Result<Self, String> {
        let content = std::fs::read_to_string(path)
            .map_err(|err| format!("读取信令配置 {} 失败: {}", path.display(), err))?;
        toml::from_str(&content)
            .map_err(|err| format!("解析信令配置 {} 失败: {}", path.display(), err))
    }

    /// 返回隐藏凭据的数据库连接串摘要，供启动日志安全输出。
    pub fn redacted_database_url(&self) -> Option<String> {
        let raw = self.database_url.as_deref()?.trim();
        if raw.is_empty() {
            return None;
        }
        Some(redact_database_url(raw))
    }
}

/// 隐藏连接串中的用户名与密码段，仅保留协议与主机/库名。
fn redact_database_url(raw: &str) -> String {
    if let Some((scheme, rest)) = raw.split_once("://")
        && let Some((_, host_and_db)) = rest.rsplit_once('@')
    {
        return format!("{scheme}://***@{host_and_db}");
    }
    if raw.contains("password=") {
        return raw
            .split_whitespace()
            .map(|part| {
                if part.starts_with("password=") {
                    "password=***"
                } else {
                    part
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
    }
    raw.to_string()
}

#[cfg(test)]
mod tests {
    use super::redact_database_url;

    #[test]
    fn redacts_postgres_uri_and_kv_passwords() {
        assert_eq!(
            redact_database_url("postgres://telekin:super-secret@airouter-db:5432/telekin"),
            "postgres://***@airouter-db:5432/telekin"
        );
        assert_eq!(
            redact_database_url("host=airouter-db user=telekin password=secret dbname=telekin"),
            "host=airouter-db user=telekin password=*** dbname=telekin"
        );
    }
}
