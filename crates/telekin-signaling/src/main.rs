//! Telekin 信令服务端可执行入口。
//!
//! 通过 Clap 加载启动配置，初始化 tracing 日志，并在 Tokio 上监听和运行 Axum HTTP/WebSocket 服务。
//! 路由构建、账号持久化和会话管理由 `telekin-signaling` 库负责。

use clap::Parser;
use telekin_signaling::{SignalingCli, SignalingConfig, SignalingState, build_router};
use tokio::net::TcpListener;
use tracing::{error, info};
use tracing_subscriber::EnvFilter;

/// 初始化日志、账号仓储和监听套接字，再运行服务。
/// 配置、初始化、绑定或运行失败时记录错误并以状态码 1 退出。
#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("telekin_signaling=info,tower_http=info")),
        )
        .init();

    let cli = SignalingCli::parse();
    let config = match SignalingConfig::load(&cli) {
        Ok(cfg) => cfg,
        Err(err) => {
            error!("{err}");
            std::process::exit(1);
        }
    };

    let listen_addr = config.listen_addr;
    let static_dir = config.static_dir.clone();
    let data_dir = config.data_dir.clone();
    let db_summary = config.redacted_database_url();
    let ice_summary: Vec<String> = config
        .ice_servers
        .iter()
        .map(|s| s.redacted_summary())
        .collect();

    let state = match SignalingState::new_async(config).await {
        Ok(s) => s,
        Err(err) => {
            error!("初始化信令与账号存储失败: {err}");
            std::process::exit(1);
        }
    };
    let storage_backend = state.storage_backend();
    let mail_summary = state.mailer().map(|m| m.redacted_summary());
    let app = build_router(state, static_dir.clone());

    let listener = match TcpListener::bind(listen_addr).await {
        Ok(l) => l,
        Err(err) => {
            error!("绑定信令监听地址 {listen_addr} 失败: {err}");
            std::process::exit(1);
        }
    };

    info!(
        listen_addr = %listen_addr,
        storage = storage_backend,
        database = ?db_summary,
        mail = ?mail_summary,
        data_dir = ?data_dir,
        static_dir = ?static_dir,
        ice_servers = ?ice_summary,
        "Telekin 账号信令服务已启动"
    );

    if let Err(err) = axum::serve(listener, app).await {
        error!("信令服务运行异常退出: {err}");
        std::process::exit(1);
    }
}
