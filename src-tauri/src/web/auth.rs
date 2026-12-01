//! Authentication, sessions and CSRF for the headless Web build.
//!
//! Security model:
//! - Admin password is stored as an Argon2id hash in SQLite. The
//!   `LEEPANEL_ADMIN_PASSWORD` / `_FILE` environment variable is only used to
//!   create the first admin and is never persisted in plaintext.
//! - Browser sessions use an opaque 256-bit token in an HttpOnly,
//!   SameSite=Strict cookie. Only the SHA-256 hash of the token is stored.
//! - Every state-changing request must carry the per-session CSRF token and
//!   pass an Origin check.
//! - Login attempts are rate limited per IP and per (IP, username).

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use argon2::password_hash::rand_core::OsRng;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use axum::extract::{ConnectInfo, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use rand::RngCore;
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::DbPool;

use super::AppState;

pub const SESSION_COOKIE: &str = "leepanel_session";
const SESSION_TTL_SECS: i64 = 7 * 24 * 3600;
const LOGIN_WINDOW: Duration = Duration::from_secs(15 * 60);
const MAX_ATTEMPTS_PER_IP: usize = 10;
const MAX_ATTEMPTS_PER_USER: usize = 5;
const MIN_ADMIN_PASSWORD_LEN: usize = 8;

pub struct Auth {
    pub db: DbPool,
    pub cookie_secure: bool,
    pub session_ttl_secs: i64,
    attempts: Mutex<HashMap<String, VecDeque<Instant>>>,
    dummy_hash: String,
}

#[derive(Debug, Clone)]
pub struct SessionRow {
    pub token_hash: String,
    pub username: String,
    pub csrf: String,
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn sha256_hex(value: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(value.as_bytes());
    hex::encode(hasher.finalize())
}

fn random_token() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, bytes)
}

fn hash_password(password: &str) -> Result<String, String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|e| format!("Failed to hash password: {}", e))
}

fn verify_password(hash: &str, password: &str) -> bool {
    PasswordHash::new(hash)
        .map(|parsed| {
            Argon2::default()
                .verify_password(password.as_bytes(), &parsed)
                .is_ok()
        })
        .unwrap_or(false)
}

fn env_flag(name: &str) -> bool {
    std::env::var(name)
        .ok()
        .map(|value| {
            matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
        .unwrap_or(false)
}

fn read_admin_password() -> Option<String> {
    if let Ok(path) = std::env::var("LEEPANEL_ADMIN_PASSWORD_FILE") {
        if !path.trim().is_empty() {
            match std::fs::read_to_string(path.trim()) {
                Ok(raw) => {
                    let value = raw.trim_end_matches(['\r', '\n']).to_string();
                    if !value.is_empty() {
                        return Some(value);
                    }
                }
                Err(e) => log::warn!("Failed to read LEEPANEL_ADMIN_PASSWORD_FILE: {}", e),
            }
        }
    }
    std::env::var("LEEPANEL_ADMIN_PASSWORD")
        .ok()
        .filter(|value| !value.is_empty())
}

pub fn init(db: DbPool, cookie_secure: bool) -> Result<Arc<Auth>, String> {
    init_inner(db, cookie_secure, None)
}

#[cfg(test)]
pub fn init_with_password(
    db: DbPool,
    cookie_secure: bool,
    initial_password: &str,
) -> Result<Arc<Auth>, String> {
    init_inner(db, cookie_secure, Some(initial_password))
}

fn init_inner(
    db: DbPool,
    cookie_secure: bool,
    password_override: Option<&str>,
) -> Result<Arc<Auth>, String> {
    let dummy_hash = hash_password(&random_token())?;
    let session_ttl_secs = std::env::var("LEEPANEL_SESSION_HOURS")
        .ok()
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|v| *v > 0)
        .map(|hours| hours * 3600)
        .unwrap_or(SESSION_TTL_SECS);

    {
        let conn = db
            .lock()
            .map_err(|_| "database lock poisoned during auth init")?;
        let _ = conn.busy_timeout(Duration::from_secs(5));
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS web_admin_users (
                 username TEXT PRIMARY KEY,
                 password_hash TEXT NOT NULL,
                 created_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS web_sessions (
                 token_hash TEXT PRIMARY KEY,
                 username TEXT NOT NULL,
                 csrf TEXT NOT NULL,
                 created_at INTEGER NOT NULL,
                 expires_at INTEGER NOT NULL,
                 last_seen INTEGER NOT NULL,
                 ip TEXT NOT NULL DEFAULT '',
                 user_agent TEXT NOT NULL DEFAULT ''
             );
             CREATE INDEX IF NOT EXISTS idx_web_sessions_expires ON web_sessions(expires_at);",
        )
        .map_err(|e| format!("Failed to initialize auth schema: {}", e))?;

        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM web_admin_users", [], |row| row.get(0))
            .map_err(|e| format!("Failed to inspect admin users: {}", e))?;

        if count == 0 {
            let password = password_override
                .map(str::to_string)
                .or_else(read_admin_password)
                .ok_or_else(|| {
                    "首次启动必须设置环境变量 LEEPANEL_ADMIN_PASSWORD（或 LEEPANEL_ADMIN_PASSWORD_FILE）。\
                     该密码只用于创建首个管理员，之后不会再次读取。"
                        .to_string()
                })?;
            if password.chars().count() < MIN_ADMIN_PASSWORD_LEN {
                return Err(format!(
                    "LEEPANEL_ADMIN_PASSWORD 至少需要 {} 个字符",
                    MIN_ADMIN_PASSWORD_LEN
                ));
            }
            if password.chars().count() < 12 {
                log::warn!("LEEPANEL_ADMIN_PASSWORD is shorter than 12 characters; consider a stronger password");
            }
            let username = std::env::var("LEEPANEL_ADMIN_USER")
                .ok()
                .filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| "admin".to_string());
            if username.len() > 64
                || !username
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            {
                return Err("LEEPANEL_ADMIN_USER may only contain [A-Za-z0-9._-] (max 64)".into());
            }
            let hash = hash_password(&password)?;
            conn.execute(
                "INSERT INTO web_admin_users (username, password_hash, created_at) VALUES (?1, ?2, ?3)",
                params![username, hash, now_secs()],
            )
            .map_err(|e| format!("Failed to create admin user: {}", e))?;
            log::info!("Created initial Web admin user `{}`", username);
        } else if env_flag("LEEPANEL_ADMIN_PASSWORD_FORCE_RESET") {
            // One-shot rotation: only when explicitly requested, otherwise the
            // environment password is never applied to an existing account.
            let password = read_admin_password().ok_or_else(|| {
                "LEEPANEL_ADMIN_PASSWORD_FORCE_RESET=1 需要同时设置 LEEPANEL_ADMIN_PASSWORD"
                    .to_string()
            })?;
            if password.chars().count() < MIN_ADMIN_PASSWORD_LEN {
                return Err(format!(
                    "新管理员密码至少需要 {} 个字符",
                    MIN_ADMIN_PASSWORD_LEN
                ));
            }
            let username = std::env::var("LEEPANEL_ADMIN_USER")
                .ok()
                .filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| "admin".to_string());
            let hash = hash_password(&password)?;
            let updated = conn
                .execute(
                    "UPDATE web_admin_users SET password_hash = ?1 WHERE username = ?2",
                    params![hash, username],
                )
                .map_err(|e| format!("Failed to reset admin password: {}", e))?;
            if updated == 0 {
                return Err(format!(
                    "LEEPANEL_ADMIN_USER `{}` 不存在，无法重置密码",
                    username
                ));
            }
            let _ = conn.execute("DELETE FROM web_sessions", []);
            log::warn!(
                "Admin password for `{}` was reset via LEEPANEL_ADMIN_PASSWORD_FORCE_RESET; all sessions were invalidated",
                username
            );
        } else if read_admin_password().is_some() {
            log::info!(
                "Admin user already exists; LEEPANEL_ADMIN_PASSWORD is ignored on subsequent starts"
            );
        }

        // Opportunistic cleanup of expired sessions.
        let _ = conn.execute(
            "DELETE FROM web_sessions WHERE expires_at <= ?1",
            params![now_secs()],
        );
    }

    Ok(Arc::new(Auth {
        db,
        cookie_secure,
        session_ttl_secs,
        attempts: Mutex::new(HashMap::new()),
        dummy_hash,
    }))
}

impl Auth {
    fn prune(&self, map: &mut HashMap<String, VecDeque<Instant>>) {
        let now = Instant::now();
        map.retain(|_, queue| {
            while let Some(front) = queue.front() {
                if now.duration_since(*front) > LOGIN_WINDOW {
                    queue.pop_front();
                } else {
                    break;
                }
            }
            !queue.is_empty()
        });
        if map.len() > 10_000 {
            map.clear();
        }
    }

    /// Check whether a login attempt is allowed. `Err(seconds)` means rate limited.
    pub fn check_rate(&self, ip: &str, username: &str) -> Result<(), u64> {
        let mut map = match self.attempts.lock() {
            Ok(map) => map,
            Err(_) => return Ok(()),
        };
        self.prune(&mut map);
        let now = Instant::now();
        for (key, limit) in [
            (format!("ip:{}", ip), MAX_ATTEMPTS_PER_IP),
            (format!("user:{}|{}", ip, username), MAX_ATTEMPTS_PER_USER),
        ] {
            if let Some(queue) = map.get(&key) {
                if queue.len() >= limit {
                    let oldest = *queue.front().unwrap_or(&now);
                    let wait = LOGIN_WINDOW
                        .checked_sub(now.duration_since(oldest))
                        .unwrap_or_default();
                    return Err(wait.as_secs().max(1));
                }
            }
        }
        Ok(())
    }

    pub fn record_failure(&self, ip: &str, username: &str) {
        if let Ok(mut map) = self.attempts.lock() {
            let now = Instant::now();
            for key in [format!("ip:{}", ip), format!("user:{}|{}", ip, username)] {
                map.entry(key).or_default().push_back(now);
            }
            self.prune(&mut map);
        }
    }

    fn clear_failures(&self, ip: &str, username: &str) {
        if let Ok(mut map) = self.attempts.lock() {
            map.remove(&format!("ip:{}", ip));
            map.remove(&format!("user:{}|{}", ip, username));
        }
    }

    pub fn username_exists(&self, username: &str) -> bool {
        self.db
            .lock()
            .ok()
            .and_then(|conn| {
                conn.query_row(
                    "SELECT 1 FROM web_admin_users WHERE username = ?1",
                    params![username],
                    |_| Ok(()),
                )
                .optional()
                .ok()
                .flatten()
            })
            .is_some()
    }

    pub fn password_hash(&self, username: &str) -> Option<String> {
        self.db
            .lock()
            .ok()
            .and_then(|conn| {
                conn.query_row(
                    "SELECT password_hash FROM web_admin_users WHERE username = ?1",
                    params![username],
                    |row| row.get::<_, String>(0),
                )
                .optional()
                .ok()
                .flatten()
            })
    }

    pub fn verify(&self, username: &str, password: &str) -> bool {
        match self.password_hash(username) {
            Some(hash) => verify_password(&hash, password),
            None => {
                // Equalize timing for unknown users.
                let _ = verify_password(&self.dummy_hash, password);
                false
            }
        }
    }

    pub fn create_session(&self, username: &str, ip: &str, user_agent: &str) -> Result<(String, String), String> {
        let token = random_token();
        let csrf = random_token();
        let token_hash = sha256_hex(&token);
        let now = now_secs();
        let expires = now + self.session_ttl_secs;
        let ua: String = user_agent.chars().take(200).collect();
        let conn = self.db.lock().map_err(|_| "database lock poisoned")?;
        let _ = conn.execute(
            "DELETE FROM web_sessions WHERE expires_at <= ?1",
            params![now],
        );
        conn.execute(
            "INSERT INTO web_sessions (token_hash, username, csrf, created_at, expires_at, last_seen, ip, user_agent)
             VALUES (?1, ?2, ?3, ?4, ?5, ?4, ?6, ?7)",
            params![token_hash, username, csrf, now, expires, ip, ua],
        )
        .map_err(|e| format!("Failed to create session: {}", e))?;
        Ok((token, csrf))
    }

    fn session_token_from_headers(headers: &HeaderMap) -> Option<String> {
        cookie_value(headers, SESSION_COOKIE)
    }

    pub fn find_session(&self, token: &str) -> Option<SessionRow> {
        let token_hash = sha256_hex(token);
        let now = now_secs();
        let conn = self.db.lock().ok()?;
        let row: Option<(String, String, i64, i64)> = conn
            .query_row(
                "SELECT username, csrf, expires_at, last_seen FROM web_sessions WHERE token_hash = ?1",
                params![token_hash],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()
            .ok()?;
        match row {
            Some((username, csrf, expires_at, last_seen)) if expires_at > now => {
                if now - last_seen > 300 {
                    let _ = conn.execute(
                        "UPDATE web_sessions SET last_seen = ?1 WHERE token_hash = ?2",
                        params![now, token_hash],
                    );
                }
                Some(SessionRow { token_hash, username, csrf })
            }
            Some(_) => {
                let _ = conn.execute(
                    "DELETE FROM web_sessions WHERE token_hash = ?1",
                    params![token_hash],
                );
                None
            }
            None => None,
        }
    }

    pub fn session_exists_by_hash(&self, token_hash: &str) -> bool {
        let now = now_secs();
        let Ok(conn) = self.db.lock() else {
            return false;
        };
        let expires: Option<i64> = conn
            .query_row(
                "SELECT expires_at FROM web_sessions WHERE token_hash = ?1",
                params![token_hash],
                |row| row.get(0),
            )
            .optional()
            .ok()
            .flatten();
        match expires {
            Some(expires_at) if expires_at > now => true,
            Some(_) => {
                let _ = conn.execute(
                    "DELETE FROM web_sessions WHERE token_hash = ?1",
                    params![token_hash],
                );
                false
            }
            None => false,
        }
    }

    pub fn token_hash_from_headers(headers: &HeaderMap) -> Option<String> {
        Self::session_token_from_headers(headers).map(|token| sha256_hex(&token))
    }

    pub fn session_from_headers(&self, headers: &HeaderMap) -> Option<SessionRow> {
        let token = Self::session_token_from_headers(headers)?;
        self.find_session(&token)
    }

    pub fn delete_session_from_headers(&self, headers: &HeaderMap) {
        if let Some(token) = Self::session_token_from_headers(headers) {
            if let Ok(conn) = self.db.lock() {
                let _ = conn.execute(
                    "DELETE FROM web_sessions WHERE token_hash = ?1",
                    params![sha256_hex(&token)],
                );
            }
        }
    }

    pub fn cookie_for(&self, token: &str) -> String {
        let secure = if self.cookie_secure { "; Secure" } else { "" };
        format!(
            "{}={}; Path=/; HttpOnly; SameSite=Strict; Max-Age={}{}",
            SESSION_COOKIE, token, self.session_ttl_secs, secure
        )
    }

    pub fn clear_cookie(&self) -> String {
        let secure = if self.cookie_secure { "; Secure" } else { "" };
        format!(
            "{}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0{}",
            SESSION_COOKIE, secure
        )
    }
}

pub fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .find_map(|part| {
            let (key, value) = part.split_once('=')?;
            if key.trim() == name {
                Some(value.trim().trim_matches('"').to_string())
            } else {
                None
            }
        })
}

pub fn json_error(status: StatusCode, message: impl Into<String>) -> Response {
    let message = message.into();
    (status, Json(json!({ "error": message }))).into_response()
}

pub fn unauthorized() -> Response {
    json_error(StatusCode::UNAUTHORIZED, "未登录或会话已过期 / Unauthorized")
}

pub fn require_session(auth: &Auth, headers: &HeaderMap) -> Result<SessionRow, Response> {
    auth.session_from_headers(headers).ok_or_else(unauthorized)
}

pub fn require_csrf(session: &SessionRow, headers: &HeaderMap) -> Result<(), Response> {
    let provided = headers
        .get("x-csrf-token")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    let expected = session.csrf.as_bytes();
    let provided = provided.as_bytes();
    if provided.len() == expected.len() && bool::from(provided.ct_eq(expected)) {
        Ok(())
    } else {
        Err(json_error(
            StatusCode::FORBIDDEN,
            "CSRF 校验失败 / Invalid CSRF token",
        ))
    }
}

/// Verify that a browser request comes from this origin.
///
/// `allowed_origins` is a static allowlist from `LEEPANEL_ALLOWED_ORIGINS`
/// (and `LEEPANEL_PUBLIC_ORIGIN`). Requests without an `Origin` header (curl,
/// native clients) must still carry the CSRF header for mutations.
pub fn origin_allowed(allowed_origins: &[String], headers: &HeaderMap, trust_proxy: bool) -> bool {
    if let Some(site) = headers
        .get("sec-fetch-site")
        .and_then(|value| value.to_str().ok())
    {
        if site.eq_ignore_ascii_case("cross-site") {
            return false;
        }
    }

    let Some(origin) = headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
    else {
        return true;
    };
    if origin.is_empty() || origin == "null" {
        return false;
    }
    if allowed_origins
        .iter()
        .any(|allowed| allowed.trim_end_matches('/').eq_ignore_ascii_case(origin))
    {
        return true;
    }
    let Some((_, authority)) = origin.split_once("://") else {
        return false;
    };
    let authority = authority.split('/').next().unwrap_or(authority);

    let host_header = if trust_proxy {
        headers
            .get("x-forwarded-host")
            .and_then(|value| value.to_str().ok())
            .or_else(|| headers.get(header::HOST).and_then(|value| value.to_str().ok()))
    } else {
        headers.get(header::HOST).and_then(|value| value.to_str().ok())
    };
    host_header
        .map(|host| host.eq_ignore_ascii_case(authority))
        .unwrap_or(false)
}

#[derive(Debug, Deserialize)]
pub struct LoginBody {
    #[serde(default)]
    pub username: Option<String>,
    pub password: String,
}

pub async fn login(
    State(state): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<std::net::SocketAddr>,
    headers: HeaderMap,
    payload: Result<Json<LoginBody>, axum::extract::rejection::JsonRejection>,
) -> Response {
    if !origin_allowed(&state.allowed_origins, &headers, state.trust_proxy) {
        return json_error(StatusCode::FORBIDDEN, "来源校验失败 / Origin not allowed");
    }
    let Json(body) = match payload {
        Ok(payload) => payload,
        Err(_) => return json_error(StatusCode::BAD_REQUEST, "请求格式错误 / Invalid JSON body"),
    };
    let username = body
        .username
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("admin")
        .to_string();

    let ip = super::client_ip(&headers, addr, state.trust_proxy);
    if let Err(wait) = state.auth.check_rate(&ip, &username) {
        let mut response = json_error(
            StatusCode::TOO_MANY_REQUESTS,
            "登录尝试过于频繁，请稍后再试 / Too many attempts",
        );
        response.headers_mut().insert(
            header::RETRY_AFTER,
            HeaderValue::from_str(&wait.to_string()).unwrap_or(HeaderValue::from_static("60")),
        );
        return response;
    }

    let auth = state.auth.clone();
    let password = body.password;
    let uname = username.clone();
    let ok = tokio::task::spawn_blocking(move || auth.verify(&uname, &password))
        .await
        .unwrap_or(false);

    if !ok {
        state.auth.record_failure(&ip, &username);
        log::warn!("Failed Web login for user `{}` from {}", username, ip);
        return json_error(
            StatusCode::UNAUTHORIZED,
            "用户名或密码错误 / Invalid username or password",
        );
    }

    state.auth.clear_failures(&ip, &username);
    let user_agent = headers
        .get(header::USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    let (token, csrf) = match state.auth.create_session(&username, &ip, user_agent) {
        Ok(value) => value,
        Err(e) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    log::info!("Web login succeeded for `{}` from {}", username, ip);

    let cookie = state.auth.cookie_for(&token);
    let mut response = Json(json!({
        "ok": true,
        "username": username,
        "csrf": csrf,
        "csrfToken": csrf,
    }))
    .into_response();
    if let Ok(value) = HeaderValue::from_str(&cookie) {
        response.headers_mut().insert(header::SET_COOKIE, value);
    }
    response
}

pub async fn me(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    match state.auth.session_from_headers(&headers) {
        Some(session) => Json(json!({
            "authenticated": true,
            "username": session.username,
            "csrf": session.csrf,
            "csrfToken": session.csrf,
        }))
        .into_response(),
        None => json_error(StatusCode::UNAUTHORIZED, "unauthorized"),
    }
}

pub async fn logout(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    if !origin_allowed(&state.allowed_origins, &headers, state.trust_proxy) {
        return json_error(StatusCode::FORBIDDEN, "来源校验失败 / Origin not allowed");
    }
    let mut owner_hash = None;
    if let Some(session) = state.auth.session_from_headers(&headers) {
        if let Err(response) = require_csrf(&session, &headers) {
            return response;
        }
        owner_hash = Some(session.token_hash);
    } else if let Some(hash) = Auth::token_hash_from_headers(&headers) {
        owner_hash = Some(hash);
    }
    state.auth.delete_session_from_headers(&headers);
    if let Some(hash) = owner_hash {
        state.web_sessions.retire_owner(&state.ctx, &hash).await;
    }
    let cookie = state.auth.clear_cookie();
    let mut response = Json(json!({ "ok": true })).into_response();
    if let Ok(value) = HeaderValue::from_str(&cookie) {
        response.headers_mut().insert(header::SET_COOKIE, value);
    }
    response
}
