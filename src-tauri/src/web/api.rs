//! JSON command endpoint. One route replaces the entire Tauri `invoke` IPC.

use std::sync::Arc;
use std::time::Instant;

use axum::extract::rejection::JsonRejection;
use axum::extract::{Json, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::{json, Value};

use super::sessions::{extract_arg_str, extract_arg_string_list};
use super::{auth, dispatch, AppState};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InvokeRequest {
    pub command: String,
    #[serde(default)]
    pub args: Value,
}

fn forbidden_session() -> Response {
    auth::json_error(
        StatusCode::FORBIDDEN,
        "无权访问该 SSH 会话或隧道 / Session or tunnel not owned by current login",
    )
}

pub async fn invoke(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    payload: Result<Json<super::mcp::UniqueJson>, JsonRejection>,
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
    let request: InvokeRequest = match payload.ok().and_then(|Json(value)| {
        // UniqueJson rejects duplicate fields before serde_json::Value can
        // silently discard them. Keep the error response independent of input.
        serde_json::from_value(value.0).ok()
    }) {
        Some(request) => request,
        None => {
            return auth::json_error(
                StatusCode::BAD_REQUEST,
                "请求格式错误：需要 {command, args} / Invalid invoke body",
            )
        }
    };

    let started = Instant::now();
    let owner = &session.token_hash;
    let map = request.args.as_object();

    // Enforce login-scoped SSH session and tunnel ownership BEFORE executing
    // any command.
    let result: Result<Value, String> = match request.command.as_str() {
        cmd if cmd.starts_with("ops_") => {
            super::ops::admin_call(&state.ctx, &session.username, cmd, request.args.clone()).await
        }
        "ssh_sessions_list" => {
            let list = state
                .web_sessions
                .list_live_for_owner(&state.ctx, &state.auth, owner)
                .await;
            serde_json::to_value(list).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_connect" => {
            let config = map
                .and_then(|m| m.get("config"))
                .cloned()
                .ok_or_else(|| "missing argument: config".to_string());
            match config {
                Ok(config) => state
                    .web_sessions
                    .connect_owned(&state.ctx, owner, config)
                    .await
                    .and_then(|sid| {
                        serde_json::to_value(sid).map_err(|e| format!("serialize result: {}", e))
                    }),
                Err(err) => Err(err),
            }
        }
        "ssh_disconnect" => {
            let Some(sid) = map.and_then(|m| extract_arg_str(m, "session_id", "sessionId")) else {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "ok": false, "error": "missing argument: sessionId" })),
                )
                    .into_response();
            };
            if !state.web_sessions.is_owned_by(&sid, owner) {
                return forbidden_session();
            }
            state
                .web_sessions
                .disconnect_owned(&state.ctx, owner, &sid)
                .await
                .map(|_| Value::Null)
        }
        "ssh_reconnect" => {
            let Some(sid) = map.and_then(|m| extract_arg_str(m, "session_id", "sessionId")) else {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "ok": false, "error": "missing argument: sessionId" })),
                )
                    .into_response();
            };
            if !state.web_sessions.is_owned_by(&sid, owner) {
                return forbidden_session();
            }
            state
                .web_sessions
                .reconnect_owned(&state.ctx, owner, &sid)
                .await
                .and_then(|new_sid| {
                    serde_json::to_value(new_sid).map_err(|e| format!("serialize result: {}", e))
                })
        }
        "ssh_confirm_host_key" | "ssh_submit_tfa_code" | "ssh_cancel_tfa_code" => {
            if let Some(sid) = map.and_then(|m| extract_arg_str(m, "session_id", "sessionId")) {
                if !state.web_sessions.is_owned_by(&sid, owner) {
                    return forbidden_session();
                }
            }
            dispatch::dispatch(&state.ctx, &request.command, request.args).await
        }
        cmd => {
            // Check sessionId ownership for any command targeting a session.
            if let Some(sid) = map.and_then(|m| extract_arg_str(m, "session_id", "sessionId")) {
                if !state.web_sessions.is_live_owned_by(&sid, owner) {
                    return forbidden_session();
                }
                if cmd == "ssh_resize" {
                    if let (Some(cols), Some(rows)) = (
                        map.and_then(|m| m.get("cols")).and_then(Value::as_u64),
                        map.and_then(|m| m.get("rows")).and_then(Value::as_u64),
                    ) {
                        state
                            .web_sessions
                            .update_pty_size(&sid, cols as u32, rows as u32);
                    }
                }
            }

            // Check tunnel ownership for tunnel commands taking tunnel_id / ids.
            match cmd {
                "tunnel_close" | "tunnel_delete" | "tunnel_get" | "tunnel_update_note" => {
                    if let Some(tid) =
                        map.and_then(|m| extract_arg_str(m, "tunnel_id", "tunnelId"))
                    {
                        if !state
                            .web_sessions
                            .can_access_tunnel(&state.ctx, &tid, owner)
                            .await
                        {
                            return forbidden_session();
                        }
                    }
                }
                "tunnel_close_batch" | "tunnel_delete_batch" => {
                    if let Some(m) = map {
                        for tid in extract_arg_string_list(m, "ids") {
                            if !state
                                .web_sessions
                                .can_access_tunnel(&state.ctx, &tid, owner)
                                .await
                            {
                                return forbidden_session();
                            }
                        }
                    }
                }
                _ => {}
            }

            let dispatched = dispatch::dispatch(&state.ctx, cmd, request.args.clone()).await;

            if let Ok(ref value) = dispatched {
                match cmd {
                    "tunnel_create" => {
                        if let Some(tid) = value.as_str() {
                            state.web_sessions.register_tunnel(tid.to_string(), owner);
                        }
                    }
                    "tunnel_restore" => {
                        if let Some(tid) =
                            map.and_then(|m| extract_arg_str(m, "tunnel_id", "tunnelId"))
                        {
                            state.web_sessions.register_tunnel(tid, owner);
                        }
                    }
                    "tunnel_restore_batch" => {
                        if let Some(m) = map {
                            for tid in extract_arg_string_list(m, "ids") {
                                state.web_sessions.register_tunnel(tid, owner);
                            }
                        }
                    }
                    "tunnel_delete" => {
                        if let Some(tid) =
                            map.and_then(|m| extract_arg_str(m, "tunnel_id", "tunnelId"))
                        {
                            state.web_sessions.remove_tunnel(&tid);
                        }
                    }
                    "tunnel_delete_batch" => {
                        if let Some(m) = map {
                            for tid in extract_arg_string_list(m, "ids") {
                                state.web_sessions.remove_tunnel(&tid);
                            }
                        }
                    }
                    _ => {}
                }
            }

            dispatched
        }
    };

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
