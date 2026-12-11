//! WebSocket 信令连接处理模块（v2 账号认证与单控路由）。
//!
//! 职责：
//! - 通过 `ClientAuth` 认证控制端，通过 `HostLoginRegister` 或 `HostRegister` 认证被控端。
//! - 按连接角色分发业务消息，拒绝未认证的设备查询、更新与控制请求。
//!
//! Axum 负责连接升级，Serde 负责协议帧编解码，Tokio 有界队列负责出站投递。
//! 账号仓储校验凭据，注册表管理设备归属、会话权限和独占控制。

use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::IntoResponse;
use futures_util::{SinkExt, StreamExt};
use telekin_protocol::{ErrorCode, SignalingMessage, UserProfile};
use tokio::sync::mpsc;
use tracing::{debug, warn};
use uuid::Uuid;

use crate::registry::{
    ConnectionRole, HostRegistrationParams, OUTBOUND_QUEUE_CAPACITY, SignalingState,
};

/// 将 Axum `/ws` 请求升级为 WebSocket，并将共享信令状态交给连接处理循环。
pub async fn ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<SignalingState>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_socket(socket, state))
}

/// 为单条连接维护身份和出站队列，将无效 JSON 映射为 `InvalidPayload`，并在退出时清理在线状态。
async fn handle_socket(socket: WebSocket, state: SignalingState) {
    let conn_id = Uuid::new_v4().to_string();
    let (mut ws_sink, mut ws_stream) = socket.split();
    let (tx, mut rx) = mpsc::channel::<SignalingMessage>(OUTBOUND_QUEUE_CAPACITY);

    let writer_conn_id = conn_id.clone();
    let writer_task = tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            match serde_json::to_string(&msg) {
                Ok(text) => {
                    if ws_sink.send(Message::Text(text.into())).await.is_err() {
                        break;
                    }
                }
                Err(err) => {
                    warn!(conn_id = %writer_conn_id, error = %err, "序列化出站信令消息失败");
                }
            }
        }
    });

    let mut role = ConnectionRole::Unauthenticated;

    while let Some(frame_result) = ws_stream.next().await {
        let frame = match frame_result {
            Ok(f) => f,
            Err(err) => {
                debug!(conn_id = %conn_id, error = %err, "WebSocket 读取中断");
                break;
            }
        };

        match frame {
            Message::Text(text) => {
                let parsed: SignalingMessage = match serde_json::from_str(&text) {
                    Ok(m) => m,
                    Err(err) => {
                        let _ = tx.try_send(SignalingMessage::Error {
                            code: ErrorCode::InvalidPayload,
                            message: format!("无法解析信令 JSON: {}", err),
                        });
                        continue;
                    }
                };
                dispatch_message(&state, &conn_id, &mut role, &tx, parsed).await;
            }
            Message::Close(_) => break,
            Message::Ping(_) | Message::Pong(_) | Message::Binary(_) => {}
        }
    }

    state.disconnect(&conn_id, &role).await;
    drop(tx);
    let _ = writer_task.await;
}

/// 将已解析的信令帧分发到认证、设备或会话操作，并将结果投递到连接的发送队列。
/// 认证成功后固定连接身份，重复认证返回 `InvalidPayload`，避免遗留在线登记或会话。
/// 设备操作按连接角色授权，SDP 和 ICE 等会话操作由注册表校验连接归属。
/// 会话请求失败使用 `SessionRejected`，其他业务错误使用 `Error`。
async fn dispatch_message(
    state: &SignalingState,
    conn_id: &str,
    role: &mut ConnectionRole,
    tx: &mpsc::Sender<SignalingMessage>,
    msg: SignalingMessage,
) {
    if *role != ConnectionRole::Unauthenticated
        && matches!(
            msg,
            SignalingMessage::ClientAuth { .. }
                | SignalingMessage::HostLoginRegister { .. }
                | SignalingMessage::HostRegister { .. }
        )
    {
        let _ = tx.try_send(SignalingMessage::Error {
            code: ErrorCode::InvalidPayload,
            message: "当前连接已完成认证，请通过新连接切换身份".to_string(),
        });
        return;
    }

    match msg {
        SignalingMessage::ClientAuth { token, device } => {
            match state
                .authenticate_client(conn_id, &token, device, tx.clone())
                .await
            {
                Ok((user, hosts, client_devices, active_host_id)) => {
                    *role = ConnectionRole::Client {
                        user_id: user.user_id.clone(),
                    };
                    let _ = tx.try_send(SignalingMessage::ClientAuthenticated {
                        user,
                        hosts,
                        client_devices,
                        active_host_id,
                    });
                }
                Err((code, message)) => {
                    let _ = tx.try_send(SignalingMessage::Error { code, message });
                }
            }
        }
        SignalingMessage::HostLoginRegister {
            email,
            password,
            register_if_missing,
            host_id,
            display_name,
            monitors,
            capabilities,
        } => {
            let label = format!("host:{host_id}");
            match state
                .accounts()
                .login_or_register(&email, &password, register_if_missing, &label)
                .await
            {
                Ok((user, access_token)) => {
                    register_host(
                        state,
                        conn_id,
                        role,
                        tx,
                        user,
                        HostRegistrationParams {
                            host_id,
                            display_name,
                            monitors,
                            capabilities,
                        },
                        Some(access_token),
                    )
                    .await;
                }
                Err((code, message)) => {
                    let _ = tx.try_send(SignalingMessage::Error { code, message });
                }
            }
        }
        SignalingMessage::HostRegister {
            token,
            host_id,
            display_name,
            monitors,
            capabilities,
        } => {
            let Some(user) = state.accounts().verify_token(&token).await else {
                let _ = tx.try_send(SignalingMessage::Error {
                    code: ErrorCode::AuthRequired,
                    message: "被控端令牌已过期或无效，请使用邮箱重新登录".to_string(),
                });
                return;
            };
            register_host(
                state,
                conn_id,
                role,
                tx,
                user,
                HostRegistrationParams {
                    host_id,
                    display_name,
                    monitors,
                    capabilities,
                },
                None,
            )
            .await;
        }
        SignalingMessage::HostUpdate {
            host_id,
            monitors,
            capabilities,
        } => {
            let ConnectionRole::Host { user_id, .. } = role else {
                let _ = tx.try_send(SignalingMessage::Error {
                    code: ErrorCode::AuthRequired,
                    message: "请先完成被控端账号认证".to_string(),
                });
                return;
            };
            if let Err((code, message)) = state
                .update_host(conn_id, user_id, &host_id, monitors, capabilities)
                .await
            {
                let _ = tx.try_send(SignalingMessage::Error { code, message });
            }
        }
        SignalingMessage::ClientListHosts => {
            let ConnectionRole::Client { user_id } = role else {
                let _ = tx.try_send(SignalingMessage::Error {
                    code: ErrorCode::AuthRequired,
                    message: "请先登录账号后再查看绑定设备".to_string(),
                });
                return;
            };
            let (hosts, client_devices, active_host_id) =
                state.list_user_devices_full(user_id).await;
            let _ = tx.try_send(SignalingMessage::HostList {
                hosts,
                client_devices,
                active_host_id,
            });
        }
        SignalingMessage::SessionRequest {
            host_id,
            client_name,
            force_switch,
        } => {
            let ConnectionRole::Client { user_id } = role else {
                let _ = tx.try_send(SignalingMessage::SessionRejected {
                    host_id,
                    code: ErrorCode::AuthRequired,
                    reason: "请先登录邮箱账号后再连接设备".to_string(),
                    active_host_id: None,
                });
                return;
            };
            let response = match state
                .request_session(conn_id, user_id, host_id, client_name, force_switch)
                .await
            {
                Ok(accepted) => accepted,
                Err(rejected) => *rejected,
            };
            let _ = tx.try_send(response);
        }
        SignalingMessage::RtcOffer { session_id, sdp } => {
            if let Err((code, message)) = state.relay_offer(conn_id, session_id, sdp).await {
                let _ = tx.try_send(SignalingMessage::Error { code, message });
            }
        }
        SignalingMessage::RtcAnswer { session_id, sdp } => {
            if let Err((code, message)) = state.relay_answer(conn_id, session_id, sdp).await {
                let _ = tx.try_send(SignalingMessage::Error { code, message });
            }
        }
        SignalingMessage::RtcIceCandidate {
            session_id,
            candidate,
            sdp_mid,
            sdp_mline_index,
        } => {
            if let Err((code, message)) = state
                .relay_ice_candidate(conn_id, session_id, candidate, sdp_mid, sdp_mline_index)
                .await
            {
                let _ = tx.try_send(SignalingMessage::Error { code, message });
            }
        }
        SignalingMessage::SessionClose { session_id, reason } => {
            if let Err((code, message)) = state.close_session(conn_id, &session_id, reason).await {
                let _ = tx.try_send(SignalingMessage::Error { code, message });
            }
        }
        SignalingMessage::Ping { ts_ms } => {
            let _ = tx.try_send(SignalingMessage::Pong { ts_ms });
        }
        SignalingMessage::Pong { .. } => {}
        other => {
            let _ = tx.try_send(SignalingMessage::Error {
                code: ErrorCode::InvalidPayload,
                message: format!("客户端不应发送服务端下发消息: {:?}", other),
            });
        }
    }
}

/// 将已认证的被控端绑定上线，成功时更新连接角色并回复 ICE 配置和可选的新令牌。
/// 注册表拒绝上线时发送其错误码和消息。
async fn register_host(
    state: &SignalingState,
    conn_id: &str,
    role: &mut ConnectionRole,
    tx: &mpsc::Sender<SignalingMessage>,
    user: UserProfile,
    params: HostRegistrationParams,
    access_token: Option<String>,
) {
    let host_id = params.host_id.clone();
    match state
        .register_authenticated_host(conn_id, user, params, tx.clone())
        .await
    {
        Ok((user, ice_servers)) => {
            *role = ConnectionRole::Host {
                user_id: user.user_id.clone(),
                host_id: host_id.clone(),
            };
            let _ = tx.try_send(SignalingMessage::HostRegistered {
                host_id,
                user,
                access_token,
                ice_servers,
            });
        }
        Err((code, message)) => {
            let _ = tx.try_send(SignalingMessage::Error { code, message });
        }
    }
}
