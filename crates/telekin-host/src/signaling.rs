//! 被控端信令客户端与账号自动绑定循环模块。
//!
//! 职责：
//! - 优先使用有效访问令牌 (`HostRegister`) 或邮箱密码 (`HostLoginRegister`) 登录信令服务并自动绑定本机；
//! - 登录成功后将新令牌持久化至本地缓存，后续断线重连不再重复发送密码；
//! - 当缓存令牌过期时自动清理并回退至邮箱密码重新认证（若已配置）；
//! - 驱动 `HostRtcSession` 接收同账号控制端的 WebRTC 会话并在断连时清理资源。
//!
//! 通过 `tokio-tungstenite` 收发 `telekin_protocol` 定义的 JSON 消息。
//! 服务端负责账号校验和会话授权，媒体及控制通道由 WebRTC 会话管理。

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use telekin_protocol::{ErrorCode, HostCapabilities, MonitorInfo, SignalingMessage};
use tokio::sync::mpsc;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;
use tracing::{error, info, warn};

use crate::config::{
    CachedHostSession, HostConfig, clear_cached_session, save_cached_session,
};
use crate::encoder::ResolvedEncoder;
use crate::rtc::HostRtcSession;

/// 使用本机配置、显示器和已探测的编码器运行信令循环，按 1 至 15 秒退避重连。
/// 收到退出信号或不可恢复的认证错误时结束。
pub async fn run_host_agent(
    mut config: HostConfig,
    monitors: Vec<MonitorInfo>,
    resolved_encoder: ResolvedEncoder,
) {
    let mut backoff_secs = 1u64;

    loop {
        match run_single_connection(&mut config, &monitors, resolved_encoder).await {
            Ok(()) => {
                info!("被控端信令连接正常关闭");
                break;
            }
            Err(ConnectionOutcome::FatalAuth(msg)) => {
                error!(reason = %msg, "账号认证失败，请检查邮箱/密码或重新登录");
                break;
            }
            Err(ConnectionOutcome::Retryable(err)) => {
                warn!(
                    error = %err,
                    retry_in_secs = backoff_secs,
                    "信令连接断开，准备重连"
                );
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {
                        info!("收到退出信号，停止被控端");
                        break;
                    }
                    _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
                }
                backoff_secs = (backoff_secs * 2).min(15);
            }
        }
    }
}

/// 向外层循环区分可退避重试的连接错误和必须退出的认证错误。
enum ConnectionOutcome {
    Retryable(String),
    FatalAuth(String),
}

/// 建立单次 WebSocket 连接并发送认证，处理心跳和消息。接收循环结束时关闭活跃会话并等待发送任务。
async fn run_single_connection(
    config: &mut HostConfig,
    monitors: &[MonitorInfo],
    resolved_encoder: ResolvedEncoder,
) -> Result<(), ConnectionOutcome> {
    info!(url = %config.signaling_url, "正在连接信令服务端...");
    let (ws_stream, _) = connect_async(&config.signaling_url)
        .await
        .map_err(|e| ConnectionOutcome::Retryable(format!("连接信令服务 {} 失败: {e}", config.signaling_url)))?;

    let (mut ws_sink, mut ws_source) = ws_stream.split();
    let (out_tx, mut out_rx) = mpsc::channel::<SignalingMessage>(128);

    let writer = tokio::spawn(async move {
        while let Some(msg) = out_rx.recv().await {
            if let Ok(text) = serde_json::to_string(&msg)
                && ws_sink.send(Message::Text(text.into())).await.is_err()
            {
                break;
            }
        }
    });

    let capabilities = HostCapabilities {
        video_codecs: vec!["H264".to_string()],
        audio: config.audio_enabled,
        clipboard: config.clipboard_enabled,
        max_fps: 60,
    };

    let auth_msg = if let Some(token) = config.access_token.clone().filter(|t| !t.is_empty()) {
        SignalingMessage::HostRegister {
            token,
            host_id: config.host_id.clone(),
            display_name: config.display_name.clone(),
            monitors: monitors.to_vec(),
            capabilities,
        }
    } else if let (Some(email), Some(password)) = (config.email.clone(), config.password.clone()) {
        SignalingMessage::HostLoginRegister {
            email,
            password,
            register_if_missing: config.register_if_missing,
            host_id: config.host_id.clone(),
            display_name: config.display_name.clone(),
            monitors: monitors.to_vec(),
            capabilities,
        }
    } else {
        return Err(ConnectionOutcome::FatalAuth(
            "没有可用的登录令牌或邮箱密码".to_string(),
        ));
    };

    out_tx
        .send(auth_msg)
        .await
        .map_err(|_| ConnectionOutcome::Retryable("发送被控端认证消息失败".to_string()))?;

    let mut active_session: Option<HostRtcSession> = None;
    let mut heartbeat = tokio::time::interval(Duration::from_secs(20));
    heartbeat.tick().await;

    let loop_result = loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                info!("收到 Ctrl+C，正在优雅退出被控端...");
                break Ok(());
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
                        if let Some(outcome) = handle_signaling_message(
                            parsed,
                            config,
                            monitors,
                            resolved_encoder,
                            &out_tx,
                            &mut active_session,
                        )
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

    if let Some(session) = active_session.take() {
        session.shutdown().await;
    }
    drop(out_tx);
    let _ = writer.await;
    loop_result
}

/// 处理认证和令牌缓存，维护唯一活跃会话，并把 SDP 和 ICE 转交给匹配的会话。
/// 返回连接处理结果时结束当前接收循环，由外层决定重连或退出。
async fn handle_signaling_message(
    msg: SignalingMessage,
    config: &mut HostConfig,
    monitors: &[MonitorInfo],
    resolved_encoder: ResolvedEncoder,
    out_tx: &mpsc::Sender<SignalingMessage>,
    active_session: &mut Option<HostRtcSession>,
) -> Option<ConnectionOutcome> {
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
            let summaries: Vec<String> = ice_servers.iter().map(|s| s.redacted_summary()).collect();
            info!(
                host_id = %host_id,
                account = %user.email,
                ice_servers = ?summaries,
                "已登录账号并自动绑定上线，等待同账号控制端连接"
            );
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
            match HostRtcSession::start(
                session_id.clone(),
                ice_servers,
                config.clone(),
                monitors.to_vec(),
                resolved_encoder,
                out_tx.clone(),
            )
            .await
            {
                Ok(session) => {
                    *active_session = Some(session);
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
            {
                info!(session_id = %session_id, reason = ?reason, "收到会话关闭通知，清理媒体与输入资源");
                if let Some(session) = active_session.take() {
                    session.shutdown().await;
                }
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
