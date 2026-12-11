//! 邮箱账号、会话令牌与绑定设备持久化仓储模块。
//!
//! 职责：
//! - 使用纯 Rust Argon2id 哈希存储账号密码，绝不落盘明文密码；
//! - 签发 256 位随机 Bearer Token，仅保存 SHA-256 令牌摘要并支持过期校验与主动吊销；
//! - 按 `(user_id, host_id)` 隔离并持久化绑定到账号下的被控端设备记录；
//! - 对同一邮箱的连续登录失败实施滑动窗口限流；
//! - 支持 PostgreSQL（优先，配置 `database_url` 时启用并在空库时自动迁移历史 `accounts.json`）
//!   以及本地原子写入 JSON 快照 / 纯内存模式。

use std::collections::{HashMap, VecDeque};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use argon2::password_hash::SaltString;
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use rand::RngCore;
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use telekin_protocol::{
    AuthValidationError, ClientDeviceInfo, DeviceKind, DeviceOs, ErrorCode, HostCapabilities,
    MonitorInfo, UserProfile, hash_token_digest, validate_email, validate_host_id,
    validate_password,
};
use tokio::sync::RwLock;
use tracing::{info, warn};
use uuid::Uuid;

use crate::now_unix_ms;
use crate::pg_store::PgStore;

/// 持久化账号记录。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct StoredUser {
    pub(crate) user_id: String,
    pub(crate) email: String,
    pub(crate) display_name: String,
    pub(crate) password_hash: String,
    pub(crate) created_at_ms: u64,
}

impl StoredUser {
    /// 投影对外账号资料，避免将密码哈希传给接口层。
    fn to_profile(&self) -> UserProfile {
        UserProfile {
            user_id: self.user_id.clone(),
            email: self.email.clone(),
            display_name: self.display_name.clone(),
            created_at_ms: self.created_at_ms,
        }
    }
}

/// 持久化令牌记录（键为 SHA-256 摘要，不含明文令牌）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct StoredToken {
    pub(crate) user_id: String,
    pub(crate) label: String,
    pub(crate) created_at_ms: u64,
    pub(crate) expires_at_ms: u64,
}

/// 持久化账号绑定设备记录。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoundDeviceRecord {
    /// 设备所属账号。
    pub user_id: String,
    /// 该账号内的设备标识。
    pub host_id: String,
    /// 规范化后的设备展示名称。
    pub display_name: String,
    /// 最近上报的显示器列表。
    pub monitors: Vec<MonitorInfo>,
    /// 最近上报的设备能力。
    pub capabilities: HostCapabilities,
    /// 首次绑定的 Unix 毫秒时间戳。
    pub bound_at_ms: u64,
    /// 最近一次保存设备快照的 Unix 毫秒时间戳。
    pub last_seen_ms: u64,
}

/// 持久化账号绑定的控制端设备记录。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoundClientDeviceRecord {
    pub user_id: String,
    pub device_id: String,
    pub display_name: String,
    pub device_kind: DeviceKind,
    pub os: DeviceOs,
    pub linked_host_id: Option<String>,
    pub bound_at_ms: u64,
    pub last_seen_ms: u64,
}

/// 注册验证码有效期（秒）：10 分钟。
pub const REGISTER_CODE_TTL_SECS: u64 = 600;
/// 同一邮箱两次发送注册验证码的最小冷却间隔（秒）。
pub const REGISTER_CODE_COOLDOWN_SECS: u64 = 60;

/// 密码重置验证码有效期（秒）：10 分钟。
pub const PASSWORD_RESET_TTL_SECS: u64 = 600;
/// 同一邮箱两次发送验证码的最小冷却间隔（秒）。
pub const PASSWORD_RESET_COOLDOWN_SECS: u64 = 60;
/// 单个验证码允许的最大错误尝试次数。
pub(crate) const VERIFICATION_MAX_ATTEMPTS: u32 = 5;
/// 同一邮箱在 15 分钟滑动窗口内最多请求的验证码次数。
const VERIFICATION_MAX_REQUESTS_PER_WINDOW: usize = 5;
const VERIFICATION_WINDOW_SECS: u64 = 900;

/// 持久化邮箱验证码记录（仅存 SHA-256 摘要，不存明文验证码）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct PasswordResetRecord {
    pub(crate) code_digest: String,
    pub(crate) attempts: u32,
    pub(crate) created_at_ms: u64,
    pub(crate) expires_at_ms: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct StoreSnapshot {
    pub(crate) schema_version: u32,
    pub(crate) users: HashMap<String, StoredUser>,
    pub(crate) email_to_user: HashMap<String, String>,
    pub(crate) tokens: HashMap<String, StoredToken>,
    pub(crate) devices: HashMap<String, BoundDeviceRecord>,
    #[serde(default)]
    pub(crate) password_resets: HashMap<String, PasswordResetRecord>,
    #[serde(default)]
    pub(crate) register_codes: HashMap<String, PasswordResetRecord>,
    #[serde(default)]
    pub(crate) client_devices: HashMap<String, BoundClientDeviceRecord>,
}

#[derive(Clone)]
enum StorageBackend {
    Json {
        file_path: Option<PathBuf>,
        snapshot: Arc<RwLock<StoreSnapshot>>,
    },
    Postgres(PgStore),
}

/// 共享账号、令牌摘要、邮箱验证码、限流计数和绑定设备状态的仓储。
#[derive(Clone)]
pub struct AccountStore {
    backend: StorageBackend,
    auth_max_failures: usize,
    auth_window: Duration,
    token_ttl_ms: u64,
    login_failures: Arc<RwLock<HashMap<String, VecDeque<Instant>>>>,
    reset_requests: Arc<RwLock<HashMap<String, VecDeque<Instant>>>>,
    register_code_requests: Arc<RwLock<HashMap<String, VecDeque<Instant>>>>,
}

impl AccountStore {
    /// 以指定限流阈值、时间窗和令牌有效期打开本地 JSON 或纯内存仓储。
    /// `data_dir` 为 `None` 时使用纯内存模式。目录初始化、快照读取或解析失败时返回错误。
    pub fn open(
        data_dir: Option<&Path>,
        auth_max_failures: usize,
        auth_window_secs: u64,
        token_ttl_days: u64,
    ) -> Result<Self, String> {
        let (file_path, snapshot) = load_json_snapshot(data_dir)?;
        Ok(Self {
            backend: StorageBackend::Json {
                file_path,
                snapshot: Arc::new(RwLock::new(snapshot)),
            },
            auth_max_failures: auth_max_failures.max(1),
            auth_window: Duration::from_secs(auth_window_secs.max(1)),
            token_ttl_ms: token_ttl_days.max(1) * 24 * 60 * 60 * 1000,
            login_failures: Arc::new(RwLock::new(HashMap::new())),
            reset_requests: Arc::new(RwLock::new(HashMap::new())),
            register_code_requests: Arc::new(RwLock::new(HashMap::new())),
        })
    }

    /// 异步打开仓储：配置了 `database_url` 时连接 PostgreSQL 并在空库时自动迁移历史 `accounts.json`，
    /// 否则回落至本地 JSON 或纯内存模式。
    pub async fn open_with_database(
        data_dir: Option<&Path>,
        database_url: Option<&str>,
        auth_max_failures: usize,
        auth_window_secs: u64,
        token_ttl_days: u64,
    ) -> Result<Self, String> {
        if let Some(url) = database_url.map(str::trim).filter(|u| !u.is_empty()) {
            let pg = PgStore::connect(url).await?;
            if let Some(dir) = data_dir {
                let legacy_path = dir.join("accounts.json");
                if legacy_path.exists() {
                    let raw = fs::read_to_string(&legacy_path).map_err(|e| {
                        format!("读取历史账号文件 {} 失败: {e}", legacy_path.display())
                    })?;
                    let snapshot = serde_json::from_str::<StoreSnapshot>(&raw).map_err(|e| {
                        format!("解析历史账号文件 {} 失败: {e}", legacy_path.display())
                    })?;
                    pg.import_snapshot_if_empty(&snapshot).await?;
                }
            }
            return Ok(Self {
                backend: StorageBackend::Postgres(pg),
                auth_max_failures: auth_max_failures.max(1),
                auth_window: Duration::from_secs(auth_window_secs.max(1)),
                token_ttl_ms: token_ttl_days.max(1) * 24 * 60 * 60 * 1000,
                login_failures: Arc::new(RwLock::new(HashMap::new())),
                reset_requests: Arc::new(RwLock::new(HashMap::new())),
                register_code_requests: Arc::new(RwLock::new(HashMap::new())),
            });
        }

        Self::open(
            data_dir,
            auth_max_failures,
            auth_window_secs,
            token_ttl_days,
        )
    }

    /// 返回当前生效的持久化后端名称（`postgres` / `json` / `memory`）。
    pub fn backend_name(&self) -> &'static str {
        match &self.backend {
            StorageBackend::Postgres(_) => "postgres",
            StorageBackend::Json {
                file_path: Some(_), ..
            } => "json",
            StorageBackend::Json {
                file_path: None, ..
            } => "memory",
        }
    }

    /// 验证并规范化邮箱，以随机盐计算 Argon2id 密码哈希并签发会话令牌。
    /// 返回账号资料和明文令牌，持久化仅含哈希与摘要。邮箱重复返回 `EmailAlreadyExists`，写入失败返回 `InternalError`。
    pub async fn register(
        &self,
        email: &str,
        password: &str,
        display_name: Option<&str>,
        token_label: &str,
    ) -> Result<(UserProfile, String), (ErrorCode, String)> {
        let normalized_email = validate_email(email).map_err(map_validation_error)?;
        validate_password(password).map_err(map_validation_error)?;

        self.create_account(normalized_email, password, display_name, token_label, None)
            .await
    }

    /// 校验一次性注册验证码后创建账号及首条会话令牌。
    pub async fn register_with_verification(
        &self,
        email: &str,
        password: &str,
        display_name: Option<&str>,
        code: &str,
        token_label: &str,
    ) -> Result<(UserProfile, String), (ErrorCode, String)> {
        let email = validate_email(email).map_err(map_validation_error)?;
        validate_password(password).map_err(map_validation_error)?;
        let code = code.trim();
        if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
            return Err((
                ErrorCode::InvalidPayload,
                "请输入 6 位数字注册验证码".to_string(),
            ));
        }

        let digest = hash_register_code(&email, code);
        let record = match &self.backend {
            StorageBackend::Json {
                file_path,
                snapshot,
            } => {
                let mut guard = snapshot.write().await;
                let record = guard
                    .register_codes
                    .get_mut(&email)
                    .ok_or_else(register_code_expired)?;
                let original = record.clone();
                let error = if !register_code_is_valid(record, now_unix_ms()) {
                    guard.register_codes.remove(&email);
                    Some(register_code_expired())
                } else if !constant_time_eq_hex(&record.code_digest, &digest) {
                    record.attempts += 1;
                    Some(register_code_incorrect())
                } else {
                    None
                };
                if let Some(error) = error {
                    if let Err(err) = persist_json_locked(file_path.as_deref(), &guard) {
                        guard.register_codes.insert(email, original);
                        return Err(err);
                    }
                    return Err(error);
                }
                original
            }
            StorageBackend::Postgres(pg) => {
                let record = pg
                    .get_register_code(&email)
                    .await?
                    .ok_or_else(register_code_expired)?;
                if !register_code_is_valid(&record, now_unix_ms()) {
                    pg.delete_register_code(
                        &email,
                        Some(&record.code_digest),
                        Some(record.created_at_ms),
                    )
                    .await?;
                    return Err(register_code_expired());
                }
                if !constant_time_eq_hex(&record.code_digest, &digest) {
                    pg.increment_register_code_attempts(&email, &record).await?;
                    return Err(register_code_incorrect());
                }
                record
            }
        };
        self.create_account(email, password, display_name, token_label, Some(&record))
            .await
    }

    async fn create_account(
        &self,
        normalized_email: String,
        password: &str,
        display_name: Option<&str>,
        token_label: &str,
        verified_code: Option<&PasswordResetRecord>,
    ) -> Result<(UserProfile, String), (ErrorCode, String)> {
        let password_hash = hash_password_argon2(password)?;
        let raw_token = generate_random_token();
        let token_digest = hash_token_digest(&raw_token);
        let now_ms = now_unix_ms();

        let safe_name = derive_display_name(display_name, &normalized_email);
        let user_id = Uuid::new_v4().to_string();

        let user = StoredUser {
            user_id: user_id.clone(),
            email: normalized_email.clone(),
            display_name: safe_name,
            password_hash,
            created_at_ms: now_ms,
        };
        let profile = user.to_profile();
        let stored_token = StoredToken {
            user_id: user_id.clone(),
            label: token_label.chars().take(64).collect(),
            created_at_ms: now_ms,
            expires_at_ms: now_ms + self.token_ttl_ms,
        };

        match &self.backend {
            StorageBackend::Json {
                file_path,
                snapshot,
            } => {
                let mut guard = snapshot.write().await;
                if guard.email_to_user.contains_key(&normalized_email) {
                    return Err((
                        ErrorCode::EmailAlreadyExists,
                        "该邮箱已注册，请直接登录".to_string(),
                    ));
                }
                let consumed_code = if let Some(verified) = verified_code {
                    let current = guard
                        .register_codes
                        .get(&normalized_email)
                        .ok_or_else(register_code_expired)?;
                    if !register_code_is_valid(current, now_unix_ms())
                        || current.created_at_ms != verified.created_at_ms
                        || !constant_time_eq_hex(&current.code_digest, &verified.code_digest)
                    {
                        return Err(register_code_expired());
                    }
                    guard.register_codes.remove(&normalized_email)
                } else {
                    None
                };
                guard
                    .email_to_user
                    .insert(normalized_email.clone(), user_id.clone());
                guard.users.insert(user_id.clone(), user);
                guard.tokens.insert(token_digest.clone(), stored_token);
                if let Err(err) = persist_json_locked(file_path.as_deref(), &guard) {
                    guard.email_to_user.remove(&normalized_email);
                    guard.users.remove(&user_id);
                    guard.tokens.remove(&token_digest);
                    if let Some(record) = consumed_code {
                        guard.register_codes.insert(normalized_email, record);
                    }
                    return Err(err);
                }
            }
            StorageBackend::Postgres(pg) => {
                pg.insert_user_with_token(&user, &token_digest, &stored_token, verified_code)
                    .await?;
            }
        }

        info!(email = %normalized_email, storage = self.backend_name(), "新邮箱账号注册成功");
        Ok((profile, raw_token))
    }

    /// 在规范化邮箱的滑动窗口内检查失败次数，再校验密码并签发新令牌。
    /// 达到阈值返回 `RateLimited`，凭据不匹配返回 `AuthFailed`。验证成功时清空失败记录并保存令牌摘要。
    pub async fn login(
        &self,
        email: &str,
        password: &str,
        token_label: &str,
    ) -> Result<(UserProfile, String), (ErrorCode, String)> {
        let normalized_email = validate_email(email).map_err(map_validation_error)?;
        if password.is_empty() {
            return Err((ErrorCode::AuthFailed, "邮箱或密码不正确".to_string()));
        }

        let now = Instant::now();
        {
            let mut failures_map = self.login_failures.write().await;
            let failures = failures_map.entry(normalized_email.clone()).or_default();
            while failures
                .front()
                .is_some_and(|ts| now.duration_since(*ts) >= self.auth_window)
            {
                failures.pop_front();
            }
            if failures.len() >= self.auth_max_failures {
                warn!(email = %normalized_email, "邮箱登录触发失败限流");
                return Err((
                    ErrorCode::RateLimited,
                    format!(
                        "登录失败次数过多，请 {} 秒后再试",
                        self.auth_window.as_secs()
                    ),
                ));
            }
        }

        let stored_hash_and_profile = match &self.backend {
            StorageBackend::Json { snapshot, .. } => {
                let guard = snapshot.read().await;
                guard
                    .email_to_user
                    .get(&normalized_email)
                    .and_then(|uid| guard.users.get(uid))
                    .map(|u| (u.password_hash.clone(), u.to_profile()))
            }
            StorageBackend::Postgres(pg) => pg.find_user_by_email(&normalized_email).await?,
        };

        let Some((stored_hash, profile)) = stored_hash_and_profile else {
            self.record_login_failure(&normalized_email).await;
            return Err((ErrorCode::AuthFailed, "邮箱或密码不正确".to_string()));
        };

        // 在释放锁后再执行 Argon2id 校验，避免阻塞其他并发请求
        if !verify_password_argon2(password, &stored_hash) {
            self.record_login_failure(&normalized_email).await;
            warn!(email = %normalized_email, "邮箱登录密码校验失败");
            return Err((ErrorCode::AuthFailed, "邮箱或密码不正确".to_string()));
        }

        let raw_token = generate_random_token();
        let token_digest = hash_token_digest(&raw_token);
        let now_ms = now_unix_ms();
        let stored_token = StoredToken {
            user_id: profile.user_id.clone(),
            label: token_label.chars().take(64).collect(),
            created_at_ms: now_ms,
            expires_at_ms: now_ms + self.token_ttl_ms,
        };

        {
            let mut failures_map = self.login_failures.write().await;
            if let Some(f) = failures_map.get_mut(&normalized_email) {
                f.clear();
            }
        }

        match &self.backend {
            StorageBackend::Json {
                file_path,
                snapshot,
            } => {
                let mut guard = snapshot.write().await;
                prune_expired_tokens(&mut guard.tokens, now_ms);
                guard.tokens.insert(token_digest, stored_token);
                persist_json_locked(file_path.as_deref(), &guard)?;
            }
            StorageBackend::Postgres(pg) => {
                pg.insert_token_and_prune(&token_digest, &stored_token, now_ms)
                    .await?;
            }
        }

        info!(
            email = %normalized_email,
            label = %token_label,
            storage = self.backend_name(),
            "邮箱账号登录成功"
        );
        Ok((profile, raw_token))
    }

    /// 为被控端返回账号资料和令牌。仅在允许自动注册且邮箱未登记时创建账号。
    /// 已登记邮箱走原有登录与限流流程，各分支沿用对应操作的错误码。
    pub async fn login_or_register(
        &self,
        email: &str,
        password: &str,
        register_if_missing: bool,
        token_label: &str,
    ) -> Result<(UserProfile, String), (ErrorCode, String)> {
        if register_if_missing {
            let normalized = validate_email(email).map_err(map_validation_error)?;
            if !self.email_exists(&normalized).await? {
                return self.register(email, password, None, token_label).await;
            }
        }
        self.login(email, password, token_label).await
    }

    /// 根据令牌摘要查询所属账号并校验有效期。
    /// 令牌为空、已过期、已吊销或账号不存在时返回 `None`。
    pub async fn verify_token(&self, raw_token: &str) -> Option<UserProfile> {
        let trimmed = raw_token.trim();
        if trimmed.is_empty() {
            return None;
        }
        let digest = hash_token_digest(trimmed);
        let now_ms = now_unix_ms();

        match &self.backend {
            StorageBackend::Json { snapshot, .. } => {
                let guard = snapshot.read().await;
                let token_rec = guard.tokens.get(&digest)?;
                if token_rec.expires_at_ms <= now_ms {
                    return None;
                }
                guard
                    .users
                    .get(&token_rec.user_id)
                    .map(StoredUser::to_profile)
            }
            StorageBackend::Postgres(pg) => pg.verify_token(&digest, now_ms).await,
        }
    }

    /// 移除指定 Bearer Token 的摘要并持久化注销结果。
    /// 摘要已经不存在时仍返回成功，写入失败返回 `InternalError`。
    pub async fn revoke_token(&self, raw_token: &str) -> Result<(), (ErrorCode, String)> {
        let digest = hash_token_digest(raw_token.trim());
        match &self.backend {
            StorageBackend::Json {
                file_path,
                snapshot,
            } => {
                let mut guard = snapshot.write().await;
                if guard.tokens.remove(&digest).is_some() {
                    persist_json_locked(file_path.as_deref(), &guard)?;
                }
                Ok(())
            }
            StorageBackend::Postgres(pg) => pg.revoke_token(&digest).await,
        }
    }

    /// 按账号和设备标识写入设备快照，并保留已有记录的首次绑定时间。
    /// 返回校验后的绑定记录。非法设备标识返回 `InvalidHostId`，持久化失败返回 `InternalError`。
    pub async fn bind_or_update_device(
        &self,
        user_id: &str,
        host_id: &str,
        display_name: &str,
        monitors: Vec<MonitorInfo>,
        capabilities: HostCapabilities,
    ) -> Result<BoundDeviceRecord, (ErrorCode, String)> {
        validate_host_id(host_id).map_err(map_validation_error)?;
        let now_ms = now_unix_ms();
        let safe_name: String = if display_name.trim().is_empty() {
            host_id.to_string()
        } else {
            display_name.trim().chars().take(64).collect()
        };

        match &self.backend {
            StorageBackend::Json {
                file_path,
                snapshot,
            } => {
                let key = device_storage_key(user_id, host_id);
                let mut guard = snapshot.write().await;
                let bound_at = guard
                    .devices
                    .get(&key)
                    .map(|d| d.bound_at_ms)
                    .unwrap_or(now_ms);
                let record = BoundDeviceRecord {
                    user_id: user_id.to_string(),
                    host_id: host_id.to_string(),
                    display_name: safe_name,
                    monitors,
                    capabilities,
                    bound_at_ms: bound_at,
                    last_seen_ms: now_ms,
                };
                guard.devices.insert(key, record.clone());
                persist_json_locked(file_path.as_deref(), &guard)?;
                Ok(record)
            }
            StorageBackend::Postgres(pg) => {
                pg.upsert_bound_device(user_id, host_id, &safe_name, monitors, capabilities, now_ms)
                    .await
            }
        }
    }

    /// 列出属于指定账号的全部已绑定设备记录（按 `host_id` 排序）。
    pub async fn list_user_devices(&self, user_id: &str) -> Vec<BoundDeviceRecord> {
        match &self.backend {
            StorageBackend::Json { snapshot, .. } => {
                let guard = snapshot.read().await;
                let mut list: Vec<BoundDeviceRecord> = guard
                    .devices
                    .values()
                    .filter(|d| d.user_id == user_id)
                    .cloned()
                    .collect();
                list.sort_by(|a, b| a.host_id.cmp(&b.host_id));
                list
            }
            StorageBackend::Postgres(pg) => pg.list_user_devices(user_id).await,
        }
    }

    /// 从指定账号移除绑定并返回记录是否存在。
    /// 移除成功后写入持久化存储，写入失败返回 `InternalError`。
    pub async fn unbind_device(
        &self,
        user_id: &str,
        host_id: &str,
    ) -> Result<bool, (ErrorCode, String)> {
        match &self.backend {
            StorageBackend::Json {
                file_path,
                snapshot,
            } => {
                let key = device_storage_key(user_id, host_id);
                let mut guard = snapshot.write().await;
                let removed = guard.devices.remove(&key).is_some();
                if removed {
                    persist_json_locked(file_path.as_deref(), &guard)?;
                }
                Ok(removed)
            }
            StorageBackend::Postgres(pg) => pg.delete_bound_device(user_id, host_id).await,
        }
    }

    /// 绑定或更新控制端设备，保留首次绑定时间。
    pub async fn bind_or_update_client_device(
        &self,
        user_id: &str,
        info: &ClientDeviceInfo,
    ) -> Result<BoundClientDeviceRecord, (ErrorCode, String)> {
        validate_host_id(&info.device_id).map_err(map_validation_error)?;
        let now_ms = now_unix_ms();
        let display_name = info.display_name.trim();
        let mut record = BoundClientDeviceRecord {
            user_id: user_id.to_string(),
            device_id: info.device_id.clone(),
            display_name: if display_name.is_empty() {
                info.device_id.clone()
            } else {
                display_name.chars().take(64).collect()
            },
            device_kind: info.device_kind,
            os: info.os,
            linked_host_id: info.linked_host_id.clone(),
            bound_at_ms: now_ms,
            last_seen_ms: now_ms,
        };
        match &self.backend {
            StorageBackend::Json {
                file_path,
                snapshot,
            } => {
                let key = device_storage_key(user_id, &info.device_id);
                let mut guard = snapshot.write().await;
                if let Some(prior) = guard.client_devices.get(&key) {
                    record.bound_at_ms = prior.bound_at_ms;
                    record.last_seen_ms = record.last_seen_ms.max(prior.last_seen_ms);
                }
                let prior = guard.client_devices.insert(key.clone(), record.clone());
                if let Err(err) = persist_json_locked(file_path.as_deref(), &guard) {
                    guard.client_devices.remove(&key);
                    if let Some(prior) = prior {
                        guard.client_devices.insert(key, prior);
                    }
                    return Err(err);
                }
                Ok(record)
            }
            StorageBackend::Postgres(pg) => pg.upsert_client_device(record).await,
        }
    }

    /// 列出指定账号的已绑定控制端设备。
    pub async fn list_user_client_devices(&self, user_id: &str) -> Vec<BoundClientDeviceRecord> {
        match &self.backend {
            StorageBackend::Json { snapshot, .. } => snapshot
                .read()
                .await
                .client_devices
                .values()
                .filter(|dev| dev.user_id == user_id)
                .cloned()
                .collect(),
            StorageBackend::Postgres(pg) => pg.list_user_client_devices(user_id).await,
        }
    }

    /// 解绑指定账号的控制端设备，返回绑定是否存在。
    pub async fn unbind_client_device(
        &self,
        user_id: &str,
        device_id: &str,
    ) -> Result<bool, (ErrorCode, String)> {
        match &self.backend {
            StorageBackend::Json {
                file_path,
                snapshot,
            } => {
                let key = device_storage_key(user_id, device_id);
                let mut guard = snapshot.write().await;
                let Some(record) = guard.client_devices.remove(&key) else {
                    return Ok(false);
                };
                if let Err(err) = persist_json_locked(file_path.as_deref(), &guard) {
                    guard.client_devices.insert(key, record);
                    return Err(err);
                }
                Ok(true)
            }
            StorageBackend::Postgres(pg) => pg.delete_client_device(user_id, device_id).await,
        }
    }

    async fn email_exists(&self, normalized_email: &str) -> Result<bool, (ErrorCode, String)> {
        match &self.backend {
            StorageBackend::Json { snapshot, .. } => Ok(snapshot
                .read()
                .await
                .email_to_user
                .contains_key(normalized_email)),
            StorageBackend::Postgres(pg) => pg.email_exists(normalized_email).await,
        }
    }

    /// 为尚未注册的邮箱签发 6 位注册验证码，仅持久化验证码摘要。
    pub async fn prepare_register_verification(
        &self,
        email: &str,
    ) -> Result<(String, String), (ErrorCode, String)> {
        let normalized = validate_email(email).map_err(map_validation_error)?;
        if self.email_exists(&normalized).await? {
            return Err((
                ErrorCode::EmailAlreadyExists,
                "该邮箱已注册，请直接登录".to_string(),
            ));
        }

        let mut requests = self.register_code_requests.write().await;
        let history = requests.entry(normalized.clone()).or_default();
        let now = Instant::now();
        check_verification_request_limit(history, now, REGISTER_CODE_COOLDOWN_SECS)?;
        let code = generate_six_digit_code();
        let now_ms = now_unix_ms();
        let record = PasswordResetRecord {
            code_digest: hash_register_code(&normalized, &code),
            attempts: 0,
            created_at_ms: now_ms,
            expires_at_ms: now_ms + REGISTER_CODE_TTL_SECS * 1000,
        };
        match &self.backend {
            StorageBackend::Json {
                file_path,
                snapshot,
            } => {
                let mut guard = snapshot.write().await;
                if guard.email_to_user.contains_key(&normalized) {
                    return Err((
                        ErrorCode::EmailAlreadyExists,
                        "该邮箱已注册，请直接登录".to_string(),
                    ));
                }
                let prior = guard.register_codes.insert(normalized.clone(), record);
                if let Err(err) = persist_json_locked(file_path.as_deref(), &guard) {
                    guard.register_codes.remove(&normalized);
                    if let Some(prior) = prior {
                        guard.register_codes.insert(normalized, prior);
                    }
                    return Err(err);
                }
            }
            StorageBackend::Postgres(pg) => pg.upsert_register_code(&normalized, &record).await?,
        }
        history.push_back(now);
        Ok((normalized, code))
    }

    /// 回滚注册验证码和冷却计时，使邮件发送失败后能够立即重试。
    pub async fn rollback_register_verification(&self, normalized_email: &str) {
        self.rollback_register_code(normalized_email, None).await;
    }

    /// 仅回滚本次发送失败的验证码，避免清理较新的验证码。
    pub(crate) async fn rollback_failed_register_email(&self, email: &str, code: &str) {
        let digest = hash_register_code(email, code);
        self.rollback_register_code(email, Some(&digest)).await;
    }

    async fn rollback_register_code(&self, email: &str, digest: Option<&str>) {
        let mut requests = self.register_code_requests.write().await;
        let removed = match &self.backend {
            StorageBackend::Json {
                file_path,
                snapshot,
            } => {
                let mut guard = snapshot.write().await;
                let matches = guard.register_codes.get(email).is_some_and(|record| {
                    digest.is_none_or(|hash| constant_time_eq_hex(&record.code_digest, hash))
                });
                if matches {
                    let prior = guard.register_codes.remove(email).expect("checked code");
                    if persist_json_locked(file_path.as_deref(), &guard).is_err() {
                        guard.register_codes.insert(email.to_string(), prior);
                        return;
                    }
                }
                matches
            }
            StorageBackend::Postgres(pg) => pg
                .delete_register_code(email, digest, None)
                .await
                .unwrap_or(false),
        };
        if (removed || digest.is_none())
            && let Some(history) = requests.get_mut(email)
        {
            history.pop_back();
        }
    }

    async fn record_login_failure(&self, normalized_email: &str) {
        let mut failures_map = self.login_failures.write().await;
        failures_map
            .entry(normalized_email.to_string())
            .or_default()
            .push_back(Instant::now());
    }

    /// 为指定邮箱签发 6 位密码重置验证码并保存摘要。
    /// 邮箱不存在时返回 `Ok(None)`（避免接口泄露账号是否存在）；触发冷却或窗口限流返回 `RateLimited`。
    pub async fn prepare_password_reset(
        &self,
        email: &str,
    ) -> Result<Option<(String, String)>, (ErrorCode, String)> {
        let normalized = validate_email(email).map_err(map_validation_error)?;
        let now = Instant::now();
        {
            let mut req_map = self.reset_requests.write().await;
            let history = req_map.entry(normalized.clone()).or_default();
            check_verification_request_limit(history, now, PASSWORD_RESET_COOLDOWN_SECS)?;
            history.push_back(now);
        }

        let exists = self.email_exists(&normalized).await?;
        if !exists {
            return Ok(None);
        }

        let code = generate_six_digit_code();
        let now_ms = now_unix_ms();
        let record = PasswordResetRecord {
            code_digest: hash_reset_code(&normalized, &code),
            attempts: 0,
            created_at_ms: now_ms,
            expires_at_ms: now_ms + PASSWORD_RESET_TTL_SECS * 1000,
        };

        match &self.backend {
            StorageBackend::Json {
                file_path,
                snapshot,
            } => {
                let mut guard = snapshot.write().await;
                guard.password_resets.insert(normalized.clone(), record);
                persist_json_locked(file_path.as_deref(), &guard)?;
            }
            StorageBackend::Postgres(pg) => {
                pg.upsert_password_reset(&normalized, &record).await?;
            }
        }

        Ok(Some((normalized, code)))
    }

    /// 邮件发送失败时回滚重置码和冷却计时，方便修复配置后立即重试。
    pub async fn rollback_password_reset(&self, normalized_email: &str) {
        {
            let mut req_map = self.reset_requests.write().await;
            if let Some(history) = req_map.get_mut(normalized_email) {
                history.pop_back();
            }
        }
        match &self.backend {
            StorageBackend::Json {
                file_path,
                snapshot,
            } => {
                let mut guard = snapshot.write().await;
                if guard.password_resets.remove(normalized_email).is_some() {
                    let _ = persist_json_locked(file_path.as_deref(), &guard);
                }
            }
            StorageBackend::Postgres(pg) => {
                let _ = pg.delete_password_reset(normalized_email).await;
            }
        }
    }

    /// 校验 6 位邮箱验证码并重置密码，同时吊销该账号全部历史会话令牌。
    pub async fn confirm_password_reset(
        &self,
        email: &str,
        code: &str,
        new_password: &str,
    ) -> Result<(), (ErrorCode, String)> {
        let normalized = validate_email(email).map_err(map_validation_error)?;
        validate_password(new_password).map_err(map_validation_error)?;

        let clean_code = code.trim();
        if clean_code.len() != 6 || !clean_code.bytes().all(|b| b.is_ascii_digit()) {
            return Err((
                ErrorCode::InvalidPayload,
                "请输入 6 位数字邮箱验证码".to_string(),
            ));
        }

        let now_ms = now_unix_ms();
        let existing = match &self.backend {
            StorageBackend::Json { snapshot, .. } => snapshot
                .read()
                .await
                .password_resets
                .get(&normalized)
                .cloned(),
            StorageBackend::Postgres(pg) => pg.get_password_reset(&normalized).await?,
        };

        let Some(rec) = existing else {
            return Err((
                ErrorCode::AuthFailed,
                "验证码无效或已过期，请重新获取".to_string(),
            ));
        };

        if rec.expires_at_ms <= now_ms || rec.attempts >= VERIFICATION_MAX_ATTEMPTS {
            match &self.backend {
                StorageBackend::Json {
                    file_path,
                    snapshot,
                } => {
                    let mut guard = snapshot.write().await;
                    if guard.password_resets.remove(&normalized).is_some() {
                        let _ = persist_json_locked(file_path.as_deref(), &guard);
                    }
                }
                StorageBackend::Postgres(pg) => {
                    let _ = pg.delete_password_reset(&normalized).await;
                }
            }
            return Err((
                ErrorCode::AuthFailed,
                "验证码已过期或错误次数过多，请重新获取".to_string(),
            ));
        }

        let expected_digest = hash_reset_code(&normalized, clean_code);
        if !constant_time_eq_hex(&rec.code_digest, &expected_digest) {
            match &self.backend {
                StorageBackend::Json {
                    file_path,
                    snapshot,
                } => {
                    let mut guard = snapshot.write().await;
                    if let Some(entry) = guard.password_resets.get_mut(&normalized) {
                        entry.attempts += 1;
                        if entry.attempts >= VERIFICATION_MAX_ATTEMPTS {
                            guard.password_resets.remove(&normalized);
                        }
                        let _ = persist_json_locked(file_path.as_deref(), &guard);
                    }
                }
                StorageBackend::Postgres(pg) => {
                    pg.increment_password_reset_attempts(&normalized, VERIFICATION_MAX_ATTEMPTS)
                        .await?;
                }
            }
            warn!(email = %normalized, "密码重置验证码校验失败");
            return Err((
                ErrorCode::AuthFailed,
                "验证码不正确，请核对邮件后重试".to_string(),
            ));
        }

        // 在释放写锁前计算 Argon2id 哈希
        let new_hash = hash_password_argon2(new_password)?;

        match &self.backend {
            StorageBackend::Json {
                file_path,
                snapshot,
            } => {
                let mut guard = snapshot.write().await;
                let Some(uid) = guard.email_to_user.get(&normalized).cloned() else {
                    return Err((
                        ErrorCode::AuthFailed,
                        "账号不存在或验证码已失效".to_string(),
                    ));
                };
                if let Some(user) = guard.users.get_mut(&uid) {
                    user.password_hash = new_hash;
                } else {
                    return Err((
                        ErrorCode::AuthFailed,
                        "账号不存在或验证码已失效".to_string(),
                    ));
                }
                guard.tokens.retain(|_, tok| tok.user_id != uid);
                guard.password_resets.remove(&normalized);
                persist_json_locked(file_path.as_deref(), &guard)?;
            }
            StorageBackend::Postgres(pg) => {
                pg.update_password_and_revoke_all_tokens(&normalized, &new_hash)
                    .await?;
            }
        }

        {
            let mut failures_map = self.login_failures.write().await;
            if let Some(f) = failures_map.get_mut(&normalized) {
                f.clear();
            }
        }

        info!(email = %normalized, storage = self.backend_name(), "邮箱验证码重置密码成功");
        Ok(())
    }
}

/// 校验同一邮箱的发送冷却和滑动窗口。
fn check_verification_request_limit(
    history: &mut VecDeque<Instant>,
    now: Instant,
    cooldown_secs: u64,
) -> Result<(), (ErrorCode, String)> {
    let window = Duration::from_secs(VERIFICATION_WINDOW_SECS);
    let cooldown = Duration::from_secs(cooldown_secs);
    while history
        .front()
        .is_some_and(|ts| now.duration_since(*ts) >= window)
    {
        history.pop_front();
    }
    if let Some(last) = history.back()
        && now.duration_since(*last) < cooldown
    {
        let wait = cooldown
            .saturating_sub(now.duration_since(*last))
            .as_secs()
            .max(1);
        return Err((
            ErrorCode::RateLimited,
            format!("验证码发送过于频繁，请 {wait} 秒后再试"),
        ));
    }
    if history.len() >= VERIFICATION_MAX_REQUESTS_PER_WINDOW {
        return Err((
            ErrorCode::RateLimited,
            "请求验证码次数过多，请 15 分钟后再试".to_string(),
        ));
    }
    Ok(())
}

fn hash_register_code(email: &str, code: &str) -> String {
    hash_token_digest(&format!("register:{email}:{code}"))
}

fn register_code_is_valid(record: &PasswordResetRecord, now_ms: u64) -> bool {
    record.expires_at_ms > now_ms && record.attempts < VERIFICATION_MAX_ATTEMPTS
}

pub(crate) fn register_code_expired() -> (ErrorCode, String) {
    (
        ErrorCode::AuthFailed,
        "注册验证码已过期或错误次数过多，请重新获取".to_string(),
    )
}

fn register_code_incorrect() -> (ErrorCode, String) {
    (
        ErrorCode::AuthFailed,
        "注册验证码不正确，请检查后重试".to_string(),
    )
}

fn load_json_snapshot(data_dir: Option<&Path>) -> Result<(Option<PathBuf>, StoreSnapshot), String> {
    if let Some(dir) = data_dir {
        fs::create_dir_all(dir).map_err(|e| format!("创建数据目录 {} 失败: {e}", dir.display()))?;
        let path = dir.join("accounts.json");
        let loaded = if path.exists() {
            let raw = fs::read_to_string(&path)
                .map_err(|e| format!("读取账号文件 {} 失败: {e}", path.display()))?;
            serde_json::from_str::<StoreSnapshot>(&raw)
                .map_err(|e| format!("解析账号文件 {} 失败: {e}", path.display()))?
        } else {
            StoreSnapshot {
                schema_version: 2,
                ..Default::default()
            }
        };
        Ok((Some(path), loaded))
    } else {
        Ok((
            None,
            StoreSnapshot {
                schema_version: 2,
                ..Default::default()
            },
        ))
    }
}

/// 在仓储写锁保护下同步临时快照，再原子替换正式文件。
/// 内存模式直接返回成功，序列化和文件操作失败映射为 `InternalError`。
fn persist_json_locked(
    file_path: Option<&Path>,
    snapshot: &StoreSnapshot,
) -> Result<(), (ErrorCode, String)> {
    let Some(path) = file_path else {
        return Ok(());
    };
    let bytes = serde_json::to_vec_pretty(snapshot)
        .map_err(|e| (ErrorCode::InternalError, format!("序列化账号数据失败: {e}")))?;
    let tmp_path = path.with_extension("json.tmp");
    let mut file = File::create(&tmp_path).map_err(|e| {
        (
            ErrorCode::InternalError,
            format!("写入临时账号文件失败: {e}"),
        )
    })?;
    file.write_all(&bytes)
        .and_then(|_| file.sync_all())
        .map_err(|e| {
            (
                ErrorCode::InternalError,
                format!("同步账号数据到磁盘失败: {e}"),
            )
        })?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600));
    }

    fs::rename(&tmp_path, path).map_err(|e| {
        (
            ErrorCode::InternalError,
            format!("原子替换账号文件失败: {e}"),
        )
    })?;
    Ok(())
}

/// 组合账号与设备标识，隔离不同账号的同名设备。
fn device_storage_key(user_id: &str, host_id: &str) -> String {
    format!("{user_id}::{host_id}")
}

/// 将协议字段校验错误映射为对应的业务错误码，并保留原始提示。
fn map_validation_error(err: AuthValidationError) -> (ErrorCode, String) {
    let code = match err {
        AuthValidationError::InvalidHostId => ErrorCode::InvalidHostId,
        AuthValidationError::InvalidEmail => ErrorCode::InvalidEmail,
        AuthValidationError::InvalidPassword => ErrorCode::InvalidPassword,
    };
    (code, err.to_string())
}

/// 使用去空白后的昵称，缺省时取邮箱本地部分，最多保留 64 个字符。
fn derive_display_name(requested: Option<&str>, normalized_email: &str) -> String {
    if let Some(name) = requested.map(str::trim).filter(|s| !s.is_empty()) {
        return name.chars().take(64).collect();
    }
    normalized_email
        .split('@')
        .next()
        .unwrap_or("Telekin User")
        .chars()
        .take(64)
        .collect()
}

/// 使用随机盐生成 Argon2id 密码哈希，失败时返回 `InternalError`。
fn hash_password_argon2(password: &str) -> Result<String, (ErrorCode, String)> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| (ErrorCode::InternalError, format!("密码哈希失败: {e}")))
}

/// 校验密码与已存 PHC 哈希，无法解析哈希时按凭据不匹配处理。
fn verify_password_argon2(password: &str, stored_hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(stored_hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

/// 使用操作系统随机源生成 256 位令牌，并以十六进制编码。
fn generate_random_token() -> String {
    let mut raw = [0u8; 32];
    OsRng.fill_bytes(&mut raw);
    hex::encode(raw)
}

/// 使用操作系统随机源生成 6 位数字验证码（无模偏差）。
fn generate_six_digit_code() -> String {
    let mut buf = [0u8; 4];
    loop {
        OsRng.fill_bytes(&mut buf);
        let val = u32::from_be_bytes(buf);
        let limit = u32::MAX - (u32::MAX % 1_000_000);
        if val < limit {
            return format!("{:06}", val % 1_000_000);
        }
    }
}

/// 绑定规范化邮箱计算重置验证码的 SHA-256 摘要。
fn hash_reset_code(normalized_email: &str, code: &str) -> String {
    hash_token_digest(&format!("reset:{normalized_email}:{code}"))
}

/// 常量时间比对十六进制摘要字符串，避免时序侧信道。
fn constant_time_eq_hex(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// 删除截至指定 Unix 毫秒时间已过期的令牌摘要。
fn prune_expired_tokens(tokens: &mut HashMap<String, StoredToken>, now_ms: u64) {
    tokens.retain(|_, rec| rec.expires_at_ms > now_ms);
}
