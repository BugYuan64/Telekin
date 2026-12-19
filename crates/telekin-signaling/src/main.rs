//! Telekin 信令服务可执行入口（零持久化）。

use clap::Parser;
use telekin_signaling::{SignalingCli, SignalingConfig, SignalingState, build_router};
use tokio::net::TcpListener;
use tracing::{error, info};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("telekin_signaling=info")),
        )
        .init();

    let cli = SignalingCli::parse();
    let config = match SignalingConfig::load(&cli) {
        Ok(config) => config,
        Err(err) => {
            error!("{err}");
            std::process::exit(1);
        }
    };

    let listen_addr = config.listen_addr.clone();
    let ice_summary: Vec<String> = config
        .ice_servers
        .iter()
        .map(|server| server.redacted_summary())
        .collect();
    let state = SignalingState::new(config.ice_servers);
    let app = build_router(state);

    let listener = match TcpListener::bind(&listen_addr).await {
        Ok(listener) => listener,
        Err(err) => {
            error!("绑定信令监听地址 {listen_addr} 失败: {err}");
            std::process::exit(1);
        }
    };

    info!(
        listen_addr = %listen_addr,
        protocol_version = telekin_protocol::PROTOCOL_VERSION,
        persistent_storage = false,
        ice_servers = ?ice_summary,
        "Telekin 零持久化配对/信令服务已启动"
    );

    if let Err(err) = axum::serve(listener, app).await {
        error!("信令服务运行异常退出: {err}");
        std::process::exit(1);
    }
}
