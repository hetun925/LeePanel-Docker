//! WebSocket event stream.
//!
//! Replaces Tauri's `listen()` IPC. Authenticated browsers subscribe to the
//! same events the desktop UI receives (`ssh-output`, `upload-progress`,
//! `tfa-code-request`, ...), strictly filtered to the SSH sessions and tunnels
//! owned by the authenticated Web login. Terminal input still goes through
//! normal `POST /api/invoke` calls, exactly like the desktop command layer.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use serde_json::json;
use tokio::sync::broadcast::error::RecvError;

use super::sessions::should_forward_ws_event;
use super::{auth, AppState};

pub async fn handler(
    State(state): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    if !auth::origin_allowed(&state.allowed_origins, &headers, state.trust_proxy) {
        return auth::json_error(StatusCode::FORBIDDEN, "Origin not allowed");
    }
    let session = match auth::require_session(&state.auth, &headers) {
        Ok(session) => session,
        Err(response) => return response,
    };
    let token = auth::cookie_value(&headers, auth::SESSION_COOKIE).unwrap_or_default();
    if token.is_empty() {
        return auth::unauthorized();
    }
    log::info!(
        "WebSocket connected: user={} ip={}",
        session.username,
        addr.ip()
    );
    upgrade.on_upgrade(move |socket| {
        handle(
            socket,
            state,
            token,
            session.token_hash,
            session.username,
            addr,
        )
    })
}

struct WsConnectionGuard {
    state: Arc<AppState>,
    token_hash: String,
}

impl Drop for WsConnectionGuard {
    fn drop(&mut self) {
        self.state.web_sessions.ws_disconnected(&self.token_hash);
    }
}

async fn send_event(socket: &mut WebSocket, event: &str, payload: serde_json::Value) -> bool {
    let message = json!({ "event": event, "payload": payload }).to_string();
    socket.send(Message::Text(message.into())).await.is_ok()
}

async fn handle(
    mut socket: WebSocket,
    state: Arc<AppState>,
    token: String,
    token_hash: String,
    username: String,
    addr: SocketAddr,
) {
    state.web_sessions.ws_connected(&token_hash);
    let _ws_guard = WsConnectionGuard {
        state: state.clone(),
        token_hash: token_hash.clone(),
    };

    let mut events = state.ctx.app.subscribe();
    if !send_event(
        &mut socket,
        "web-connected",
        json!({
            "username": username,
            "version": env!("CARGO_PKG_VERSION"),
            "transport": "websocket",
        }),
    )
    .await
    {
        return;
    }

    let mut ping = tokio::time::interval(Duration::from_secs(60));
    ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut session_check = tokio::time::interval(Duration::from_secs(15));
    session_check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            incoming = socket.recv() => {
                match incoming {
                    None => break,
                    Some(Err(_)) => break,
                    Some(Ok(Message::Close(_))) => break,
                    Some(Ok(Message::Ping(payload))) => {
                        if socket.send(Message::Pong(payload)).await.is_err() { break; }
                    }
                    Some(Ok(Message::Text(text))) => {
                        if let Ok(value) = serde_json::from_str::<serde_json::Value>(text.as_str()) {
                            if value.get("type").and_then(|v| v.as_str()) == Some("ping") {
                                if !send_event(&mut socket, "web-pong", json!({})).await { break; }
                            }
                        }
                    }
                    Some(Ok(_)) => {}
                }
            }
            event = events.recv() => {
                match event {
                    Ok(value) => {
                        if !should_forward_ws_event(&state.web_sessions, &token_hash, &value) {
                            continue;
                        }
                        if socket.send(Message::Text(value.to_string().into())).await.is_err() {
                            break;
                        }
                    }
                    Err(RecvError::Lagged(dropped)) => {
                        if !send_event(&mut socket, "web-events-lagged", json!({ "dropped": dropped })).await {
                            break;
                        }
                    }
                    Err(RecvError::Closed) => break,
                }
            }
            _ = ping.tick() => {
                if socket.send(Message::Ping(Bytes::new())).await.is_err() {
                    break;
                }
            }
            _ = session_check.tick() => {
                if state.auth.find_session(&token).is_none() {
                    state.web_sessions.retire_owner(&state.ctx, &token_hash).await;
                    let _ = send_event(&mut socket, "web-session-expired", json!({})).await;
                    let _ = socket.send(Message::Close(None)).await;
                    break;
                }
            }
        }
    }
    log::info!("WebSocket disconnected: user={} ip={}", username, addr.ip());
}
