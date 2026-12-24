//! WebSocket 信令连接处理（v3：无账号配对与设备签名鉴权中继）。
//!
//! 职责：
//! - 维护连接出站队列与心跳；
//! - 校验消息类型与基本字段，将主机/控制端消息交给 `SignalingState` 内存路由；
//! - 服务端只转发消息与事件，不保存任何配对/账号/设备持久化数据。

use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::IntoResponse;
use futures_util::{SinkExt, StreamExt};
use telekin_protocol::{
    ErrorCode, SignalingMessage, ed25519_verify, host_hello_sig_message, now_unix_ms,
    validate_device_id, validate_host_id, validate_public_key_b64,
};
use tokio::sync::mpsc;
use tracing::{debug, warn};

use crate::registry::{HostRegistration, OUTBOUND_QUEUE_CAPACITY, SignalingState};

/// 将 `/ws` 请求升级为 WebSocket 并交给连接处理循环。
pub async fn ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<SignalingState>,
) -> impl IntoResponse {
    ws.max_message_size(256 * 1024)
        .max_frame_size(256 * 1024)
        .on_upgrade(move |socket| handle_socket(socket, state))
}

async fn handle_socket(socket: WebSocket, state: SignalingState) {
    let conn_id = telekin_protocol::random_token_b64(12);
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

    state
        .register_controller_connection(&conn_id, tx.clone())
        .await;

    let mut host_id: Option<String> = None;

    while let Some(frame_result) = ws_stream.next().await {
        let frame = match frame_result {
            Ok(frame) => frame,
            Err(err) => {
                debug!(conn_id = %conn_id, error = %err, "WebSocket 读取中断");
                break;
            }
        };
        match frame {
            Message::Text(text) => {
                let parsed: SignalingMessage = match serde_json::from_str(&text) {
                    Ok(message) => message,
                    Err(err) => {
                        let _ = tx.try_send(SignalingMessage::Error {
                            code: ErrorCode::InvalidPayload,
                            message: format!("无法解析信令 JSON: {err}"),
                        });
                        continue;
                    }
                };
                dispatch_message(&state, &conn_id, &mut host_id, &tx, parsed).await;
            }
            Message::Close(_) => break,
            Message::Ping(_) | Message::Pong(_) | Message::Binary(_) => {}
        }
    }

    state.disconnect(&conn_id, host_id.as_deref()).await;
    drop(tx);
    let _ = writer_task.await;
}

fn protocol_error(code: ErrorCode, message: impl Into<String>) -> SignalingMessage {
    SignalingMessage::Error {
        code,
        message: message.into(),
    }
}

async fn dispatch_message(
    state: &SignalingState,
    conn_id: &str,
    host_id: &mut Option<String>,
    tx: &mpsc::Sender<SignalingMessage>,
    message: SignalingMessage,
) {
    let is_host = host_id.is_some();
    match message {
        // ---------- 主机消息 ----------
        SignalingMessage::HostHello {
            host_id: hello_host_id,
            host_public_key,
            display_name,
            timestamp_ms,
            signature,
            monitors,
            capabilities,
        } => {
            if is_host {
                let _ = tx.try_send(protocol_error(
                    ErrorCode::InvalidPayload,
                    "当前连接已注册为主机",
                ));
                return;
            }
            if validate_host_id(&hello_host_id).is_err() {
                let _ = tx.try_send(protocol_error(
                    ErrorCode::InvalidHostId,
                    "host_id 必须为 3~64 位字母、数字、连字符或下划线",
                ));
                return;
            }
            if validate_public_key_b64(&host_public_key).is_err() {
                let _ = tx.try_send(protocol_error(
                    ErrorCode::InvalidSignature,
                    "主机公钥格式无效",
                ));
                return;
            }
            // 拒绝过旧/未来的 HostHello 时间戳，降低签名重放窗口。
            let now = now_unix_ms();
            if timestamp_ms.abs_diff(now) > 600_000 {
                let _ = tx.try_send(protocol_error(
                    ErrorCode::InvalidSignature,
                    "主机上线时间戳超出允许范围",
                ));
                return;
            }
            let sig_message = host_hello_sig_message(
                &hello_host_id,
                &host_public_key,
                &display_name,
                timestamp_ms,
            );
            if ed25519_verify(&host_public_key, &sig_message, &signature).is_err() {
                let _ = tx.try_send(protocol_error(
                    ErrorCode::InvalidSignature,
                    "主机上线签名校验失败",
                ));
                return;
            }
            // 退出控制端占位连接记录，再登记主机。
            state.disconnect(conn_id, None).await;
            match state
                .register_host(
                    conn_id,
                    HostRegistration {
                        host_id: hello_host_id.clone(),
                        host_public_key,
                        display_name,
                        monitors,
                        capabilities,
                        tx: tx.clone(),
                    },
                )
                .await
            {
                Ok(ice_servers) => {
                    *host_id = Some(hello_host_id.clone());
                    let _ = tx.try_send(SignalingMessage::HostRegistered {
                        host_id: hello_host_id,
                        ice_servers,
                    });
                }
                Err((code, message)) => {
                    let _ = tx.try_send(protocol_error(code, message));
                }
            }
        }
        SignalingMessage::HostUpdate {
            host_id: msg_host_id,
            monitors,
            capabilities,
        } => {
            let Some(role_host_id) = host_id.as_deref() else {
                let _ = tx.try_send(protocol_error(ErrorCode::AuthRequired, "请先发送 HostHello"));
                return;
            };
            if role_host_id != msg_host_id {
                let _ = tx.try_send(protocol_error(ErrorCode::Unauthorized, "主机 ID 与连接不匹配"));
                return;
            }
            if let Err((code, message)) = state
                .update_host(conn_id, role_host_id, monitors, capabilities)
                .await
            {
                let _ = tx.try_send(protocol_error(code, message));
            }
        }
        SignalingMessage::PairAccepted {
            host_id: msg_host_id,
            controller_id,
            host_signature,
            timestamp_ms,
            monitors,
            capabilities,
            ice_servers,
        } => {
            let Some(role_host_id) = host_id.as_deref() else {
                let _ = tx.try_send(protocol_error(ErrorCode::AuthRequired, "请先发送 HostHello"));
                return;
            };
            if role_host_id != msg_host_id {
                let _ = tx.try_send(protocol_error(ErrorCode::Unauthorized, "主机 ID 与连接不匹配"));
                return;
            }
            state
                .route_host_to_controller(
                    conn_id,
                    role_host_id,
                    &controller_id.clone(),
                    SignalingMessage::PairAccepted {
                        host_id: msg_host_id,
                        controller_id,
                        host_signature,
                        timestamp_ms,
                        monitors,
                        capabilities,
                        ice_servers,
                    },
                )
                .await;
        }
        SignalingMessage::PairRejected {
            host_id: msg_host_id,
            controller_id,
            code,
            reason,
        } => {
            let Some(role_host_id) = host_id.as_deref() else {
                let _ = tx.try_send(protocol_error(ErrorCode::AuthRequired, "请先发送 HostHello"));
                return;
            };
            if role_host_id != msg_host_id {
                return;
            }
            state
                .route_host_to_controller(
                    conn_id,
                    role_host_id,
                    &controller_id.clone(),
                    SignalingMessage::PairRejected {
                        host_id: msg_host_id,
                        controller_id,
                        code,
                        reason,
                    },
                )
                .await;
        }
        SignalingMessage::AuthChallenge {
            host_id: msg_host_id,
            controller_id,
            nonce,
        } => {
            let Some(role_host_id) = host_id.as_deref() else {
                let _ = tx.try_send(protocol_error(ErrorCode::AuthRequired, "请先发送 HostHello"));
                return;
            };
            if role_host_id != msg_host_id {
                return;
            }
            state
                .route_host_to_controller(
                    conn_id,
                    role_host_id,
                    &controller_id.clone(),
                    SignalingMessage::AuthChallenge {
                        host_id: msg_host_id,
                        controller_id,
                        nonce,
                    },
                )
                .await;
        }
        SignalingMessage::ControllerAuthorized {
            host_id: msg_host_id,
            controller_id,
            host_signature,
            timestamp_ms,
        } => {
            let Some(role_host_id) = host_id.as_deref() else {
                let _ = tx.try_send(protocol_error(ErrorCode::AuthRequired, "请先发送 HostHello"));
                return;
            };
            if role_host_id != msg_host_id {
                return;
            }
            state
                .route_host_to_controller(
                    conn_id,
                    role_host_id,
                    &controller_id.clone(),
                    SignalingMessage::ControllerAuthorized {
                        host_id: msg_host_id,
                        controller_id,
                        host_signature,
                        timestamp_ms,
                    },
                )
                .await;
        }
        SignalingMessage::RtcAnswer {
            session_id,
            sdp,
            signature,
        } => {
            if !is_host {
                let _ = tx.try_send(protocol_error(ErrorCode::Unauthorized, "仅主机可发送 RtcAnswer"));
                return;
            }
            state.relay_answer(conn_id, &session_id, sdp, signature).await;
        }
        SignalingMessage::SessionClose { session_id, reason } => {
            state.close_session(conn_id, &session_id, reason).await;
        }
        SignalingMessage::HostRevokePairing { controller_id } => {
            let Some(role_host_id) = host_id.as_deref() else {
                let _ = tx.try_send(protocol_error(ErrorCode::AuthRequired, "请先发送 HostHello"));
                return;
            };
            state
                .handle_host_revoke_pairing(conn_id, role_host_id, &controller_id)
                .await;
        }

        // ---------- 控制端消息 ----------
        SignalingMessage::PairRequest {
            host_id: msg_host_id,
            pair_nonce,
            controller_id,
            controller_name,
            controller_public_key,
        } => {
            if is_host {
                let _ = tx.try_send(protocol_error(ErrorCode::InvalidPayload, "主机连接不能发送 PairRequest"));
                return;
            }
            if validate_host_id(&msg_host_id).is_err()
                || validate_device_id(&controller_id).is_err()
                || validate_public_key_b64(&controller_public_key).is_err()
                || pair_nonce.trim().is_empty()
            {
                let _ = tx.try_send(protocol_error(ErrorCode::InvalidPayload, "配对参数格式无效"));
                return;
            }
            state
                .handle_pair_request(
                    conn_id,
                    &msg_host_id,
                    &pair_nonce,
                    &controller_id,
                    &controller_name,
                    &controller_public_key,
                )
                .await;
        }
        SignalingMessage::ControllerHello {
            host_id: msg_host_id,
            controller_id,
            controller_name,
            controller_public_key,
        } => {
            if is_host {
                let _ = tx.try_send(protocol_error(ErrorCode::InvalidPayload, "主机连接不能发送 ControllerHello"));
                return;
            }
            if validate_host_id(&msg_host_id).is_err()
                || validate_device_id(&controller_id).is_err()
                || validate_public_key_b64(&controller_public_key).is_err()
            {
                let _ = tx.try_send(protocol_error(ErrorCode::InvalidPayload, "连接参数格式无效"));
                return;
            }
            state
                .handle_controller_hello(
                    conn_id,
                    &msg_host_id,
                    &controller_id,
                    &controller_name,
                    &controller_public_key,
                )
                .await;
        }
        SignalingMessage::AuthProof {
            host_id: msg_host_id,
            controller_id,
            signature,
        } => {
            if is_host {
                let _ = tx.try_send(protocol_error(ErrorCode::InvalidPayload, "主机连接不能发送 AuthProof"));
                return;
            }
            state
                .handle_auth_proof(conn_id, &msg_host_id, &controller_id, &signature)
                .await;
        }
        SignalingMessage::SessionRequest { host_id: msg_host_id } => {
            if is_host {
                let _ = tx.try_send(protocol_error(ErrorCode::InvalidPayload, "主机连接不能发送 SessionRequest"));
                return;
            }
            state.handle_session_request(conn_id, &msg_host_id).await;
        }
        SignalingMessage::RtcOffer {
            session_id,
            sdp,
            signature,
        } => {
            if is_host {
                let _ = tx.try_send(protocol_error(ErrorCode::InvalidPayload, "主机连接不能发送 RtcOffer"));
                return;
            }
            state.relay_offer(conn_id, &session_id, sdp, signature).await;
        }
        SignalingMessage::RtcIceCandidate {
            session_id,
            candidate,
            sdp_mid,
            sdp_mline_index,
        } => {
            state
                .relay_ice_candidate(conn_id, &session_id, candidate, sdp_mid, sdp_mline_index)
                .await;
        }
        SignalingMessage::ControllerUnbind {
            host_id: msg_host_id,
            controller_id,
        } => {
            if is_host {
                let _ = tx.try_send(protocol_error(ErrorCode::InvalidPayload, "主机连接不能发送 ControllerUnbind"));
                return;
            }
            state
                .handle_controller_unbind(conn_id, &msg_host_id, &controller_id)
                .await;
        }

        // ---------- 公共消息 ----------
        SignalingMessage::Ping { ts_ms } => {
            let _ = tx.try_send(SignalingMessage::Pong { ts_ms });
        }
        SignalingMessage::Pong { .. } => {}
        SignalingMessage::HostRegistered { .. } | SignalingMessage::Error { .. } => {
            let _ = tx.try_send(protocol_error(
                ErrorCode::InvalidPayload,
                "客户端不应发送服务端下发消息",
            ));
        }
        _ => {
            let _ = tx.try_send(protocol_error(
                ErrorCode::InvalidPayload,
                "不支持的协议消息",
            ));
        }
    }
}
