//! Telekin 信令服务库入口。
//!
//! 通过配置、账号仓储和设备注册表组装 Axum HTTP/WebSocket 服务，供可执行入口和集成测试复用。
//! 共享消息与认证字段由 `telekin-protocol` 定义，监听套接字由调用方管理。

use std::time::{SystemTime, UNIX_EPOCH};

pub mod accounts;
pub mod config;
pub mod http;
pub mod mailer;
mod pg_store;
pub mod registry;
pub mod ws;

pub use accounts::AccountStore;
pub use config::{MailConfig, SignalingCli, SignalingConfig};
pub use http::build_router;
pub use mailer::Mailer;
pub use registry::SignalingState;

/// 为持久化快照、令牌有效期和设备在线记录提供统一的 Unix 毫秒时间戳。
fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
