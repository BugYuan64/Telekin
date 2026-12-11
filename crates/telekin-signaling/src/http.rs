//! HTTP REST 账号鉴权、设备管理与静态前端托管模块。
//!
//! 使用 Axum 和 Serde 接收 REST 请求并统一映射协议错误，通过 `SignalingState` 调用账号仓储和设备注册表。
//! 健康检查、注册和登录公开，其余 REST 接口要求有效 Bearer Token。WebSocket 认证由连接处理模块负责。
//! 配置了存在的静态目录时，通过 tower-http 同端口托管网页控制端。

use std::path::PathBuf;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use telekin_protocol::{
    ClientDeviceInfo, ClientDeviceSummary, ErrorCode, HostSummary, IceServerConfig,
    PROTOCOL_VERSION, UserProfile,
};
use tower_http::cors::{Any, CorsLayer};
use tower_http::services::{ServeDir, ServeFile};
use tower_http::trace::TraceLayer;

use crate::accounts::{
    PASSWORD_RESET_COOLDOWN_SECS, PASSWORD_RESET_TTL_SECS, REGISTER_CODE_COOLDOWN_SECS,
    REGISTER_CODE_TTL_SECS,
};
use crate::registry::SignalingState;
use crate::ws::ws_handler;
use tracing::{error, info};

#[derive(Debug, Serialize)]
struct HealthResponse {
    status: &'static str,
    protocol_version: u32,
    online_hosts: usize,
    storage: &'static str,
    password_reset_enabled: bool,
    register_verification_required: bool,
}

#[derive(Debug, Serialize)]
struct ApiErrorBody {
    code: ErrorCode,
    message: String,
}

#[derive(Debug, Deserialize)]
struct RegisterRequest {
    email: String,
    password: String,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    device: Option<ClientDeviceInfo>,
}

#[derive(Debug, Deserialize)]
struct LoginRequest {
    email: String,
    password: String,
    #[serde(default)]
    client_label: Option<String>,
    #[serde(default)]
    device: Option<ClientDeviceInfo>,
}

#[derive(Debug, Serialize)]
struct AuthResponse {
    access_token: String,
    user: UserProfile,
}

#[derive(Debug, Serialize)]
struct MeResponse {
    user: UserProfile,
}

#[derive(Debug, Serialize)]
struct DevicesResponse {
    hosts: Vec<HostSummary>,
    client_devices: Vec<ClientDeviceSummary>,
    active_host_id: Option<String>,
}

#[derive(Debug, Serialize)]
struct IceServersResponse {
    ice_servers: Vec<IceServerConfig>,
}

#[derive(Debug, Serialize)]
struct OkResponse {
    ok: bool,
}

#[derive(Debug, Deserialize)]
struct EmailCodeRequest {
    email: String,
}

#[derive(Debug, Serialize)]
struct EmailCodeResponse {
    ok: bool,
    cooldown_secs: u64,
    expires_in_secs: u64,
}

#[derive(Debug, Deserialize)]
struct PasswordResetConfirmBody {
    email: String,
    code: String,
    new_password: String,
}

/// 注册 REST 与 WebSocket 路由、共享状态和 CORS，并按配置启用静态目录与首页回退。
pub fn build_router(state: SignalingState, static_dir: Option<PathBuf>) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([Method::GET, Method::POST, Method::DELETE, Method::OPTIONS])
        .allow_headers([header::CONTENT_TYPE, header::AUTHORIZATION, header::ACCEPT]);

    let router = Router::new()
        .route("/api/health", get(health_handler))
        .route("/api/auth/register", post(register_handler))
        .route("/api/auth/register/code", post(register_code_handler))
        .route("/api/auth/login", post(login_handler))
        .route(
            "/api/auth/password-reset/request",
            post(password_reset_request_handler),
        )
        .route(
            "/api/auth/password-reset/confirm",
            post(password_reset_confirm_handler),
        )
        .route("/api/auth/logout", post(logout_handler))
        .route("/api/auth/me", get(me_handler))
        .route("/api/devices", get(devices_handler))
        .route("/api/devices/{host_id}", delete(unbind_device_handler))
        .route("/api/ice-servers", get(ice_servers_handler))
        .route("/ws", get(ws_handler))
        .with_state(state)
        .layer(cors)
        .layer(TraceLayer::new_for_http());

    if let Some(dir) = static_dir.filter(|p| p.exists()) {
        let index_file = dir.join("index.html");
        let serve = ServeDir::new(dir).not_found_service(ServeFile::new(index_file));
        router.fallback_service(serve)
    } else {
        router
    }
}

/// 将协议错误码映射为 HTTP 状态码，并在 JSON 响应中保留业务错误。
fn error_response(code: ErrorCode, message: String) -> Response {
    let status = match code {
        ErrorCode::InvalidPayload
        | ErrorCode::InvalidEmail
        | ErrorCode::InvalidPassword
        | ErrorCode::InvalidHostId => StatusCode::BAD_REQUEST,
        ErrorCode::AuthRequired | ErrorCode::AuthFailed => StatusCode::UNAUTHORIZED,
        ErrorCode::Unauthorized => StatusCode::FORBIDDEN,
        ErrorCode::HostNotFound | ErrorCode::SessionNotFound => StatusCode::NOT_FOUND,
        ErrorCode::EmailAlreadyExists
        | ErrorCode::HostIdTaken
        | ErrorCode::AlreadyControlling
        | ErrorCode::HostBusy => StatusCode::CONFLICT,
        ErrorCode::RateLimited => StatusCode::TOO_MANY_REQUESTS,
        ErrorCode::InternalError => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (status, Json(ApiErrorBody { code, message })).into_response()
}

/// 从 Authorization 请求头提取非空 Bearer Token，接受 `Bearer` 和 `bearer` 前缀。
fn extract_bearer_token(headers: &HeaderMap) -> Option<&str> {
    let raw = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let trimmed = raw.trim();
    trimmed
        .strip_prefix("Bearer ")
        .or_else(|| trimmed.strip_prefix("bearer "))
        .map(str::trim)
        .filter(|t| !t.is_empty())
}

/// 验证请求的 Bearer Token，返回账号资料和原令牌，缺失或失效时返回 HTTP 401。
async fn require_auth(
    state: &SignalingState,
    headers: &HeaderMap,
) -> Result<(UserProfile, String), Response> {
    let Some(token) = extract_bearer_token(headers) else {
        return Err(error_response(
            ErrorCode::AuthRequired,
            "缺少有效的登录令牌，请先登录".to_string(),
        ));
    };
    let Some(user) = state.accounts().verify_token(token).await else {
        return Err(error_response(
            ErrorCode::AuthRequired,
            "登录令牌无效或已过期，请重新登录".to_string(),
        ));
    };
    Ok((user, token.to_string()))
}

/// 公开返回服务状态、协议版本和在线设备总数。
async fn health_handler(State(state): State<SignalingState>) -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok",
        protocol_version: PROTOCOL_VERSION,
        online_hosts: state.total_online_hosts().await,
        storage: state.storage_backend(),
        password_reset_enabled: state.mailer().is_some(),
        register_verification_required: state.mailer().is_some(),
    })
}

/// 接收邮箱、密码和可选昵称，创建账号后以 HTTP 201 返回资料和令牌。
/// 邮箱冲突映射为 HTTP 409。
async fn register_handler(
    State(state): State<SignalingState>,
    Json(req): Json<RegisterRequest>,
) -> Response {
    let accounts = state.accounts();
    let display_name = req.display_name.as_deref();
    let code = req
        .code
        .as_deref()
        .map(str::trim)
        .filter(|code| !code.is_empty());
    let result = if let Some(code) = code {
        accounts
            .register_with_verification(
                &req.email,
                &req.password,
                display_name,
                code,
                "web-register",
            )
            .await
    } else if state.mailer().is_some() {
        return error_response(
            ErrorCode::InvalidPayload,
            "请输入 6 位数字注册验证码".to_string(),
        );
    } else {
        accounts
            .register(&req.email, &req.password, display_name, "web-register")
            .await
    };
    match result {
        Ok((user, access_token)) => {
            if let Some(device) = req.device {
                state.bind_http_client_device(&user.user_id, &device).await;
            }
            (
                StatusCode::CREATED,
                Json(AuthResponse { access_token, user }),
            )
                .into_response()
        }
        Err((code, msg)) => error_response(code, msg),
    }
}

/// 使用邮箱、密码和可选客户端标签登录，成功后返回资料和新令牌。
/// 凭据不匹配返回 HTTP 401，邮箱失败次数达到滑动窗口阈值时返回 HTTP 429。
async fn login_handler(
    State(state): State<SignalingState>,
    Json(req): Json<LoginRequest>,
) -> Response {
    let label = req.client_label.as_deref().unwrap_or("web-login");
    match state
        .accounts()
        .login(&req.email, &req.password, label)
        .await
    {
        Ok((user, access_token)) => {
            if let Some(device) = req.device {
                state.bind_http_client_device(&user.user_id, &device).await;
            }
            (StatusCode::OK, Json(AuthResponse { access_token, user })).into_response()
        }
        Err((code, msg)) => error_response(code, msg),
    }
}

/// 为尚未注册的邮箱生成并发送 6 位注册验证码。
async fn register_code_handler(
    State(state): State<SignalingState>,
    Json(req): Json<EmailCodeRequest>,
) -> Response {
    let Some(mailer) = state.mailer() else {
        return error_response(
            ErrorCode::InternalError,
            "服务端尚未配置邮件发送服务，暂不支持发送注册验证码".to_string(),
        );
    };
    let (email, code) = match state
        .accounts()
        .prepare_register_verification(&req.email)
        .await
    {
        Ok(prepared) => prepared,
        Err((code, msg)) => return error_response(code, msg),
    };
    if let Err(err) = mailer
        .send_register_verification_code(&email, &code, REGISTER_CODE_TTL_SECS / 60)
        .await
    {
        state
            .accounts()
            .rollback_failed_register_email(&email, &code)
            .await;
        error!(email = %email, error = %err, "发送注册验证码邮件失败");
        return error_response(
            ErrorCode::InternalError,
            "验证码邮件发送失败，请稍后重试或检查服务端邮件配置".to_string(),
        );
    }
    Json(EmailCodeResponse {
        ok: true,
        cooldown_secs: REGISTER_CODE_COOLDOWN_SECS,
        expires_in_secs: REGISTER_CODE_TTL_SECS,
    })
    .into_response()
}

/// 生成 6 位密码重置验证码并通过配置的邮件服务发送到目标邮箱。
async fn password_reset_request_handler(
    State(state): State<SignalingState>,
    Json(req): Json<EmailCodeRequest>,
) -> Response {
    let Some(mailer) = state.mailer() else {
        return error_response(
            ErrorCode::InternalError,
            "服务端尚未配置邮件发送服务，暂不支持邮箱找回密码".to_string(),
        );
    };

    let prepared = match state.accounts().prepare_password_reset(&req.email).await {
        Ok(val) => val,
        Err((code, msg)) => return error_response(code, msg),
    };

    if let Some((normalized_email, code)) = prepared {
        let ttl_mins = (PASSWORD_RESET_TTL_SECS / 60).max(1);
        if let Err(err) = mailer
            .send_password_reset_code(&normalized_email, &code, ttl_mins)
            .await
        {
            state
                .accounts()
                .rollback_password_reset(&normalized_email)
                .await;
            error!(email = %normalized_email, error = %err, "发送密码重置验证码邮件失败");
            return error_response(
                ErrorCode::InternalError,
                "验证码邮件发送失败，请稍后重试或检查服务端邮件配置".to_string(),
            );
        }
        info!(email = %normalized_email, "密码重置验证码邮件已发送");
    }

    (
        StatusCode::OK,
        Json(EmailCodeResponse {
            ok: true,
            cooldown_secs: PASSWORD_RESET_COOLDOWN_SECS,
            expires_in_secs: PASSWORD_RESET_TTL_SECS,
        }),
    )
        .into_response()
}

/// 校验 6 位邮箱验证码并重置登录密码，成功后吊销该账号全部历史会话令牌。
async fn password_reset_confirm_handler(
    State(state): State<SignalingState>,
    Json(req): Json<PasswordResetConfirmBody>,
) -> Response {
    match state
        .accounts()
        .confirm_password_reset(&req.email, &req.code, &req.new_password)
        .await
    {
        Ok(()) => (StatusCode::OK, Json(OkResponse { ok: true })).into_response(),
        Err((code, msg)) => error_response(code, msg),
    }
}

/// 验证并吊销当前请求的令牌，持久化失败时返回 HTTP 500。
async fn logout_handler(State(state): State<SignalingState>, headers: HeaderMap) -> Response {
    let (_, token) = match require_auth(&state, &headers).await {
        Ok(res) => res,
        Err(resp) => return resp,
    };
    match state.accounts().revoke_token(&token).await {
        Ok(()) => (StatusCode::OK, Json(OkResponse { ok: true })).into_response(),
        Err((code, msg)) => error_response(code, msg),
    }
}

/// 返回当前 Bearer Token 对应的账号资料，认证失败时返回 HTTP 401。
async fn me_handler(State(state): State<SignalingState>, headers: HeaderMap) -> Response {
    let (user, _) = match require_auth(&state, &headers).await {
        Ok(res) => res,
        Err(resp) => return resp,
    };
    (StatusCode::OK, Json(MeResponse { user })).into_response()
}

/// 返回当前账号的绑定设备、在线状态及当前被控设备 ID。
async fn devices_handler(State(state): State<SignalingState>, headers: HeaderMap) -> Response {
    let (user, _) = match require_auth(&state, &headers).await {
        Ok(res) => res,
        Err(resp) => return resp,
    };
    let (hosts, client_devices, active_host_id) = state.list_user_devices_full(&user.user_id).await;
    (
        StatusCode::OK,
        Json(DevicesResponse {
            hosts,
            client_devices,
            active_host_id,
        }),
    )
        .into_response()
}

/// 解绑当前账号内指定 ID 的设备，并清理其在线登记与活跃会话。
/// 当前账号下没有该绑定时返回 HTTP 404。
async fn unbind_device_handler(
    State(state): State<SignalingState>,
    headers: HeaderMap,
    Path(host_id): Path<String>,
) -> Response {
    let (user, _) = match require_auth(&state, &headers).await {
        Ok(res) => res,
        Err(resp) => return resp,
    };
    match state.unbind_user_device(&user.user_id, &host_id).await {
        Ok(true) => (StatusCode::OK, Json(OkResponse { ok: true })).into_response(),
        Ok(false) => error_response(
            ErrorCode::HostNotFound,
            "当前账号下未找到该设备".to_string(),
        ),
        Err((code, msg)) => error_response(code, msg),
    }
}

/// 验证 Bearer Token 后返回 ICE 配置，认证失败时返回 HTTP 401。
async fn ice_servers_handler(State(state): State<SignalingState>, headers: HeaderMap) -> Response {
    if let Err(resp) = require_auth(&state, &headers).await {
        return resp;
    }
    (
        StatusCode::OK,
        Json(IceServersResponse {
            ice_servers: state.ice_servers(),
        }),
    )
        .into_response()
}
