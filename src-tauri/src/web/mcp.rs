//! Minimal authenticated MCP (Model Context Protocol) endpoint.
//!
//! Scope of this module:
//! - JSON-RPC 2.0 over authenticated HTTP POST at `/api/mcp`.
//! - Independent bearer tokens, stored only as SHA-256 hashes in the existing
//!   `settings` table (no schema migration).
//! - Explicit per-server/tool authorizations, stored in the same table as JSON.
//! - Read-only tools plus `ssh_exec` / `docker_restart` behind human approval.
//! - Bounded command length, timeout, output size, concurrency and rate.
//! - Audit records in `op_log` and a bounded execution history for the UI.
//!
//! This is not a general-purpose remote shell. Commands still run through the
//! existing SSH manager and the target server's configured account; the MCP
//! token never contains or returns SSH credentials.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::extract::rejection::JsonRejection;
use axum::extract::{Json, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use rand::RngCore;
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::config::{ConfigManager, Connection};
use crate::credentials::{self, CredKind};
use crate::{audit, server, ssh, WebContext};

use super::auth;
use super::keys;
use super::AppState;

const TOKENS_KEY: &str = "mcp.tokens.v1";
const AUTH_KEY: &str = "mcp.authorizations.v1";
const APPROVALS_KEY: &str = "mcp.approvals.v1";
const EXECUTIONS_KEY: &str = "mcp.executions.v1";
const MAX_TOKENS: usize = 32;
const MAX_EXECUTIONS: usize = 200;
const MAX_APPROVALS: usize = 100;
const APPROVAL_TTL_SECS: i64 = 10 * 60;
const TOKEN_TTL_SECS: i64 = 30 * 24 * 60 * 60;
const RATE_WINDOW_SECS: u64 = 60;
const RATE_LIMIT: usize = 60;
const MAX_ACTIVE_PER_TOKEN: usize = 2;
const MAX_COMMAND_BYTES: usize = 8 * 1024;
const MAX_OUTPUT_BYTES: usize = 64 * 1024;
const SSH_CONNECT_TIMEOUT_SECS: u64 = 20;
const SSH_COMMAND_TIMEOUT_SECS: u64 = 60;

static STARTED_AT: OnceLock<i64> = OnceLock::new();
static RATE: OnceLock<Mutex<HashMap<String, VecDeque<Instant>>>> = OnceLock::new();
static ACTIVE: OnceLock<Mutex<HashMap<String, usize>>> = OnceLock::new();
static APPROVAL_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static TOKEN_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static EXECUTION_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static AUTH_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
struct McpToken {
    id: String,
    name: String,
    token_hash: String,
    prefix: String,
    created_at: i64,
    last_used_at: Option<i64>,
    revoked_at: Option<i64>,
    expires_at: Option<i64>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
struct TokenSummary {
    id: String,
    name: String,
    prefix: String,
    created_at: String,
    last_used_at: Option<String>,
    revoked_at: Option<String>,
    expires_at: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct McpAuthorization {
    pub token_id: String,
    pub server_id: String,
    pub server_name: String,
    pub host: String,
    pub username: String,
    pub tools: Vec<String>,
    pub command_policy: String,
    pub require_approval: bool,
    pub expires_at: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
struct McpApproval {
    id: String,
    token_id: String,
    token_name: String,
    tool: String,
    server_id: String,
    command: String,
    args_hash: String,
    status: String,
    created_at: i64,
    expires_at: i64,
    decided_at: Option<i64>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
struct McpExecution {
    id: String,
    token_id: String,
    token_name: String,
    tool: String,
    server_id: String,
    server_name: String,
    command: String,
    result: String,
    status: String,
    approval: String,
    executed_at: String,
}

#[derive(Deserialize)]
struct RpcRequest {
    #[serde(default)]
    jsonrpc: String,
    #[serde(default)]
    id: Value,
    method: String,
    #[serde(default)]
    params: Value,
}

pub fn init() {
    STARTED_AT.get_or_init(now_secs);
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
    format!("mcp_{}", URL_SAFE_NO_PAD.encode(bytes))
}

/// Convert epoch seconds to a compact UTC RFC3339 string without pulling in a
/// date-time crate. Used only for display in the admin UI and audit records.
fn iso8601(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        year,
        month,
        day,
        sod / 3600,
        (sod % 3600) / 60,
        sod % 60
    )
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    (y + if m <= 2 { 1 } else { 0 }, m as u32, d as u32)
}

fn get_setting(db: &crate::DbPool, key: &str) -> Result<Option<String>, String> {
    let conn = db.lock().map_err(|_| "database lock poisoned".to_string())?;
    conn.query_row(
        "SELECT value FROM settings WHERE key = ?1",
        rusqlite::params![key],
        |row| row.get(0),
    )
    .optional()
    .map_err(|e| format!("read setting {}: {}", key, e))
}

fn set_setting(db: &crate::DbPool, key: &str, value: &str) -> Result<(), String> {
    let conn = db.lock().map_err(|_| "database lock poisoned".to_string())?;
    conn.execute(
        "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
        rusqlite::params![key, value],
    )
    .map_err(|e| format!("write setting {}: {}", key, e))?;
    Ok(())
}

fn load_json<T: for<'de> Deserialize<'de>>(ctx: &WebContext, key: &str) -> Result<Vec<T>, String> {
    let Some(raw) = get_setting(&ctx.db, key)? else {
        return Ok(Vec::new());
    };
    if raw.trim().is_empty() {
        return Ok(Vec::new());
    }
    serde_json::from_str(&raw).map_err(|e| format!("invalid {}: {}", key, e))
}

fn save_json<T: Serialize>(ctx: &WebContext, key: &str, value: &[T]) -> Result<(), String> {
    let raw = serde_json::to_string(value).map_err(|e| format!("serialize {}: {}", key, e))?;
    set_setting(&ctx.db, key, &raw)
}

fn load_tokens(ctx: &WebContext) -> Result<Vec<McpToken>, String> {
    load_json(ctx, TOKENS_KEY)
}

fn save_tokens(ctx: &WebContext, tokens: &[McpToken]) -> Result<(), String> {
    save_json(ctx, TOKENS_KEY, tokens)
}

fn load_authorizations(ctx: &WebContext) -> Result<Vec<McpAuthorization>, String> {
    load_json(ctx, AUTH_KEY)
}

fn load_approvals(ctx: &WebContext) -> Result<Vec<McpApproval>, String> {
    load_json(ctx, APPROVALS_KEY)
}

fn save_approvals(ctx: &WebContext, approvals: &[McpApproval]) -> Result<(), String> {
    let mut list = approvals.to_vec();
    if list.len() > MAX_APPROVALS {
        list.truncate(MAX_APPROVALS);
    }
    save_json(ctx, APPROVALS_KEY, &list)
}

fn load_executions(ctx: &WebContext) -> Result<Vec<McpExecution>, String> {
    load_json(ctx, EXECUTIONS_KEY)
}

fn save_execution(ctx: &WebContext, execution: McpExecution) -> Result<(), String> {
    let lock = EXECUTION_LOCK.get_or_init(|| Mutex::new(()));
    let _guard = lock.lock().map_err(|_| "execution lock poisoned".to_string())?;
    let mut list = load_executions(ctx)?;
    list.insert(0, execution);
    list.truncate(MAX_EXECUTIONS);
    save_json(ctx, EXECUTIONS_KEY, &list)
}

fn token_is_active(token: &McpToken, now: i64) -> bool {
    token.revoked_at.is_none() && token.expires_at.map(|v| v > now).unwrap_or(true)
}

fn mcp_endpoint() -> String {
    if let Ok(value) = std::env::var("LEEPANEL_MCP_ENDPOINT") {
        if !value.trim().is_empty() {
            return value.trim().trim_end_matches('/').to_string();
        }
    }
    if let Ok(origin) = std::env::var("LEEPANEL_PUBLIC_ORIGIN") {
        let origin = origin.trim().trim_end_matches('/');
        if !origin.is_empty() {
            return format!("{}/api/mcp", origin);
        }
    }
    "/api/mcp".to_string()
}

fn token_summary(token: &McpToken) -> TokenSummary {
    TokenSummary {
        id: token.id.clone(),
        name: token.name.clone(),
        prefix: token.prefix.clone(),
        created_at: iso8601(token.created_at),
        last_used_at: token.last_used_at.map(iso8601),
        revoked_at: token.revoked_at.map(iso8601),
        expires_at: token.expires_at.map(iso8601),
    }
}

fn authorization_active(auth: &McpAuthorization, now: &str) -> bool {
    auth.expires_at.as_deref().map(|value| value > now).unwrap_or(true)
}

fn authorization_for<'a>(
    authorizations: &'a [McpAuthorization],
    token_id: &str,
    server_id: &str,
    tool: &str,
    now: &str,
) -> Option<&'a McpAuthorization> {
    authorizations.iter().find(|item| {
        item.token_id == token_id
            && item.server_id == server_id
            && item.tools.iter().any(|value| value == tool)
            && authorization_active(item, now)
    })
}

fn tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "ssh_list_servers",
            "description": "List the SSH servers explicitly authorized for this MCP token. Never returns credentials.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        }),
        json!({
            "name": "ssh_get_status",
            "description": "Read basic uptime, memory and disk status from an authorized server.",
            "inputSchema": {
                "type": "object",
                "properties": { "serverId": { "type": "string" } },
                "required": ["serverId"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "ssh_exec",
            "description": "Run one of the exact read-only commands (uptime, df -h, free -m, uname -a, whoami, id, cat /etc/os-release, docker ps). Free-form commands are rejected. Approval may be required by the authorization.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "serverId": { "type": "string" },
                    "command": { "type": "string" },
                    "timeoutSec": { "type": "integer", "minimum": 1, "maximum": 60 }
                },
                "required": ["serverId", "command"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "docker_list",
            "description": "List Docker containers on an authorized server.",
            "inputSchema": {
                "type": "object",
                "properties": { "serverId": { "type": "string" } },
                "required": ["serverId"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "docker_logs",
            "description": "Read bounded recent logs from one Docker container.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "serverId": { "type": "string" },
                    "container": { "type": "string" },
                    "tail": { "type": "integer", "minimum": 1, "maximum": 500 }
                },
                "required": ["serverId", "container"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "docker_restart",
            "description": "Restart one Docker container. Always requires human approval before execution.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "serverId": { "type": "string" },
                    "container": { "type": "string" }
                },
                "required": ["serverId", "container"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "system_logs",
            "description": "Read bounded recent system journal lines from an authorized server.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "serverId": { "type": "string" },
                    "lines": { "type": "integer", "minimum": 1, "maximum": 500 }
                },
                "required": ["serverId"],
                "additionalProperties": false
            }
        }),
    ]
}

fn redact_text(value: &str) -> String {
    value
        .lines()
        .map(|line| {
            let lower = line.to_ascii_lowercase();
            let sensitive = ["password", "passwd", "passphrase", "token", "secret", "private_key", "api_key", "bearer"]
                .iter()
                .any(|needle| lower.contains(needle));
            if sensitive {
                "[redacted]".to_string()
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn truncate_output(value: String) -> String {
    if value.len() <= MAX_OUTPUT_BYTES {
        return value;
    }
    let mut cut = MAX_OUTPUT_BYTES;
    while cut > 0 && !value.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}\n[output truncated at {} bytes]", &value[..cut], MAX_OUTPUT_BYTES)
}

fn validate_docker_container_name(value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 128
        || value.starts_with('.')
        || !value.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
    {
        return Err("invalid Docker container name".into());
    }
    Ok(())
}

fn validate_command(command: &str) -> Result<(), String> {
    if command.trim().is_empty() {
        return Err("command is empty".into());
    }
    if command.len() > MAX_COMMAND_BYTES {
        return Err(format!("command exceeds {} bytes", MAX_COMMAND_BYTES));
    }
    if command.contains('\0') {
        return Err("command contains NUL".into());
    }
    Ok(())
}

fn read_only_command_allowed(command: &str) -> bool {
    let normalized = command.trim().trim_end_matches(';').trim();
    matches!(
        normalized,
        "uptime"
            | "df -h"
            | "free -m"
            | "uname -a"
            | "whoami"
            | "id"
            | "cat /etc/os-release"
            | "docker ps"
            | "docker ps -a"
    )
}

fn args_hash(tool: &str, args: &Value) -> String {
    let mut material = tool.to_string();
    for key in ["serverId", "command", "container", "tail", "lines", "timeoutSec"] {
        if let Some(value) = args.get(key) {
            material.push('|');
            material.push_str(&value.to_string());
        }
    }
    sha256_hex(&material)
}

fn json_content(value: Value, is_error: bool) -> Value {
    json!({
        "content": [{ "type": "text", "text": serde_json::to_string_pretty(&value).unwrap_or_else(|_| value.to_string()) }],
        "isError": is_error
    })
}

fn json_text(value: String, is_error: bool) -> Value {
    json!({
        "content": [{ "type": "text", "text": value }],
        "isError": is_error
    })
}

fn jsonrpc_error(id: Value, message: &str) -> Response {
    Json(json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": -32000, "message": message }
    }))
    .into_response()
}

fn unauthorized(message: &str) -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({ "error": message })),
    )
        .into_response()
}

fn authenticate(ctx: &WebContext, headers: &HeaderMap) -> Result<McpToken, String> {
    let lock = TOKEN_LOCK.get_or_init(|| Mutex::new(()));
    let _guard = lock.lock().map_err(|_| "token lock poisoned".to_string())?;
    let raw = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer ").or_else(|| value.strip_prefix("bearer ")))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "missing bearer token".to_string())?;
    let digest = sha256_hex(raw);
    let now = now_secs();
    let mut tokens = load_tokens(ctx)?;
    let index = tokens.iter().position(|token| {
        token_is_active(token, now) && bool::from(token.token_hash.as_bytes().ct_eq(digest.as_bytes()))
    }).ok_or_else(|| "invalid or expired token".to_string())?;
    tokens[index].last_used_at = Some(now);
    save_tokens(ctx, &tokens)?;
    Ok(tokens[index].clone())
}

fn check_rate(token_id: &str) -> Result<(), String> {
    let map = RATE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = map.lock().map_err(|_| "rate limiter unavailable".to_string())?;
    let entry = guard.entry(token_id.to_string()).or_default();
    let now = Instant::now();
    while let Some(front) = entry.front() {
        if now.duration_since(*front).as_secs() >= RATE_WINDOW_SECS {
            entry.pop_front();
        } else {
            break;
        }
    }
    if entry.len() >= RATE_LIMIT {
        return Err("rate limit exceeded".into());
    }
    entry.push_back(now);
    Ok(())
}

struct ActiveGuard {
    token_id: String,
}

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        if let Some(map) = ACTIVE.get() {
            if let Ok(mut guard) = map.lock() {
                let remove = if let Some(count) = guard.get_mut(&self.token_id) {
                    *count = count.saturating_sub(1);
                    *count == 0
                } else {
                    false
                };
                if remove {
                    guard.remove(&self.token_id);
                }
            }
        }
    }
}

fn enter_active(token_id: &str) -> Result<ActiveGuard, String> {
    let map = ACTIVE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = map.lock().map_err(|_| "concurrency limiter unavailable".to_string())?;
    let count = guard.entry(token_id.to_string()).or_insert(0);
    if *count >= MAX_ACTIVE_PER_TOKEN {
        return Err("too many concurrent MCP requests for this token".into());
    }
    *count += 1;
    Ok(ActiveGuard { token_id: token_id.to_string() })
}

fn server_by_id(ctx: &WebContext, server_id: &str) -> Result<Connection, String> {
    let conn = ctx.db.lock().map_err(|_| "database lock poisoned".to_string())?;
    ConfigManager::list(&conn)
        .into_iter()
        .find(|connection| connection.id == server_id)
        .ok_or_else(|| "server not found".to_string())
}

fn resolve_key_path(ctx: &WebContext, connection: &Connection) -> Result<Option<String>, String> {
    let Some(key_path) = connection.key_path.as_deref() else {
        return Ok(None);
    };
    if !key_path.starts_with(keys::KEY_REF_PREFIX) {
        return Ok(Some(key_path.to_string()));
    }
    let mut config = json!({ "keyPath": key_path });
    keys::resolve_config_key_path(ctx, &mut config)?;
    Ok(config.get("keyPath").and_then(Value::as_str).map(str::to_string))
}

async fn connect_server(ctx: &WebContext, connection: &Connection) -> Result<String, String> {
    if connection.auth_mode == "sudo" {
        return Err("MCP execution is disabled for sudo-mode connections in this phase; use a dedicated non-root account with an explicit command allowlist.".into());
    }
    let password = credentials::store_get(&connection.id, CredKind::Password)?;
    let passphrase = credentials::store_get(&connection.id, CredKind::Passphrase)?;
    let sudo_password = credentials::store_get(&connection.id, CredKind::SudoPassword)?;
    let key_path = resolve_key_path(ctx, connection)?;
    let session_id = format!("mcp-{}", uuid::Uuid::new_v4());
    let manager = ctx.ssh_mgr.clone();
    let app = ctx.app.clone();
    let sid = session_id.clone();
    let host = connection.host.clone();
    let username = connection.username.clone();
    let auth_mode = connection.auth_mode.clone();
    let port = connection.port;

    let connect = async move {
        let manager = manager.lock().await;
        manager
            .connect(
                sid.clone(),
                host,
                port,
                username,
                password,
                key_path,
                passphrase,
                auth_mode,
                sudo_password,
                app,
                120,
                40,
            )
            .await
    };

    match tokio::time::timeout(Duration::from_secs(SSH_CONNECT_TIMEOUT_SECS), connect).await {
        Ok(Ok(())) => Ok(session_id),
        Ok(Err(error)) => Err(error),
        Err(_) => {
            if let Ok(mut pending) = ctx.host_key_pending.lock() {
                pending.remove(&session_id);
            }
            let manager = ctx.ssh_mgr.lock().await;
            let _ = manager.disconnect(&session_id).await;
            Err(
                "SSH connection timed out. A first-contact host key may need to be trusted from the LeePanel UI first."
                    .into(),
            )
        }
    }
}

async fn disconnect_server(ctx: &WebContext, session_id: &str) {
    let manager = ctx.ssh_mgr.lock().await;
    let _ = manager.disconnect(session_id).await;
}

async fn session_for(ctx: &WebContext, session_id: &str) -> Result<ssh::SshSession, String> {
    let manager = ctx.ssh_mgr.lock().await;
    manager.get_session(session_id)
}

async fn cache_for(ctx: &WebContext) -> Result<std::sync::Arc<ssh::SshCache>, String> {
    let manager = ctx.ssh_mgr.lock().await;
    Ok(manager.cache.clone())
}

fn audit_mcp(
    ctx: &WebContext,
    connection: &Connection,
    tool: &str,
    command: &str,
    result: &str,
    detail: &str,
) {
    if let Ok(conn) = ctx.db.lock() {
        audit::audit_log(
            &conn,
            &connection.host,
            &connection.username,
            &format!("mcp:{}", tool),
            &redact_text(command),
            result,
            &redact_text(detail),
        );
    }
}

fn record_execution(
    ctx: &WebContext,
    token: &McpToken,
    tool: &str,
    server_id: &str,
    server_name: &str,
    command: &str,
    result: &str,
    status: &str,
    approval: &str,
) -> Result<(), String> {
    save_execution(
        ctx,
        McpExecution {
            id: uuid::Uuid::new_v4().to_string(),
            token_id: token.id.clone(),
            token_name: token.name.clone(),
            tool: tool.to_string(),
            server_id: server_id.to_string(),
            server_name: server_name.to_string(),
            command: redact_text(command),
            result: truncate_output(redact_text(result)),
            status: status.to_string(),
            approval: approval.to_string(),
            executed_at: iso8601(now_secs()),
        },
    )
}

fn approval_matches(approval: &McpApproval, token_id: &str, tool: &str, server_id: &str, hash: &str, now: i64) -> bool {
    approval.token_id == token_id
        && approval.tool == tool
        && approval.server_id == server_id
        && approval.args_hash == hash
        && approval.expires_at > now
}

enum ApprovalClaim {
    Approved,
    Pending(String),
}

/// Claim or create an approval while holding one process-wide lock. Approved
/// records are marked used before any network work, so two concurrent calls
/// cannot execute the same approval and a failed execution does not make it
/// replayable.
fn claim_approval(
    ctx: &WebContext,
    token: &McpToken,
    tool: &str,
    server_id: &str,
    command: &str,
    hash: &str,
) -> Result<ApprovalClaim, String> {
    let lock = APPROVAL_LOCK.get_or_init(|| Mutex::new(()));
    let _guard = lock.lock().map_err(|_| "approval lock poisoned".to_string())?;
    let now = now_secs();
    let mut approvals = load_approvals(ctx)?;
    if let Some(existing) = approvals.iter_mut().find(|item| {
        item.status == "approved" && approval_matches(item, &token.id, tool, server_id, hash, now)
    }) {
        existing.status = "used".to_string();
        existing.decided_at = Some(now);
        save_approvals(ctx, &approvals)?;
        return Ok(ApprovalClaim::Approved);
    }
    if let Some(existing) = approvals.iter().find(|item| {
        item.status == "pending" && approval_matches(item, &token.id, tool, server_id, hash, now)
    }) {
        return Ok(ApprovalClaim::Pending(existing.id.clone()));
    }
    let approval = McpApproval {
        id: uuid::Uuid::new_v4().to_string(),
        token_id: token.id.clone(),
        token_name: token.name.clone(),
        tool: tool.to_string(),
        server_id: server_id.to_string(),
        // Show the exact command to the human approver; execution records are
        // redacted separately. A redacted approval cannot be meaningfully approved.
        command: command.to_string(),
        args_hash: hash.to_string(),
        status: "pending".to_string(),
        created_at: now,
        expires_at: now + APPROVAL_TTL_SECS,
        decided_at: None,
    };
    approvals.insert(0, approval.clone());
    save_approvals(ctx, &approvals)?;
    Ok(ApprovalClaim::Pending(approval.id))
}

fn approval_required_result(approval_id: &str) -> Value {
    json_content(
        json!({
            "status": "pending_approval",
            "approvalId": approval_id,
            "message": "Human approval is required. Approve it in LeePanel AI Terminal, then retry the same tool call."
        }),
        false,
    )
}

async fn tool_ssh_list_servers(ctx: &WebContext, token: &McpToken) -> Result<Value, String> {
    let now = iso8601(now_secs());
    let authorizations = load_authorizations(ctx)?;
    let mut seen = HashSet::new();
    let mut servers = Vec::new();
    for auth in authorizations {
        if auth.token_id == token.id && authorization_active(&auth, &now) && seen.insert(auth.server_id.clone()) {
            servers.push(json!({
                "serverId": auth.server_id,
                "name": auth.server_name,
                "host": auth.host,
                "username": auth.username,
                "tools": auth.tools
            }));
        }
    }
    Ok(json_content(json!({ "servers": servers }), false))
}

async fn tool_ssh_get_status(ctx: &WebContext, token: &McpToken, args: &Value) -> Result<Value, String> {
    let server_id = args.get("serverId").and_then(Value::as_str).ok_or("serverId is required")?;
    let now = iso8601(now_secs());
    let authorizations = load_authorizations(ctx)?;
    if authorization_for(&authorizations, &token.id, server_id, "ssh_get_status", &now).is_none() {
        return Ok(json_text("server/tool is not authorized for this MCP client".into(), true));
    }
    let connection = server_by_id(ctx, server_id)?;
    let session_id = connect_server(ctx, &connection).await?;
    let result = async {
        let session = session_for(ctx, &session_id).await?;
        let (stdout, stderr, _code) = ssh::session_exec_with_output(
            &session,
            "uptime; free -m; df -h",
            SSH_COMMAND_TIMEOUT_SECS,
        )
        .await?;
        Ok::<String, String>(truncate_output(format!("{}{}", stdout, stderr)))
    }
    .await;
    disconnect_server(ctx, &session_id).await;
    let body = result?;
    audit_mcp(ctx, &connection, "ssh_get_status", "uptime; free -m; df -h", "success", "");
    record_execution(ctx, token, "ssh_get_status", server_id, &connection.name, "uptime; free -m; df -h", &body, "success", "not-required")?;
    Ok(json_text(body, false))
}

async fn tool_ssh_exec(ctx: &WebContext, token: &McpToken, args: &Value) -> Result<Value, String> {
    let server_id = args.get("serverId").and_then(Value::as_str).ok_or("serverId is required")?;
    let command = args.get("command").and_then(Value::as_str).ok_or("command is required")?;
    validate_command(command)?;
    let timeout = args.get("timeoutSec").and_then(Value::as_u64).unwrap_or(30).clamp(1, 60);
    let now = iso8601(now_secs());
    let authorizations = load_authorizations(ctx)?;
    let authorization = authorization_for(&authorizations, &token.id, server_id, "ssh_exec", &now)
        .ok_or("server/tool is not authorized for this MCP client")?;
    let connection = server_by_id(ctx, server_id)?;
    let hash = args_hash("ssh_exec", args);
    let policy = authorization.command_policy.as_str();
    if !matches!(policy, "read-only" | "allowlist" | "approval-required") {
        return Ok(json_text("unknown command policy; denying execution".into(), true));
    }
    if !read_only_command_allowed(command) {
        return Ok(json_text("free-form ssh_exec is disabled; only the fixed read-only command set is allowed in this phase".into(), true));
    }
    let needs_approval = authorization.require_approval || policy == "approval-required";
    if needs_approval {
        match claim_approval(ctx, token, "ssh_exec", server_id, command, &hash)? {
            ApprovalClaim::Pending(id) => return Ok(approval_required_result(&id)),
            ApprovalClaim::Approved => {}
        }
    }
    let session_id = connect_server(ctx, &connection).await?;
    let result = async {
        let session = session_for(ctx, &session_id).await?;
        let (stdout, stderr, code) = ssh::session_exec_with_output(&session, command, timeout).await?;
        Ok::<(String, String, i32), String>((stdout, stderr, code))
    }
    .await;
    disconnect_server(ctx, &session_id).await;
    let (stdout, stderr, code) = result?;
    let output = truncate_output(redact_text(&format!("{}{}", stdout, stderr)));
    let status = if code == 0 { "success" } else { "failed" };
    audit_mcp(ctx, &connection, "ssh_exec", command, status, &format!("exit={}", code));
    record_execution(ctx, token, "ssh_exec", server_id, &connection.name, command, &output, status, if needs_approval { "approved" } else { "not-required" })?;
    Ok(json_text(output, code != 0))
}

async fn tool_docker_list(ctx: &WebContext, token: &McpToken, args: &Value) -> Result<Value, String> {
    let server_id = args.get("serverId").and_then(Value::as_str).ok_or("serverId is required")?;
    let now = iso8601(now_secs());
    let authorizations = load_authorizations(ctx)?;
    if authorization_for(&authorizations, &token.id, server_id, "docker_list", &now).is_none() {
        return Ok(json_text("server/tool is not authorized for this MCP client".into(), true));
    }
    let connection = server_by_id(ctx, server_id)?;
    let session_id = connect_server(ctx, &connection).await?;
    let result = async {
        let session = session_for(ctx, &session_id).await?;
        let cache = cache_for(ctx).await?;
        server::docker_container_list(&session, &*cache, &session_id).await
    }
    .await;
    disconnect_server(ctx, &session_id).await;
    let containers = result?;
    let body = serde_json::to_string_pretty(&containers).unwrap_or_else(|_| "[]".to_string());
    audit_mcp(ctx, &connection, "docker_list", "docker ps -a", "success", "");
    record_execution(ctx, token, "docker_list", server_id, &connection.name, "docker ps -a", &body, "success", "not-required")?;
    Ok(json_text(truncate_output(body), false))
}

async fn tool_docker_logs(ctx: &WebContext, token: &McpToken, args: &Value) -> Result<Value, String> {
    let server_id = args.get("serverId").and_then(Value::as_str).ok_or("serverId is required")?;
    let container = args.get("container").and_then(Value::as_str).ok_or("container is required")?;
    validate_docker_container_name(container)?;
    let tail = args.get("tail").and_then(Value::as_u64).unwrap_or(100).clamp(1, 500) as usize;
    let now = iso8601(now_secs());
    let authorizations = load_authorizations(ctx)?;
    if authorization_for(&authorizations, &token.id, server_id, "docker_logs", &now).is_none() {
        return Ok(json_text("server/tool is not authorized for this MCP client".into(), true));
    }
    let connection = server_by_id(ctx, server_id)?;
    let session_id = connect_server(ctx, &connection).await?;
    let result = async {
        let session = session_for(ctx, &session_id).await?;
        let cache = cache_for(ctx).await?;
        server::docker_container_logs(&session, &*cache, &session_id, container, tail).await
    }
    .await;
    disconnect_server(ctx, &session_id).await;
    let body = truncate_output(redact_text(&result?));
    audit_mcp(ctx, &connection, "docker_logs", &format!("docker logs --tail {} {}", tail, container), "success", "");
    record_execution(ctx, token, "docker_logs", server_id, &connection.name, &format!("docker logs --tail {} {}", tail, container), &body, "success", "not-required")?;
    Ok(json_text(truncate_output(body), false))
}

async fn tool_docker_restart(ctx: &WebContext, token: &McpToken, args: &Value) -> Result<Value, String> {
    let server_id = args.get("serverId").and_then(Value::as_str).ok_or("serverId is required")?;
    let container = args.get("container").and_then(Value::as_str).ok_or("container is required")?;
    validate_docker_container_name(container)?;
    let now = iso8601(now_secs());
    let authorizations = load_authorizations(ctx)?;
    if authorization_for(&authorizations, &token.id, server_id, "docker_restart", &now).is_none() {
        return Ok(json_text("server/tool is not authorized for this MCP client".into(), true));
    }
    let connection = server_by_id(ctx, server_id)?;
    let command = format!("docker restart {}", container);
    let hash = args_hash("docker_restart", args);
    match claim_approval(ctx, token, "docker_restart", server_id, &command, &hash)? {
        ApprovalClaim::Pending(id) => return Ok(approval_required_result(&id)),
        ApprovalClaim::Approved => {}
    }
    let session_id = connect_server(ctx, &connection).await?;
    let result = async {
        let session = session_for(ctx, &session_id).await?;
        let cache = cache_for(ctx).await?;
        server::docker_container_action(&session, &*cache, &session_id, container, "restart").await
    }
    .await;
    disconnect_server(ctx, &session_id).await;
    let output = result?;
    audit_mcp(ctx, &connection, "docker_restart", &command, "success", "");
    record_execution(ctx, token, "docker_restart", server_id, &connection.name, &command, &output, "success", "approved")?;
    Ok(json_text(truncate_output(output), false))
}

async fn tool_system_logs(ctx: &WebContext, token: &McpToken, args: &Value) -> Result<Value, String> {
    let server_id = args.get("serverId").and_then(Value::as_str).ok_or("serverId is required")?;
    let lines = args.get("lines").and_then(Value::as_u64).unwrap_or(100).clamp(1, 500);
    let now = iso8601(now_secs());
    let authorizations = load_authorizations(ctx)?;
    if authorization_for(&authorizations, &token.id, server_id, "system_logs", &now).is_none() {
        return Ok(json_text("server/tool is not authorized for this MCP client".into(), true));
    }
    let connection = server_by_id(ctx, server_id)?;
    let session_id = connect_server(ctx, &connection).await?;
    let command = format!("journalctl -n {} --no-pager", lines);
    let result = async {
        let session = session_for(ctx, &session_id).await?;
        let (stdout, stderr, code) = ssh::session_exec_with_output(&session, &command, SSH_COMMAND_TIMEOUT_SECS).await?;
        Ok::<(String, String, i32), String>((stdout, stderr, code))
    }
    .await;
    disconnect_server(ctx, &session_id).await;
    let (stdout, stderr, code) = result?;
    let output = truncate_output(redact_text(&format!("{}{}", stdout, stderr)));
    let status = if code == 0 { "success" } else { "failed" };
    audit_mcp(ctx, &connection, "system_logs", &command, status, "");
    record_execution(ctx, token, "system_logs", server_id, &connection.name, &command, &output, status, "not-required")?;
    Ok(json_text(output, code != 0))
}

async fn call_tool(ctx: &WebContext, token: &McpToken, params: &Value) -> Result<Value, String> {
    let name = params.get("name").and_then(Value::as_str).ok_or("tool name is required")?;
    let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
    match name {
        "ssh_list_servers" => tool_ssh_list_servers(ctx, token).await,
        "ssh_get_status" => tool_ssh_get_status(ctx, token, &args).await,
        "ssh_exec" => tool_ssh_exec(ctx, token, &args).await,
        "docker_list" => tool_docker_list(ctx, token, &args).await,
        "docker_logs" => tool_docker_logs(ctx, token, &args).await,
        "docker_restart" => tool_docker_restart(ctx, token, &args).await,
        "system_logs" => tool_system_logs(ctx, token, &args).await,
        other => Err(format!("unknown tool: {}", other)),
    }
}

async fn tools_list(ctx: &WebContext, token: &McpToken) -> Result<Value, String> {
    let now = iso8601(now_secs());
    let authorizations = load_authorizations(ctx)?;
    let allowed: HashSet<String> = authorizations
        .iter()
        .filter(|auth| auth.token_id == token.id && authorization_active(*auth, &now))
        .flat_map(|auth| auth.tools.iter().cloned())
        .collect();
    let tools: Vec<Value> = tool_definitions()
        .into_iter()
        .filter(|tool| {
            tool.get("name")
                .and_then(Value::as_str)
                .map(|name| allowed.contains(name))
                .unwrap_or(false)
        })
        .collect();
    Ok(json!({ "tools": tools }))
}

pub fn status(ctx: &WebContext) -> Result<Value, String> {
    let now = now_secs();
    let tokens = load_tokens(ctx)?;
    let active: Vec<&McpToken> = tokens.iter().filter(|token| token_is_active(*token, now)).collect();
    let connected = active.iter().filter(|token| token.last_used_at.map(|v| now - v <= 300).unwrap_or(false)).count();
    let last_connection = active.iter().filter_map(|token| token.last_used_at).max();
    let state = if active.is_empty() { "not_configured" } else { "running" };
    let executions = load_executions(ctx)?;
    let approvals = load_approvals(ctx)?
        .into_iter()
        .filter(|item| item.status == "pending" && item.expires_at > now)
        .map(|item| json!({
            "id": item.id,
            "tokenId": item.token_id,
            "tokenName": item.token_name,
            "tool": item.tool,
            "serverId": item.server_id,
            "command": item.command,
            "createdAt": iso8601(item.created_at),
            "expiresAt": iso8601(item.expires_at)
        }))
        .collect::<Vec<_>>();
    Ok(json!({
        "state": state,
        "endpoint": mcp_endpoint(),
        "startedAt": STARTED_AT.get().map(|value| iso8601(*value)),
        "connectedClients": connected,
        "lastConnectionAt": last_connection.map(iso8601),
        "clients": [],
        "tokens": tokens.iter().map(token_summary).collect::<Vec<_>>(),
        "approvals": approvals,
        "executions": executions
    }))
}

pub fn create_token(ctx: &WebContext, name: &str) -> Result<Value, String> {
    let lock = TOKEN_LOCK.get_or_init(|| Mutex::new(()));
    let _guard = lock.lock().map_err(|_| "token lock poisoned".to_string())?;
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 64 {
        return Err("token name must be 1-64 characters".into());
    }
    let mut tokens = load_tokens(ctx)?;
    if tokens.len() >= MAX_TOKENS {
        return Err(format!("at most {} MCP tokens are allowed", MAX_TOKENS));
    }
    let raw = random_token();
    let now = now_secs();
    let record = McpToken {
        id: uuid::Uuid::new_v4().to_string(),
        name: name.to_string(),
        token_hash: sha256_hex(&raw),
        prefix: raw.chars().take(12).collect(),
        created_at: now,
        last_used_at: None,
        revoked_at: None,
        expires_at: Some(now + TOKEN_TTL_SECS),
    };
    let summary = token_summary(&record);
    tokens.push(record);
    save_tokens(ctx, &tokens)?;
    Ok(json!({
        "id": summary.id,
        "name": summary.name,
        "prefix": summary.prefix,
        "createdAt": summary.created_at,
        "token": raw,
        "endpoint": mcp_endpoint(),
        "note": "The token is shown only once. Store it in the MCP client's secret store; it is not stored in plaintext by LeePanel."
    }))
}

pub fn revoke_token(ctx: &WebContext, id: &str) -> Result<Value, String> {
    let token_lock = TOKEN_LOCK.get_or_init(|| Mutex::new(()));
    let _token_guard = token_lock.lock().map_err(|_| "token lock poisoned".to_string())?;
    let approval_lock = APPROVAL_LOCK.get_or_init(|| Mutex::new(()));
    let _approval_guard = approval_lock.lock().map_err(|_| "approval lock poisoned".to_string())?;
    let mut tokens = load_tokens(ctx)?;
    let token = tokens.iter_mut().find(|token| token.id == id).ok_or("token not found")?;
    token.revoked_at = Some(now_secs());
    save_tokens(ctx, &tokens)?;
    let mut approvals = load_approvals(ctx)?;
    for approval in approvals.iter_mut().filter(|item| item.token_id == id && item.status == "pending") {
        approval.status = "denied".to_string();
        approval.decided_at = Some(now_secs());
    }
    save_approvals(ctx, &approvals)?;
    Ok(json!({ "ok": true }))
}

pub fn decide_approval(ctx: &WebContext, id: &str, approve: bool) -> Result<Value, String> {
    let lock = APPROVAL_LOCK.get_or_init(|| Mutex::new(()));
    let _guard = lock.lock().map_err(|_| "approval lock poisoned".to_string())?;
    let mut approvals = load_approvals(ctx)?;
    let approval = approvals.iter_mut().find(|item| item.id == id).ok_or("approval not found")?;
    if approval.status != "pending" {
        return Err("approval is no longer pending".into());
    }
    if approval.expires_at <= now_secs() {
        approval.status = "expired".to_string();
        save_approvals(ctx, &approvals)?;
        return Err("approval expired".into());
    }
    approval.status = if approve { "approved".to_string() } else { "denied".to_string() };
    approval.decided_at = Some(now_secs());
    save_approvals(ctx, &approvals)?;
    Ok(json!({ "ok": true }))
}

pub async fn handler(
    State(state): State<std::sync::Arc<AppState>>,
    headers: HeaderMap,
    payload: Result<Json<Value>, JsonRejection>,
) -> Response {
    if !auth::origin_allowed(&state.allowed_origins, &headers, state.trust_proxy) {
        return unauthorized("origin not allowed");
    }
    let token = match authenticate(&state.ctx, &headers) {
        Ok(token) => token,
        Err(error) => return unauthorized(&error),
    };
    if let Err(error) = check_rate(&token.id) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({ "error": error })),
        )
            .into_response();
    }
    let Json(body) = match payload {
        Ok(payload) => payload,
        Err(_) => return jsonrpc_error(Value::Null, "invalid JSON-RPC body"),
    };
    let request: RpcRequest = match serde_json::from_value(body) {
        Ok(request) => request,
        Err(error) => return jsonrpc_error(Value::Null, &format!("invalid JSON-RPC request: {}", error)),
    };
    if request.method == "notifications/initialized" {
        return StatusCode::ACCEPTED.into_response();
    }
    if request.jsonrpc != "2.0" {
        return jsonrpc_error(request.id, "jsonrpc must be 2.0");
    }
    let id = request.id;
    match request.method.as_str() {
        "initialize" => Json(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": "2024-11-05",
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "leepanel", "version": env!("CARGO_PKG_VERSION") }
            }
        }))
        .into_response(),
        "ping" => Json(json!({ "jsonrpc": "2.0", "id": id, "result": {} })).into_response(),
        "tools/list" => match tools_list(&state.ctx, &token).await {
            Ok(result) => Json(json!({ "jsonrpc": "2.0", "id": id, "result": result })).into_response(),
            Err(error) => jsonrpc_error(id, &error),
        },
        "tools/call" => {
            let _guard = match enter_active(&token.id) {
                Ok(guard) => guard,
                Err(error) => return jsonrpc_error(id, &error),
            };
            match call_tool(&state.ctx, &token, &request.params).await {
                Ok(result) => Json(json!({ "jsonrpc": "2.0", "id": id, "result": result })).into_response(),
                Err(error) => Json(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": json_content(json!({ "error": error }), true)
                }))
                .into_response(),
            }
        }
        other => jsonrpc_error(id, &format!("method not found: {}", other)),
    }
}

pub fn list_authorizations(ctx: &WebContext) -> Result<Value, String> {
    Ok(serde_json::to_value(load_authorizations(ctx)?).map_err(|e| e.to_string())?)
}

pub fn set_authorizations(ctx: &WebContext, value: Value) -> Result<Value, String> {
    let lock = AUTH_LOCK.get_or_init(|| Mutex::new(()));
    let _guard = lock.lock().map_err(|_| "authorization lock poisoned".to_string())?;
    let authorizations: Vec<McpAuthorization> = serde_json::from_value(value)
        .map_err(|e| format!("invalid authorizations: {}", e))?;
    let known_servers: HashSet<String> = {
        let conn = ctx.db.lock().map_err(|_| "database lock poisoned".to_string())?;
        ConfigManager::list(&conn).into_iter().map(|item| item.id).collect()
    };
    let now = now_secs();
    let known_tools: HashSet<String> = tool_definitions()
        .into_iter()
        .filter_map(|tool| tool.get("name").and_then(Value::as_str).map(str::to_string))
        .collect();
    let known_tokens: HashSet<String> = load_tokens(ctx)?
        .into_iter()
        .filter(|token| token_is_active(token, now))
        .map(|token| token.id)
        .collect();
    for authorization in &authorizations {
        if authorization.token_id.trim().is_empty() || !known_tokens.contains(&authorization.token_id) {
            return Err(format!("unknown or revoked MCP token: {}", authorization.token_id));
        }
        if !known_servers.contains(&authorization.server_id) {
            return Err(format!("unknown server: {}", authorization.server_id));
        }
        if authorization.tools.is_empty() || !authorization.tools.iter().all(|tool| known_tools.contains(tool)) {
            return Err(format!("invalid tool set for server: {}", authorization.server_id));
        }
        if !matches!(authorization.command_policy.as_str(), "read-only" | "allowlist" | "approval-required") {
            return Err("invalid command policy".into());
        }
    }
    save_json(ctx, AUTH_KEY, &authorizations)?;
    Ok(json!({ "ok": true }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_is_formatted_as_utc() {
        assert_eq!(iso8601(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso8601(86_400), "1970-01-02T00:00:00Z");
    }

    #[test]
    fn read_only_policy_is_exact() {
        assert!(read_only_command_allowed("uptime"));
        assert!(read_only_command_allowed(" df -h; "));
        assert!(!read_only_command_allowed("uptime; rm -rf /"));
        assert!(!read_only_command_allowed("bash -c 'id'"));
    }

    #[test]
    fn command_limits_reject_empty_and_nul() {
        assert!(validate_command("").is_err());
        assert!(validate_command("uptime\0").is_err());
        assert!(validate_command(&"x".repeat(MAX_COMMAND_BYTES + 1)).is_err());
        assert!(validate_command("uptime").is_ok());
    }

    #[test]
    fn sensitive_lines_are_redacted() {
        assert_eq!(redact_text("password=hunter2\nuptime"), "[redacted]\nuptime");
        assert_eq!(redact_text("Bearer abc.def"), "[redacted]");
    }

    #[test]
    fn approval_hash_is_stable_and_argument_bound() {
        let a = serde_json::json!({ "serverId": "s1", "command": "uptime" });
        let b = serde_json::json!({ "command": "uptime", "serverId": "s1" });
        assert_eq!(args_hash("ssh_exec", &a), args_hash("ssh_exec", &b));
        assert_ne!(args_hash("ssh_exec", &a), args_hash("ssh_exec", &serde_json::json!({ "serverId": "s1", "command": "id" })));
    }
}
