//! Headless web server (feature = `web`).
//!
//! The same `leepanel` core and all 200 non-desktop commands are served over
//! HTTP/WebSocket instead of Tauri IPC. The React frontend is unchanged; a
//! Vite alias swaps the `@tauri-apps/*` modules for browser shims.
//!
//! Endpoints:
//!
//! ```text
//! GET  /healthz                  unauthenticated liveness probe
//! POST /api/auth/login           admin login (rate limited)
//! GET  /api/auth/me              session + CSRF token
//! POST /api/auth/logout
//! POST /api/invoke               Tauri command dispatcher
//! GET  /api/ws                   event stream (WebSocket)
//! POST /api/transfer/upload      raw SFTP chunk upload
//! GET  /api/transfer/download    streamed SFTP download
//! GET  /api/transfer/db-backup   streamed MySQL backup download
//! POST /api/keys                 encrypted private-key upload
//! GET  /api/keys/{id}            read an uploaded key back as text
//! *                              static React build (SPA fallback)
//! ```

mod api;
pub mod auth;
mod dispatch;
#[cfg(test)]
mod integration_tests;
pub mod keys;
pub(crate) mod mcp;
pub(crate) mod ops;
pub(crate) mod ops_adapter;
pub mod sessions;
mod transfer;
mod ws;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{DefaultBodyLimit, Request};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::json;
use tokio::sync::Mutex as AsyncMutex;
use tower_http::compression::CompressionLayer;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::set_header::SetResponseHeaderLayer;

use crate::runtime::AppHandle;
use crate::ssh::SshManager;
use crate::tunnel::TunnelManager;
use crate::{DbPool, HostKeyPending, TfaCodePending, WebContext};

pub const MAX_CHUNK_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_KEY_BYTES: usize = 1024 * 1024;
pub const MAX_DB_IMPORT_BYTES: usize = 256 * 1024 * 1024;

pub struct AppState {
    pub ctx: WebContext,
    pub auth: Arc<auth::Auth>,
    pub web_sessions: Arc<sessions::WebSessionRegistry>,
    pub allowed_origins: Vec<String>,
    pub trust_proxy: bool,
    pub static_dir: PathBuf,
}

fn env_bool(name: &str) -> Option<bool> {
    let value = std::env::var(name).ok()?;
    let value = value.trim().to_ascii_lowercase();
    if value.is_empty() || value == "auto" {
        return None;
    }
    Some(matches!(value.as_str(), "1" | "true" | "yes" | "on"))
}

pub fn client_ip(headers: &HeaderMap, addr: SocketAddr, trust_proxy: bool) -> String {
    if trust_proxy {
        if let Some(value) = headers
            .get("x-forwarded-for")
            .and_then(|value| value.to_str().ok())
        {
            if let Some(first) = value.split(',').next().map(str::trim).filter(|v| !v.is_empty()) {
                return first.to_string();
            }
        }
    }
    addr.ip().to_string()
}

fn public_origin() -> Option<String> {
    std::env::var("LEEPANEL_PUBLIC_ORIGIN")
        .ok()
        .map(|value| value.trim().trim_end_matches('/').to_string())
        .filter(|value| !value.is_empty())
}

fn allowed_origins(public_origin: Option<&str>) -> Vec<String> {
    let mut origins: Vec<String> = std::env::var("LEEPANEL_ALLOWED_ORIGINS")
        .ok()
        .map(|raw| {
            raw.split(',')
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(|value| value.trim_end_matches('/').to_string())
                .collect()
        })
        .unwrap_or_default();
    if let Some(origin) = public_origin {
        if !origins.iter().any(|value| value.eq_ignore_ascii_case(origin)) {
            origins.push(origin.to_string());
        }
    }
    origins
}

/// Refuse to serve if any credential is still stored in plaintext. This is a
/// second line of defence after the two migrations: an old database may carry
/// a premature `done` marker that makes the migration skip rows.
fn verify_no_plaintext_credentials(db: &DbPool) -> Result<(), String> {
    let conn = db
        .lock()
        .map_err(|_| "database lock poisoned during credential verification")?;
    let pending: i64 = conn
        .query_row(
            "SELECT
                (SELECT COUNT(*) FROM connections
                  WHERE COALESCE(password, '') != '' OR COALESCE(passphrase, '') != '')
              + (SELECT COUNT(*) FROM db_credentials
                  WHERE COALESCE(password, '') NOT IN ('', 'vault:'))",
            [],
            |row| row.get(0),
        )
        .map_err(|e| format!("Failed to verify credential encryption: {}", e))?;
    if pending > 0 {
        return Err(format!(
            "检测到 {} 条凭据仍未加密，拒绝启动。请备份 /data 后重试，或检查 LEEPANEL_MASTER_KEY / master.key 是否匹配。",
            pending
        ));
    }
    Ok(())
}

pub fn run() -> Result<(), String> {
    let _ = env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("info,hyper=warn,axum=warn"),
    )
    .try_init();

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("Failed to create tokio runtime: {}", e))?;
    runtime.block_on(run_async())
}

async fn run_async() -> Result<(), String> {
    let data_dir = crate::db::db_dir();
    std::fs::create_dir_all(&data_dir)
        .map_err(|e| format!("Failed to create data dir {}: {}", data_dir.display(), e))?;

    crate::vault::init(&data_dir).map_err(|e| format!("Credential vault init failed: {}", e))?;
    mcp::init();

    let db: DbPool = Arc::new(
        crate::db::init_db().map_err(|e| format!("Database init failed: {}", e))?,
    );
    // Fail closed: if any pre-existing plaintext credential cannot be moved
    // into the vault, refuse to start rather than serve with plaintext at rest.
    let ssh_migrated = crate::db::migrate_credentials(&db).map_err(|e| {
        format!(
            "SSH 凭据迁移失败，拒绝以明文凭据启动：{}（请先备份 /data 并检查主密钥）",
            e
        )
    })?;
    if ssh_migrated > 0 {
        log::info!("Migrated {} SSH credentials into the vault", ssh_migrated);
    }
    let db_migrated = crate::db::migrate_db_credentials(&db).map_err(|e| {
        format!(
            "数据库凭据迁移失败，拒绝以明文凭据启动：{}（请先备份 /data 并检查主密钥）",
            e
        )
    })?;
    if db_migrated > 0 {
        log::info!("Encrypted {} saved database passwords", db_migrated);
    }
    verify_no_plaintext_credentials(&db)?;
    keys::cleanup_materialized_keys();

    let ssh_mgr = Arc::new(AsyncMutex::new(SshManager::new()));
    let tunnel_mgr = Arc::new(AsyncMutex::new(TunnelManager::new()));
    let host_key_pending: HostKeyPending =
        Arc::new(std::sync::Mutex::new(std::collections::HashMap::new()));
    let tfa_code_pending: TfaCodePending =
        Arc::new(std::sync::Mutex::new(std::collections::HashMap::new()));

    let app = AppHandle::new(
        db.clone(),
        ssh_mgr.clone(),
        tunnel_mgr.clone(),
        host_key_pending.clone(),
        tfa_code_pending.clone(),
    );
    let ctx = WebContext {
        db: db.clone(),
        ssh_mgr,
        tunnel_mgr,
        host_key_pending,
        tfa_code_pending,
        app,
        data_dir: data_dir.clone(),
    };

    ops::init(&ctx)?;
    let public_origin = public_origin();
    let cookie_secure = env_bool("LEEPANEL_COOKIE_SECURE").unwrap_or_else(|| {
        public_origin
            .as_deref()
            .map(|origin| origin.to_ascii_lowercase().starts_with("https://"))
            .unwrap_or(false)
    });
    let trust_proxy = env_bool("LEEPANEL_TRUST_PROXY").unwrap_or(false);
    if trust_proxy {
        log::warn!(
            "LEEPANEL_TRUST_PROXY=1: X-Forwarded-For is trusted for client IPs. Only enable this when the panel is reachable exclusively through a trusted reverse proxy."
        );
    }
    let allowed = allowed_origins(public_origin.as_deref());
    let auth = auth::init(db.clone(), cookie_secure)?;

    let static_dir = std::env::var("LEEPANEL_STATIC_DIR")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/app/dist"));
    let index_file = static_dir.join("index.html");
    if !index_file.exists() {
        log::warn!(
            "Frontend build not found at {} — serving a placeholder page",
            index_file.display()
        );
    }

    let web_sessions = Arc::new(sessions::WebSessionRegistry::new());
    sessions::spawn_reaper(ctx.clone(), auth.clone(), web_sessions.clone());

    let state = Arc::new(AppState {
        ctx,
        auth,
        web_sessions,
        allowed_origins: allowed,
        trust_proxy,
        static_dir: static_dir.clone(),
    });

    let app = build_router(state.clone(), cookie_secure);

    let bind = std::env::var("LEEPANEL_BIND")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| {
            let port = std::env::var("LEEPANEL_PORT")
                .ok()
                .and_then(|value| value.parse::<u16>().ok())
                .unwrap_or(8080);
            format!("0.0.0.0:{}", port)
        });
    let listener = tokio::net::TcpListener::bind(&bind)
        .await
        .map_err(|e| format!("Failed to bind {}: {}", bind, e))?;
    let local = listener
        .local_addr()
        .map(|addr| addr.to_string())
        .unwrap_or_else(|_| bind.clone());
    log::info!("LeePanel Web listening on http://{}", local);
    log::info!("Data directory: {}", data_dir.display());
    log::info!("Static directory: {}", static_dir.display());
    if !cookie_secure {
        log::warn!(
            "Session cookies are not marked Secure (HTTP mode). Put the panel behind HTTPS and set LEEPANEL_COOKIE_SECURE=1 or LEEPANEL_PUBLIC_ORIGIN=https://..."
        );
    }

    let state_for_shutdown = state.clone();
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await
    .map_err(|e| format!("HTTP server error: {}", e))?;

    log::info!("HTTP server stopped, closing SSH sessions");
    let manager = state_for_shutdown.ctx.ssh_mgr.lock().await;
    manager.shutdown_all().await;
    drop(manager);
    keys::cleanup_materialized_keys();
    Ok(())
}

pub(crate) fn build_router(state: Arc<AppState>, cookie_secure: bool) -> Router {
    let invoke_route = post(api::invoke).layer(DefaultBodyLimit::max(2 * 1024 * 1024));
    let mcp_route = post(mcp::handler).layer(DefaultBodyLimit::max(1024 * 1024));
    let key_route = post(transfer::upload_key).layer(DefaultBodyLimit::max(MAX_KEY_BYTES));
    let upload_route = post(transfer::upload_chunk).layer(DefaultBodyLimit::max(MAX_CHUNK_BYTES));
    let db_import_route =
        post(transfer::import_database).layer(DefaultBodyLimit::max(MAX_DB_IMPORT_BYTES));

    let api_router = Router::new()
        .route("/auth/login", post(auth::login))
        .route("/auth/logout", post(auth::logout))
        .route("/auth/me", get(auth::me))
        .route("/invoke", invoke_route)
        .route("/mcp", mcp_route)
        .route("/ws", get(ws::handler))
        .route("/transfer/upload", upload_route)
        .route("/transfer/download", get(transfer::download_file))
        .route("/transfer/db-backup", get(transfer::download_db_backup))
        .route("/transfer/db-import", db_import_route)
        .route("/keys", key_route)
        .route("/keys/{id}", get(transfer::get_key))
        .fallback(|| async {
            (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": "API endpoint not found" })),
            )
        })
        .layer(middleware::from_fn(no_store))
        .layer(middleware::from_fn(access_log))
        .with_state(state.clone());

    let mut app = Router::new()
        .route("/healthz", get(healthz))
        .nest("/api", api_router);

    let index_file = state.static_dir.join("index.html");
    if index_file.exists() {
        app = app.fallback_service(
            ServeDir::new(&state.static_dir).fallback(ServeFile::new(index_file)),
        );
    } else {
        app = app.fallback(missing_frontend);
    }

    let app = app
        .layer(middleware::from_fn(html_no_cache))
        .layer(CompressionLayer::new())
        .layer(SetResponseHeaderLayer::overriding(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::X_FRAME_OPTIONS,
            HeaderValue::from_static("DENY"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            HeaderName::from_static("referrer-policy"),
            HeaderValue::from_static("no-referrer"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            HeaderName::from_static("content-security-policy"),
            HeaderValue::from_static(
                "default-src 'self'; base-uri 'none'; object-src 'none'; frame-ancestors 'none'; \
                 script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; \
                 font-src 'self' data:; connect-src 'self' ws: wss:; form-action 'self'",
            ),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            HeaderName::from_static("permissions-policy"),
            HeaderValue::from_static("camera=(), microphone=(), geolocation=()"),
        ));

    if cookie_secure {
        app.layer(SetResponseHeaderLayer::overriding(
            header::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=31536000; includeSubDomains"),
        ))
    } else {
        app
    }
}

async fn healthz() -> impl IntoResponse {
    Json(json!({
        "status": "ok",
        "service": "leepanel-web",
        "version": env!("CARGO_PKG_VERSION"),
    }))
}

async fn missing_frontend() -> impl IntoResponse {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Html(
            "<!doctype html><html><head><meta charset=\"utf-8\"><title>LeePanel Web</title></head>\
             <body style=\"font-family:system-ui;background:#0d1117;color:#c9d1d9;padding:40px\">\
             <h1>LeePanel Web</h1><p>前端构建未找到。请先运行 <code>npm run build:web</code>，\
             并把 <code>dist/</code> 放到 <code>/app/dist</code>（或设置 LEEPANEL_STATIC_DIR）。</p>\
             <p>Frontend build not found. Run <code>npm run build:web</code> and mount it at \
             <code>/app/dist</code>, or set LEEPANEL_STATIC_DIR.</p></body></html>",
        ),
    )
}

async fn no_store(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

async fn html_no_cache(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let is_html = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.to_ascii_lowercase().contains("text/html"))
        .unwrap_or(false);
    if is_html {
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    }
    response
}

async fn access_log(request: Request, next: Next) -> Response {
    let method = request.method().clone();
    let path = request.uri().path().to_string();
    let started = std::time::Instant::now();
    let response = next.run(request).await;
    log::debug!(
        "{} {} -> {} ({:.0}ms)",
        method,
        path,
        response.status().as_u16(),
        started.elapsed().as_secs_f64() * 1000.0
    );
    response
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    log::info!("Shutdown signal received");
    // Allow in-flight requests a short grace period before the listener closes.
    tokio::time::sleep(Duration::from_millis(200)).await;
}
