//! Telekin Windows 被控端命令行入口：支持前台运行、Windows Service 管理与二维码配对。

use std::io::{BufRead, Write};
use std::sync::Arc;

use clap::Parser;
use telekin_host::capture::{enable_dpi_awareness, enumerate_monitors};
use telekin_host::config::{HostCli, HostCommand, HostConfig, ServiceAction};
use telekin_host::display::DisplayTopologyManager;
use telekin_host::encoder::{ResolvedEncoder, probe_encoder_excluding};
use telekin_host::gpu_policy::detect_and_evaluate_policy;
use telekin_host::service;
use telekin_host::signaling::{
    HostAgentStatus, HostRunOptions, PairingDecision, PairingPrompt, PairingPromptKind,
    run_host_agent,
};
use telekin_protocol::MonitorInfo;
use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;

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

async fn run(cli: HostCli) -> Result<(), String> {
    match cli.command.clone() {
        Some(HostCommand::Service {
            action: ServiceAction::Install,
        }) => {
            println!("{}", service::install_windows_service(cli.config.as_deref())?);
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
            let session_zero = service::is_session_zero();
            let (result_tx, result_rx) = std::sync::mpsc::sync_channel(1);
            service::run_windows_service_dispatcher(move |shutdown| {
                let result = if session_zero {
                    // Session 0 无法采集交互桌面：转由活动用户会话 worker 运行被控端。
                    service::run_service_host_session(cli.config.as_deref(), shutdown)
                } else {
                    prepare_host(&cli).map(|(config, monitors, encoder)| {
                        let options = HostRunOptions {
                            shutdown,
                            commands: None,
                            on_status: Arc::new(log_status),
                            on_prompt: Some(Arc::new(cli_prompt)),
                        };
                        runtime.block_on(run_host_agent(config, monitors, encoder, options));
                    })
                };
                let _ = result_tx.send(result);
            })?;
            result_rx
                .recv()
                .map_err(|_| "Windows 服务未返回被控端运行结果".to_string())??;
        }
        None => {
            let (config, monitors, encoder) = prepare_host(&cli)?;
            let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
            tokio::spawn(async move {
                let _ = tokio::signal::ctrl_c().await;
                let _ = shutdown_tx.send(true);
            });
            let options = HostRunOptions {
                shutdown: shutdown_rx,
                commands: None,
                on_status: Arc::new(log_status),
                on_prompt: Some(Arc::new(cli_prompt)),
            };
            run_host_agent(config, monitors, encoder, options).await;
        }
    }
    Ok(())
}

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

fn log_status(status: HostAgentStatus) {
    match status {
        HostAgentStatus::Online {
            host_id,
            display_name,
            signaling_url,
            qr_uri,
            fingerprint,
            trusted_controller_count,
            expires_at_ms,
            ..
        } => {
            println!("\n=== Telekin 被控端 ===");
            println!("主机: {display_name} ({host_id})");
            println!("信令: {signaling_url}");
            println!("主机公钥指纹: {fingerprint}");
            println!("已信任手机数: {trusted_controller_count}");
            println!("二维码内容: {qr_uri}");
            println!("过期时间(ms): {expires_at_ms}\n");
        }
        HostAgentStatus::Controlling { controller_name, .. } => {
            println!("[Telekin] 手机 {controller_name} 已连接");
        }
        HostAgentStatus::AlreadyBound {
            controller_name, ..
        } => info!(%controller_name, "该设备已绑定，已复用现有绑定"),
        HostAgentStatus::Connecting => info!("正在连接信令服务..."),
        HostAgentStatus::Stopped => info!("被控端已停止"),
        HostAgentStatus::Error { message } => warn!(%message, "被控端异常"),
    }
}

fn cli_prompt(prompt: PairingPrompt, reply: tokio::sync::oneshot::Sender<PairingDecision>) {
    std::thread::spawn(move || {
        let kind = match prompt.kind {
            PairingPromptKind::NewPairing => "请求配对",
            PairingPromptKind::Reconnect => "请求重新连接",
            PairingPromptKind::SessionConsent => "请求接入会话",
        };
        print!(
            "\n[Telekin] 设备 {}（{}，指纹 {}）{kind}\n输入 y=允许本次, a=始终信任, 其他=拒绝: ",
            prompt.controller_name, prompt.controller_id, prompt.fingerprint
        );
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        let _ = std::io::stdin().lock().read_line(&mut line);
        let decision = match line.trim().to_ascii_lowercase().as_str() {
            "y" | "yes" => PairingDecision::AllowOnce,
            "a" | "always" => PairingDecision::AlwaysTrust,
            _ => PairingDecision::Reject,
        };
        let _ = reply.send(decision);
    });
}
