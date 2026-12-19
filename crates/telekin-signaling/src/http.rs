//! 信令服务 HTTP 路由（仅健康检查与 WebSocket 升级，无静态前端托管）。

use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::get;
use serde_json::json;

use crate::registry::SignalingState;
use crate::ws::ws_handler;

/// 构建 HTTP 路由。
pub fn build_router(state: SignalingState) -> Router {
    Router::new()
        .route("/api/health", get(health_handler))
        .route("/ws", get(ws_handler))
        .fallback(not_found_handler)
        .with_state(state)
}

async fn health_handler(State(state): State<SignalingState>) -> impl IntoResponse {
    let body = json!({
        "status": "ok",
        "service": "telekin-signaling",
        "protocol_version": telekin_protocol::PROTOCOL_VERSION,
        "online_hosts": state.online_host_count().await,
        "persistent_storage": false,
    });
    (StatusCode::OK, axum::Json(body))
}

async fn not_found_handler() -> impl IntoResponse {
    (
        StatusCode::NOT_FOUND,
        axum::Json(json!({ "error": "not_found" })),
    )
}
