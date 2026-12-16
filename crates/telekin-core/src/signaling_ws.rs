//! 异步 WebSocket 信令客户端（`tokio-tungstenite`）。
//!
//! 职责：
//! - 建连后立即发送 `ClientAuth { token, device }` 完成账号视角认证；
//! - 维护 20 秒应用层心跳 (`Ping`/`Pong`) 与 1s..=15s 指数退避自动重连；
//! - 通过 `watch::Receiver<bool>` 实现确定性优雅退出；
//! - 将服务端信令帧转换为结构化内部 `SignalingEvent`，供会话状态机驱动 WebRTC 协商。

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures_util::{SinkExt, StreamExt};
use telekin_protocol::{
    ClientDeviceInfo, ClientDeviceSummary, ErrorCode, HostSummary, IceServerConfig,
    SignalingMessage, UserProfile,
};
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::{connect_async, tungstenite::Message};
use tracing::{debug, info, warn};

use crate::error::{CoreError, CoreResult};
use crate::types::SignalingState;

/// 应用层心跳发送周期（20 秒）。
pub const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(20);
/// 超过该时长未收到任何 Pong 响应则判定链路僵死并触发重连。
pub const HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(50);
/// 初始重连退避时长（1 秒）。
pub const RECONNECT_BASE_DELAY: Duration = Duration::from_secs(1);
/// 重连退避上限（15 秒）。
pub const RECONNECT_MAX_DELAY: Duration = Duration::from_secs(15);

/// 计算指数退避重连等待时长（1s -> 2s -> 4s -> 8s -> 15s 封顶）。
pub fn compute_reconnect_backoff(attempt: u32) -> Duration {
    let shift = attempt.min(4);
    let secs = RECONNECT_BASE_DELAY.as_secs().saturating_mul(1u64 << shift);
    Duration::from_secs(secs.min(RECONNECT_MAX_DELAY.as_secs()))
}

/// WebSocket 信令客户端连接配置。
#[derive(Debug, Clone)]
pub struct SignalingClientConfig {
    pub ws_url: String,
    pub access_token: String,
    pub device: Option<ClientDeviceInfo>,
}

/// 信令客户端向上层会话状态机分发的内部事件。
#[derive(Debug, Clone)]
pub enum SignalingEvent {
    StateChanged(SignalingState),
    Authenticated {
        user: UserProfile,
        hosts: Vec<HostSummary>,
        client_devices: Vec<ClientDeviceSummary>,
        active_host_id: Option<String>,
    },
    AuthInvalid {
        message: String,
    },
    HostList {
        hosts: Vec<HostSummary>,
        client_devices: Vec<ClientDeviceSummary>,
        active_host_id: Option<String>,
    },
    SessionAccepted {
        session_id: String,
        host: HostSummary,
        ice_servers: Vec<IceServerConfig>,
    },
    SessionRejected {
        host_id: String,
        code: ErrorCode,
        reason: String,
        active_host_id: Option<String>,
    },
    RtcAnswer {
        session_id: String,
        sdp: String,
    },
    RtcIceCandidate {
        session_id: String,
        candidate: String,
        sdp_mid: Option<String>,
        sdp_mline_index: Option<u16>,
    },
    SessionClose {
        session_id: String,
        reason: Option<String>,
    },
    Error {
        code: ErrorCode,
        message: String,
    },
}

/// WebSocket 信令发送句柄，可在多线程间克隆共享。
#[derive(Debug, Clone)]
pub struct SignalingHandle {
    outbound_tx: mpsc::UnboundedSender<SignalingMessage>,
}

impl SignalingHandle {
    /// 发送任意协议信令消息。
    pub fn send(&self, message: SignalingMessage) -> CoreResult<()> {
        self.outbound_tx
            .send(message)
            .map_err(|_| CoreError::InvalidState("信令连接尚未启动或已关闭".into()))
    }

    /// 请求刷新当前账号名下的绑定设备列表（`ClientListHosts`）。
    pub fn request_host_list(&self) -> CoreResult<()> {
        self.send(SignalingMessage::ClientListHosts)
    }

    /// 申请控制指定在线主机（`SessionRequest`）。
    pub fn request_control(
        &self,
        host_id: impl Into<String>,
        client_name: impl Into<String>,
        force_switch: bool,
    ) -> CoreResult<()> {
        self.send(SignalingMessage::SessionRequest {
            host_id: host_id.into().trim().to_string(),
            client_name: client_name.into().trim().to_string(),
            force_switch,
        })
    }

    /// 转发控制端生成的 WebRTC SDP Offer。
    pub fn send_offer(&self, session_id: impl Into<String>, sdp: String) -> CoreResult<()> {
        self.send(SignalingMessage::RtcOffer {
            session_id: session_id.into(),
            sdp,
        })
    }

    /// 转发 WebRTC SDP Answer（协议对称辅助）。
    pub fn send_answer(&self, session_id: impl Into<String>, sdp: String) -> CoreResult<()> {
        self.send(SignalingMessage::RtcAnswer {
            session_id: session_id.into(),
            sdp,
        })
    }

    /// 转发本地 Trickle ICE 候选。
    pub fn send_ice_candidate(
        &self,
        session_id: impl Into<String>,
        candidate: String,
        sdp_mid: Option<String>,
        sdp_mline_index: Option<u16>,
    ) -> CoreResult<()> {
        self.send(SignalingMessage::RtcIceCandidate {
            session_id: session_id.into(),
            candidate,
            sdp_mid,
            sdp_mline_index,
        })
    }

    /// 通知对端关闭指定远程控制会话。
    pub fn send_session_close(
        &self,
        session_id: impl Into<String>,
        reason: Option<String>,
    ) -> CoreResult<()> {
        self.send(SignalingMessage::SessionClose {
            session_id: session_id.into(),
            reason,
        })
    }
}

/// 在当前 Tokio 运行时上启动后台 WebSocket 信令客户端循环，返回发送句柄。
pub fn spawn_signaling_client(
    config: SignalingClientConfig,
    events_tx: mpsc::UnboundedSender<SignalingEvent>,
    shutdown_rx: watch::Receiver<bool>,
) -> SignalingHandle {
    let (outbound_tx, outbound_rx) = mpsc::unbounded_channel();
    tokio::spawn(run_signaling_loop(
        config,
        outbound_rx,
        events_tx,
        shutdown_rx,
    ));
    SignalingHandle { outbound_tx }
}

enum ConnectionOutcome {
    Shutdown,
    AuthInvalid,
    Disconnected {
        was_authenticated: bool,
        reason: Option<String>,
    },
}

async fn run_signaling_loop(
    config: SignalingClientConfig,
    mut outbound_rx: mpsc::UnboundedReceiver<SignalingMessage>,
    events_tx: mpsc::UnboundedSender<SignalingEvent>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let mut attempt: u32 = 0;

    while !*shutdown_rx.borrow() {
        let state = if attempt == 0 {
            SignalingState::Connecting
        } else {
            SignalingState::Reconnecting
        };
        let _ = events_tx.send(SignalingEvent::StateChanged(state));

        let outcome =
            run_single_connection(&config, &mut outbound_rx, &events_tx, &mut shutdown_rx).await;

        match outcome {
            ConnectionOutcome::Shutdown => break,
            ConnectionOutcome::AuthInvalid => {
                let _ = events_tx.send(SignalingEvent::StateChanged(SignalingState::Disconnected));
                return;
            }
            ConnectionOutcome::Disconnected {
                was_authenticated,
                reason: err_reason,
            } => {
                if *shutdown_rx.borrow() {
                    break;
                }
                if was_authenticated {
                    attempt = 0;
                }
                if let Some(reason) = err_reason {
                    let _ = events_tx.send(SignalingEvent::StateChanged(SignalingState::Error(
                        reason,
                    )));
                }
                let delay = compute_reconnect_backoff(attempt);
                attempt = attempt.saturating_add(1);
                let _ = events_tx.send(SignalingEvent::StateChanged(SignalingState::Reconnecting));
                debug!(?delay, attempt, "信令连接断开，等待指数退避重连");
                tokio::select! {
                    changed = shutdown_rx.changed() => {
                        if changed.is_err() || *shutdown_rx.borrow() {
                            break;
                        }
                    }
                    _ = tokio::time::sleep(delay) => {}
                }
            }
        }
    }

    let _ = events_tx.send(SignalingEvent::StateChanged(SignalingState::Disconnected));
}

async fn run_single_connection(
    config: &SignalingClientConfig,
    outbound_rx: &mut mpsc::UnboundedReceiver<SignalingMessage>,
    events_tx: &mpsc::UnboundedSender<SignalingEvent>,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> ConnectionOutcome {
    let connect_fut = connect_async(&config.ws_url);
    let ws_stream = tokio::select! {
        changed = shutdown_rx.changed() => {
            if changed.is_err() || *shutdown_rx.borrow() {
                return ConnectionOutcome::Shutdown;
            }
            return ConnectionOutcome::Disconnected { was_authenticated: false, reason: None };
        }
        res = tokio::time::timeout(Duration::from_secs(12), connect_fut) => {
            match res {
                Ok(Ok((stream, _))) => stream,
                Ok(Err(err)) => {
                    warn!(url = %config.ws_url, error = %err, "连接信令 WebSocket 失败");
                    return ConnectionOutcome::Disconnected {
                        was_authenticated: false,
                        reason: Some(format!("连接信令服务失败: {err}")),
                    };
                }
                Err(_) => {
                    warn!(url = %config.ws_url, "连接信令 WebSocket 超时");
                    return ConnectionOutcome::Disconnected {
                        was_authenticated: false,
                        reason: Some("连接信令服务超时".into()),
                    };
                }
            }
        }
    };

    info!(url = %config.ws_url, "信令 WebSocket 已建立，发送 ClientAuth");
    let (mut writer, mut reader) = ws_stream.split();

    // 建连后立刻发送 ClientAuth 完成账号认证。
    let auth_msg = SignalingMessage::ClientAuth {
        token: config.access_token.clone(),
        device: config.device.clone(),
    };
    if let Err(err) = send_ws_json(&mut writer, &auth_msg).await {
        return ConnectionOutcome::Disconnected {
            was_authenticated: false,
            reason: Some(format!("发送认证帧失败: {err}")),
        };
    }

    let mut was_authenticated = false;
    let mut heartbeat = tokio::time::interval(HEARTBEAT_INTERVAL);
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // 跳过立即触发的首拍，等满 20 秒后再发首次心跳。
    heartbeat.tick().await;
    let mut last_pong_at = Instant::now();

    loop {
        tokio::select! {
            biased;
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    let _ = writer.send(Message::Close(None)).await;
                    return ConnectionOutcome::Shutdown;
                }
            }
            maybe_out = outbound_rx.recv() => {
                let Some(msg) = maybe_out else {
                    let _ = writer.send(Message::Close(None)).await;
                    return ConnectionOutcome::Shutdown;
                };
                if let Err(err) = send_ws_json(&mut writer, &msg).await {
                    return ConnectionOutcome::Disconnected {
                        was_authenticated,
                        reason: Some(format!("发送信令消息失败: {err}")),
                    };
                }
            }
            _ = heartbeat.tick() => {
                if last_pong_at.elapsed() > HEARTBEAT_TIMEOUT {
                    warn!("信令心跳超时，主动断开以触发重连");
                    let _ = writer.send(Message::Close(None)).await;
                    return ConnectionOutcome::Disconnected {
                        was_authenticated,
                        reason: Some("信令心跳超时".into()),
                    };
                }
                let ping = SignalingMessage::Ping { ts_ms: now_ms() };
                if let Err(err) = send_ws_json(&mut writer, &ping).await {
                    return ConnectionOutcome::Disconnected {
                        was_authenticated,
                        reason: Some(format!("发送心跳失败: {err}")),
                    };
                }
            }
            maybe_in = reader.next() => {
                match maybe_in {
                    Some(Ok(Message::Text(text))) => {
                        let parsed = serde_json::from_str::<SignalingMessage>(text.as_str());
                        match parsed {
                            Ok(SignalingMessage::Pong { .. }) => {
                                last_pong_at = Instant::now();
                            }
                            Ok(SignalingMessage::Ping { ts_ms }) => {
                                last_pong_at = Instant::now();
                                let _ = send_ws_json(&mut writer, &SignalingMessage::Pong { ts_ms }).await;
                            }
                            Ok(msg) => {
                                last_pong_at = Instant::now();
                                if matches!(msg, SignalingMessage::ClientAuthenticated { .. }) {
                                    was_authenticated = true;
                                }
                                if let Some(outcome) = dispatch_server_message(msg, events_tx) {
                                    let _ = writer.send(Message::Close(None)).await;
                                    return outcome;
                                }
                            }
                            Err(err) => {
                                warn!(error = %err, "忽略无法解析的信令 JSON 帧");
                                let _ = events_tx.send(SignalingEvent::Error {
                                    code: ErrorCode::InvalidPayload,
                                    message: format!("无法解析信令消息: {err}"),
                                });
                            }
                        }
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        last_pong_at = Instant::now();
                        let _ = writer.send(Message::Pong(payload)).await;
                    }
                    Some(Ok(Message::Pong(_))) => {
                        last_pong_at = Instant::now();
                    }
                    Some(Ok(Message::Close(_))) => {
                        return ConnectionOutcome::Disconnected {
                            was_authenticated,
                            reason: None,
                        };
                    }
                    Some(Ok(Message::Binary(_) | Message::Frame(_))) => {}
                    Some(Err(err)) => {
                        warn!(error = %err, "信令 WebSocket 读取异常");
                        return ConnectionOutcome::Disconnected {
                            was_authenticated,
                            reason: Some(format!("信令读取失败: {err}")),
                        };
                    }
                    None => {
                        return ConnectionOutcome::Disconnected {
                            was_authenticated,
                            reason: None,
                        };
                    }
                }
            }
        }
    }
}

fn dispatch_server_message(
    msg: SignalingMessage,
    events_tx: &mpsc::UnboundedSender<SignalingEvent>,
) -> Option<ConnectionOutcome> {
    match msg {
        SignalingMessage::ClientAuthenticated {
            user,
            hosts,
            client_devices,
            active_host_id,
        } => {
            let _ = events_tx.send(SignalingEvent::StateChanged(SignalingState::Authenticated));
            let _ = events_tx.send(SignalingEvent::Authenticated {
                user,
                hosts,
                client_devices,
                active_host_id,
            });
        }
        SignalingMessage::HostList {
            hosts,
            client_devices,
            active_host_id,
        } => {
            let _ = events_tx.send(SignalingEvent::HostList {
                hosts,
                client_devices,
                active_host_id,
            });
        }
        SignalingMessage::SessionAccepted {
            session_id,
            host,
            ice_servers,
        } => {
            let _ = events_tx.send(SignalingEvent::SessionAccepted {
                session_id,
                host,
                ice_servers,
            });
        }
        SignalingMessage::SessionRejected {
            host_id,
            code,
            reason,
            active_host_id,
        } => {
            let _ = events_tx.send(SignalingEvent::SessionRejected {
                host_id,
                code,
                reason,
                active_host_id,
            });
        }
        SignalingMessage::RtcAnswer { session_id, sdp } => {
            let _ = events_tx.send(SignalingEvent::RtcAnswer { session_id, sdp });
        }
        SignalingMessage::RtcIceCandidate {
            session_id,
            candidate,
            sdp_mid,
            sdp_mline_index,
        } => {
            let _ = events_tx.send(SignalingEvent::RtcIceCandidate {
                session_id,
                candidate,
                sdp_mid,
                sdp_mline_index,
            });
        }
        SignalingMessage::SessionClose { session_id, reason } => {
            let _ = events_tx.send(SignalingEvent::SessionClose { session_id, reason });
        }
        SignalingMessage::Error { code, message } => {
            if matches!(code, ErrorCode::AuthRequired | ErrorCode::AuthFailed) {
                let _ = events_tx.send(SignalingEvent::AuthInvalid { message });
                return Some(ConnectionOutcome::AuthInvalid);
            }
            let _ = events_tx.send(SignalingEvent::Error { code, message });
        }
        _ => {}
    }
    None
}

async fn send_ws_json<S>(writer: &mut S, msg: &SignalingMessage) -> CoreResult<()>
where
    S: futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    let text = serde_json::to_string(msg)
        .map_err(|err| CoreError::Protocol(format!("序列化信令消息失败: {err}")))?;
    writer
        .send(Message::Text(text.into()))
        .await
        .map_err(|err| CoreError::Network(err.to_string()))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconnect_backoff_grows_exponentially_and_caps_at_15s() {
        assert_eq!(compute_reconnect_backoff(0), Duration::from_secs(1));
        assert_eq!(compute_reconnect_backoff(1), Duration::from_secs(2));
        assert_eq!(compute_reconnect_backoff(2), Duration::from_secs(4));
        assert_eq!(compute_reconnect_backoff(3), Duration::from_secs(8));
        assert_eq!(compute_reconnect_backoff(4), Duration::from_secs(15));
        assert_eq!(compute_reconnect_backoff(99), Duration::from_secs(15));
    }

    #[test]
    fn translates_server_messages_to_signaling_events() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let user = UserProfile {
            user_id: "u1".into(),
            email: "a@b.com".into(),
            display_name: "A".into(),
            created_at_ms: 1,
        };
        assert!(
            dispatch_server_message(
                SignalingMessage::ClientAuthenticated {
                    user: user.clone(),
                    hosts: vec![],
                    client_devices: vec![],
                    active_host_id: None,
                },
                &tx,
            )
            .is_none()
        );
        assert!(matches!(
            rx.try_recv().unwrap(),
            SignalingEvent::StateChanged(SignalingState::Authenticated)
        ));
        assert!(matches!(
            rx.try_recv().unwrap(),
            SignalingEvent::Authenticated { .. }
        ));

        let outcome = dispatch_server_message(
            SignalingMessage::Error {
                code: ErrorCode::AuthRequired,
                message: "token expired".into(),
            },
            &tx,
        );
        assert!(matches!(outcome, Some(ConnectionOutcome::AuthInvalid)));
        assert!(matches!(
            rx.try_recv().unwrap(),
            SignalingEvent::AuthInvalid { .. }
        ));
    }
}
