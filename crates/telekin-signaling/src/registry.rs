//! 账号隔离的设备注册表与单设备独占控制路由模块。
//!
//! 职责：
//! - 按账号 (`user_id`) 严格隔离在线被控端、控制端连接与活跃控制会话；
//! - 将持久化绑定设备列表与实时在线状态合并为完整的 `HostSummary` 视图；
//! - 同一账号一次只能控制一台设备。其他控制端占用时返回 `HostBusy`，原控制端未确认切换时返回
//!   `AlreadyControlling`，确认后先关闭旧会话再建立新会话。
//! - 严格验证 SDP Offer / Answer / ICE 候选的会话归属并处理断线清理。
//!
//! 基于 Tokio 读写锁管理在线状态，以 `AccountStore` 提供绑定快照，并用有界队列投递
//! `telekin-protocol` 消息。凭据存储归账号仓储，帧编码和连接角色选择归 WebSocket 层。

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use telekin_protocol::{
    ClientDeviceInfo, ClientDeviceSummary, ErrorCode, HostCapabilities, HostSummary,
    IceServerConfig, MonitorInfo, SignalingMessage, UserProfile, validate_host_id,
};
use tokio::sync::{RwLock, mpsc};
use tracing::{info, warn};
use uuid::Uuid;

use crate::accounts::{AccountStore, BoundClientDeviceRecord, BoundDeviceRecord};
use crate::config::SignalingConfig;
use crate::mailer::Mailer;
use crate::now_unix_ms;

/// 单条 WebSocket 连接的发送队列容量，防止慢客户端造成服务端内存堆积。
pub const OUTBOUND_QUEUE_CAPACITY: usize = 128;

/// WebSocket 连接身份角色。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionRole {
    /// 尚未完成令牌或账号认证的连接。
    Unauthenticated,
    /// 已通过邮箱账号令牌认证的控制端连接。
    Client { user_id: String },
    /// 已通过账号认证并自动绑定的在线被控端连接。
    Host { user_id: String, host_id: String },
}

/// 被控端请求上线时提交的设备标识与能力快照。
/// 账号身份和连接发送队列由调用方在认证后单独提供。
pub struct HostRegistrationParams {
    /// 当前账号内的设备标识。
    pub host_id: String,
    /// 设备列表中的展示名。
    pub display_name: String,
    /// 上线时可用的显示器列表。
    pub monitors: Vec<MonitorInfo>,
    /// 上线时声明的媒体与控制能力。
    pub capabilities: HostCapabilities,
}

/// 在线被控端内存键：按 `(user_id, host_id)` 隔离不同账号的同名设备。
#[derive(Debug, Clone, Hash, PartialEq, Eq)]
struct HostKey {
    user_id: String,
    host_id: String,
}

/// 在线被控端运行时记录。
struct OnlineHostRecord {
    conn_id: String,
    host_id: String,
    display_name: String,
    monitors: Vec<MonitorInfo>,
    capabilities: HostCapabilities,
    active_session_id: Option<String>,
    active_client_name: Option<String>,
    last_seen_ms: u64,
    tx: mpsc::Sender<SignalingMessage>,
}

/// 已认证控制端运行时记录。
struct OnlineClientRecord {
    user_id: String,
    device_id: Option<String>,
    tx: mpsc::Sender<SignalingMessage>,
}

/// 活跃 WebRTC 控制会话记录。
struct SessionRecord {
    user_id: String,
    host_id: String,
    host_conn_id: String,
    client_conn_id: String,
}

struct RuntimeInner {
    hosts: HashMap<HostKey, OnlineHostRecord>,
    clients: HashMap<String, OnlineClientRecord>,
    sessions: HashMap<String, SessionRecord>,
    /// 账号级单会话锁：`user_id -> session_id`，严格保证同一账号一次只控制一台设备。
    account_active_session: HashMap<String, String>,
}

/// 信令服务共享状态入口（聚合配置、持久化账号仓储与实时会话注册表）。
#[derive(Clone)]
pub struct SignalingState {
    config: Arc<SignalingConfig>,
    accounts: AccountStore,
    mailer: Option<Arc<Mailer>>,
    runtime: Arc<RwLock<RuntimeInner>>,
}

impl SignalingState {
    /// 根据配置同步加载本地 JSON 或内存账号仓储，并初始化空的在线注册表。
    /// 若配置了 `database_url`，请调用异步构造器 [`SignalingState::new_async`]。
    pub fn new(config: SignalingConfig) -> Result<Self, String> {
        if config
            .database_url
            .as_deref()
            .is_some_and(|u| !u.trim().is_empty())
        {
            return Err(
                "已配置 database_url，请使用 SignalingState::new_async 初始化 PostgreSQL 仓储"
                    .to_string(),
            );
        }
        let mailer = Mailer::from_config(config.mail.as_ref())?.map(Arc::new);
        let accounts = AccountStore::open(
            config.data_dir.as_deref(),
            config.auth_max_failures,
            config.auth_window_secs,
            config.token_ttl_days,
        )?;
        Ok(Self::from_parts(config, accounts, mailer))
    }

    /// 根据配置异步初始化 PostgreSQL、本地 JSON 或内存账号仓储。
    pub async fn new_async(config: SignalingConfig) -> Result<Self, String> {
        let mailer = Mailer::from_config(config.mail.as_ref())?.map(Arc::new);
        let accounts = AccountStore::open_with_database(
            config.data_dir.as_deref(),
            config.database_url.as_deref(),
            config.auth_max_failures,
            config.auth_window_secs,
            config.token_ttl_days,
        )
        .await?;
        Ok(Self::from_parts(config, accounts, mailer))
    }

    fn from_parts(
        config: SignalingConfig,
        accounts: AccountStore,
        mailer: Option<Arc<Mailer>>,
    ) -> Self {
        Self {
            config: Arc::new(config),
            accounts,
            mailer,
            runtime: Arc::new(RwLock::new(RuntimeInner {
                hosts: HashMap::new(),
                clients: HashMap::new(),
                sessions: HashMap::new(),
                account_active_session: HashMap::new(),
            })),
        }
    }

    /// 返回当前生效的持久化存储后端类型（`postgres` / `json` / `memory`）。
    pub fn storage_backend(&self) -> &'static str {
        self.accounts.backend_name()
    }

    /// 返回可选的邮件发信器（未配置邮件服务时为 `None`）。
    pub fn mailer(&self) -> Option<&Mailer> {
        self.mailer.as_deref()
    }

    /// 访问持久化账号与设备绑定仓储。
    pub fn accounts(&self) -> &AccountStore {
        &self.accounts
    }

    /// 返回当前配置的 ICE 服务器列表（仅对已认证用户下发）。
    pub fn ice_servers(&self) -> Vec<IceServerConfig> {
        self.config.ice_servers.clone()
    }

    /// 返回全局在线被控端总数（供 `/api/health` 监控指标使用，不含任何隐私信息）。
    pub async fn total_online_hosts(&self) -> usize {
        self.runtime.read().await.hosts.len()
    }

    /// 用有效令牌将连接登记为控制端，返回账号资料、名下设备和当前被控设备 ID。
    /// 令牌失效时返回 `AuthRequired`，连接登记保持原状。
    pub async fn authenticate_client(
        &self,
        conn_id: &str,
        token: &str,
        device: Option<ClientDeviceInfo>,
        tx: mpsc::Sender<SignalingMessage>,
    ) -> Result<
        (
            UserProfile,
            Vec<HostSummary>,
            Vec<ClientDeviceSummary>,
            Option<String>,
        ),
        (ErrorCode, String),
    > {
        let Some(user) = self.accounts.verify_token(token).await else {
            return Err((
                ErrorCode::AuthRequired,
                "登录已失效，请重新使用邮箱登录".to_string(),
            ));
        };

        let device_id =
            if let Some(info) = device.filter(|info| validate_host_id(&info.device_id).is_ok()) {
                self.bind_client_device(&user.user_id, &info).await;
                Some(info.device_id)
            } else {
                None
            };
        let has_device = device_id.is_some();
        {
            let mut rt = self.runtime.write().await;
            rt.clients.insert(
                conn_id.to_string(),
                OnlineClientRecord {
                    user_id: user.user_id.clone(),
                    device_id,
                    tx,
                },
            );
        }

        if has_device {
            self.broadcast_user_host_list_except(&user.user_id, Some(conn_id))
                .await;
        }
        let (hosts, client_devices, active_host_id) =
            self.list_user_devices_full(&user.user_id).await;
        Ok((user, hosts, client_devices, active_host_id))
    }

    /// 查询指定账号名下的全部绑定设备（合并持久化记录与实时在线/控制态）及当前被控设备 ID。
    pub async fn list_user_hosts(&self, user_id: &str) -> (Vec<HostSummary>, Option<String>) {
        let bound = self.accounts.list_user_devices(user_id).await;
        let rt = self.runtime.read().await;
        merge_bound_and_online(&bound, &rt, user_id)
    }

    /// 查询指定账号的被控端、控制端及当前被控设备 ID。
    pub async fn list_user_devices_full(
        &self,
        user_id: &str,
    ) -> (Vec<HostSummary>, Vec<ClientDeviceSummary>, Option<String>) {
        let (bound, clients) = tokio::join!(
            self.accounts.list_user_devices(user_id),
            self.accounts.list_user_client_devices(user_id)
        );
        let rt = self.runtime.read().await;
        let (hosts, active_host_id) = merge_bound_and_online(&bound, &rt, user_id);
        let client_devices = summarize_client_devices(clients, &rt, user_id);
        (hosts, client_devices, active_host_id)
    }

    /// 保存 HTTP 登录或注册携带的控制端信息。在线状态仍由 WebSocket 连接维护。
    pub(crate) async fn bind_http_client_device(&self, user_id: &str, device: &ClientDeviceInfo) {
        if validate_host_id(&device.device_id).is_ok()
            && self.bind_client_device(user_id, device).await
        {
            self.broadcast_user_host_list(user_id).await;
        }
    }

    async fn bind_client_device(&self, user_id: &str, device: &ClientDeviceInfo) -> bool {
        if let Err((code, message)) = self
            .accounts
            .bind_or_update_client_device(user_id, device)
            .await
        {
            warn!(%user_id, device_id = %device.device_id, ?code, %message, "绑定控制端设备失败");
            return false;
        }
        true
    }

    /// 校验设备标识并将已认证的被控端绑定上线，随后广播同账号设备列表。
    /// 非法标识返回 `InvalidHostId`，同账号内已被其他在线连接占用返回 `HostIdTaken`。
    /// 仓储写入失败时返回其错误，绑定成功时返回账号资料和 ICE 配置。
    pub async fn register_authenticated_host(
        &self,
        conn_id: &str,
        user: UserProfile,
        params: HostRegistrationParams,
        tx: mpsc::Sender<SignalingMessage>,
    ) -> Result<(UserProfile, Vec<IceServerConfig>), (ErrorCode, String)> {
        let HostRegistrationParams {
            host_id,
            display_name,
            monitors,
            capabilities,
        } = params;
        if validate_host_id(&host_id).is_err() {
            return Err((
                ErrorCode::InvalidHostId,
                "host_id 必须为 3~64 位字母、数字、连字符或下划线".to_string(),
            ));
        }

        let key = HostKey {
            user_id: user.user_id.clone(),
            host_id: host_id.clone(),
        };

        {
            let rt = self.runtime.read().await;
            if let Some(existing) = rt.hosts.get(&key)
                && existing.conn_id != conn_id
            {
                return Err((
                    ErrorCode::HostIdTaken,
                    format!(
                        "当前账号下的设备 ID '{}' 已在线，请更换标识或关闭旧进程",
                        host_id
                    ),
                ));
            }
        }

        let bound_rec = self
            .accounts
            .bind_or_update_device(
                &user.user_id,
                &host_id,
                &display_name,
                monitors.clone(),
                capabilities.clone(),
            )
            .await?;

        {
            let mut rt = self.runtime.write().await;
            rt.clients.remove(conn_id);
            rt.hosts.insert(
                key,
                OnlineHostRecord {
                    conn_id: conn_id.to_string(),
                    host_id: host_id.clone(),
                    display_name: bound_rec.display_name,
                    monitors,
                    capabilities,
                    active_session_id: None,
                    active_client_name: None,
                    last_seen_ms: now_unix_ms(),
                    tx,
                },
            );
        }

        info!(
            user_email = %user.email,
            host_id = %host_id,
            conn_id = %conn_id,
            "被控端登录认证成功并自动绑定至账号"
        );
        self.broadcast_user_host_list(&user.user_id).await;
        Ok((user, self.ice_servers()))
    }

    /// 更新当前账号内由此连接登记的设备，并广播最新在线状态。
    /// 设备离线返回 `HostNotFound`，连接不符返回 `Unauthorized`。绑定快照写入失败时仍保留在线更新。
    pub async fn update_host(
        &self,
        conn_id: &str,
        user_id: &str,
        host_id: &str,
        monitors: Vec<MonitorInfo>,
        capabilities: HostCapabilities,
    ) -> Result<(), (ErrorCode, String)> {
        let key = HostKey {
            user_id: user_id.to_string(),
            host_id: host_id.to_string(),
        };
        let display_name = {
            let mut rt = self.runtime.write().await;
            let Some(host) = rt.hosts.get_mut(&key) else {
                return Err((ErrorCode::HostNotFound, "目标主机未上线".to_string()));
            };
            if host.conn_id != conn_id {
                return Err((ErrorCode::Unauthorized, "无权更新其他设备状态".to_string()));
            }
            host.monitors = monitors.clone();
            host.capabilities = capabilities.clone();
            host.last_seen_ms = now_unix_ms();
            host.display_name.clone()
        };

        let _ = self
            .accounts
            .bind_or_update_device(user_id, host_id, &display_name, monitors, capabilities)
            .await;
        self.broadcast_user_host_list(user_id).await;
        Ok(())
    }

    /// 移除账号名下的绑定，先通知活跃会话的双方，再移除在线登记并广播设备列表。
    /// 返回是否移除了持久化记录。仓储失败时直接返回其错误。
    pub async fn unbind_user_device(
        &self,
        user_id: &str,
        host_id: &str,
    ) -> Result<bool, (ErrorCode, String)> {
        let removed = self.accounts.unbind_device(user_id, host_id).await?;
        let key = HostKey {
            user_id: user_id.to_string(),
            host_id: host_id.to_string(),
        };
        let was_online = {
            let mut rt = self.runtime.write().await;
            if let Some(sid) = rt
                .hosts
                .get(&key)
                .and_then(|host| host.active_session_id.clone())
            {
                close_session_locked(&mut rt, &sid, Some("device_unbound"));
            }
            rt.hosts.remove(&key).is_some()
        };
        let client_removed = self.accounts.unbind_client_device(user_id, host_id).await;
        if removed || was_online || matches!(&client_removed, Ok(true)) {
            self.broadcast_user_host_list(user_id).await;
        }
        Ok(removed | client_removed?)
    }

    /// 在同一写锁下检查账号和设备的占用状态，并建立独占控制会话。
    /// 其他连接占用时返回含 `HostBusy` 的拒绝帧。原控制端只有显式确认切换时才会关闭旧会话并建立新会话。
    /// 原控制端未确认切换时返回 `AlreadyControlling`，目标离线或归属其他账号时返回 `HostNotFound`。
    pub async fn request_session(
        &self,
        client_conn_id: &str,
        user_id: &str,
        host_id: String,
        client_name: String,
        force_switch: bool,
    ) -> Result<SignalingMessage, Box<SignalingMessage>> {
        let bound_devices = self.accounts.list_user_devices(user_id).await;
        let bound_at_ms = bound_devices
            .iter()
            .find(|d| d.host_id == host_id)
            .map(|d| d.bound_at_ms)
            .unwrap_or_else(now_unix_ms);

        let key = HostKey {
            user_id: user_id.to_string(),
            host_id: host_id.clone(),
        };

        let response = {
            let mut rt = self.runtime.write().await;

            // 1. 仅允许控制当前登录账号名下的在线设备
            let Some(target_host_busy_by_other) = rt.hosts.get(&key).map(|h| {
                h.active_session_id.as_ref().and_then(|sid| {
                    rt.sessions.get(sid).and_then(|s| {
                        if s.client_conn_id != client_conn_id {
                            Some(
                                h.active_client_name
                                    .clone()
                                    .unwrap_or_else(|| "其他控制端".to_string()),
                            )
                        } else {
                            None
                        }
                    })
                })
            }) else {
                return Err(Box::new(SignalingMessage::SessionRejected {
                    host_id,
                    code: ErrorCode::HostNotFound,
                    reason: "目标设备不在线或未绑定在当前账号下".to_string(),
                    active_host_id: active_host_for_account(&rt, user_id),
                }));
            };

            // 2. 严格互斥：一台设备同一时刻只能被一个控制端控制，拒绝其他控制端抢占
            if let Some(occupier) = target_host_busy_by_other {
                return Err(Box::new(SignalingMessage::SessionRejected {
                    host_id,
                    code: ErrorCode::HostBusy,
                    reason: format!(
                        "该设备正被「{occupier}」控制中，一台设备同时只能被一个控制端控制，请等待对方断开后再连接"
                    ),
                    active_host_id: active_host_for_account(&rt, user_id),
                }));
            }

            // 3. 账号级单设备控制约束：同一账号一次只能控制一台设备
            if let Some(existing_sid) = rt.account_active_session.get(user_id).cloned() {
                let existing_info = rt
                    .sessions
                    .get(&existing_sid)
                    .map(|s| (s.host_id.clone(), s.client_conn_id.clone()));
                if let Some((existing_host_id, existing_client_conn_id)) = existing_info {
                    // 若该账号活跃会话属于另一个控制端，同样拒绝当前控制端抢占，需原控制端先断开
                    if existing_client_conn_id != client_conn_id {
                        let occupier = rt
                            .hosts
                            .get(&HostKey {
                                user_id: user_id.to_string(),
                                host_id: existing_host_id.clone(),
                            })
                            .and_then(|h| h.active_client_name.clone())
                            .unwrap_or_else(|| "其他控制端".to_string());
                        return Err(Box::new(SignalingMessage::SessionRejected {
                            host_id,
                            code: ErrorCode::HostBusy,
                            reason: format!(
                                "当前账号已在「{occupier}」上控制设备「{existing_host_id}」，请先在对方端断开后再控制"
                            ),
                            active_host_id: Some(existing_host_id),
                        }));
                    }
                    if !force_switch {
                        return Err(Box::new(SignalingMessage::SessionRejected {
                            host_id,
                            code: ErrorCode::AlreadyControlling,
                            reason: format!(
                                "当前账号正在控制「{existing_host_id}」，同一账号一次只能控制一台设备，请先断开或确认切换"
                            ),
                            active_host_id: Some(existing_host_id),
                        }));
                    }
                    close_session_locked(&mut rt, &existing_sid, Some("switched_target_device"));
                }
            }

            let session_id = Uuid::new_v4().to_string();
            let ice_servers = self.ice_servers();
            let safe_client_name: String = if client_name.trim().is_empty() {
                "Web Controller".to_string()
            } else {
                client_name.trim().chars().take(64).collect()
            };

            let (host_conn_id, host_tx, host_summary) = {
                let host = rt.hosts.get_mut(&key).expect("checked host online");
                host.active_session_id = Some(session_id.clone());
                host.active_client_name = Some(safe_client_name.clone());
                host.last_seen_ms = now_unix_ms();
                let summary = HostSummary {
                    host_id: host.host_id.clone(),
                    display_name: host.display_name.clone(),
                    online: true,
                    monitors: host.monitors.clone(),
                    capabilities: host.capabilities.clone(),
                    bound_at_ms,
                    last_seen_ms: host.last_seen_ms,
                    active_session: true,
                    active_client_name: Some(safe_client_name.clone()),
                };
                (host.conn_id.clone(), host.tx.clone(), summary)
            };

            rt.sessions.insert(
                session_id.clone(),
                SessionRecord {
                    user_id: user_id.to_string(),
                    host_id: host_id.clone(),
                    host_conn_id,
                    client_conn_id: client_conn_id.to_string(),
                },
            );
            rt.account_active_session
                .insert(user_id.to_string(), session_id.clone());

            let _ = host_tx.try_send(SignalingMessage::IncomingSession {
                session_id: session_id.clone(),
                client_id: client_conn_id.to_string(),
                client_name: safe_client_name,
                ice_servers: ice_servers.clone(),
            });

            info!(
                session_id = %session_id,
                user_id = %user_id,
                host_id = %host_id,
                "同账号设备控制会话已建立"
            );

            SignalingMessage::SessionAccepted {
                session_id,
                host: host_summary,
                ice_servers,
            }
        };

        self.broadcast_user_host_list(user_id).await;
        Ok(response)
    }

    /// 将 SDP Offer 投递给同会话的被控端，仅接受该会话控制端的发送请求。
    /// 会话缺失、发送方不符或设备离线分别返回 `SessionNotFound`、`Unauthorized` 或 `HostNotFound`。
    pub async fn relay_offer(
        &self,
        sender_conn_id: &str,
        session_id: String,
        sdp: String,
    ) -> Result<(), (ErrorCode, String)> {
        let rt = self.runtime.read().await;
        let Some(session) = rt.sessions.get(&session_id) else {
            return Err((ErrorCode::SessionNotFound, "会话不存在或已关闭".to_string()));
        };
        if session.client_conn_id != sender_conn_id {
            return Err((
                ErrorCode::Unauthorized,
                "仅会话控制端可发送 Offer".to_string(),
            ));
        }
        let key = HostKey {
            user_id: session.user_id.clone(),
            host_id: session.host_id.clone(),
        };
        let Some(host) = rt.hosts.get(&key) else {
            return Err((ErrorCode::HostNotFound, "目标设备已离线".to_string()));
        };
        let _ = host
            .tx
            .try_send(SignalingMessage::RtcOffer { session_id, sdp });
        Ok(())
    }

    /// 将 SDP Answer 投递给同会话的控制端，仅接受该会话被控端的发送请求。
    /// 会话或控制端缺失时返回 `SessionNotFound`，发送方不符时返回 `Unauthorized`。
    pub async fn relay_answer(
        &self,
        sender_conn_id: &str,
        session_id: String,
        sdp: String,
    ) -> Result<(), (ErrorCode, String)> {
        let rt = self.runtime.read().await;
        let Some(session) = rt.sessions.get(&session_id) else {
            return Err((ErrorCode::SessionNotFound, "会话不存在或已关闭".to_string()));
        };
        if session.host_conn_id != sender_conn_id {
            return Err((
                ErrorCode::Unauthorized,
                "仅会话被控端可发送 Answer".to_string(),
            ));
        }
        let Some(client) = rt.clients.get(&session.client_conn_id) else {
            return Err((ErrorCode::SessionNotFound, "控制端已离线".to_string()));
        };
        let _ = client
            .tx
            .try_send(SignalingMessage::RtcAnswer { session_id, sdp });
        Ok(())
    }

    /// 将 Trickle ICE 候选和可选媒体索引投递给同会话的另一方。
    /// 非会话成员返回 `Unauthorized`，会话或对端缺失时返回相应的离线错误。
    pub async fn relay_ice_candidate(
        &self,
        sender_conn_id: &str,
        session_id: String,
        candidate: String,
        sdp_mid: Option<String>,
        sdp_mline_index: Option<u16>,
    ) -> Result<(), (ErrorCode, String)> {
        let rt = self.runtime.read().await;
        let Some(session) = rt.sessions.get(&session_id) else {
            return Err((ErrorCode::SessionNotFound, "会话不存在或已关闭".to_string()));
        };

        let msg = SignalingMessage::RtcIceCandidate {
            session_id,
            candidate,
            sdp_mid,
            sdp_mline_index,
        };

        if sender_conn_id == session.client_conn_id {
            let key = HostKey {
                user_id: session.user_id.clone(),
                host_id: session.host_id.clone(),
            };
            if let Some(host) = rt.hosts.get(&key) {
                let _ = host.tx.try_send(msg);
                return Ok(());
            }
            return Err((ErrorCode::HostNotFound, "目标设备已离线".to_string()));
        }

        if sender_conn_id == session.host_conn_id {
            if let Some(client) = rt.clients.get(&session.client_conn_id) {
                let _ = client.tx.try_send(msg);
                return Ok(());
            }
            return Err((ErrorCode::SessionNotFound, "控制端已离线".to_string()));
        }

        Err((ErrorCode::Unauthorized, "当前连接不属于该会话".to_string()))
    }

    /// 允许会话双方主动结束会话、释放占用并广播同账号设备列表。
    /// 会话已结束时仍返回成功，其他连接尝试关闭时返回 `Unauthorized`。
    pub async fn close_session(
        &self,
        sender_conn_id: &str,
        session_id: &str,
        reason: Option<String>,
    ) -> Result<(), (ErrorCode, String)> {
        let affected_user = {
            let mut rt = self.runtime.write().await;
            let Some(session) = rt.sessions.get(session_id) else {
                return Ok(());
            };
            if session.client_conn_id != sender_conn_id && session.host_conn_id != sender_conn_id {
                return Err((ErrorCode::Unauthorized, "无权关闭他人会话".to_string()));
            }
            let uid = session.user_id.clone();
            close_session_locked(&mut rt, session_id, reason.as_deref());
            uid
        };
        self.broadcast_user_host_list(&affected_user).await;
        Ok(())
    }

    /// 按连接的角色清理在线记录和相关会话，向同账号控制端广播状态变化。
    /// 清理被控端前先核对连接 ID，以免旧连接断开时移除同名设备的新连接。
    pub async fn disconnect(&self, conn_id: &str, role: &ConnectionRole) {
        let affected_user = {
            let mut rt = self.runtime.write().await;
            match role {
                ConnectionRole::Unauthenticated => None,
                ConnectionRole::Host { user_id, host_id } => {
                    let key = HostKey {
                        user_id: user_id.clone(),
                        host_id: host_id.clone(),
                    };
                    if let Some(host) = rt.hosts.get(&key) {
                        if host.conn_id == conn_id {
                            let sid = host.active_session_id.clone();
                            rt.hosts.remove(&key);
                            if let Some(session_id) = sid {
                                close_session_locked(
                                    &mut rt,
                                    &session_id,
                                    Some("host_disconnected"),
                                );
                            }
                            info!(user_id = %user_id, host_id = %host_id, "被控端离线并已清理");
                            Some(user_id.clone())
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                }
                ConnectionRole::Client { user_id } => {
                    let had_device = rt
                        .clients
                        .remove(conn_id)
                        .is_some_and(|rec| rec.device_id.is_some());
                    let owned_sid = rt
                        .sessions
                        .iter()
                        .find(|(_, s)| s.client_conn_id == conn_id)
                        .map(|(sid, _)| sid.clone());
                    if let Some(sid) = &owned_sid {
                        close_session_locked(&mut rt, sid, Some("client_disconnected"));
                    }
                    (had_device || owned_sid.is_some()).then(|| user_id.clone())
                }
            }
        };

        if let Some(uid) = affected_user {
            self.broadcast_user_host_list(&uid).await;
        }
    }

    /// 向属于 `user_id` 的全部在线控制端广播最新绑定设备列表与当前控制态。
    async fn broadcast_user_host_list(&self, user_id: &str) {
        self.broadcast_user_host_list_except(user_id, None).await;
    }

    async fn broadcast_user_host_list_except(&self, user_id: &str, excluded_conn_id: Option<&str>) {
        let (bound, clients) = tokio::join!(
            self.accounts.list_user_devices(user_id),
            self.accounts.list_user_client_devices(user_id)
        );
        let rt = self.runtime.read().await;
        let (hosts, active_host_id) = merge_bound_and_online(&bound, &rt, user_id);
        let msg = SignalingMessage::HostList {
            hosts,
            client_devices: summarize_client_devices(clients, &rt, user_id),
            active_host_id,
        };
        for (conn_id, client) in &rt.clients {
            if client.user_id == user_id && Some(conn_id.as_str()) != excluded_conn_id {
                let _ = client.tx.try_send(msg.clone());
            }
        }
    }
}

/// 根据同账号 WebSocket 在线记录汇总控制端设备，优先显示在线和最近活跃的设备。
fn summarize_client_devices(
    bound: Vec<BoundClientDeviceRecord>,
    rt: &RuntimeInner,
    user_id: &str,
) -> Vec<ClientDeviceSummary> {
    let online_ids: HashSet<&str> = rt
        .clients
        .values()
        .filter(|client| client.user_id == user_id)
        .filter_map(|client| client.device_id.as_deref())
        .collect();
    let mut devices: Vec<_> = bound
        .into_iter()
        .map(|record| ClientDeviceSummary {
            online: online_ids.contains(record.device_id.as_str()),
            device_id: record.device_id,
            display_name: record.display_name,
            device_kind: record.device_kind,
            os: record.os,
            bound_at_ms: record.bound_at_ms,
            last_seen_ms: record.last_seen_ms,
            linked_host_id: record.linked_host_id,
        })
        .collect();
    devices.sort_unstable_by(|a, b| {
        (Reverse(a.online), Reverse(a.last_seen_ms), &a.device_id).cmp(&(
            Reverse(b.online),
            Reverse(b.last_seen_ms),
            &b.device_id,
        ))
    });
    devices
}

/// 通过账号的会话索引取得当前被控设备 ID。
fn active_host_for_account(rt: &RuntimeInner, user_id: &str) -> Option<String> {
    let sid = rt.account_active_session.get(user_id)?;
    rt.sessions.get(sid).map(|s| s.host_id.clone())
}

/// 合并该账号的绑定快照和在线状态，优先显示在线设备。
fn merge_bound_and_online(
    bound: &[BoundDeviceRecord],
    rt: &RuntimeInner,
    user_id: &str,
) -> (Vec<HostSummary>, Option<String>) {
    let active_host_id = active_host_for_account(rt, user_id);
    let mut hosts: Vec<HostSummary> = bound
        .iter()
        .map(|rec| {
            let key = HostKey {
                user_id: user_id.to_string(),
                host_id: rec.host_id.clone(),
            };
            if let Some(online) = rt.hosts.get(&key) {
                HostSummary {
                    host_id: rec.host_id.clone(),
                    display_name: online.display_name.clone(),
                    online: true,
                    monitors: online.monitors.clone(),
                    capabilities: online.capabilities.clone(),
                    bound_at_ms: rec.bound_at_ms,
                    last_seen_ms: online.last_seen_ms,
                    active_session: online.active_session_id.is_some(),
                    active_client_name: online.active_client_name.clone(),
                }
            } else {
                HostSummary {
                    host_id: rec.host_id.clone(),
                    display_name: rec.display_name.clone(),
                    online: false,
                    monitors: rec.monitors.clone(),
                    capabilities: rec.capabilities.clone(),
                    bound_at_ms: rec.bound_at_ms,
                    last_seen_ms: rec.last_seen_ms,
                    active_session: false,
                    active_client_name: None,
                }
            }
        })
        .collect();

    // 在线设备优先排前，其次按 host_id 排序
    hosts.sort_by(|a, b| b.online.cmp(&a.online).then(a.host_id.cmp(&b.host_id)));
    (hosts, active_host_id)
}

/// 在调用方持有的写锁内移除会话、释放账号和设备占用，并通知仍在线的参与方。
fn close_session_locked(rt: &mut RuntimeInner, session_id: &str, reason: Option<&str>) {
    let Some(session) = rt.sessions.remove(session_id) else {
        return;
    };
    if rt
        .account_active_session
        .get(&session.user_id)
        .is_some_and(|sid| sid == session_id)
    {
        rt.account_active_session.remove(&session.user_id);
    }
    let close_msg = SignalingMessage::SessionClose {
        session_id: session_id.to_string(),
        reason: reason.map(ToString::to_string),
    };
    let key = HostKey {
        user_id: session.user_id,
        host_id: session.host_id,
    };
    if let Some(host) = rt.hosts.get_mut(&key) {
        if host.active_session_id.as_deref() == Some(session_id) {
            host.active_session_id = None;
            host.active_client_name = None;
        }
        let _ = host.tx.try_send(close_msg.clone());
    }
    if let Some(client) = rt.clients.get(&session.client_conn_id) {
        let _ = client.tx.try_send(close_msg);
    }
}
