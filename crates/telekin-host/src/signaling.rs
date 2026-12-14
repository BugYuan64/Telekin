//! 被控端信令客户端与账号自动绑定循环模块。
//!
//! 职责：
//! - 优先使用有效访问令牌 (`HostRegister`) 或邮箱密码 (`HostLoginRegister`) 登录信令服务并自动绑定本机；
//! - 登录成功后将新令牌持久化至本地缓存，后续断线重连不再重复发送密码；
//! - 当缓存令牌过期时自动清理并回退至邮箱密码重新认证（若已配置）；
//! - 驱动 `HostRtcSession` 接收同账号控制端的 WebRTC 会话，在断连或收到停止信号时清理资源；
//! - 向内嵌调用方报告连接和会话状态，由 CLI 将 Ctrl+C 转为同一种停止信号。
//!
//! 通过 `tokio-tungstenite` 收发 `telekin_protocol` 定义的 JSON 消息。
//! 服务端负责账号校验和会话授权，媒体及控制通道由 WebRTC 会话管理。

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use telekin_protocol::{ErrorCode, HostCapabilities, MonitorInfo, SignalingMessage};
use tokio::sync::{RwLock, mpsc, oneshot, watch};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;
use tracing::{error, info, warn};

use crate::agent_hub::AgentControlHub;
use crate::config::{CachedHostSession, HostConfig, clear_cached_session, save_cached_session};
use crate::encoder::ResolvedEncoder;
use crate::gpu_policy::{EvaluatedCodecPolicy, detect_and_evaluate_policy};
use crate::ipc_server::run_ipc_server;
use crate::media_transport::{HostCodecCapabilities, probe_codec_capabilities_with_policy};
use crate::rtc::{HostRtcSession, SessionConsentOptions, select_monitor};

/// 本机用户在收到控制端接入确认弹窗时作出的裁决。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostConsentDecision {
    /// 允许本次会话接入。
    Approve,
    /// 允许本次接入并将该控制端名称加入运行时永久信任列表。
    ApproveAndTrust,
    /// 拒绝接入并可选附带原因说明。
    Reject(Option<String>),
}

/// 异步接入确认回调：参数为 `(session_id, client_name, reply_tx)`。
pub type ConsentHandler = Arc<
    dyn Fn(String, String, oneshot::Sender<HostConsentDecision>) + Send + Sync,
>;

/// 被控端运行期状态，供命令行日志与 Windows 桌面一体端 UI 和系统托盘同步展示。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostAgentStatus {
    /// 已停止运行。
    Stopped,
    /// 正在连接信令服务或完成认证绑定。
    Connecting,
    /// 已绑定上线，等待控制端接入。
    Online {
        /// 已上线的被控端标识。
        host_id: String,
    },
    /// 正在被某个控制端远程控制。
    Controlling {
        /// 正在被控制的被控端标识。
        host_id: String,
        /// 控制端展示名称。
        client_name: String,
    },
    /// 出现连接或认证错误。可重试错误触发退避重连，致命认证错误终止循环。
    Error {
        /// 用于日志或界面展示的错误说明。
        message: String,
    },
}

/// 启动 CLI 被控端，将 Ctrl+C 转为停止信号后交由共享信令循环处理。
pub async fn run_host_agent(
    config: HostConfig,
    monitors: Vec<MonitorInfo>,
    resolved_encoder: ResolvedEncoder,
) {
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let listener = tokio::spawn(async move {
        match tokio::signal::ctrl_c().await {
            Ok(()) => info!("收到 Ctrl+C，正在优雅退出被控端..."),
            Err(err) => warn!(error = %err, "监听 Ctrl+C 失败"),
        }
        let _ = shutdown_tx.send(true);
    });
    run_host_agent_with_control(config, monitors, resolved_encoder, shutdown_rx, |_| {}).await;
    listener.abort();
}

/// 带外部优雅停止信号与状态回调的被控端信令主循环，供桌面一体端内嵌与 CLI 复用。
/// 停止值为 `true` 或发送端关闭时退出。可恢复错误按 1 至 15 秒退避，成功注册后重置退避时间。
/// 致命认证错误以 `Error` 结束，正常停止以 `Stopped` 结束。
pub async fn run_host_agent_with_control<F>(
    config: HostConfig,
    monitors: Vec<MonitorInfo>,
    resolved_encoder: ResolvedEncoder,
    shutdown_rx: watch::Receiver<bool>,
    on_status: F,
) where
    F: Fn(HostAgentStatus) + Send + Sync + 'static,
{
    run_host_agent_with_control_and_consent(
        config,
        monitors,
        resolved_encoder,
        shutdown_rx,
        on_status,
        None,
    )
    .await;
}

/// 带外部优雅停止信号、状态回调与可选本机接入确认回调的被控端信令主循环。
pub async fn run_host_agent_with_control_and_consent<F>(
    config: HostConfig,
    monitors: Vec<MonitorInfo>,
    resolved_encoder: ResolvedEncoder,
    mut shutdown_rx: watch::Receiver<bool>,
    on_status: F,
    consent_handler: Option<ConsentHandler>,
) where
    F: Fn(HostAgentStatus) + Send + Sync + 'static,
{
    let initial_monitor = select_monitor(&monitors, config.monitor_index);
    let agent_hub = AgentControlHub::new(
        initial_monitor,
        monitors.clone(),
        config.disable_input,
        config.clipboard_enabled,
        config.test_pattern,
    );
    let trusted_clients: Arc<RwLock<HashSet<String>>> = Arc::new(RwLock::new(
        config
            .trusted_clients
            .iter()
            .map(|name| name.trim().to_string())
            .filter(|name| !name.is_empty())
            .collect(),
    ));
    let ipc_task = if !config.disable_ipc && !*shutdown_rx.borrow() {
        let pipe_name = config.ipc_pipe.clone();
        let hub_for_ipc = Arc::clone(&agent_hub);
        let ipc_shutdown = shutdown_rx.clone();
        info!(pipe = %pipe_name, "启动本机外部 MCP Agent IPC 监听服务");
        Some(tokio::spawn(async move {
            if let Err(err) = run_ipc_server(pipe_name.clone(), hub_for_ipc, ipc_shutdown).await {
                warn!(pipe = %pipe_name, error = %err, "本机 MCP IPC 监听异常退出");
            }
        }))
    } else {
        None
    };

    let mut agent = HostAgent {
        config,
        monitors,
        resolved_encoder,
        codec_capabilities: None,
        gpu_policy: None,
        agent_hub: Arc::clone(&agent_hub),
        trusted_clients,
        consent_handler,
        on_status: &on_status,
        backoff_secs: 1,
    };

    while !*shutdown_rx.borrow() {
        on_status(HostAgentStatus::Connecting);
        match agent.run_single_connection(&mut shutdown_rx).await {
            Ok(()) => {
                info!("被控端信令连接正常关闭");
                break;
            }
            Err(ConnectionOutcome::FatalAuth(message)) => {
                error!(reason = %message, "账号认证失败，请检查邮箱/密码或重新登录");
                let _ = agent_hub.cancel_builtin_task(None).await;
                if let Some(task) = ipc_task {
                    task.abort();
                }
                on_status(HostAgentStatus::Error { message });
                return;
            }
            Err(ConnectionOutcome::Retryable(message)) => {
                warn!(
                    error = %message,
                    retry_in_secs = agent.backoff_secs,
                    "信令连接断开，准备重连"
                );
                on_status(HostAgentStatus::Error { message });
                tokio::select! {
                    biased;
                    _ = wait_for_shutdown(&mut shutdown_rx) => break,
                    _ = tokio::time::sleep(Duration::from_secs(agent.backoff_secs)) => {}
                }
                agent.backoff_secs = (agent.backoff_secs * 2).min(15);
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
    on_status(HostAgentStatus::Stopped);
}

/// 等待停止请求，忽略仍为 `false` 的通知，并在发送端关闭时结束等待。
async fn wait_for_shutdown(shutdown_rx: &mut watch::Receiver<bool>) {
    while !*shutdown_rx.borrow_and_update() {
        if shutdown_rx.changed().await.is_err() {
            break;
        }
    }
}

/// 向外层循环区分可退避重试的连接错误和必须退出的认证错误。
enum ConnectionOutcome {
    Retryable(String),
    FatalAuth(String),
}

/// 保存跨连接复用的配置、编码器、状态回调和重连退避时间。
struct HostAgent<'a> {
    config: HostConfig,
    monitors: Vec<MonitorInfo>,
    resolved_encoder: ResolvedEncoder,
    codec_capabilities: Option<HostCodecCapabilities>,
    gpu_policy: Option<EvaluatedCodecPolicy>,
    agent_hub: Arc<AgentControlHub>,
    trusted_clients: Arc<RwLock<HashSet<String>>>,
    consent_handler: Option<ConsentHandler>,
    on_status: &'a (dyn Fn(HostAgentStatus) + Send + Sync),
    backoff_secs: u64,
}

impl HostAgent<'_> {
    /// 建立单次 WebSocket 连接并发送认证，处理心跳和消息。停止时释放会话资源并关闭信令。
    async fn run_single_connection(
        &mut self,
        shutdown_rx: &mut watch::Receiver<bool>,
    ) -> Result<(), ConnectionOutcome> {
        let config = &self.config;
        info!(url = %config.signaling_url, "正在连接信令服务端...");
        let (ws_stream, _) = tokio::select! {
            biased;
            _ = wait_for_shutdown(shutdown_rx) => return Ok(()),
            result = connect_async(&config.signaling_url) => result.map_err(|err| {
                ConnectionOutcome::Retryable(format!("连接信令服务 {} 失败: {err}", config.signaling_url))
            })?,
        };

        let capabilities = HostCapabilities {
            video_codecs: vec!["H264".to_string()],
            audio: config.audio_enabled,
            clipboard: config.clipboard_enabled,
            max_fps: crate::config::MAX_STREAM_FPS,
        };

        let auth_msg = if let Some(token) = config.access_token.clone().filter(|t| !t.is_empty()) {
            SignalingMessage::HostRegister {
                token,
                host_id: config.host_id.clone(),
                display_name: config.display_name.clone(),
                monitors: self.monitors.clone(),
                capabilities,
            }
        } else if let (Some(email), Some(password)) =
            (config.email.clone(), config.password.clone())
        {
            SignalingMessage::HostLoginRegister {
                email,
                password,
                register_if_missing: config.register_if_missing,
                host_id: config.host_id.clone(),
                display_name: config.display_name.clone(),
                monitors: self.monitors.clone(),
                capabilities,
            }
        } else {
            return Err(ConnectionOutcome::FatalAuth(
                "没有可用的登录令牌或邮箱密码".to_string(),
            ));
        };

        let (mut ws_sink, mut ws_source) = ws_stream.split();
        let (out_tx, mut out_rx) = mpsc::channel::<SignalingMessage>(128);
        out_tx
            .send(auth_msg)
            .await
            .map_err(|_| ConnectionOutcome::Retryable("发送被控端认证消息失败".to_string()))?;

        // 独立关闭信号使发送任务能够退出，即使 WebRTC 回调仍持有消息发送端。
        let (close_tx, mut close_rx) = oneshot::channel::<Option<SignalingMessage>>();
        let mut writer = tokio::spawn(async move {
            loop {
                let (message, closing) = tokio::select! {
                    biased;
                    close = &mut close_rx => (close.ok().flatten(), true),
                    message = out_rx.recv() => {
                        let closing = message.is_none();
                        (message, closing)
                    }
                };
                if let Some(message) = message
                    && let Ok(text) = serde_json::to_string(&message)
                    && ws_sink.send(Message::Text(text.into())).await.is_err()
                {
                    break;
                }
                if closing {
                    let _ = ws_sink.close().await;
                    break;
                }
            }
        });

        let mut active_session: Option<HostRtcSession> = None;
        let mut heartbeat = tokio::time::interval(Duration::from_secs(20));
        heartbeat.tick().await;

        let loop_result = loop {
            tokio::select! {
                biased;
                _ = wait_for_shutdown(shutdown_rx) => break Ok(()),
                _ = async {
                    if let Some(session) = &mut active_session {
                        session.wait_for_failure().await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                } => {
                    if let Some(session) = active_session.take() {
                        session.shutdown().await;
                        (self.on_status)(HostAgentStatus::Online {
                            host_id: self.config.host_id.clone(),
                        });
                    }
                }
                _ = heartbeat.tick() => {
                    let ts_ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis() as u64;
                    if out_tx.try_send(SignalingMessage::Ping { ts_ms }).is_err() {
                        break Err(ConnectionOutcome::Retryable("信令心跳发送队列拥塞".to_string()));
                    }
                }
                frame = ws_source.next() => {
                    let Some(frame_res) = frame else {
                        break Err(ConnectionOutcome::Retryable("信令 WebSocket 流已关闭".to_string()));
                    };
                    let frame = match frame_res {
                        Ok(f) => f,
                        Err(err) => break Err(ConnectionOutcome::Retryable(format!("读取信令帧失败: {err}"))),
                    };
                    match frame {
                        Message::Text(text) => {
                            let parsed: SignalingMessage = match serde_json::from_str(&text) {
                                Ok(m) => m,
                                Err(err) => {
                                    warn!(error = %err, "忽略无法解析的信令 JSON");
                                    continue;
                                }
                            };
                            if let Some(outcome) = self
                                .handle_signaling_message(parsed, &out_tx, &mut active_session)
                                .await
                            {
                                break Err(outcome);
                            }
                        }
                        Message::Close(_) => {
                            break Err(ConnectionOutcome::Retryable("服务端主动关闭了 WebSocket".to_string()));
                        }
                        _ => {}
                    }
                }
            }
        };

        let session_close = if let Some(session) = active_session.take() {
            session.shutdown().await;
            loop_result
                .is_ok()
                .then_some(SignalingMessage::SessionClose {
                    session_id: session.session_id,
                    reason: Some("host_stopped".to_string()),
                })
        } else {
            None
        };
        let _ = close_tx.send(session_close);
        // 网络写端失去响应时仍允许桌面端完成停止。
        if tokio::time::timeout(Duration::from_secs(2), &mut writer)
            .await
            .is_err()
        {
            writer.abort();
            let _ = writer.await;
        }
        loop_result
    }

    /// 处理认证和令牌缓存，维护唯一活跃会话，并把 SDP 和 ICE 转交给匹配的会话。
    /// 返回连接处理结果时结束当前接收循环，由外层决定重连或退出。
    async fn handle_signaling_message(
        &mut self,
        msg: SignalingMessage,
        out_tx: &mpsc::Sender<SignalingMessage>,
        active_session: &mut Option<HostRtcSession>,
    ) -> Option<ConnectionOutcome> {
        let config = &mut self.config;
        match msg {
            SignalingMessage::HostRegistered {
                host_id,
                user,
                access_token,
                ice_servers,
            } => {
                if let Some(new_token) = access_token {
                    config.access_token = Some(new_token.clone());
                    config.email = Some(user.email.clone());
                    let cached = CachedHostSession {
                        signaling_url: config.signaling_url.clone(),
                        email: user.email.clone(),
                        access_token: new_token,
                    };
                    if let Err(err) = save_cached_session(&config.token_file, &cached) {
                        warn!(error = %err, "持久化本地会话令牌失败（不影响本次运行）");
                    }
                }
                let summaries: Vec<String> =
                    ice_servers.iter().map(|s| s.redacted_summary()).collect();
                info!(
                    host_id = %host_id,
                    account = %user.email,
                    ice_servers = ?summaries,
                    "已登录账号并自动绑定上线，等待同账号控制端连接"
                );
                self.backoff_secs = 1;
                (self.on_status)(HostAgentStatus::Online {
                    host_id: config.host_id.clone(),
                });
                None
            }
            SignalingMessage::IncomingSession {
                session_id,
                client_id,
                client_name,
                ice_servers,
            } => {
                info!(
                    session_id = %session_id,
                    client_id = %client_id,
                    client_name = %client_name,
                    "收到同账号控制端的新远程控制会话"
                );
                if let Some(old) = active_session.take() {
                    old.shutdown().await;
                }
                if self.codec_capabilities.is_none() || self.gpu_policy.is_none() {
                    let ffmpeg_path = config.ffmpeg_path.clone();
                    let policy_path = config.codec_policy_path.clone();
                    let extra_encoders = config.disabled_encoders.clone();
                    let extra_codecs = config.disabled_codecs.clone();
                    let (policy, caps) = tokio::task::spawn_blocking(move || {
                        let policy = detect_and_evaluate_policy(
                            policy_path.as_deref(),
                            &extra_encoders,
                            &extra_codecs,
                        );
                        let caps = probe_codec_capabilities_with_policy(&ffmpeg_path, &policy);
                        (policy, caps)
                    })
                    .await
                    .unwrap_or_default();
                    self.gpu_policy = Some(policy);
                    self.codec_capabilities = Some(caps);
                }
                let codec_caps = self
                    .codec_capabilities
                    .as_ref()
                    .expect("cached codec capabilities")
                    .clone();
                let gpu_policy = self
                    .gpu_policy
                    .as_ref()
                    .expect("cached gpu policy")
                    .clone();
                match HostRtcSession::start_with_codec_capabilities(
                    session_id.clone(),
                    client_name.clone(),
                    ice_servers,
                    config.clone(),
                    self.monitors.clone(),
                    self.resolved_encoder,
                    out_tx.clone(),
                    Arc::clone(&self.agent_hub),
                    codec_caps,
                    gpu_policy,
                    SessionConsentOptions {
                        handler: self.consent_handler.clone(),
                        trusted_clients: Arc::clone(&self.trusted_clients),
                    },
                )
                .await
                {
                    Ok(session) => {
                        *active_session = Some(session);
                        (self.on_status)(HostAgentStatus::Controlling {
                            host_id: config.host_id.clone(),
                            client_name,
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
                None
            }
            SignalingMessage::RtcOffer { session_id, sdp } => {
                if let Some(session) = active_session.as_ref()
                    && session.session_id == session_id
                {
                    match session.accept_offer(sdp).await {
                        Ok(answer_sdp) => {
                            let _ = out_tx.try_send(SignalingMessage::RtcAnswer {
                                session_id,
                                sdp: answer_sdp,
                            });
                        }
                        Err(err) => {
                            error!(session_id = %session_id, error = %err, "处理 SDP Offer 失败");
                            let _ = out_tx.try_send(SignalingMessage::SessionClose {
                                session_id,
                                reason: Some(format!("offer_failed: {err}")),
                            });
                        }
                    }
                }
                None
            }
            SignalingMessage::RtcIceCandidate {
                session_id,
                candidate,
                sdp_mid,
                sdp_mline_index,
            } => {
                if let Some(session) = active_session.as_ref()
                    && session.session_id == session_id
                    && let Err(err) = session
                        .add_ice_candidate(candidate, sdp_mid, sdp_mline_index)
                        .await
                {
                    warn!(session_id = %session_id, error = %err, "注入控制端 ICE 候选失败");
                }
                None
            }
            SignalingMessage::SessionClose { session_id, reason } => {
                if active_session
                    .as_ref()
                    .is_some_and(|s| s.session_id == session_id)
                    && let Some(session) = active_session.take()
                {
                    info!(session_id = %session_id, reason = ?reason, "收到会话关闭通知，清理媒体与输入资源");
                    session.shutdown().await;
                    (self.on_status)(HostAgentStatus::Online {
                        host_id: config.host_id.clone(),
                    });
                }
                None
            }
            SignalingMessage::Error { code, message } => {
                match code {
                    ErrorCode::AuthRequired => {
                        // 清除失效令牌。存在邮箱密码时在下次退避重连时改用密码认证。
                        clear_cached_session(&config.token_file);
                        config.access_token = None;
                        if config.email.is_some() && config.password.is_some() {
                            Some(ConnectionOutcome::Retryable(
                                "缓存令牌已失效，改用邮箱密码重新登录".to_string(),
                            ))
                        } else {
                            Some(ConnectionOutcome::FatalAuth(message))
                        }
                    }
                    ErrorCode::AuthFailed
                    | ErrorCode::InvalidEmail
                    | ErrorCode::InvalidPassword
                    | ErrorCode::RateLimited => Some(ConnectionOutcome::FatalAuth(message)),
                    _ => {
                        error!(code = ?code, message = %message, "收到信令服务错误响应");
                        None
                    }
                }
            }
            SignalingMessage::Pong { .. } | SignalingMessage::Ping { .. } => None,
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use futures_util::FutureExt;

    use super::*;

    /// 停止值已经为 `true` 时直接完成，且只报告一次停止状态。
    #[test]
    fn stops_immediately_when_shutdown_is_already_requested() {
        let (_shutdown_tx, shutdown_rx) = watch::channel(true);
        let (status_tx, mut status_rx) = mpsc::unbounded_channel();
        let agent = run_host_agent_with_control(
            HostConfig::default(),
            Vec::new(),
            ResolvedEncoder::X264,
            shutdown_rx,
            move |status| status_tx.send(status).unwrap(),
        );

        assert_eq!(agent.now_or_never(), Some(()));
        assert_eq!(status_rx.try_recv(), Ok(HostAgentStatus::Stopped));
        assert_eq!(
            status_rx.try_recv(),
            Err(mpsc::error::TryRecvError::Disconnected)
        );
    }

    #[test]
    fn consent_variant_stops_immediately_when_shutdown_is_requested() {
        let (_shutdown_tx, shutdown_rx) = watch::channel(true);
        let (status_tx, mut status_rx) = mpsc::unbounded_channel();
        let handler: ConsentHandler = Arc::new(|_, _, tx| {
            let _ = tx.send(HostConsentDecision::Approve);
        });
        let agent = run_host_agent_with_control_and_consent(
            HostConfig::default(),
            Vec::new(),
            ResolvedEncoder::X264,
            shutdown_rx,
            move |status| status_tx.send(status).unwrap(),
            Some(handler),
        );

        assert_eq!(agent.now_or_never(), Some(()));
        assert_eq!(status_rx.try_recv(), Ok(HostAgentStatus::Stopped));
    }
}
