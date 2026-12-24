//! 内存信令注册表（零持久化）。
//!
//! 职责：
//! - 维护在线主机表、控制端连接元数据与活跃会话表（全部仅内存）；
//! - 按 `host_id` 路由配对/鉴权消息，按 `(host_id, controller_id)` 路由主机回包；
//! - 强制单主机单活跃会话互斥，管理 SDP/ICE 转发与断线级联清理；
//! - 服务端不保存任何配对记录或账号信息，设备信任关系仅存在于 Windows 与 Android 本机。

use std::collections::HashMap;
use std::sync::Arc;

use telekin_protocol::{
    ErrorCode, HostCapabilities, HostSummary, IceServerConfig, MonitorInfo, SignalingMessage,
    random_token_b64,
};
use tokio::sync::{RwLock, mpsc};

/// 出站消息队列容量。
pub const OUTBOUND_QUEUE_CAPACITY: usize = 256;

/// 共享信令状态。
#[derive(Clone)]
pub struct SignalingState {
    ice_servers: Arc<Vec<IceServerConfig>>,
    runtime: Arc<RwLock<Runtime>>,
}

#[derive(Default)]
struct Runtime {
    hosts: HashMap<String, OnlineHost>,
    controllers: HashMap<String, ControllerConn>,
    controller_index: HashMap<(String, String), String>,
    /// (host_id, controller_id) -> 提交过 AuthProof 的连接，用于把 ControllerAuthorized 精确回给证明者。
    auth_proof_conn: HashMap<(String, String), String>,
    sessions: HashMap<String, SessionRecord>,
}

pub struct OnlineHost {
    pub conn_id: String,
    pub host_id: String,
    pub public_key: String,
    pub display_name: String,
    pub monitors: Vec<MonitorInfo>,
    pub capabilities: HostCapabilities,
    pub active_session_id: Option<String>,
    pub active_client_name: Option<String>,
    pub tx: mpsc::Sender<SignalingMessage>,
}

struct ControllerConn {
    host_id: Option<String>,
    controller_id: Option<String>,
    controller_name: Option<String>,
    controller_public_key: Option<String>,
    authorized: bool,
    tx: mpsc::Sender<SignalingMessage>,
}

struct SessionRecord {
    host_id: String,
    host_conn_id: String,
    controller_conn_id: String,
    controller_id: String,
    controller_name: String,
}

/// 主机上线参数。
pub struct HostRegistration {
    pub host_id: String,
    pub host_public_key: String,
    pub display_name: String,
    pub monitors: Vec<MonitorInfo>,
    pub capabilities: HostCapabilities,
    pub tx: mpsc::Sender<SignalingMessage>,
}

impl SignalingState {
    pub fn new(ice_servers: Vec<IceServerConfig>) -> Self {
        Self {
            ice_servers: Arc::new(ice_servers),
            runtime: Arc::new(RwLock::new(Runtime::default())),
        }
    }

    pub fn ice_servers(&self) -> Vec<IceServerConfig> {
        (*self.ice_servers).clone()
    }

    pub async fn online_host_count(&self) -> usize {
        self.runtime.read().await.hosts.len()
    }

    /// 登记控制端连接（连接建立时调用，用于后续断开清理）。
    pub async fn register_controller_connection(
        &self,
        conn_id: &str,
        tx: mpsc::Sender<SignalingMessage>,
    ) {
        let mut runtime = self.runtime.write().await;
        runtime.controllers.insert(
            conn_id.to_string(),
            ControllerConn {
                host_id: None,
                controller_id: None,
                controller_name: None,
                controller_public_key: None,
                authorized: false,
                tx,
            },
        );
    }

    /// 登记在线主机；同一 host_id 已被其他连接占用时拒绝。
    pub async fn register_host(
        &self,
        conn_id: &str,
        reg: HostRegistration,
    ) -> Result<Vec<IceServerConfig>, (ErrorCode, String)> {
        let mut runtime = self.runtime.write().await;
        if let Some(existing) = runtime.hosts.get(&reg.host_id)
            && existing.conn_id != conn_id
        {
            return Err((
                ErrorCode::HostBusy,
                "该主机 ID 已在其他连接上线".to_string(),
            ));
        }
        runtime.hosts.insert(
            reg.host_id.clone(),
            OnlineHost {
                conn_id: conn_id.to_string(),
                host_id: reg.host_id,
                public_key: reg.host_public_key,
                display_name: reg.display_name,
                monitors: reg.monitors,
                capabilities: reg.capabilities,
                active_session_id: None,
                active_client_name: None,
                tx: reg.tx,
            },
        );
        Ok((*self.ice_servers).clone())
    }

    pub async fn update_host(
        &self,
        conn_id: &str,
        host_id: &str,
        monitors: Vec<MonitorInfo>,
        capabilities: HostCapabilities,
    ) -> Result<(), (ErrorCode, String)> {
        let mut runtime = self.runtime.write().await;
        let Some(host) = runtime.hosts.get_mut(host_id) else {
            return Err((ErrorCode::HostNotFound, "主机不在线".to_string()));
        };
        if host.conn_id != conn_id {
            return Err((ErrorCode::Unauthorized, "主机连接归属不匹配".to_string()));
        }
        host.monitors = monitors;
        host.capabilities = capabilities;
        Ok(())
    }

    /// 控制端发起配对认领；服务端只记录连接元数据并转发给在线主机。
    pub async fn handle_pair_request(
        &self,
        conn_id: &str,
        host_id: &str,
        pair_nonce: &str,
        controller_id: &str,
        controller_name: &str,
        controller_public_key: &str,
    ) {
        let mut runtime = self.runtime.write().await;
        let Some(host_tx) = runtime.hosts.get(host_id).map(|h| h.tx.clone()) else {
            let _ = send_to_controller(
                &runtime,
                conn_id,
                SignalingMessage::Error {
                    code: ErrorCode::HostNotFound,
                    message: "目标电脑未上线，请确认电脑端已启动并显示二维码".to_string(),
                },
            );
            return;
        };
        let index_key = (host_id.to_string(), controller_id.to_string());
        if let Some(existing_conn) = runtime.controller_index.get(&index_key).cloned()
            && existing_conn != conn_id
            && let Some(existing) = runtime.controllers.get(&existing_conn)
            && existing.controller_public_key.as_deref() != Some(controller_public_key)
        {
            if let Some(ctrl) = runtime.controllers.get(conn_id) {
                let _ = ctrl.tx.try_send(SignalingMessage::Error {
                    code: ErrorCode::Unauthorized,
                    message: "该设备连接正在进行中，请关闭旧连接后重试".to_string(),
                });
            }
            return;
        }
        if let Some(ctrl) = runtime.controllers.get_mut(conn_id) {
            ctrl.host_id = Some(host_id.to_string());
            ctrl.controller_id = Some(controller_id.to_string());
            ctrl.controller_name = Some(controller_name.to_string());
            ctrl.controller_public_key = Some(controller_public_key.to_string());
            ctrl.authorized = false;
        }
        runtime
            .controller_index
            .insert((host_id.to_string(), controller_id.to_string()), conn_id.to_string());
        let _ = host_tx.try_send(SignalingMessage::PairRequest {
            host_id: host_id.to_string(),
            pair_nonce: pair_nonce.to_string(),
            controller_id: controller_id.to_string(),
            controller_name: controller_name.to_string(),
            controller_public_key: controller_public_key.to_string(),
        });
    }

    /// 控制端重连握手；记录元数据并转发给主机发起挑战。
    pub async fn handle_controller_hello(
        &self,
        conn_id: &str,
        host_id: &str,
        controller_id: &str,
        controller_name: &str,
        controller_public_key: &str,
    ) {
        let mut runtime = self.runtime.write().await;
        let Some(host_tx) = runtime.hosts.get(host_id).map(|h| h.tx.clone()) else {
            let _ = send_to_controller(
                &runtime,
                conn_id,
                SignalingMessage::Error {
                    code: ErrorCode::HostNotFound,
                    message: "目标电脑未上线".to_string(),
                },
            );
            return;
        };
        let index_key = (host_id.to_string(), controller_id.to_string());
        if let Some(existing_conn) = runtime.controller_index.get(&index_key).cloned()
            && existing_conn != conn_id
            && let Some(existing) = runtime.controllers.get(&existing_conn)
            && existing.controller_public_key.as_deref() != Some(controller_public_key)
        {
            if let Some(ctrl) = runtime.controllers.get(conn_id) {
                let _ = ctrl.tx.try_send(SignalingMessage::Error {
                    code: ErrorCode::Unauthorized,
                    message: "该设备连接正在进行中，请关闭旧连接后重试".to_string(),
                });
            }
            return;
        }
        if let Some(ctrl) = runtime.controllers.get_mut(conn_id) {
            ctrl.host_id = Some(host_id.to_string());
            ctrl.controller_id = Some(controller_id.to_string());
            ctrl.controller_name = Some(controller_name.to_string());
            ctrl.controller_public_key = Some(controller_public_key.to_string());
            ctrl.authorized = false;
        }
        runtime
            .controller_index
            .insert((host_id.to_string(), controller_id.to_string()), conn_id.to_string());
        let _ = host_tx.try_send(SignalingMessage::ControllerHello {
            host_id: host_id.to_string(),
            controller_id: controller_id.to_string(),
            controller_name: controller_name.to_string(),
            controller_public_key: controller_public_key.to_string(),
        });
    }

    /// 转发控制端挑战应答给主机。
    pub async fn handle_auth_proof(
        &self,
        conn_id: &str,
        host_id: &str,
        controller_id: &str,
        signature: &str,
    ) {
        let mut runtime = self.runtime.write().await;
        let Some(ctrl) = runtime.controllers.get(conn_id) else {
            return;
        };
        if ctrl.controller_id.as_deref() != Some(controller_id)
            || ctrl.host_id.as_deref() != Some(host_id)
        {
            return;
        }
        let proof_key = (host_id.to_string(), controller_id.to_string());
        if let Some(host) = runtime.hosts.get(host_id) {
            if host
                .tx
                .try_send(SignalingMessage::AuthProof {
                    host_id: host_id.to_string(),
                    controller_id: controller_id.to_string(),
                    signature: signature.to_string(),
                })
                .is_err()
            {
                return;
            }
            runtime.auth_proof_conn.insert(proof_key, conn_id.to_string());
        }
    }

    /// 主机确认配对成功 / 拒绝 / 下发挑战 / 授权通过：按 `(host_id, controller_id)` 转发给控制端。
    ///
    /// `ControllerAuthorized` 只回给提交过 `AuthProof` 的连接，避免控制端索引被覆盖后授权落到他人连接。
    pub async fn route_host_to_controller(
        &self,
        host_conn_id: &str,
        host_id: &str,
        controller_id: &str,
        message: SignalingMessage,
    ) {
        let mut runtime = self.runtime.write().await;
        let host_matches = runtime
            .hosts
            .get(host_id)
            .is_some_and(|host| host.conn_id == host_conn_id);
        if !host_matches {
            return;
        }
        let key = (host_id.to_string(), controller_id.to_string());
        let controller_conn_id = if matches!(message, SignalingMessage::ControllerAuthorized { .. }) {
            let Some(proof_conn) = runtime.auth_proof_conn.remove(&key) else {
                return;
            };
            let Some(ctrl) = runtime.controllers.get_mut(&proof_conn) else {
                return;
            };
            if ctrl.host_id.as_deref() != Some(host_id)
                || ctrl.controller_id.as_deref() != Some(controller_id)
                || ctrl.controller_public_key.is_none()
            {
                return;
            }
            ctrl.authorized = true;
            proof_conn
        } else {
            let Some(controller_conn_id) = runtime.controller_index.get(&key).cloned() else {
                return;
            };
            if let Some(ctrl) = runtime.controllers.get(&controller_conn_id)
                && (ctrl.host_id.as_deref() != Some(host_id)
                    || ctrl.controller_id.as_deref() != Some(controller_id))
            {
                return;
            }
            controller_conn_id
        };
        if let Some(ctrl) = runtime.controllers.get(&controller_conn_id) {
            let _ = ctrl.tx.try_send(message);
        }
    }

    /// 主机吊销某台已绑定手机。
    pub async fn handle_host_revoke_pairing(
        &self,
        host_conn_id: &str,
        host_id: &str,
        controller_id: &str,
    ) {
        let mut runtime = self.runtime.write().await;
        let host_matches = runtime
            .hosts
            .get(host_id)
            .is_some_and(|host| host.conn_id == host_conn_id);
        if !host_matches {
            return;
        }
        let key = (host_id.to_string(), controller_id.to_string());
        runtime.auth_proof_conn.remove(&key);
        if let Some(controller_conn_id) = runtime.controller_index.remove(&key)
            && let Some(ctrl) = runtime.controllers.get_mut(&controller_conn_id)
        {
            ctrl.authorized = false;
            let _ = ctrl.tx.try_send(SignalingMessage::PairingRevoked {
                host_id: host_id.to_string(),
                controller_id: controller_id.to_string(),
            });
        }
        let session_ids: Vec<String> = runtime
            .sessions
            .iter()
            .filter(|(_, s)| s.host_id == host_id && s.controller_id == controller_id)
            .map(|(id, _)| id.clone())
            .collect();
        for session_id in session_ids {
            close_session_locked(&mut runtime, &session_id, Some("pairing_revoked"));
        }
    }

    /// 控制端本地解绑并通知主机移除信任。
    ///
    /// 只接受已完成设备签名认证且连接元数据匹配的控制端连接，防止任意连接伪造解绑。
    pub async fn handle_controller_unbind(
        &self,
        conn_id: &str,
        host_id: &str,
        controller_id: &str,
    ) {
        let mut runtime = self.runtime.write().await;
        let authorized = runtime.controllers.get(conn_id).is_some_and(|ctrl| {
            ctrl.authorized
                && ctrl.host_id.as_deref() == Some(host_id)
                && ctrl.controller_id.as_deref() == Some(controller_id)
        });
        if !authorized {
            return;
        }
        if let Some(host) = runtime.hosts.get(host_id) {
            let _ = host.tx.try_send(SignalingMessage::ControllerUnbind {
                host_id: host_id.to_string(),
                controller_id: controller_id.to_string(),
            });
        }
        let key = (host_id.to_string(), controller_id.to_string());
        runtime.auth_proof_conn.remove(&key);
        if runtime.controller_index.get(&key).is_some_and(|owner| owner == conn_id) {
            runtime.controller_index.remove(&key);
        }
        let session_ids: Vec<String> = runtime
            .sessions
            .iter()
            .filter(|(_, s)| s.host_id == host_id && s.controller_id == controller_id)
            .map(|(id, _)| id.clone())
            .collect();
        for session_id in session_ids {
            close_session_locked(&mut runtime, &session_id, Some("controller_unbound"));
        }
        if let Some(ctrl) = runtime.controllers.get_mut(conn_id) {
            ctrl.authorized = false;
        }
    }

    /// 控制端请求建立会话。
    pub async fn handle_session_request(&self, conn_id: &str, host_id: &str) {
        let mut runtime = self.runtime.write().await;
        let Some(ctrl) = runtime.controllers.get(conn_id) else {
            return;
        };
        if !ctrl.authorized || ctrl.host_id.as_deref() != Some(host_id) {
            let _ = ctrl.tx.try_send(SignalingMessage::SessionRejected {
                host_id: host_id.to_string(),
                code: ErrorCode::AuthRequired,
                reason: "请先完成设备签名认证".to_string(),
            });
            return;
        }
        let controller_id = ctrl.controller_id.clone().unwrap_or_default();
        let controller_name = ctrl
            .controller_name
            .clone()
            .unwrap_or_else(|| "Android".to_string());
        let controller_public_key = ctrl.controller_public_key.clone();
        let ctrl_tx = ctrl.tx.clone();

        let Some(host) = runtime.hosts.get(host_id) else {
            let _ = ctrl_tx.try_send(SignalingMessage::SessionRejected {
                host_id: host_id.to_string(),
                code: ErrorCode::HostNotFound,
                reason: "目标电脑未上线".to_string(),
            });
            return;
        };
        if host.active_session_id.is_some() {
            let reason = match host.active_client_name.as_deref() {
                Some(name) => format!("电脑正被 {name} 控制，请稍后重试"),
                None => "电脑正被其他设备控制，请稍后重试".to_string(),
            };
            let _ = ctrl_tx.try_send(SignalingMessage::SessionRejected {
                host_id: host_id.to_string(),
                code: ErrorCode::HostBusy,
                reason,
            });
            return;
        }
        let host_tx = host.tx.clone();
        let host_summary = HostSummary {
            host_id: host.host_id.clone(),
            display_name: host.display_name.clone(),
            online: true,
            monitors: host.monitors.clone(),
            capabilities: host.capabilities.clone(),
            active_session: true,
            active_client_name: Some(controller_name.clone()),
        };
        let session_id = random_token_b64(18);
        let session = SessionRecord {
            host_id: host_id.to_string(),
            host_conn_id: host.conn_id.clone(),
            controller_conn_id: conn_id.to_string(),
            controller_id: controller_id.clone(),
            controller_name: controller_name.clone(),
        };
        if let Some(host) = runtime.hosts.get_mut(host_id) {
            host.active_session_id = Some(session_id.clone());
            host.active_client_name = Some(controller_name.clone());
        }
        runtime.sessions.insert(session_id.clone(), session);
        let ice_servers = (*self.ice_servers).clone();
        if host_tx
            .try_send(SignalingMessage::IncomingSession {
                session_id: session_id.clone(),
                controller_id,
                controller_name,
                controller_public_key,
                ice_servers: ice_servers.clone(),
            })
            .is_err()
        {
            runtime.sessions.remove(&session_id);
            if let Some(host) = runtime.hosts.get_mut(host_id) {
                host.active_session_id = None;
                host.active_client_name = None;
            }
            let _ = ctrl_tx.try_send(SignalingMessage::SessionRejected {
                host_id: host_id.to_string(),
                code: ErrorCode::InternalError,
                reason: "主机连接不可用，请重试".to_string(),
            });
            return;
        }
        let _ = ctrl_tx.try_send(SignalingMessage::SessionAccepted {
            session_id,
            host: host_summary,
            ice_servers,
        });
    }

    /// 控制端转发 SDP Offer 给主机。
    pub async fn relay_offer(
        &self,
        conn_id: &str,
        session_id: &str,
        sdp: String,
        signature: Option<String>,
    ) {
        let runtime = self.runtime.read().await;
        let Some(session) = runtime.sessions.get(session_id) else {
            return;
        };
        if session.controller_conn_id != conn_id {
            return;
        }
        if let Some(host) = runtime.hosts.get(&session.host_id) {
            let _ = host.tx.try_send(SignalingMessage::RtcOffer {
                session_id: session_id.to_string(),
                sdp,
                signature,
            });
        }
    }

    /// 主机转发 SDP Answer 给控制端。
    pub async fn relay_answer(
        &self,
        host_conn_id: &str,
        session_id: &str,
        sdp: String,
        signature: Option<String>,
    ) {
        let runtime = self.runtime.read().await;
        let Some(session) = runtime.sessions.get(session_id) else {
            return;
        };
        if session.host_conn_id != host_conn_id {
            return;
        }
        if let Some(ctrl) = runtime.controllers.get(&session.controller_conn_id) {
            let _ = ctrl.tx.try_send(SignalingMessage::RtcAnswer {
                session_id: session_id.to_string(),
                sdp,
                signature,
            });
        }
    }

    /// 转发 Trickle ICE 候选（自动根据发送方角色决定方向）。
    pub async fn relay_ice_candidate(
        &self,
        conn_id: &str,
        session_id: &str,
        candidate: String,
        sdp_mid: Option<String>,
        sdp_mline_index: Option<u16>,
    ) {
        let runtime = self.runtime.read().await;
        let Some(session) = runtime.sessions.get(session_id) else {
            return;
        };
        let msg = SignalingMessage::RtcIceCandidate {
            session_id: session_id.to_string(),
            candidate,
            sdp_mid,
            sdp_mline_index,
        };
        if session.controller_conn_id == conn_id {
            if let Some(host) = runtime.hosts.get(&session.host_id) {
                let _ = host.tx.try_send(msg);
            }
        } else if session.host_conn_id == conn_id
            && let Some(ctrl) = runtime.controllers.get(&session.controller_conn_id)
        {
            let _ = ctrl.tx.try_send(msg);
        }
    }

    /// 主动关闭会话并通知对端。
    pub async fn close_session(&self, conn_id: &str, session_id: &str, reason: Option<String>) {
        let mut runtime = self.runtime.write().await;
        let Some(session) = runtime.sessions.get(session_id) else {
            return;
        };
        if session.controller_conn_id != conn_id && session.host_conn_id != conn_id {
            return;
        }
        close_session_locked(&mut runtime, session_id, reason.as_deref());
    }

    /// 连接断开清理：主机断线关闭其会话；控制端断线关闭其会话并解除索引。
    pub async fn disconnect(&self, conn_id: &str, host_id: Option<&str>) {
        let mut runtime = self.runtime.write().await;
        if let Some(host_id) = host_id {
            let owned = runtime
                .hosts
                .get(host_id)
                .is_some_and(|host| host.conn_id == conn_id);
            if owned {
                let active_session = runtime
                    .hosts
                    .remove(host_id)
                    .and_then(|host| host.active_session_id);
                if let Some(session_id) = active_session {
                    close_session_locked(&mut runtime, &session_id, Some("host_disconnected"));
                }
                runtime
                    .controller_index
                    .retain(|(hid, _), _| hid != host_id);
                runtime.auth_proof_conn.retain(|(hid, _), _| hid != host_id);
            }
            return;
        }
        runtime.controllers.remove(conn_id);
        runtime.auth_proof_conn.retain(|_, cid| cid != conn_id);
        let session_ids: Vec<String> = runtime
            .sessions
            .iter()
            .filter(|(_, s)| s.controller_conn_id == conn_id)
            .map(|(id, _)| id.clone())
            .collect();
        for session_id in session_ids {
            close_session_locked(&mut runtime, &session_id, Some("controller_disconnected"));
        }
        runtime
            .controller_index
            .retain(|_, cid| cid != conn_id);
    }

    /// 转发主机侧对特定会话的关闭消息（主机发起的 SessionClose 由 `close_session` 处理，
    /// 此方法仅用于主机在拒绝/失败时通知对端）。
    pub async fn notify_controller_session_close(
        &self,
        host_conn_id: &str,
        session_id: &str,
        reason: Option<String>,
    ) {
        let mut runtime = self.runtime.write().await;
        let Some(session) = runtime.sessions.get(session_id) else {
            return;
        };
        if session.host_conn_id != host_conn_id {
            return;
        }
        close_session_locked(&mut runtime, session_id, reason.as_deref());
    }
}

fn send_to_controller(
    runtime: &Runtime,
    conn_id: &str,
    message: SignalingMessage,
) -> Result<(), ()> {
    if let Some(ctrl) = runtime.controllers.get(conn_id) {
        ctrl.tx.try_send(message).map_err(|_| ())
    } else {
        Err(())
    }
}

fn close_session_locked(runtime: &mut Runtime, session_id: &str, reason: Option<&str>) {
    let Some(session) = runtime.sessions.remove(session_id) else {
        return;
    };
    if let Some(host) = runtime.hosts.get_mut(&session.host_id)
        && host.active_session_id.as_deref() == Some(session_id)
    {
        host.active_session_id = None;
        host.active_client_name = None;
    }
    let close = SignalingMessage::SessionClose {
        session_id: session_id.to_string(),
        reason: reason.map(str::to_string),
    };
    if let Some(host) = runtime.hosts.get(&session.host_id) {
        let _ = host.tx.try_send(close.clone());
    }
    if let Some(ctrl) = runtime.controllers.get(&session.controller_conn_id) {
        let _ = ctrl.tx.try_send(close);
    }
}

/// 控制端连接元数据校验辅助（供 ws 层检查）。
impl SignalingState {
    pub async fn controller_metadata(
        &self,
        conn_id: &str,
    ) -> Option<(Option<String>, Option<String>, Option<String>)> {
        let runtime = self.runtime.read().await;
        runtime.controllers.get(conn_id).map(|c| {
            (
                c.host_id.clone(),
                c.controller_id.clone(),
                c.controller_name.clone(),
            )
        })
    }
}

#[allow(dead_code)]
fn _session_fields_used(session: &SessionRecord) -> (&str, &str) {
    (&session.controller_name, &session.controller_id)
}
