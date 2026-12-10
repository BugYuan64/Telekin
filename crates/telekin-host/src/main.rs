//! Telekin Windows 被控端可执行入口（v2 邮箱登录自动绑定）。
//!
//! 启动流程：
//! 1. 开启 Per-Monitor V2 DPI 感知；
//! 2. 加载邮箱账号凭据（或本地缓存会话令牌）与编码参数；
//! 3. 枚举显示器并探测最优硬件/软件 H.264 编码器；
//! 4. 接入信令服务并自动绑定本机至登录账号，等待同账号控制端连接。
//!
//! 由 Tokio 驱动，使用 `clap` 解析参数、`tracing` 记录日志，并将会话管理委托给 `telekin_host`。

use clap::Parser;
use telekin_host::capture::{enable_dpi_awareness, enumerate_monitors};
use telekin_host::config::{HostCli, HostConfig};
use telekin_host::encoder::probe_encoder;
use telekin_host::signaling::run_host_agent;
use tracing::{error, info};
use tracing_subscriber::EnvFilter;

/// 初始化 DPI 感知和日志后加载配置、探测编码器。启动检查失败时记录错误并以状态码 1 退出。
#[tokio::main]
async fn main() {
    enable_dpi_awareness();

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("telekin_host=info,webrtc=warn")),
        )
        .init();

    let cli = HostCli::parse();
    let config = match HostConfig::load(&cli) {
        Ok(res) => res,
        Err(err) => {
            error!("{err}");
            std::process::exit(1);
        }
    };

    let monitors = enumerate_monitors(config.test_pattern);
    let resolved_encoder = match probe_encoder(&config.ffmpeg_path, config.encoder) {
        Ok(enc) => enc,
        Err(err) => {
            error!("{err}");
            std::process::exit(1);
        }
    };

    info!(
        host_id = %config.host_id,
        display_name = %config.display_name,
        email = ?config.email,
        signaling_url = %config.signaling_url,
        encoder = resolved_encoder.label(),
        fps = config.fps,
        bitrate_kbps = config.bitrate_kbps,
        monitors = monitors.len(),
        audio = config.audio_enabled,
        clipboard = config.clipboard_enabled,
        test_pattern = config.test_pattern,
        "Telekin Windows 被控端启动就绪"
    );

    run_host_agent(config, monitors, resolved_encoder).await;
}
