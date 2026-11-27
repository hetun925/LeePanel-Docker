//! JSON command endpoint. One route replaces the entire Tauri `invoke` IPC.

use std::sync::Arc;
use std::time::Instant;

use axum::extract::rejection::JsonRejection;
use axum::extract::{Json, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{auth, dispatch, AppState};

#[derive(Debug, Deserialize)]
pub struct InvokeRequest {
    pub command: String,
    #[serde(default)]
    pub args: Value,
}

pub async fn invoke(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    payload: Result<Json<InvokeRequest>, JsonRejection>,
) -> Response {
    let session = match auth::require_session(&state.auth, &headers) {
        Ok(session) => session,
        Err(response) => return response,
    };
    if let Err(response) = auth::require_csrf(&session, &headers) {
        return response;
    }
    if !auth::origin_allowed(&state.allowed_origins, &headers, state.trust_proxy) {
        return auth::json_error(
            StatusCode::FORBIDDEN,
            "来源校验失败 / Origin not allowed",
        );
    }
    let Json(request) = match payload {
        Ok(payload) => payload,
        Err(_) => {
            return auth::json_error(
                StatusCode::BAD_REQUEST,
                "请求格式错误：需要 {command, args} / Invalid invoke body",
            )
        }
    };

    let started = Instant::now();
    let result = dispatch::dispatch(&state.ctx, &request.command, request.args).await;
    let elapsed = started.elapsed();
    if elapsed.as_secs() >= 5 {
        log::info!(
            "command {} took {:.1}s (user={})",
            request.command,
            elapsed.as_secs_f64(),
            session.username
        );
    }
    match result {
        Ok(data) => Json(json!({ "ok": true, "data": data })).into_response(),
        Err(error) => {
            log::debug!("command {} failed: {}", request.command, error);
            (
                StatusCode::BAD_REQUEST,
                Json(json!({ "ok": false, "error": error })),
            )
                .into_response()
        }
    }
}
