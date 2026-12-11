//! PostgreSQL 账号、令牌摘要与绑定设备持久化实现。
//!
//! 职责：
//! - 使用纯 Rust `tokio-postgres` + `deadpool-postgres`（无 C/OpenSSL 依赖，兼容静态 musl 交叉编译）
//!   连接复用的 PostgreSQL 实例；
//! - 启动时幂等创建 `telekin_users`、`telekin_tokens` 与 `telekin_bound_devices` 三张表；
//! - 若数据库尚为空且存在历史 `accounts.json` 快照，在单事务内自动迁移现有账号、令牌与绑定设备；
//! - 提供原子化账号注册、令牌校验/清理/吊销与按 `(user_id, host_id)` 隔离的设备读写操作。

use std::str::FromStr;

use deadpool_postgres::{Manager, ManagerConfig, Pool, RecyclingMethod};
use telekin_protocol::{ErrorCode, HostCapabilities, MonitorInfo, UserProfile};
use tokio_postgres::error::SqlState;
use tokio_postgres::{Config as PgConfig, NoTls};
use tracing::{error, info};

use crate::accounts::{
    BoundDeviceRecord, PasswordResetRecord, StoreSnapshot, StoredToken, StoredUser,
};

const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS telekin_users (
    user_id       TEXT PRIMARY KEY,
    email         TEXT NOT NULL UNIQUE,
    display_name  TEXT NOT NULL,
    password_hash TEXT NOT NULL,
    created_at_ms BIGINT NOT NULL
);

CREATE TABLE IF NOT EXISTS telekin_tokens (
    token_digest  TEXT PRIMARY KEY,
    user_id       TEXT NOT NULL REFERENCES telekin_users(user_id) ON DELETE CASCADE,
    label         TEXT NOT NULL,
    created_at_ms BIGINT NOT NULL,
    expires_at_ms BIGINT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_telekin_tokens_user_id ON telekin_tokens(user_id);
CREATE INDEX IF NOT EXISTS idx_telekin_tokens_expires ON telekin_tokens(expires_at_ms);

CREATE TABLE IF NOT EXISTS telekin_bound_devices (
    user_id       TEXT NOT NULL REFERENCES telekin_users(user_id) ON DELETE CASCADE,
    host_id       TEXT NOT NULL,
    display_name  TEXT NOT NULL,
    monitors      JSONB NOT NULL DEFAULT '[]'::jsonb,
    capabilities  JSONB NOT NULL,
    bound_at_ms   BIGINT NOT NULL,
    last_seen_ms  BIGINT NOT NULL,
    PRIMARY KEY (user_id, host_id)
);

CREATE TABLE IF NOT EXISTS telekin_password_resets (
    email         TEXT PRIMARY KEY REFERENCES telekin_users(email) ON DELETE CASCADE,
    code_digest   TEXT NOT NULL,
    attempts      INTEGER NOT NULL DEFAULT 0,
    created_at_ms BIGINT NOT NULL,
    expires_at_ms BIGINT NOT NULL
);
"#;

/// PostgreSQL 连接池仓储封装。
#[derive(Clone)]
pub(crate) struct PgStore {
    pool: Pool,
}

impl PgStore {
    /// 建立连接池、验证连通性并幂等初始化表结构。
    pub(crate) async fn connect(database_url: &str) -> Result<Self, String> {
        let pg_cfg = PgConfig::from_str(database_url)
            .map_err(|e| format!("解析 PostgreSQL 连接串失败: {e}"))?;
        let mgr_cfg = ManagerConfig {
            recycling_method: RecyclingMethod::Fast,
        };
        let mgr = Manager::from_config(pg_cfg, NoTls, mgr_cfg);
        let pool = Pool::builder(mgr)
            .max_size(8)
            .build()
            .map_err(|e| format!("创建 PostgreSQL 连接池失败: {e}"))?;

        let client = pool
            .get()
            .await
            .map_err(|e| format!("连接 PostgreSQL 失败: {e}"))?;
        client
            .batch_execute(SCHEMA_SQL)
            .await
            .map_err(|e| format!("初始化 Telekin PostgreSQL 表结构失败: {e}"))?;

        Ok(Self { pool })
    }

    /// 仅当 `telekin_users` 表为空时，将历史 `accounts.json` 快照一次性导入 PostgreSQL。
    pub(crate) async fn import_snapshot_if_empty(
        &self,
        snapshot: &StoreSnapshot,
    ) -> Result<(usize, usize, usize), String> {
        if snapshot.users.is_empty() && snapshot.tokens.is_empty() && snapshot.devices.is_empty() {
            return Ok((0, 0, 0));
        }

        let mut client = self
            .pool
            .get()
            .await
            .map_err(|e| format!("获取 PostgreSQL 连接失败: {e}"))?;
        let existing_users: i64 = client
            .query_one("SELECT COUNT(*) FROM telekin_users", &[])
            .await
            .map_err(|e| format!("查询已有账号数失败: {e}"))?
            .get(0);
        if existing_users > 0 {
            return Ok((0, 0, 0));
        }

        let tx = client
            .transaction()
            .await
            .map_err(|e| format!("开启迁移事务失败: {e}"))?;

        let mut imported_users = 0usize;
        for user in snapshot.users.values() {
            let affected = tx
                .execute(
                    "INSERT INTO telekin_users (user_id, email, display_name, password_hash, created_at_ms)
                     VALUES ($1, $2, $3, $4, $5)
                     ON CONFLICT DO NOTHING",
                    &[
                        &user.user_id,
                        &user.email,
                        &user.display_name,
                        &user.password_hash,
                        &(user.created_at_ms as i64),
                    ],
                )
                .await
                .map_err(|e| format!("迁移账号 {} 失败: {e}", user.email))?;
            if affected > 0 {
                imported_users += 1;
            }
        }

        let mut imported_tokens = 0usize;
        for (digest, tok) in &snapshot.tokens {
            if !snapshot.users.contains_key(&tok.user_id) {
                continue;
            }
            let affected = tx
                .execute(
                    "INSERT INTO telekin_tokens (token_digest, user_id, label, created_at_ms, expires_at_ms)
                     VALUES ($1, $2, $3, $4, $5)
                     ON CONFLICT DO NOTHING",
                    &[
                        digest,
                        &tok.user_id,
                        &tok.label,
                        &(tok.created_at_ms as i64),
                        &(tok.expires_at_ms as i64),
                    ],
                )
                .await
                .map_err(|e| format!("迁移令牌摘要失败: {e}"))?;
            if affected > 0 {
                imported_tokens += 1;
            }
        }

        let mut imported_devices = 0usize;
        for dev in snapshot.devices.values() {
            if !snapshot.users.contains_key(&dev.user_id) {
                continue;
            }
            let monitors_json = serde_json::to_string(&dev.monitors)
                .map_err(|e| format!("序列化迁移设备显示器失败: {e}"))?;
            let caps_json = serde_json::to_string(&dev.capabilities)
                .map_err(|e| format!("序列化迁移设备能力失败: {e}"))?;
            let affected = tx
                .execute(
                    "INSERT INTO telekin_bound_devices
                        (user_id, host_id, display_name, monitors, capabilities, bound_at_ms, last_seen_ms)
                     VALUES ($1, $2, $3, $4::text::jsonb, $5::text::jsonb, $6, $7)
                     ON CONFLICT DO NOTHING",
                    &[
                        &dev.user_id,
                        &dev.host_id,
                        &dev.display_name,
                        &monitors_json,
                        &caps_json,
                        &(dev.bound_at_ms as i64),
                        &(dev.last_seen_ms as i64),
                    ],
                )
                .await
                .map_err(|e| format!("迁移绑定设备 {} 失败: {e}", dev.host_id))?;
            if affected > 0 {
                imported_devices += 1;
            }
        }

        tx.commit()
            .await
            .map_err(|e| format!("提交 accounts.json 迁移事务失败: {e}"))?;

        info!(
            imported_users,
            imported_tokens,
            imported_devices,
            "已自动将历史 accounts.json 数据导入 PostgreSQL"
        );
        Ok((imported_users, imported_tokens, imported_devices))
    }

    /// 在单事务内写入新账号与首条令牌摘要，邮箱重复映射为 `EmailAlreadyExists`。
    pub(crate) async fn insert_user_with_token(
        &self,
        user: &StoredUser,
        token_digest: &str,
        token: &StoredToken,
    ) -> Result<(), (ErrorCode, String)> {
        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|e| internal_db_error("开启注册事务", e))?;

        if let Err(err) = tx
            .execute(
                "INSERT INTO telekin_users (user_id, email, display_name, password_hash, created_at_ms)
                 VALUES ($1, $2, $3, $4, $5)",
                &[
                    &user.user_id,
                    &user.email,
                    &user.display_name,
                    &user.password_hash,
                    &(user.created_at_ms as i64),
                ],
            )
            .await
        {
            if err.code() == Some(&SqlState::UNIQUE_VIOLATION) {
                return Err((
                    ErrorCode::EmailAlreadyExists,
                    "该邮箱已注册，请直接登录".to_string(),
                ));
            }
            return Err(internal_db_error("写入新账号", err));
        }

        tx.execute(
            "INSERT INTO telekin_tokens (token_digest, user_id, label, created_at_ms, expires_at_ms)
             VALUES ($1, $2, $3, $4, $5)",
            &[
                &token_digest,
                &token.user_id,
                &token.label,
                &(token.created_at_ms as i64),
                &(token.expires_at_ms as i64),
            ],
        )
        .await
        .map_err(|e| internal_db_error("写入注册会话令牌", e))?;

        tx.commit()
            .await
            .map_err(|e| internal_db_error("提交注册事务", e))?;
        Ok(())
    }

    /// 检查规范化邮箱是否已注册。
    pub(crate) async fn email_exists(&self, normalized_email: &str) -> Result<bool, (ErrorCode, String)> {
        let client = self.get_client().await?;
        let row = client
            .query_opt(
                "SELECT 1 FROM telekin_users WHERE email = $1 LIMIT 1",
                &[&normalized_email],
            )
            .await
            .map_err(|e| internal_db_error("查询邮箱是否存在", e))?;
        Ok(row.is_some())
    }

    /// 按规范化邮箱查询密码哈希与用户资料。
    pub(crate) async fn find_user_by_email(
        &self,
        normalized_email: &str,
    ) -> Result<Option<(String, UserProfile)>, (ErrorCode, String)> {
        let client = self.get_client().await?;
        let row = client
            .query_opt(
                "SELECT user_id, email, display_name, password_hash, created_at_ms
                 FROM telekin_users
                 WHERE email = $1",
                &[&normalized_email],
            )
            .await
            .map_err(|e| internal_db_error("查询登录账号", e))?;

        Ok(row.map(|r| {
            let password_hash: String = r.get("password_hash");
            let created_at_ms: i64 = r.get("created_at_ms");
            let profile = UserProfile {
                user_id: r.get("user_id"),
                email: r.get("email"),
                display_name: r.get("display_name"),
                created_at_ms: created_at_ms.max(0) as u64,
            };
            (password_hash, profile)
        }))
    }

    /// 清理过期令牌并写入新的令牌摘要。
    pub(crate) async fn insert_token_and_prune(
        &self,
        token_digest: &str,
        token: &StoredToken,
        now_ms: u64,
    ) -> Result<(), (ErrorCode, String)> {
        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|e| internal_db_error("开启令牌写入事务", e))?;

        tx.execute(
            "DELETE FROM telekin_tokens WHERE expires_at_ms <= $1",
            &[&(now_ms as i64)],
        )
        .await
        .map_err(|e| internal_db_error("清理过期令牌", e))?;

        tx.execute(
            "INSERT INTO telekin_tokens (token_digest, user_id, label, created_at_ms, expires_at_ms)
             VALUES ($1, $2, $3, $4, $5)",
            &[
                &token_digest,
                &token.user_id,
                &token.label,
                &(token.created_at_ms as i64),
                &(token.expires_at_ms as i64),
            ],
        )
        .await
        .map_err(|e| internal_db_error("写入会话令牌", e))?;

        tx.commit()
            .await
            .map_err(|e| internal_db_error("提交令牌写入事务", e))?;
        Ok(())
    }

    /// 按令牌摘要和当前时间戳校验有效会话并返回对应账号资料。
    pub(crate) async fn verify_token(&self, digest: &str, now_ms: u64) -> Option<UserProfile> {
        let client = match self.pool.get().await {
            Ok(c) => c,
            Err(err) => {
                error!(error = %err, "校验令牌时获取 PostgreSQL 连接失败");
                return None;
            }
        };
        let row = match client
            .query_opt(
                "SELECT u.user_id, u.email, u.display_name, u.created_at_ms
                 FROM telekin_tokens t
                 INNER JOIN telekin_users u ON u.user_id = t.user_id
                 WHERE t.token_digest = $1 AND t.expires_at_ms > $2",
                &[&digest, &(now_ms as i64)],
            )
            .await
        {
            Ok(row) => row,
            Err(err) => {
                error!(error = %err, "校验令牌时查询 PostgreSQL 失败");
                return None;
            }
        };

        row.map(|r| {
            let created_at_ms: i64 = r.get("created_at_ms");
            UserProfile {
                user_id: r.get("user_id"),
                email: r.get("email"),
                display_name: r.get("display_name"),
                created_at_ms: created_at_ms.max(0) as u64,
            }
        })
    }

    /// 删除指定令牌摘要。
    pub(crate) async fn revoke_token(&self, digest: &str) -> Result<(), (ErrorCode, String)> {
        let client = self.get_client().await?;
        client
            .execute(
                "DELETE FROM telekin_tokens WHERE token_digest = $1",
                &[&digest],
            )
            .await
            .map_err(|e| internal_db_error("吊销会话令牌", e))?;
        Ok(())
    }

    /// 绑定或更新账号名下设备，冲突时保留首次绑定时间戳。
    pub(crate) async fn upsert_bound_device(
        &self,
        user_id: &str,
        host_id: &str,
        display_name: &str,
        monitors: Vec<MonitorInfo>,
        capabilities: HostCapabilities,
        now_ms: u64,
    ) -> Result<BoundDeviceRecord, (ErrorCode, String)> {
        let monitors_json = serde_json::to_string(&monitors)
            .map_err(|e| (ErrorCode::InternalError, format!("序列化设备显示器失败: {e}")))?;
        let caps_json = serde_json::to_string(&capabilities)
            .map_err(|e| (ErrorCode::InternalError, format!("序列化设备能力失败: {e}")))?;

        let client = self.get_client().await?;
        let row = client
            .query_one(
                "INSERT INTO telekin_bound_devices
                    (user_id, host_id, display_name, monitors, capabilities, bound_at_ms, last_seen_ms)
                 VALUES ($1, $2, $3, $4::text::jsonb, $5::text::jsonb, $6, $7)
                 ON CONFLICT (user_id, host_id) DO UPDATE SET
                    display_name = EXCLUDED.display_name,
                    monitors = EXCLUDED.monitors,
                    capabilities = EXCLUDED.capabilities,
                    last_seen_ms = EXCLUDED.last_seen_ms
                 RETURNING bound_at_ms",
                &[
                    &user_id,
                    &host_id,
                    &display_name,
                    &monitors_json,
                    &caps_json,
                    &(now_ms as i64),
                    &(now_ms as i64),
                ],
            )
            .await
            .map_err(|e| internal_db_error("保存绑定设备记录", e))?;

        let bound_at_ms: i64 = row.get("bound_at_ms");
        Ok(BoundDeviceRecord {
            user_id: user_id.to_string(),
            host_id: host_id.to_string(),
            display_name: display_name.to_string(),
            monitors,
            capabilities,
            bound_at_ms: bound_at_ms.max(0) as u64,
            last_seen_ms: now_ms,
        })
    }

    /// 列出指定账号名下的全部已绑定设备（按 `host_id` 升序）。
    pub(crate) async fn list_user_devices(&self, user_id: &str) -> Vec<BoundDeviceRecord> {
        let client = match self.pool.get().await {
            Ok(c) => c,
            Err(err) => {
                error!(error = %err, user_id = %user_id, "查询设备列表时获取 PostgreSQL 连接失败");
                return Vec::new();
            }
        };
        let rows = match client
            .query(
                "SELECT user_id, host_id, display_name, monitors::text AS monitors_text,
                        capabilities::text AS caps_text, bound_at_ms, last_seen_ms
                 FROM telekin_bound_devices
                 WHERE user_id = $1
                 ORDER BY host_id ASC",
                &[&user_id],
            )
            .await
        {
            Ok(rows) => rows,
            Err(err) => {
                error!(error = %err, user_id = %user_id, "查询绑定设备列表失败");
                return Vec::new();
            }
        };

        rows.into_iter()
            .map(|r| {
                let monitors_text: String = r.get("monitors_text");
                let caps_text: String = r.get("caps_text");
                let bound_at_ms: i64 = r.get("bound_at_ms");
                let last_seen_ms: i64 = r.get("last_seen_ms");
                let monitors: Vec<MonitorInfo> =
                    serde_json::from_str(&monitors_text).unwrap_or_default();
                let capabilities: HostCapabilities = serde_json::from_str(&caps_text)
                    .unwrap_or(HostCapabilities {
                        video_codecs: Vec::new(),
                        audio: false,
                        clipboard: false,
                        max_fps: 30,
                    });
                BoundDeviceRecord {
                    user_id: r.get("user_id"),
                    host_id: r.get("host_id"),
                    display_name: r.get("display_name"),
                    monitors,
                    capabilities,
                    bound_at_ms: bound_at_ms.max(0) as u64,
                    last_seen_ms: last_seen_ms.max(0) as u64,
                }
            })
            .collect()
    }

    /// 移除指定账号名下的设备绑定并返回记录是否存在。
    pub(crate) async fn delete_bound_device(
        &self,
        user_id: &str,
        host_id: &str,
    ) -> Result<bool, (ErrorCode, String)> {
        let client = self.get_client().await?;
        let affected = client
            .execute(
                "DELETE FROM telekin_bound_devices WHERE user_id = $1 AND host_id = $2",
                &[&user_id, &host_id],
            )
            .await
            .map_err(|e| internal_db_error("解绑设备记录", e))?;
        Ok(affected > 0)
    }

    /// 写入或覆盖指定邮箱的密码重置验证码摘要。
    pub(crate) async fn upsert_password_reset(
        &self,
        email: &str,
        record: &PasswordResetRecord,
    ) -> Result<(), (ErrorCode, String)> {
        let client = self.get_client().await?;
        client
            .execute(
                "INSERT INTO telekin_password_resets (email, code_digest, attempts, created_at_ms, expires_at_ms)
                 VALUES ($1, $2, $3, $4, $5)
                 ON CONFLICT (email) DO UPDATE SET
                    code_digest = EXCLUDED.code_digest,
                    attempts = 0,
                    created_at_ms = EXCLUDED.created_at_ms,
                    expires_at_ms = EXCLUDED.expires_at_ms",
                &[
                    &email,
                    &record.code_digest,
                    &(record.attempts as i32),
                    &(record.created_at_ms as i64),
                    &(record.expires_at_ms as i64),
                ],
            )
            .await
            .map_err(|e| internal_db_error("保存密码重置验证码", e))?;
        Ok(())
    }

    /// 读取指定邮箱的密码重置验证码记录。
    pub(crate) async fn get_password_reset(
        &self,
        email: &str,
    ) -> Result<Option<PasswordResetRecord>, (ErrorCode, String)> {
        let client = self.get_client().await?;
        let row = client
            .query_opt(
                "SELECT code_digest, attempts, created_at_ms, expires_at_ms
                 FROM telekin_password_resets
                 WHERE email = $1",
                &[&email],
            )
            .await
            .map_err(|e| internal_db_error("查询密码重置验证码", e))?;
        Ok(row.map(|r| {
            let attempts: i32 = r.get("attempts");
            let created_at_ms: i64 = r.get("created_at_ms");
            let expires_at_ms: i64 = r.get("expires_at_ms");
            PasswordResetRecord {
                code_digest: r.get("code_digest"),
                attempts: attempts.max(0) as u32,
                created_at_ms: created_at_ms.max(0) as u64,
                expires_at_ms: expires_at_ms.max(0) as u64,
            }
        }))
    }

    /// 递增错误校验次数；达到上限时自动作废验证码。
    pub(crate) async fn increment_password_reset_attempts(
        &self,
        email: &str,
        max_attempts: u32,
    ) -> Result<(), (ErrorCode, String)> {
        let client = self.get_client().await?;
        let row = client
            .query_opt(
                "UPDATE telekin_password_resets
                 SET attempts = attempts + 1
                 WHERE email = $1
                 RETURNING attempts",
                &[&email],
            )
            .await
            .map_err(|e| internal_db_error("更新验证码失败计数", e))?;
        if let Some(r) = row {
            let attempts: i32 = r.get("attempts");
            if attempts >= max_attempts as i32 {
                let _ = self.delete_password_reset(email).await;
            }
        }
        Ok(())
    }

    /// 删除指定邮箱的密码重置验证码记录。
    pub(crate) async fn delete_password_reset(&self, email: &str) -> Result<(), (ErrorCode, String)> {
        let client = self.get_client().await?;
        client
            .execute("DELETE FROM telekin_password_resets WHERE email = $1", &[&email])
            .await
            .map_err(|e| internal_db_error("清理密码重置验证码", e))?;
        Ok(())
    }

    /// 在单事务内更新密码哈希、删除重置码并吊销该账号的全部旧会话令牌。
    pub(crate) async fn update_password_and_revoke_all_tokens(
        &self,
        email: &str,
        new_password_hash: &str,
    ) -> Result<(), (ErrorCode, String)> {
        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|e| internal_db_error("开启重置密码事务", e))?;

        let row = tx
            .query_opt(
                "UPDATE telekin_users SET password_hash = $1 WHERE email = $2 RETURNING user_id",
                &[&new_password_hash, &email],
            )
            .await
            .map_err(|e| internal_db_error("更新账号密码哈希", e))?;

        let Some(row) = row else {
            return Err((ErrorCode::AuthFailed, "账号不存在或验证码已失效".to_string()));
        };
        let user_id: String = row.get("user_id");

        tx.execute(
            "DELETE FROM telekin_tokens WHERE user_id = $1",
            &[&user_id],
        )
        .await
        .map_err(|e| internal_db_error("吊销旧会话令牌", e))?;

        tx.execute(
            "DELETE FROM telekin_password_resets WHERE email = $1",
            &[&email],
        )
        .await
        .map_err(|e| internal_db_error("删除已使用的重置验证码", e))?;

        tx.commit()
            .await
            .map_err(|e| internal_db_error("提交重置密码事务", e))?;
        Ok(())
    }

    async fn get_client(&self) -> Result<deadpool_postgres::Object, (ErrorCode, String)> {
        self.pool.get().await.map_err(|e| {
            error!(error = %e, "获取 PostgreSQL 连接失败");
            (
                ErrorCode::InternalError,
                "数据库暂时不可用，请稍后重试".to_string(),
            )
        })
    }
}

fn internal_db_error(action: &str, err: tokio_postgres::Error) -> (ErrorCode, String) {
    error!(action = %action, error = %err, "PostgreSQL 操作失败");
    (
        ErrorCode::InternalError,
        format!("持久化操作失败（{action}）"),
    )
}
