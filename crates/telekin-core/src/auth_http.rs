//! 邮箱账号认证、设备管理 HTTP REST 客户端与本地令牌缓存持久化模块。
//!
//! 职责：
//! - 将 `ws://`/`wss://` 信令地址规范化转换为 `http://`/`https://` REST 基础地址（及反向转换）；
//! - 封装与 `telekin-signaling/src/http.rs` 与 `apps/web/src/rtc/authApi.ts` 完全对齐的全部 REST 接口；
//! - 管理 `<token_dir>/session.json` 本地登录会话缓存，支持无密自动恢复与注销清理。

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use reqwest::{Client, Method, Response, StatusCode};
use serde::{Deserialize, Serialize};
use telekin_protocol::{
    ClientDeviceInfo, ClientDeviceSummary, ErrorCode, HostSummary, IceServerConfig, UserProfile,
};

use crate::error::{CoreError, CoreResult};
use crate::types::{AuthSession, DevicesList, EmailCodeResult};

/// 默认认证与设备管理 REST 请求超时（毫秒）。
pub const AUTH_REQUEST_TIMEOUT_MS: u64 = 12_000;
/// 登出请求超时（毫秒）。
pub const LOGOUT_REQUEST_TIMEOUT_MS: u64 = 5_000;
/// 密码重置邮件请求超时（毫秒）。
pub const PASSWORD_RESET_TIMEOUT_MS: u64 = 18_000;
/// 本地令牌缓存文件名。
pub const SESSION_CACHE_FILE: &str = "session.json";

/// 将信令地址（`ws://`/`wss://`/`http://`/`https://`）规范化为不含末尾斜杠和 `/ws` 的 HTTP(S) 基址。
pub fn signaling_url_to_http_base(raw: &str) -> CoreResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CoreError::Protocol("服务端地址不能为空".into()));
    }
    let lower = trimmed.to_ascii_lowercase();
    let (scheme, rest) = if lower.starts_with("wss://") {
        ("https://", &trimmed[6..])
    } else if lower.starts_with("ws://") {
        ("http://", &trimmed[5..])
    } else if lower.starts_with("https://") {
        ("https://", &trimmed[8..])
    } else if lower.starts_with("http://") {
        ("http://", &trimmed[7..])
    } else {
        return Err(CoreError::Protocol(format!(
            "不支持的服务端地址协议，请使用 http(s):// 或 ws(s)://: {trimmed}"
        )));
    };

    let rest = rest.trim_end_matches('/');
    if rest.is_empty() {
        return Err(CoreError::Protocol(format!(
            "服务端地址缺少主机名: {trimmed}"
        )));
    }

    let stripped = match rest.strip_suffix("/ws") {
        Some(prefix) if !prefix.is_empty() => prefix.trim_end_matches('/'),
        _ => rest,
    };
    if stripped.is_empty() || stripped.starts_with('/') {
        return Err(CoreError::Protocol(format!(
            "服务端地址缺少主机名: {trimmed}"
        )));
    }

    Ok(format!("{scheme}{stripped}"))
}

/// 将 HTTP(S) 或 WS(S) 地址规范化为 WebSocket 信令连接地址（自动补全 `/ws` 路径）。
pub fn http_base_to_signaling_ws(raw: &str) -> CoreResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CoreError::Protocol("信令地址不能为空".into()));
    }
    let lower = trimmed.to_ascii_lowercase();
    let (scheme, rest) = if lower.starts_with("https://") {
        ("wss://", &trimmed[8..])
    } else if lower.starts_with("http://") {
        ("ws://", &trimmed[7..])
    } else if lower.starts_with("wss://") {
        ("wss://", &trimmed[6..])
    } else if lower.starts_with("ws://") {
        ("ws://", &trimmed[5..])
    } else {
        return Err(CoreError::Protocol(format!(
            "不支持的信令地址协议，请使用 ws(s):// 或 http(s)://: {trimmed}"
        )));
    };

    let rest = rest.trim_end_matches('/');
    if rest.is_empty() || rest.starts_with('/') {
        return Err(CoreError::Protocol(format!(
            "信令地址缺少主机名: {trimmed}"
        )));
    }

    if rest.ends_with("/ws") {
        Ok(format!("{scheme}{rest}"))
    } else if rest.contains('/') {
        // 保留调用方显式指定的非根路径，如果末尾不是 /ws 则追加 /ws
        Ok(format!("{scheme}{rest}/ws"))
    } else {
        Ok(format!("{scheme}{rest}/ws"))
    }
}

/// RFC 3986 路径段百分号编码，安全拼接 `/api/devices/{host_id}`。
fn encode_path_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        let unreserved = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~');
        if unreserved {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// 持久化到本地 `<token_dir>/session.json` 的登录会话缓存。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CachedClientSession {
    pub base_url: String,
    pub access_token: String,
    pub user: UserProfile,
}

/// 返回本地会话缓存文件绝对路径（`<token_dir>/session.json`）。
pub fn session_cache_path(token_dir: &Path) -> PathBuf {
    token_dir.join(SESSION_CACHE_FILE)
}

#[cfg(unix)]
fn write_session_file_private(path: &Path, body: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(body.as_bytes())?;
    file.sync_all()?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(())
}

#[cfg(not(unix))]
fn write_session_file_private(path: &Path, body: &str) -> std::io::Result<()> {
    fs::write(path, body)
}

/// 保存登录会话缓存到 `<token_dir>/session.json`（先写临时文件再原子替换；Unix 下强制 0600 权限）。
pub fn save_cached_session(token_dir: &Path, session: &CachedClientSession) -> CoreResult<()> {
    fs::create_dir_all(token_dir)?;
    let target = session_cache_path(token_dir);
    let tmp = token_dir.join(format!("{SESSION_CACHE_FILE}.tmp"));
    let body = serde_json::to_string_pretty(session)
        .map_err(|err| CoreError::Protocol(format!("序列化本地会话缓存失败: {err}")))?;
    write_session_file_private(&tmp, &body)?;
    if let Err(rename_err) = fs::rename(&tmp, &target) {
        // Windows 在某些覆盖场景下可能返回权限/目标已存在错误，退化为直接写入。
        let _ = fs::remove_file(&tmp);
        write_session_file_private(&target, &body).map_err(|_| CoreError::Io(rename_err))?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&target, fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// 从 `<token_dir>/session.json` 读取已保存的本地登录会话缓存；不存在或损坏时返回 `None`。
pub fn load_cached_session(token_dir: &Path) -> Option<CachedClientSession> {
    let raw = fs::read_to_string(session_cache_path(token_dir)).ok()?;
    let cached = serde_json::from_str::<CachedClientSession>(&raw).ok()?;
    if cached.access_token.trim().is_empty() {
        return None;
    }
    Some(cached)
}

/// 删除 `<token_dir>/session.json` 本地缓存（文件不存在时视为成功）。
pub fn clear_cached_session(token_dir: &Path) -> CoreResult<()> {
    let target = session_cache_path(token_dir);
    match fs::remove_file(target) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(CoreError::Io(err)),
    }
}

#[derive(Debug, Deserialize)]
struct ApiErrorBody {
    code: Option<ErrorCode>,
    message: Option<String>,
}

#[derive(Debug, Serialize)]
struct EmailCodeRequest<'a> {
    email: &'a str,
}

#[derive(Debug, Deserialize)]
struct EmailCodeResponse {
    cooldown_secs: u64,
    expires_in_secs: u64,
}

#[derive(Debug, Serialize)]
struct RegisterRequest<'a> {
    email: &'a str,
    password: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    display_name: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    device: Option<&'a ClientDeviceInfo>,
}

#[derive(Debug, Serialize)]
struct LoginRequest<'a> {
    email: &'a str,
    password: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    client_label: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    device: Option<&'a ClientDeviceInfo>,
}

#[derive(Debug, Deserialize)]
struct AuthResponse {
    access_token: String,
    user: UserProfile,
}

#[derive(Debug, Deserialize)]
struct MeResponse {
    user: UserProfile,
}

#[derive(Debug, Deserialize)]
struct DevicesResponse {
    hosts: Vec<HostSummary>,
    #[serde(default)]
    client_devices: Vec<ClientDeviceSummary>,
    #[serde(default)]
    active_host_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct IceServersResponse {
    ice_servers: Vec<IceServerConfig>,
}

#[derive(Debug, Serialize)]
struct PasswordResetConfirmRequest<'a> {
    email: &'a str,
    code: &'a str,
    new_password: &'a str,
}

#[derive(Debug, Deserialize)]
struct OkResponse {
    #[allow(dead_code)]
    ok: bool,
}

/// Telekin 账号认证与设备管理异步 HTTP REST 客户端。
#[derive(Debug, Clone)]
pub struct AuthHttpClient {
    base_url: String,
    http: Client,
}

fn is_loopback_http_base(base_url: &str) -> bool {
    let lower = base_url.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("http://")
        .or_else(|| lower.strip_prefix("https://"))
        .unwrap_or("");
    for host in ["127.0.0.1", "localhost", "[::1]"] {
        if let Some(after) = rest.strip_prefix(host)
            && (after.is_empty() || after.starts_with(':') || after.starts_with('/'))
        {
            return true;
        }
    }
    false
}

impl AuthHttpClient {
    /// 从任意 `http(s)://` 或 `ws(s)://` 服务端地址构建 HTTP 客户端。
    pub fn new(server_url: impl AsRef<str>) -> CoreResult<Self> {
        let base_url = signaling_url_to_http_base(server_url.as_ref())?;
        let mut builder = Client::builder().timeout(Duration::from_millis(AUTH_REQUEST_TIMEOUT_MS));
        if is_loopback_http_base(&base_url) {
            builder = builder.no_proxy();
        }
        let http = builder
            .build()
            .map_err(|err| CoreError::Network(format!("初始化 HTTP 客户端失败: {err}")))?;
        Ok(Self { base_url, http })
    }

    /// 返回规范化后的 HTTP(S) 基础地址。
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// 申请发送 6 位注册邮箱验证码 (`POST /api/auth/register/code`)。
    pub async fn request_register_code(&self, email: &str) -> CoreResult<EmailCodeResult> {
        let resp: EmailCodeResponse = self
            .send_json(
                Method::POST,
                "/api/auth/register/code",
                None,
                Some(&EmailCodeRequest {
                    email: email.trim(),
                }),
                Duration::from_millis(AUTH_REQUEST_TIMEOUT_MS),
            )
            .await?;
        Ok(EmailCodeResult {
            cooldown_secs: resp.cooldown_secs,
            expires_in_secs: resp.expires_in_secs,
        })
    }

    /// 注册新账号并返回令牌与资料 (`POST /api/auth/register`)。
    pub async fn register(
        &self,
        email: &str,
        password: &str,
        display_name: Option<&str>,
        code: Option<&str>,
        device: Option<&ClientDeviceInfo>,
    ) -> CoreResult<AuthSession> {
        let display_name = display_name.map(str::trim).filter(|s| !s.is_empty());
        let code = code.map(str::trim).filter(|s| !s.is_empty());
        let resp: AuthResponse = self
            .send_json(
                Method::POST,
                "/api/auth/register",
                None,
                Some(&RegisterRequest {
                    email: email.trim(),
                    password,
                    display_name,
                    code,
                    device,
                }),
                Duration::from_millis(AUTH_REQUEST_TIMEOUT_MS),
            )
            .await?;
        Ok(AuthSession {
            access_token: resp.access_token,
            user: resp.user,
        })
    }

    /// 邮箱密码登录已有账号 (`POST /api/auth/login`)。
    pub async fn login(
        &self,
        email: &str,
        password: &str,
        client_label: Option<&str>,
        device: Option<&ClientDeviceInfo>,
    ) -> CoreResult<AuthSession> {
        let client_label = client_label.map(str::trim).filter(|s| !s.is_empty());
        let resp: AuthResponse = self
            .send_json(
                Method::POST,
                "/api/auth/login",
                None,
                Some(&LoginRequest {
                    email: email.trim(),
                    password,
                    client_label,
                    device,
                }),
                Duration::from_millis(AUTH_REQUEST_TIMEOUT_MS),
            )
            .await?;
        Ok(AuthSession {
            access_token: resp.access_token,
            user: resp.user,
        })
    }

    /// 使用 Bearer Token 校验并获取当前账号资料 (`GET /api/auth/me`)。
    pub async fn fetch_current_user(&self, token: &str) -> CoreResult<UserProfile> {
        let resp: MeResponse = self
            .send_json(
                Method::GET,
                "/api/auth/me",
                Some(token),
                Option::<&()>::None,
                Duration::from_millis(AUTH_REQUEST_TIMEOUT_MS),
            )
            .await?;
        Ok(resp.user)
    }

    /// 吊销当前 Bearer Token (`POST /api/auth/logout`)；若网络断开或令牌已失效仍返回 `Ok(())` 以便本地注销。
    pub async fn logout(&self, token: &str) -> CoreResult<()> {
        let url = format!("{}/api/auth/logout", self.base_url);
        let result = self
            .http
            .post(url)
            .bearer_auth(token)
            .timeout(Duration::from_millis(LOGOUT_REQUEST_TIMEOUT_MS))
            .send()
            .await;
        match result {
            Ok(resp) if resp.status().is_success() || resp.status() == StatusCode::UNAUTHORIZED => {
                Ok(())
            }
            Ok(resp) => Err(parse_error_response(resp).await),
            Err(_) => Ok(()),
        }
    }

    /// 通过 HTTP 拉取当前账号名下的所有绑定设备与在线状态 (`GET /api/devices`)。
    pub async fn list_devices_http(&self, token: &str) -> CoreResult<DevicesList> {
        let resp: DevicesResponse = self
            .send_json(
                Method::GET,
                "/api/devices",
                Some(token),
                Option::<&()>::None,
                Duration::from_millis(AUTH_REQUEST_TIMEOUT_MS),
            )
            .await?;
        Ok(DevicesList {
            hosts: resp.hosts,
            client_devices: resp.client_devices,
            active_host_id: resp.active_host_id,
        })
    }

    /// 解绑当前账号名下指定 `host_id` 的设备 (`DELETE /api/devices/{host_id}`)。
    pub async fn unbind_device(&self, token: &str, host_id: &str) -> CoreResult<()> {
        let encoded = encode_path_segment(host_id.trim());
        let path = format!("/api/devices/{encoded}");
        let _: OkResponse = self
            .send_json(
                Method::DELETE,
                &path,
                Some(token),
                Option::<&()>::None,
                Duration::from_millis(AUTH_REQUEST_TIMEOUT_MS),
            )
            .await?;
        Ok(())
    }

    /// 申请发送 6 位密码重置邮箱验证码 (`POST /api/auth/password-reset/request`)。
    pub async fn request_password_reset(&self, email: &str) -> CoreResult<EmailCodeResult> {
        let resp: EmailCodeResponse = self
            .send_json(
                Method::POST,
                "/api/auth/password-reset/request",
                None,
                Some(&EmailCodeRequest {
                    email: email.trim(),
                }),
                Duration::from_millis(PASSWORD_RESET_TIMEOUT_MS),
            )
            .await?;
        Ok(EmailCodeResult {
            cooldown_secs: resp.cooldown_secs,
            expires_in_secs: resp.expires_in_secs,
        })
    }

    /// 提交 6 位验证码与新密码完成密码重置 (`POST /api/auth/password-reset/confirm`)。
    pub async fn confirm_password_reset(
        &self,
        email: &str,
        code: &str,
        new_password: &str,
    ) -> CoreResult<()> {
        let _: OkResponse = self
            .send_json(
                Method::POST,
                "/api/auth/password-reset/confirm",
                None,
                Some(&PasswordResetConfirmRequest {
                    email: email.trim(),
                    code: code.trim(),
                    new_password,
                }),
                Duration::from_millis(AUTH_REQUEST_TIMEOUT_MS),
            )
            .await?;
        Ok(())
    }

    /// 获取当前服务端配置的 ICE (STUN/TURN) 列表 (`GET /api/ice-servers`)。
    pub async fn fetch_ice_servers(&self, token: &str) -> CoreResult<Vec<IceServerConfig>> {
        let resp: IceServersResponse = self
            .send_json(
                Method::GET,
                "/api/ice-servers",
                Some(token),
                Option::<&()>::None,
                Duration::from_millis(AUTH_REQUEST_TIMEOUT_MS),
            )
            .await?;
        Ok(resp.ice_servers)
    }

    async fn send_json<B, T>(
        &self,
        method: Method,
        path: &str,
        bearer_token: Option<&str>,
        body: Option<&B>,
        timeout: Duration,
    ) -> CoreResult<T>
    where
        B: Serialize + ?Sized,
        T: for<'de> Deserialize<'de>,
    {
        let url = format!("{}{}", self.base_url, path);
        let mut req = self.http.request(method, &url).timeout(timeout);
        if let Some(token) = bearer_token {
            req = req.bearer_auth(token);
        }
        if let Some(payload) = body {
            req = req.json(payload);
        }
        let resp = req.send().await.map_err(|err| {
            if err.is_timeout() {
                CoreError::Network(format!(
                    "请求 {} 超时（{} 秒）",
                    self.base_url,
                    timeout.as_secs().max(1)
                ))
            } else {
                CoreError::Network(format!("无法连接至 {}: {err}", self.base_url))
            }
        })?;

        if !resp.status().is_success() {
            return Err(parse_error_response(resp).await);
        }

        resp.json::<T>()
            .await
            .map_err(|err| CoreError::Protocol(format!("解析服务端响应 JSON 失败: {err}")))
    }
}

async fn parse_error_response(resp: Response) -> CoreError {
    let status = resp.status();
    if let Ok(body) = resp.json::<ApiErrorBody>().await {
        let message = body
            .message
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| format!("请求失败（HTTP {}）", status.as_u16()));
        if let Some(code) = body.code {
            return CoreError::auth(Some(code), message);
        }
        return CoreError::auth(None, message);
    }
    let code = if status == StatusCode::UNAUTHORIZED {
        Some(ErrorCode::AuthRequired)
    } else if status == StatusCode::TOO_MANY_REQUESTS {
        Some(ErrorCode::RateLimited)
    } else {
        Some(ErrorCode::InternalError)
    };
    CoreError::auth(code, format!("请求失败（HTTP {}）", status.as_u16()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_between_ws_and_http_urls() {
        assert_eq!(
            signaling_url_to_http_base("wss://remote.example.com/ws").unwrap(),
            "https://remote.example.com"
        );
        assert_eq!(
            signaling_url_to_http_base("ws://127.0.0.1:8080/ws/").unwrap(),
            "http://127.0.0.1:8080"
        );
        assert_eq!(
            signaling_url_to_http_base("https://remote.example.com/").unwrap(),
            "https://remote.example.com"
        );
        assert_eq!(
            signaling_url_to_http_base("http://192.168.1.5:9000").unwrap(),
            "http://192.168.1.5:9000"
        );
        assert!(signaling_url_to_http_base("ftp://example.com").is_err());
        assert!(signaling_url_to_http_base("   ").is_err());

        assert_eq!(
            http_base_to_signaling_ws("https://remote.example.com").unwrap(),
            "wss://remote.example.com/ws"
        );
        assert_eq!(
            http_base_to_signaling_ws("http://127.0.0.1:8080/").unwrap(),
            "ws://127.0.0.1:8080/ws"
        );
        assert_eq!(
            http_base_to_signaling_ws("wss://remote.example.com/ws").unwrap(),
            "wss://remote.example.com/ws"
        );
        assert_eq!(
            http_base_to_signaling_ws("ws://127.0.0.1:8080").unwrap(),
            "ws://127.0.0.1:8080/ws"
        );
    }

    #[test]
    fn persists_loads_and_clears_cached_session() {
        let dir = std::env::temp_dir().join(format!("telekin-core-cache-{}", uuid::Uuid::new_v4()));
        let session = CachedClientSession {
            base_url: "https://remote.example.com".into(),
            access_token: "tok-123".into(),
            user: UserProfile {
                user_id: "u1".into(),
                email: "alice@example.com".into(),
                display_name: "Alice".into(),
                created_at_ms: 1_700_000_000_000,
            },
        };
        assert!(load_cached_session(&dir).is_none());
        save_cached_session(&dir, &session).expect("save");
        assert_eq!(load_cached_session(&dir), Some(session));
        clear_cached_session(&dir).expect("clear");
        assert!(load_cached_session(&dir).is_none());
        clear_cached_session(&dir).expect("idempotent clear");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn encodes_path_segment_safely() {
        assert_eq!(encode_path_segment("office-pc_01"), "office-pc_01");
        assert_eq!(encode_path_segment("a/b c"), "a%2Fb%20c");
    }
}
