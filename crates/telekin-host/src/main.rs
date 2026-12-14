//! Telekin 被控端启动入口，分派前台会话和 Windows 服务命令。

use std::sync::mpsc;

use clap::Parser;
use telekin_host::capture::{enable_dpi_awareness, enumerate_monitors};
use telekin_host::config::{HostCli, HostCommand, HostConfig, ServiceAction};
use telekin_host::display::DisplayTopologyManager;
use telekin_host::encoder::{ResolvedEncoder, probe_encoder_excluding};
use telekin_host::gpu_policy::detect_and_evaluate_policy;
use telekin_host::service;
use telekin_host::signaling::{run_host_agent, run_host_agent_with_control};
use telekin_protocol::MonitorInfo;
use tracing::{error, info};
use tracing_subscriber::EnvFilter;

/// 初始化日志与 DPI 感知，分派启动命令并统一处理失败状态码。
#[tokio::main]
async fn main() {
    enable_dpi_awareness();

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("telekin_host=info,webrtc=warn")),
        )
        .init();

    if let Err(error) = run(HostCli::parse()).await {
        error!("{error}");
        std::process::exit(1);
    }
}

/// 管理命令无需加载登录配置，前台与服务共用启动探测。
async fn run(cli: HostCli) -> Result<(), String> {
    match cli.command {
        Some(HostCommand::Service {
            action: ServiceAction::Install,
        }) => {
            println!(
                "{}",
                service::install_windows_service(cli.config.as_deref())?
            );
        }
        Some(HostCommand::Service {
            action: ServiceAction::Uninstall,
        }) => {
            println!("{}", service::uninstall_windows_service()?);
        }
        Some(HostCommand::Service {
            action: ServiceAction::Status,
        }) => {
            let status = serde_json::json!({
                "service": service::query_service_status(),
                "virtual_display": DisplayTopologyManager::probe_virtual_display(),
            });
            println!("{status:#}");
        }
        Some(HostCommand::Service {
            action: ServiceAction::Run,
        }) => {
            let runtime = tokio::runtime::Handle::current();
            let (result_tx, result_rx) = mpsc::sync_channel(1);
            service::run_windows_service_dispatcher(move |shutdown| {
                let result = prepare_host(&cli).map(|(config, monitors, encoder)| {
                    runtime.block_on(run_host_agent_with_control(
                        config,
                        monitors,
                        encoder,
                        shutdown,
                        |_| {},
                    ));
                });
                let _ = result_tx.send(result);
            })?;
            result_rx
                .recv()
                .map_err(|_| "Windows 服务未返回被控端运行结果".to_string())??;
        }
        None => {
            let (config, monitors, encoder) = prepare_host(&cli)?;
            run_host_agent(config, monitors, encoder).await;
        }
    }
    Ok(())
}

/// 加载登录配置，枚举显示器并探测 H.264 编码器。
fn prepare_host(cli: &HostCli) -> Result<(HostConfig, Vec<MonitorInfo>, ResolvedEncoder), String> {
    let config = HostConfig::load(cli)?;
    let monitors = enumerate_monitors(config.test_pattern);
    let gpu_policy = detect_and_evaluate_policy(
        config.codec_policy_path.as_deref(),
        &config.disabled_encoders,
        &config.disabled_codecs,
    );
    let disabled_h264 = gpu_policy.disabled_h264_backends();
    let resolved_encoder =
        probe_encoder_excluding(&config.ffmpeg_path, config.encoder, &disabled_h264)?;

    info!(
        host_id = %config.host_id,
        display_name = %config.display_name,
        email = ?config.email,
        signaling_url = %config.signaling_url,
        encoder = resolved_encoder.label(),
        gpu = ?gpu_policy.primary_gpu,
        prefer_gpu_nv12 = config.prefer_gpu_nv12,
        fps = config.fps,
        bitrate_kbps = config.bitrate_kbps,
        monitors = monitors.len(),
        audio = config.audio_enabled,
        clipboard = config.clipboard_enabled,
        test_pattern = config.test_pattern,
        "Telekin Windows 被控端启动就绪"
    );
    Ok((config, monitors, resolved_encoder))
}
