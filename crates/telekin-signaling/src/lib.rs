//! Telekin 零持久化配对与信令服务库。
//!
//! 模块：
//! - `config`：监听地址与 ICE 服务器配置；
//! - `registry`：仅内存的在线主机/控制端/会话路由状态；
//! - `ws`：WebSocket 信令与配对消息处理；
//! - `http`：`/api/health` 与 `/ws` 路由。

pub mod config;
pub mod http;
pub mod registry;
pub mod ws;

pub use config::{SignalingCli, SignalingConfig};
pub use http::build_router;
pub use registry::SignalingState;
