//! Windows 被控端信令循环：主机身份上线、二维码配对、挑战签名鉴权与会话生命周期。
//!
//! 流程：
//! 1. 读取本机 Ed25519 身份与受信任手机列表；
//! 2. 连接信令服务发送 `HostHello`，收到 `HostRegistered` 后本地生成一次性二维码并回调状态；
//! 3. 处理 `PairRequest`（弹窗确认 允许本次/始终信任/拒绝）、`ControllerHello`/`AuthProof`（挑战签名）；
//! 4. 处理 `IncomingSession` 创建 `HostRtcSession`，转发 SDP/ICE，断线或命令吊销时清理。

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use telekin_protocol::{
    ErrorCode, HostCapabilities, HostSummary, IceServerConfig, MonitorInfo, PairingQrPayload,
    SignalingMessage, auth_proof_sig_message, ed25519_sign, ed25519_verify, host_authorized_sig_message,
    host_hello_sig_message, now_unix_ms, pair_accepted_sig_message, public_key_fingerprint,
    random_token_b64, validate_device_id, validate_public_key_b64,
};
use tokio::sync::{mpsc, oneshot, watch};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;
use tracing::{error, info, warn};

use crate::agent_hub::AgentControlHub;
use crate::config::{HostConfig, MAX_STREAM_FPS};
use crate::encoder::ResolvedEncoder;
use crate::identity::{HostIdentity, PairingQr, TrustedController, TrustedControllerStore};
use crate::ipc_server::run_ipc_server;
use crate::rtc::{HostRtcSession, select_monitor};

/// 本机用户在收到控制端接入确认弹窗时作出的裁决（兼容 RTC 会话可选接入确认）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostConsentDecision {
    Approve,
    ApproveAndTrust,
    Reject(Option<String>),
}

/// 异步接入确认回调：参数为 `(session_id, client_name, reply_tx)`。
pub type ConsentHandler = Arc<
    dyn Fn(String, String, oneshot::Sender<HostConsentDecision>) + Send + Sync,
>;

/// 配对确认类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairingPromptKind {
    NewPairing,
    Reconnect,
    /// 已绑定设备发起会话时，`require_consent=true` 触发的会话级接入确认。
    SessionConsent,
}

/// 主机弹窗确认请求。
#[derive(Debug, Clone)]
pub struct PairingPrompt {
    pub request_id: String,
    pub kind: PairingPromptKind,
    pub host_id: String,
    pub controller_id: String,
    pub controller_name: String,
    pub controller_public_key: String,
    pub fingerprint: String,
}

/// 用户在 Windows 弹窗中的选择。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairingDecision {
    /// 允许本次配对/连接，不写入长期信任列表（下次连接需再次确认）。
    AllowOnce,
    /// 始终信任：写入本地 `trusted-controllers.json`，后续免确认重连。
    AlwaysTrust,
    /// 拒绝。
    Reject,
}

/// 弹窗回调：接收请求与一次性回复通道。
pub type PairingPromptHandler = Arc<dyn Fn(PairingPrompt, oneshot::Sender<PairingDecision>) + Send + Sync>;

/// 主机运行状态（推送给 Windows 轻壳/托盘与 CLI）。
#[derive(Debug, Clone)]
pub enum HostAgentStatus {
    Stopped,
    Connecting,
    Online {
        host_id: String,
        display_name: String,
        signaling_url: String,
        qr_uri: String,
        qr_svg: String,
        qr_payload: String,
        expires_at_ms: u64,
        fingerprint: String,
        trusted_controller_count: usize,
    },
    Controlling {
        host_id: String,
        controller_id: String,
        controller_name: String,
    },
    /// 已绑定的手机重新扫描二维码：主机自动复用现有绑定并通知界面显示“该设备已绑定”。
    AlreadyBound {
        controller_id: String,
        controller_name: String,
    },
    Error {
        message: String,
    },
}

/// Windows 轻壳/托盘通知主机执行的控制命令。
#[derive(Debug, Clone)]
pub enum HostCommand {
    RefreshQr,
    RevokeController(String),
    RevokeAllControllers,
}

/// 主机运行选项与回调。
pub struct HostRunOptions {
    pub shutdown: watch::Receiver<bool>,
    pub commands: Option<mpsc::Receiver<HostCommand>>,
    pub on_status: Arc<dyn Fn(HostAgentStatus) + Send + Sync>,
    pub on_prompt: Option<PairingPromptHandler>,
}

impl HostRunOptions {
    /// CLI 默认选项：状态输出到日志，配对请求默认拒绝（由调用方覆盖）。
    pub fn with_status_logger(shutdown: watch::Receiver<bool>) -> Self {
        Self {
            shutdown,
            commands: None,
            on_status: Arc::new(|status| match status {
                HostAgentStatus::Online {
                    host_id,
                    display_name,
                    signaling_url,
                    qr_uri,
                    ..
                } => info!(%host_id, %display_name, %signaling_url, qr = %qr_uri, "等待手机扫码配对"),
                HostAgentStatus::Controlling {
                    host_id,
                    controller_name,
                    ..
                } => info!(%host_id, %controller_name, "手机已连接控制"),
                HostAgentStatus::AlreadyBound {
                    controller_name, ..
                } => info!(%controller_name, "已绑定手机重复请求配对，已复用现有绑定"),
                HostAgentStatus::Connecting => info!("正在连接信令服务..."),
                HostAgentStatus::Stopped => info!("被控端已停止"),
                HostAgentStatus::Error { message } => error!(%message, "被控端异常"),
            }),
            on_prompt: None,
        }
    }
}

struct ActiveSession {
    session: HostRtcSession,
    closed_rx: watch::Receiver<bool>,
}

/// 运行被控端信令主循环；直到 `options.shutdown` 变为 true 后返回。
pub async fn run_host_agent(
    config: HostConfig,
    monitors: Vec<MonitorInfo>,
    resolved_encoder: ResolvedEncoder,
    mut options: HostRunOptions,
) {
    // 统一由被控端运行时确保 Windows UDP 入站放行规则，覆盖桌面壳、服务与 CLI。
    // 无管理员权限时静默失败，不阻塞启动；仅在 Windows 生效。
    let _ = crate::net::ensure_self_firewall_rule();
    if let Err(err) = crate::config::migrate_legacy_state() {
        warn!(%err, "迁移旧版主机状态目录失败");
    }
    let state_dir = crate::config::state_dir();
    let mut identity = match HostIdentity::load_or_create(&state_dir, &config.display_name) {
        Ok(identity) => identity,
        Err(err) => {
            (options.on_status)(HostAgentStatus::Error { message: err });
            return;
        }
    };
    if identity.display_name != config.display_name {
        identity.display_name = config.display_name.clone();
        if let Err(err) = identity.save(&state_dir) {
            warn!(%err, "更新主机显示名失败");
        }
    }
    let mut trusted = TrustedControllerStore::load(&state_dir);
    let capabilities = HostCapabilities {
        video_codecs: vec!["H264".to_string()],
        audio: config.audio_enabled,
        clipboard: config.clipboard_enabled,
        max_fps: MAX_STREAM_FPS,
    };
    let initial_monitor = select_monitor(&monitors, config.monitor_index);
    let agent_hub = AgentControlHub::new(
        initial_monitor,
        monitors.clone(),
        config.disable_input,
        config.clipboard_enabled,
        config.test_pattern,
    );
    let ipc_task = if !config.disable_ipc && !*options.shutdown.borrow() {
        let pipe_name = config.ipc_pipe.clone();
        let hub_for_ipc = Arc::clone(&agent_hub);
        let ipc_shutdown = options.shutdown.clone();
        info!(pipe = %pipe_name, "启动本机外部 MCP Agent IPC 监听服务");
        Some(tokio::spawn(async move {
            if let Err(err) = run_ipc_server(pipe_name.clone(), hub_for_ipc, ipc_shutdown).await {
                warn!(pipe = %pipe_name, error = %err, "本机 MCP IPC 监听异常退出");
            }
        }))
    } else {
        None
    };
    let mut backoff_secs = 1u64;

    while !*options.shutdown.borrow() {
        (options.on_status)(HostAgentStatus::Connecting);
        match run_connection(
            &config,
            &identity,
            &mut trusted,
            &state_dir,
            &monitors,
            &capabilities,
            resolved_encoder,
            Arc::clone(&agent_hub),
            &mut options,
        )
        .await
        {
            ConnectionExit::Stopped => break,
            ConnectionExit::Retryable(message) => {
                if !*options.shutdown.borrow() {
                    (options.on_status)(HostAgentStatus::Error { message });
                    tokio::select! {
                        _ = options.shutdown.changed() => break,
                        _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
                    }
                    backoff_secs = (backoff_secs * 2).min(8);
                }
            }
        }
    }
    let _ = agent_hub.cancel_builtin_task(None).await;
    if let Some(mut task) = ipc_task
        && tokio::time::timeout(Duration::from_secs(1), &mut task)
            .await
            .is_err()
    {
        task.abort();
    }
    (options.on_status)(HostAgentStatus::Stopped);
}

enum ConnectionExit {
    Stopped,
    Retryable(String),
}

/// 构造并向信令服务发送配对确认（含主机签名），供首次配对与已绑定设备复用路径共用。
fn send_pair_accepted(
    out_tx: &mpsc::Sender<SignalingMessage>,
    identity: &HostIdentity,
    controller_id: &str,
    controller_public_key: &str,
    monitors: &[MonitorInfo],
    capabilities: &HostCapabilities,
    ice_servers: &[IceServerConfig],
) -> bool {
    let ts = now_unix_ms();
    let host_signature = match ed25519_sign(
        &identity.host_private_key,
        &pair_accepted_sig_message(
            &identity.host_id,
            controller_id,
            controller_public_key,
            ts,
        ),
    ) {
        Ok(sig) => sig,
        Err(err) => {
            warn!(%err, "主机配对签名失败");
            return false;
        }
    };
    let _ = out_tx.try_send(SignalingMessage::PairAccepted {
        host_id: identity.host_id.clone(),
        controller_id: controller_id.to_string(),
        host_signature,
        timestamp_ms: ts,
        monitors: monitors.to_vec(),
        capabilities: capabilities.clone(),
        ice_servers: ice_servers.to_vec(),
    });
    true
}

fn make_qr(identity: &HostIdentity, config: &HostConfig) -> Result<PairingQr, String> {
    identity.build_pairing_qr(&config.signaling_url, config.pair_ttl_secs)
}

fn emit_online(
    options: &HostRunOptions,
    config: &HostConfig,
    identity: &HostIdentity,
    qr: &PairingQr,
    trusted: &TrustedControllerStore,
) {
    (options.on_status)(HostAgentStatus::Online {
        host_id: identity.host_id.clone(),
        display_name: config.display_name.clone(),
        signaling_url: config.signaling_url.clone(),
        qr_uri: qr.uri.clone(),
        qr_svg: qr.svg.clone(),
        qr_payload: qr.uri.clone(),
        expires_at_ms: qr.payload.expires_at_ms,
        fingerprint: qr.fingerprint.clone(),
        trusted_controller_count: trusted.controllers.len(),
    });
}

async fn next_command(
    commands: &mut Option<mpsc::Receiver<HostCommand>>,
) -> Option<HostCommand> {
    match commands.as_mut() {
        Some(rx) => rx.recv().await,
        None => std::future::pending().await,
    }
}

async fn wait_session_closed(closed: &mut Option<watch::Receiver<bool>>) {
    match closed.as_mut() {
        Some(rx) => {
            let _ = rx.wait_for(|closed| *closed).await;
        }
        None => std::future::pending().await,
    }
}

async fn ask_prompt(
    options: &mut HostRunOptions,
    prompt: PairingPrompt,
) -> PairingDecision {
    let Some(handler) = options.on_prompt.clone() else {
        return PairingDecision::Reject;
    };
    let (tx, rx) = oneshot::channel();
    handler(prompt, tx);
    tokio::select! {
        _ = options.shutdown.changed() => PairingDecision::Reject,
        res = tokio::time::timeout(Duration::from_secs(60), rx) => {
            res.ok().and_then(Result::ok).unwrap_or(PairingDecision::Reject)
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_connection(
    config: &HostConfig,
    identity: &HostIdentity,
    trusted: &mut TrustedControllerStore,
    state_dir: &std::path::Path,
    monitors: &[MonitorInfo],
    capabilities: &HostCapabilities,
    resolved_encoder: ResolvedEncoder,
    agent_hub: Arc<AgentControlHub>,
    options: &mut HostRunOptions,
) -> ConnectionExit {
    let (ws_stream, _) = tokio::select! {
        biased;
        _ = options.shutdown.changed() => return ConnectionExit::Stopped,
        result = connect_async(&config.signaling_url) => match result {
            Ok(pair) => pair,
            Err(err) => return ConnectionExit::Retryable(format!("连接信令服务失败: {err}")),
        },
    };
    let (mut ws_sink, mut ws_stream) = ws_stream.split();
    let (out_tx, mut out_rx) = mpsc::channel::<SignalingMessage>(256);
    let writer = tokio::spawn(async move {
        while let Some(message) = out_rx.recv().await {
            match serde_json::to_string(&message) {
                Ok(text) => {
                    if ws_sink.send(Message::Text(text.into())).await.is_err() {
                        break;
                    }
                }
                Err(err) => warn!(%err, "序列化信令消息失败"),
            }
        }
    });

    let now = now_unix_ms();
    let signature = match ed25519_sign(
        &identity.host_private_key,
        &host_hello_sig_message(
            &identity.host_id,
            &identity.host_public_key,
            &config.display_name,
            now,
        ),
    ) {
        Ok(sig) => sig,
        Err(err) => {
            writer.abort();
            return ConnectionExit::Retryable(format!("主机签名失败: {err}"));
        }
    };
    let _ = out_tx
        .send(SignalingMessage::HostHello {
            host_id: identity.host_id.clone(),
            host_public_key: identity.host_public_key.clone(),
            display_name: config.display_name.clone(),
            timestamp_ms: now,
            signature,
            monitors: monitors.to_vec(),
            capabilities: capabilities.clone(),
        })
        .await;

    let mut ice_servers: Vec<IceServerConfig> = Vec::new();
    let mut current_qr: Option<PairingQr> = None;
    let mut session_allowed: HashMap<String, (String, String)> = HashMap::new(); // controller_id -> (name, pubkey)
    let mut pending_challenges: HashMap<String, (String, String, String)> = HashMap::new();
    let mut authorized_controller: Option<(String, String, String)> = None;
    let mut active_session: Option<ActiveSession> = None;
    let mut active_closed: Option<watch::Receiver<bool>> = None;
    let mut registered = false;
    let mut heartbeat = tokio::time::interval(Duration::from_secs(20));
    heartbeat.tick().await;
    let mut qr_ticker = tokio::time::interval(Duration::from_secs(1));
    qr_ticker.tick().await;

    loop {
        tokio::select! {
            biased;
            _ = options.shutdown.changed() => {
                if *options.shutdown.borrow() {
                    cleanup_session(&mut active_session).await;
                    writer.abort();
                    return ConnectionExit::Stopped;
                }
            }
            command = next_command(&mut options.commands) => {
                let Some(command) = command else { continue };
                handle_command(
                    command,
                    identity,
                    config,
                    trusted,
                    state_dir,
                    &mut session_allowed,
                    &mut authorized_controller,
                    &mut active_session,
                    &mut current_qr,
                    &out_tx,
                    options,
                )
                .await;
                active_closed = active_session.as_ref().map(|active| active.closed_rx.clone());
            }
            _ = wait_session_closed(&mut active_closed) => {
                active_closed = None;
                if let Some(active) = active_session.take() {
                    active.session.shutdown().await;
                    info!(session_id = %active.session.session_id, "WebRTC 会话已结束");
                }
                if registered && let Some(qr) = current_qr.as_ref() {
                    emit_online(options, config, identity, qr, trusted);
                }
            }
            _ = heartbeat.tick() => {
                if out_tx.try_send(SignalingMessage::Ping { ts_ms: now_unix_ms() }).is_err() {
                    cleanup_session(&mut active_session).await;
                    writer.abort();
                    return ConnectionExit::Retryable("信令心跳发送队列拥塞".to_string());
                }
            }
            _ = qr_ticker.tick() => {
                if registered
                    && let Some(qr) = current_qr.as_ref()
                    && now_unix_ms() >= qr.payload.expires_at_ms
                {
                    match make_qr(identity, config) {
                        Ok(qr) => {
                            current_qr = Some(qr);
                            emit_online(options, config, identity, current_qr.as_ref().unwrap(), trusted);
                            info!("二维码配对码已刷新");
                        }
                        Err(err) => warn!(%err, "刷新二维码失败"),
                    }
                }
            }
            frame = ws_stream.next() => {
                let Some(frame_result) = frame else {
                    cleanup_session(&mut active_session).await;
                    writer.abort();
                    return ConnectionExit::Retryable("信令 WebSocket 流已关闭".to_string());
                };
                let frame = match frame_result {
                    Ok(frame) => frame,
                    Err(err) => {
                        cleanup_session(&mut active_session).await;
                        writer.abort();
                        return ConnectionExit::Retryable(format!("读取信令帧失败: {err}"));
                    }
                };
                let Message::Text(text) = frame else {
                    if matches!(frame, Message::Close(_)) {
                        cleanup_session(&mut active_session).await;
                        writer.abort();
                        return ConnectionExit::Retryable("服务端关闭了 WebSocket".to_string());
                    }
                    continue;
                };
                let parsed: SignalingMessage = match serde_json::from_str(&text) {
                    Ok(message) => message,
                    Err(err) => {
                        warn!(%err, "忽略无法解析的信令 JSON");
                        continue;
                    }
                };
                match parsed {
                    SignalingMessage::HostRegistered { host_id, ice_servers: servers } => {
                        if host_id != identity.host_id {
                            continue;
                        }
                        ice_servers = servers;
                        match make_qr(identity, config) {
                            Ok(qr) => {
                                registered = true;
                                emit_online(options, config, identity, &qr, trusted);
                                current_qr = Some(qr);
                                info!(host_id = %identity.host_id, "主机已上线，等待手机扫码配对");
                            }
                            Err(err) => {
                                cleanup_session(&mut active_session).await;
                                writer.abort();
                                return ConnectionExit::Retryable(err);
                            }
                        }
                    }
                    SignalingMessage::PairRequest {
                        host_id,
                        pair_nonce,
                        controller_id,
                        controller_name,
                        controller_public_key,
                    } => {
                        if host_id != identity.host_id {
                            continue;
                        }
                        if validate_device_id(&controller_id).is_err()
                            || validate_public_key_b64(&controller_public_key).is_err()
                        {
                            let _ = out_tx.try_send(SignalingMessage::PairRejected {
                                host_id: identity.host_id.clone(),
                                controller_id,
                                code: ErrorCode::InvalidPayload,
                                reason: "配对请求参数无效".to_string(),
                            });
                            continue;
                        }
                        let now = now_unix_ms();
                        let valid_nonce = current_qr
                            .as_ref()
                            .is_some_and(|qr| qr.payload.pair_nonce == pair_nonce && now <= qr.payload.expires_at_ms);
                        if !valid_nonce {
                            let _ = out_tx.try_send(SignalingMessage::PairRejected {
                                host_id: identity.host_id.clone(),
                                controller_id,
                                code: ErrorCode::PairingExpired,
                                reason: "二维码已过期或无效，请刷新后重新扫描".to_string(),
                            });
                            continue;
                        }
                        let already_bound = trusted
                            .find(&controller_id)
                            .is_some_and(|entry| entry.controller_public_key == controller_public_key)
                            || session_allowed
                                .get(&controller_id)
                                .is_some_and(|(_, public_key)| public_key == &controller_public_key);
                        if already_bound {
                            // 该手机已在本机绑定列表中：不再重复弹出配对确认，自动复用现有信任关系。
                            let _ = send_pair_accepted(
                                &out_tx,
                                identity,
                                &controller_id,
                                &controller_public_key,
                                monitors,
                                capabilities,
                                &ice_servers,
                            );
                            (options.on_status)(HostAgentStatus::AlreadyBound {
                                controller_id: controller_id.clone(),
                                controller_name: controller_name.clone(),
                            });
                            if let Ok(qr) = make_qr(identity, config) {
                                current_qr = Some(qr);
                                emit_online(
                                    options,
                                    config,
                                    identity,
                                    current_qr.as_ref().unwrap(),
                                    trusted,
                                );
                            }
                            continue;
                        }
                        let fingerprint = public_key_fingerprint(&controller_public_key).unwrap_or_default();
                        let decision = ask_prompt(
                            options,
                            PairingPrompt {
                                request_id: random_token_b64(12),
                                kind: PairingPromptKind::NewPairing,
                                host_id: identity.host_id.clone(),
                                controller_id: controller_id.clone(),
                                controller_name: controller_name.clone(),
                                controller_public_key: controller_public_key.clone(),
                                fingerprint,
                            },
                        )
                        .await;
                        match decision {
                            PairingDecision::Reject => {
                                let _ = out_tx.try_send(SignalingMessage::PairRejected {
                                    host_id: identity.host_id.clone(),
                                    controller_id,
                                    code: ErrorCode::Unauthorized,
                                    reason: "本机用户拒绝了配对请求".to_string(),
                                });
                            }
                            PairingDecision::AllowOnce | PairingDecision::AlwaysTrust => {
                                if matches!(decision, PairingDecision::AlwaysTrust) {
                                    trusted.upsert(TrustedController {
                                        controller_id: controller_id.clone(),
                                        controller_name: controller_name.clone(),
                                        controller_public_key: controller_public_key.clone(),
                                        paired_at_ms: now,
                                    });
                                    if let Err(err) = trusted.save(state_dir) {
                                        warn!(%err, "保存受信任手机列表失败");
                                    }
                                } else {
                                    session_allowed.insert(
                                        controller_id.clone(),
                                        (controller_name.clone(), controller_public_key.clone()),
                                    );
                                }
                                if !send_pair_accepted(
                                    &out_tx,
                                    identity,
                                    &controller_id,
                                    &controller_public_key,
                                    monitors,
                                    capabilities,
                                    &ice_servers,
                                ) {
                                    continue;
                                }
                                // 配对码一次性消费后立即刷新，防止截图复用
                                if let Ok(qr) = make_qr(identity, config) {
                                    current_qr = Some(qr);
                                    emit_online(options, config, identity, current_qr.as_ref().unwrap(), trusted);
                                }
                            }
                        }
                    }
                    SignalingMessage::ControllerHello {
                        host_id,
                        controller_id,
                        controller_name,
                        controller_public_key,
                    } => {
                        if host_id != identity.host_id {
                            continue;
                        }
                        if validate_device_id(&controller_id).is_err()
                            || validate_public_key_b64(&controller_public_key).is_err()
                        {
                            continue;
                        }
                        let trusted_match = trusted.find(&controller_id).map(|entry| {
                            entry.controller_public_key == controller_public_key
                        });
                        let allowed = match trusted_match {
                            Some(true) => true,
                            Some(false) => {
                                let _ = out_tx.try_send(SignalingMessage::PairRejected {
                                    host_id: identity.host_id.clone(),
                                    controller_id,
                                    code: ErrorCode::InvalidSignature,
                                    reason: "设备公钥与已绑定记录不一致".to_string(),
                                });
                                continue;
                            }
                            None => {
                                let once_allowed = session_allowed
                                    .get(&controller_id)
                                    .is_some_and(|(_, key)| key == &controller_public_key);
                                if once_allowed {
                                    true
                                } else {
                                    let fingerprint = public_key_fingerprint(&controller_public_key).unwrap_or_default();
                                    let decision = ask_prompt(
                                        options,
                                        PairingPrompt {
                                            request_id: random_token_b64(12),
                                            kind: PairingPromptKind::Reconnect,
                                            host_id: identity.host_id.clone(),
                                            controller_id: controller_id.clone(),
                                            controller_name: controller_name.clone(),
                                            controller_public_key: controller_public_key.clone(),
                                            fingerprint,
                                        },
                                    )
                                    .await;
                                    match decision {
                                        PairingDecision::Reject => {
                                            let _ = out_tx.try_send(SignalingMessage::PairRejected {
                                                host_id: identity.host_id.clone(),
                                                controller_id,
                                                code: ErrorCode::Unauthorized,
                                                reason: "本机用户拒绝了连接请求".to_string(),
                                            });
                                            continue;
                                        }
                                        PairingDecision::AllowOnce => {
                                            session_allowed.insert(
                                                controller_id.clone(),
                                                (controller_name.clone(), controller_public_key.clone()),
                                            );
                                            true
                                        }
                                        PairingDecision::AlwaysTrust => {
                                            trusted.upsert(TrustedController {
                                                controller_id: controller_id.clone(),
                                                controller_name: controller_name.clone(),
                                                controller_public_key: controller_public_key.clone(),
                                                paired_at_ms: now_unix_ms(),
                                            });
                                            if let Err(err) = trusted.save(state_dir) {
                                                warn!(%err, "保存受信任手机列表失败");
                                            }
                                            if registered && let Some(qr) = current_qr.as_ref() {
                                                emit_online(options, config, identity, qr, trusted);
                                            }
                                            true
                                        }
                                    }
                                }
                            }
                        };
                        if allowed {
                            let nonce = random_token_b64(24);
                            pending_challenges.insert(
                                controller_id.clone(),
                                (nonce.clone(), controller_public_key, controller_name),
                            );
                            let _ = out_tx.try_send(SignalingMessage::AuthChallenge {
                                host_id: identity.host_id.clone(),
                                controller_id,
                                nonce,
                            });
                        }
                    }
                    SignalingMessage::AuthProof {
                        host_id,
                        controller_id,
                        signature,
                    } => {
                        if host_id != identity.host_id {
                            continue;
                        }
                        let Some((nonce, controller_public_key, controller_name)) =
                            pending_challenges.get(&controller_id).cloned()
                        else {
                            continue;
                        };
                        let message = auth_proof_sig_message(&identity.host_id, &controller_id, &nonce);
                        if ed25519_verify(&controller_public_key, &message, &signature).is_err() {
                            let _ = out_tx.try_send(SignalingMessage::PairRejected {
                                host_id: identity.host_id.clone(),
                                controller_id,
                                code: ErrorCode::InvalidSignature,
                                reason: "设备签名校验失败".to_string(),
                            });
                            continue;
                        }
                        pending_challenges.remove(&controller_id);
                        let ts = now_unix_ms();
                        let host_signature = match ed25519_sign(
                            &identity.host_private_key,
                            &host_authorized_sig_message(&identity.host_id, &controller_id, &nonce),
                        ) {
                            Ok(sig) => sig,
                            Err(_) => continue,
                        };
                        authorized_controller = Some((
                            controller_id.clone(),
                            controller_name.clone(),
                            controller_public_key.clone(),
                        ));
                        let _ = out_tx.try_send(SignalingMessage::ControllerAuthorized {
                            host_id: identity.host_id.clone(),
                            controller_id,
                            host_signature,
                            timestamp_ms: ts,
                        });
                    }
                    SignalingMessage::IncomingSession {
                        session_id,
                        controller_id,
                        controller_name,
                        controller_public_key: session_controller_public_key,
                        ice_servers: session_ice,
                    } => {
                        let authorized = authorized_controller.as_ref().is_some_and(
                            |(id, _, public_key)| {
                                id == &controller_id
                                    && session_controller_public_key.as_deref()
                                        == Some(public_key.as_str())
                            },
                        );
                        if !authorized {
                            let _ = out_tx.try_send(SignalingMessage::SessionClose {
                                session_id,
                                reason: Some("unauthorized".to_string()),
                            });
                            continue;
                        }
                        let controller_public_key = authorized_controller
                            .as_ref()
                            .map(|(_, _, key)| key.clone())
                            .unwrap_or_default();
                        let trusted_device = trusted.find(&controller_id).is_some_and(|entry| {
                            entry.controller_public_key == controller_public_key
                        });
                        if config.require_consent && !trusted_device {
                            let fingerprint =
                                public_key_fingerprint(&controller_public_key).unwrap_or_default();
                            let decision = ask_prompt(
                                options,
                                PairingPrompt {
                                    request_id: random_token_b64(12),
                                    kind: PairingPromptKind::SessionConsent,
                                    host_id: identity.host_id.clone(),
                                    controller_id: controller_id.clone(),
                                    controller_name: controller_name.clone(),
                                    controller_public_key: controller_public_key.clone(),
                                    fingerprint,
                                },
                            )
                            .await;
                            match decision {
                                PairingDecision::Reject => {
                                    let _ = out_tx.try_send(SignalingMessage::SessionClose {
                                        session_id,
                                        reason: Some("consent_rejected".to_string()),
                                    });
                                    continue;
                                }
                                PairingDecision::AlwaysTrust => {
                                    trusted.upsert(TrustedController {
                                        controller_id: controller_id.clone(),
                                        controller_name: controller_name.clone(),
                                        controller_public_key: controller_public_key.clone(),
                                        paired_at_ms: now_unix_ms(),
                                    });
                                    if let Err(err) = trusted.save(state_dir) {
                                        warn!(%err, "保存受信任手机列表失败");
                                    }
                                }
                                PairingDecision::AllowOnce => {}
                            }
                        }
                        cleanup_session(&mut active_session).await;
                        active_closed = None;
                        match HostRtcSession::start(
                            session_id.clone(),
                            controller_name.clone(),
                            session_ice,
                            config.clone(),
                            monitors.to_vec(),
                            resolved_encoder,
                            out_tx.clone(),
                            Arc::clone(&agent_hub),
                        )
                        .await
                        {
                            Ok(session) => {
                                let closed_rx = session.subscribe_closed();
                                active_closed = Some(closed_rx.clone());
                                active_session = Some(ActiveSession { session, closed_rx });
                                (options.on_status)(HostAgentStatus::Controlling {
                                    host_id: identity.host_id.clone(),
                                    controller_id,
                                    controller_name,
                                });
                            }
                            Err(err) => {
                                error!(session_id = %session_id, error = %err, "初始化 WebRTC 会话失败");
                                let _ = out_tx.try_send(SignalingMessage::SessionClose {
                                    session_id,
                                    reason: Some(format!("host_init_failed: {err}")),
                                });
                            }
                        }
                    }
                    SignalingMessage::RtcOffer {
                        session_id,
                        sdp,
                        signature,
                    } => {
                        if let Some(active) = active_session.as_ref()
                            && active.session.session_id == session_id
                        {
                            let controller_public_key = authorized_controller
                                .as_ref()
                                .map(|(_, _, key)| key.clone());
                            let verified = match (&signature, controller_public_key.as_deref()) {
                                (Some(sig), Some(public_key)) => ed25519_verify(
                                    public_key,
                                    &telekin_protocol::sdp_offer_sig_message(&session_id, &sdp),
                                    sig,
                                )
                                .is_ok(),
                                _ => false,
                            };
                            if !verified {
                                error!(session_id = %session_id, "SDP Offer 签名校验失败，忽略该 Offer");
                                let _ = out_tx.try_send(SignalingMessage::Error {
                                    code: ErrorCode::InvalidSignature,
                                    message: "控制端 SDP Offer 签名校验失败".to_string(),
                                });
                                continue;
                            }
                            match active.session.accept_offer(sdp).await {
                                Ok(answer_sdp) => {
                                    let answer_signature = ed25519_sign(
                                        &identity.host_private_key,
                                        &telekin_protocol::sdp_answer_sig_message(
                                            &session_id,
                                            &answer_sdp,
                                        ),
                                    )
                                    .ok();
                                    let _ = out_tx.try_send(SignalingMessage::RtcAnswer {
                                        session_id,
                                        sdp: answer_sdp,
                                        signature: answer_signature,
                                    });
                                }
                                Err(err) => {
                                    error!(session_id = %session_id, error = %err, "处理 SDP Offer 失败（保留会话等待重试）");
                                    let _ = out_tx.try_send(SignalingMessage::Error {
                                        code: ErrorCode::InvalidPayload,
                                        message: format!("处理 SDP Offer 失败: {err}"),
                                    });
                                }
                            }
                        }
                    }
                    SignalingMessage::RtcIceCandidate {
                        session_id,
                        candidate,
                        sdp_mid,
                        sdp_mline_index,
                    } => {
                        if let Some(active) = active_session.as_ref()
                            && active.session.session_id == session_id
                            && let Err(err) = active
                                .session
                                .add_ice_candidate(candidate, sdp_mid, sdp_mline_index)
                                .await
                        {
                            warn!(session_id = %session_id, error = %err, "注入 ICE 候选失败");
                        }
                    }
                    SignalingMessage::SessionClose { session_id, reason } => {
                        if active_session
                            .as_ref()
                            .is_some_and(|active| active.session.session_id == session_id)
                        {
                            info!(session_id = %session_id, reason = ?reason, "收到会话关闭通知");
                            cleanup_session(&mut active_session).await;
                            active_closed = None;
                            if registered && let Some(qr) = current_qr.as_ref() {
                                emit_online(options, config, identity, qr, trusted);
                            }
                        }
                    }
                    SignalingMessage::ControllerUnbind {
                        host_id,
                        controller_id,
                    } => {
                        if host_id != identity.host_id {
                            continue;
                        }
                        let removed = trusted.remove(&controller_id);
                        if removed && let Err(err) = trusted.save(state_dir) {
                            warn!(%err, "保存受信任手机列表失败");
                        }
                        session_allowed.remove(&controller_id);
                        pending_challenges.remove(&controller_id);
                        if authorized_controller
                            .as_ref()
                            .is_some_and(|(id, _, _)| id == &controller_id)
                        {
                            authorized_controller = None;
                            cleanup_session(&mut active_session).await;
                            active_closed = None;
                        }
                        if registered && let Some(qr) = current_qr.as_ref() {
                            emit_online(options, config, identity, qr, trusted);
                        }
                    }
                    SignalingMessage::Ping { ts_ms } => {
                        let _ = out_tx.try_send(SignalingMessage::Pong { ts_ms });
                    }
                    SignalingMessage::Pong { .. } => {}
                    SignalingMessage::Error { code, message } => {
                        match code {
                            ErrorCode::InvalidSignature
                            | ErrorCode::InvalidHostId
                            | ErrorCode::HostBusy => {
                                cleanup_session(&mut active_session).await;
                                writer.abort();
                                return ConnectionExit::Retryable(message);
                            }
                            _ => warn!(?code, %message, "收到信令服务错误"),
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn handle_command(
    command: HostCommand,
    identity: &HostIdentity,
    config: &HostConfig,
    trusted: &mut TrustedControllerStore,
    state_dir: &std::path::Path,
    session_allowed: &mut HashMap<String, (String, String)>,
    authorized_controller: &mut Option<(String, String, String)>,
    active_session: &mut Option<ActiveSession>,
    current_qr: &mut Option<PairingQr>,
    out_tx: &mpsc::Sender<SignalingMessage>,
    options: &HostRunOptions,
) {
    match command {
        HostCommand::RefreshQr => {
            match make_qr(identity, config) {
                Ok(qr) => {
                    *current_qr = Some(qr);
                    emit_online(options, config, identity, current_qr.as_ref().unwrap(), trusted);
                }
                Err(err) => warn!(%err, "刷新二维码失败"),
            }
        }
        HostCommand::RevokeController(controller_id) => {
            let removed = trusted.remove(&controller_id);
            if removed && let Err(err) = trusted.save(state_dir) {
                warn!(%err, "保存受信任手机列表失败");
            }
            session_allowed.remove(&controller_id);
            let _ = out_tx.try_send(SignalingMessage::HostRevokePairing {
                controller_id: controller_id.clone(),
            });
            if authorized_controller
                .as_ref()
                .is_some_and(|(id, _, _)| id == &controller_id)
            {
                *authorized_controller = None;
                cleanup_session(active_session).await;
            }
            if let Some(qr) = current_qr.as_ref() {
                emit_online(options, config, identity, qr, trusted);
            }
        }
        HostCommand::RevokeAllControllers => {
            let ids = trusted.clear();
            if let Err(err) = trusted.save(state_dir) {
                warn!(%err, "保存受信任手机列表失败");
            }
            for id in ids.iter().chain(session_allowed.keys()) {
                let _ = out_tx.try_send(SignalingMessage::HostRevokePairing {
                    controller_id: id.clone(),
                });
            }
            session_allowed.clear();
            *authorized_controller = None;
            cleanup_session(active_session).await;
            if let Some(qr) = current_qr.as_ref() {
                emit_online(options, config, identity, qr, trusted);
            }
        }
    }
}

async fn cleanup_session(active: &mut Option<ActiveSession>) {
    if let Some(active) = active.take() {
        active.session.shutdown().await;
    }
}

#[allow(dead_code)]
fn _unused(monitors: &[MonitorInfo], config: &HostConfig) {
    let _ = select_monitor(monitors, config.monitor_index);
    let _: Option<HostSummary> = None;
    let _: Option<PairingQrPayload> = None;
}
