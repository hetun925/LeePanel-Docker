//! Minimal authenticated MCP (Model Context Protocol) endpoint.
//!
//! Scope of this module:
//! - JSON-RPC 2.0 over authenticated HTTP POST at `/api/mcp`.
//! - Independent bearer tokens, stored only as SHA-256 hashes in the existing
//!   `settings` table (no schema migration).
//! - Explicit per-server/tool authorizations, stored in the same table as JSON.
//! - Read-only tools plus `ssh_exec` / `docker_restart` behind human approval.
//! - Strict argument validation, canonical target-bound approval hashing,
//!   bounded output separation (stdout/stderr/error), unified secret redaction,
//!   concurrency/rate limiting, and full audit + lazy execution detail lookup.
//!
//! This is not a general-purpose remote shell. Commands still run through the
//! existing SSH manager and the target server's configured account; the MCP
//! token never contains or returns SSH credentials.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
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
const EXECUTION_DETAILS_KEY: &str = "mcp.execution_details.v1";
const MAX_TOKENS: usize = 32;
const MAX_STORED_TOKENS: usize = 64;
const MAX_EXECUTIONS: usize = 200;
const MAX_APPROVALS: usize = 100;
const APPROVAL_TTL_SECS: i64 = 10 * 60;
const TOKEN_TTL_SECS: i64 = 30 * 24 * 60 * 60;
const RATE_WINDOW_SECS: u64 = 60;
const RATE_LIMIT: usize = 60;
const MAX_ACTIVE_PER_TOKEN: usize = 2;
const MAX_COMMAND_BYTES: usize = 8 * 1024;
const MAX_STDOUT_BYTES: usize = 32 * 1024;
const MAX_STDERR_BYTES: usize = 32 * 1024;
const MAX_ERROR_BYTES: usize = 4 * 1024;
const MAX_MCP_RESPONSE_BYTES: usize = 64 * 1024;
const SUMMARY_MAX_CHARS: usize = 512;
const SUMMARY_MAX_LINES: usize = 4;
const SSH_CONNECT_TIMEOUT_SECS: u64 = 20;
const SSH_COMMAND_TIMEOUT_SECS: u64 = 60;

static STARTED_AT: OnceLock<i64> = OnceLock::new();
static RATE: OnceLock<Mutex<HashMap<String, VecDeque<Instant>>>> = OnceLock::new();
static ACTIVE: OnceLock<Mutex<HashMap<String, usize>>> = OnceLock::new();
// Lock ordering whenever multiple locks are acquired: TOKEN_LOCK -> AUTH_LOCK -> APPROVAL_LOCK.
static TOKEN_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static AUTH_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static APPROVAL_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static EXECUTION_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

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
    #[serde(default)]
    target_host: String,
    #[serde(default)]
    target_port: u16,
    #[serde(default)]
    target_username: String,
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
    #[serde(default)]
    exit_code: Option<i32>,
    #[serde(default)]
    truncated: bool,
    #[serde(default)]
    has_details: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct McpExecutionDetail {
    pub id: String,
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i32>,
    pub error: Option<String>,
    pub truncated: bool,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
}

struct NormalizedOutcome {
    stdout: String,
    stderr: String,
    exit_code: Option<i32>,
    error: Option<String>,
    stdout_truncated: bool,
    stderr_truncated: bool,
    truncated: bool,
    summary: String,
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

/// Decode objects before conversion to `Value`, which otherwise silently keeps
/// the last duplicate key. The rule applies recursively to operation arguments.
pub(crate) struct UniqueJson(pub(crate) Value);

impl<'de> Deserialize<'de> for UniqueJson {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct UniqueVisitor;
        impl<'de> serde::de::Visitor<'de> for UniqueVisitor {
            type Value = UniqueJson;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("JSON with unique object field names")
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(UniqueJson(Value::Null))
            }
            fn visit_bool<E: serde::de::Error>(self, value: bool) -> Result<Self::Value, E> {
                Ok(UniqueJson(Value::Bool(value)))
            }
            fn visit_i64<E: serde::de::Error>(self, value: i64) -> Result<Self::Value, E> {
                Ok(UniqueJson(Value::from(value)))
            }
            fn visit_u64<E: serde::de::Error>(self, value: u64) -> Result<Self::Value, E> {
                Ok(UniqueJson(Value::from(value)))
            }
            fn visit_f64<E: serde::de::Error>(self, value: f64) -> Result<Self::Value, E> {
                serde_json::Number::from_f64(value)
                    .map(|number| UniqueJson(Value::Number(number)))
                    .ok_or_else(|| E::custom("non-finite JSON number"))
            }
            fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Self::Value, E> {
                Ok(UniqueJson(Value::String(value.to_string())))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut values = Vec::new();
                while let Some(UniqueJson(value)) = seq.next_element()? {
                    values.push(value);
                }
                Ok(UniqueJson(Value::Array(values)))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut values = serde_json::Map::new();
                while let Some(key) = map.next_key::<String>()? {
                    if values.contains_key(&key) {
                        // Do not echo attacker-controlled field names into logs.
                        return Err(serde::de::Error::custom("duplicate JSON field"));
                    }
                    let UniqueJson(value) = map.next_value()?;
                    values.insert(key, value);
                }
                Ok(UniqueJson(Value::Object(values)))
            }
        }
        deserializer.deserialize_any(UniqueVisitor)
    }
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

fn days_from_civil(year: i64, month: u32, day: u32) -> Option<i64> {
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let is_leap = (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0);
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => if is_leap { 29 } else { 28 },
        _ => return None,
    };
    if day > max_day {
        return None;
    }
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = month as i64;
    let d = day as u64;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) as u64 + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe as i64 - 719_468)
}

/// Strictly parse an RFC3339 timestamp (`YYYY-MM-DDTHH:MM:SS[.fff](Z|±HH:MM)`)
/// into UTC epoch seconds. Returns `None` for any malformed string so expiry
/// checks always fail closed.
fn parse_rfc3339_epoch(raw: &str) -> Option<i64> {
    let s = raw.trim();
    if s.len() < 20 {
        return None;
    }
    let bytes = s.as_bytes();
    if bytes[4] != b'-'
        || bytes[7] != b'-'
        || !matches!(bytes[10], b'T' | b't')
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return None;
    }
    let year: i64 = s[0..4].parse().ok()?;
    let month: u32 = s[5..7].parse().ok()?;
    let day: u32 = s[8..10].parse().ok()?;
    let hour: u32 = s[11..13].parse().ok()?;
    let minute: u32 = s[14..16].parse().ok()?;
    let second: u32 = s[17..19].parse().ok()?;
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }

    let mut rest = &s[19..];
    if let Some(after_dot) = rest.strip_prefix('.') {
        let frac_len = after_dot
            .bytes()
            .take_while(|b| b.is_ascii_digit())
            .count();
        if frac_len == 0 || frac_len > 9 {
            return None;
        }
        rest = &after_dot[frac_len..];
    }

    let tz_offset_secs: i64 = if rest == "Z" || rest == "z" {
        0
    } else if rest.len() == 6
        && matches!(rest.as_bytes()[0], b'+' | b'-')
        && rest.as_bytes()[3] == b':'
    {
        let sign = if rest.as_bytes()[0] == b'+' { 1 } else { -1 };
        let tz_h: i64 = rest[1..3].parse().ok()?;
        let tz_m: i64 = rest[4..6].parse().ok()?;
        if tz_h > 23 || tz_m > 59 {
            return None;
        }
        sign * (tz_h * 3600 + tz_m * 60)
    } else {
        return None;
    };

    let days = days_from_civil(year, month, day)?;
    let local_secs = days
        .checked_mul(86_400)?
        .checked_add((hour as i64) * 3600 + (minute as i64) * 60 + (second as i64))?;
    local_secs.checked_sub(tz_offset_secs)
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

fn load_execution_details(ctx: &WebContext) -> Result<HashMap<String, McpExecutionDetail>, String> {
    let Some(raw) = get_setting(&ctx.db, EXECUTION_DETAILS_KEY)? else {
        return Ok(HashMap::new());
    };
    if raw.trim().is_empty() {
        return Ok(HashMap::new());
    }
    serde_json::from_str(&raw).map_err(|e| format!("invalid {}: {}", EXECUTION_DETAILS_KEY, e))
}

fn save_execution_details(
    ctx: &WebContext,
    details: &HashMap<String, McpExecutionDetail>,
) -> Result<(), String> {
    let raw = serde_json::to_string(details)
        .map_err(|e| format!("serialize {}: {}", EXECUTION_DETAILS_KEY, e))?;
    set_setting(&ctx.db, EXECUTION_DETAILS_KEY, &raw)
}

fn save_execution_with_detail(
    ctx: &WebContext,
    execution: McpExecution,
    detail: Option<McpExecutionDetail>,
) -> Result<(), String> {
    let lock = EXECUTION_LOCK.get_or_init(|| Mutex::new(()));
    let _guard = lock
        .lock()
        .map_err(|_| "execution lock poisoned".to_string())?;
    let mut list = load_executions(ctx)?;
    let mut details = load_execution_details(ctx)?;
    if let Some(detail) = detail {
        details.insert(execution.id.clone(), detail);
    }
    list.insert(0, execution);
    list.truncate(MAX_EXECUTIONS);
    let kept: HashSet<&str> = list.iter().map(|e| e.id.as_str()).collect();
    details.retain(|id, _| kept.contains(id.as_str()));
    save_json(ctx, EXECUTIONS_KEY, &list)?;
    save_execution_details(ctx, &details)?;
    Ok(())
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

fn authorization_active(auth: &McpAuthorization, now: i64) -> bool {
    match auth.expires_at.as_deref().map(str::trim) {
        None | Some("") => true,
        Some(raw) => parse_rfc3339_epoch(raw).map(|exp| exp > now).unwrap_or(false),
    }
}

fn authorization_for<'a>(
    authorizations: &'a [McpAuthorization],
    token_id: &str,
    server_id: &str,
    tool: &str,
    now: i64,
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

fn redact_pem_blocks(value: &str) -> String {
    let mut result = String::with_capacity(value.len());
    let mut rest = value;
    loop {
        let lower = rest.to_ascii_lowercase();
        let Some(begin_pos) = lower.find("-----begin ") else {
            result.push_str(rest);
            break;
        };
        let after_begin = &lower[begin_pos..];
        let Some(header_end_rel) = after_begin.find("-----") else {
            result.push_str(rest);
            break;
        };
        // Find the closing "-----" of the BEGIN header line.
        let after_prefix = &after_begin[5..];
        let Some(close_rel) = after_prefix.find("-----") else {
            result.push_str(rest);
            break;
        };
        let header = &after_prefix[..close_rel];
        let _ = header_end_rel;
        if !header.contains("private key") {
            let advance = begin_pos + 5 + close_rel + 5;
            result.push_str(&rest[..advance]);
            rest = &rest[advance..];
            continue;
        }
        result.push_str(&rest[..begin_pos]);
        result.push_str("[redacted]");
        let body_start = begin_pos + 5 + close_rel + 5;
        let body_lower = &lower[body_start..];
        if let Some(end_pos) = body_lower.find("-----end ") {
            let after_end = &body_lower[end_pos + 5..];
            if let Some(end_close) = after_end.find("-----") {
                rest = &rest[body_start + end_pos + 5 + end_close + 5..];
                continue;
            }
        }
        // Unterminated PEM private key block: fail closed through EOF.
        break;
    }
    result
}

fn redact_mcp_tokens(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(pos) = rest.find("mcp_") {
        let before_ok = pos == 0
            || !rest[..pos]
                .chars()
                .next_back()
                .map(|c| c.is_ascii_alphanumeric() || c == '_')
                .unwrap_or(false);
        if !before_ok {
            out.push_str(&rest[..pos + 4]);
            rest = &rest[pos + 4..];
            continue;
        }
        let after = &rest[pos + 4..];
        let token_len = after
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
            .count();
        if token_len >= 8 {
            out.push_str(&rest[..pos]);
            out.push_str("[redacted]");
            rest = &after[token_len..];
        } else {
            out.push_str(&rest[..pos + 4]);
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

pub(crate) fn redact_text(value: &str) -> String {
    let without_pem = redact_pem_blocks(value);
    without_pem
        .lines()
        .map(|line| {
            let lower = line.to_ascii_lowercase();
            let sensitive = [
                "password",
                "passwd",
                "passphrase",
                "token",
                "secret",
                "private_key",
                "private-key",
                "api_key",
                "api-key",
                "credential",
                "bearer ",
                "authorization:",
                "x-csrf-token",
                "cookie:",
                "set-cookie:",
            ]
            .iter()
            .any(|needle| lower.contains(needle));
            if sensitive {
                "[redacted]".to_string()
            } else {
                redact_mcp_tokens(line)
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Truncate UTF-8 safely to `max_bytes`, returning `(text, truncated)`.
fn truncate_utf8_bytes(value: &str, max_bytes: usize) -> (String, bool) {
    if value.len() <= max_bytes {
        return (value.to_string(), false);
    }
    let mut cut = max_bytes;
    while cut > 0 && !value.is_char_boundary(cut) {
        cut -= 1;
    }
    (value[..cut].to_string(), true)
}

fn build_concise_summary(
    stdout: &str,
    stderr: &str,
    error: Option<&str>,
    exit_code: Option<i32>,
    truncated: bool,
) -> String {
    // Error-first priority so failed/timed-out/denied causes are always visible
    // in the collapsed summary row.
    let source = if let Some(err) = error.filter(|s| !s.trim().is_empty()) {
        if !stderr.trim().is_empty() && !err.contains(stderr.trim()) {
            format!("{}\n{}", err.trim(), stderr.trim())
        } else {
            err.trim().to_string()
        }
    } else if exit_code.map(|c| c != 0).unwrap_or(false) && !stderr.trim().is_empty() {
        stderr.trim().to_string()
    } else if !stdout.trim().is_empty() {
        stdout.trim().to_string()
    } else if !stderr.trim().is_empty() {
        stderr.trim().to_string()
    } else if truncated {
        "[output truncated]".to_string()
    } else {
        String::new()
    };

    let normalized = source.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let limited = lines
        .iter()
        .take(SUMMARY_MAX_LINES)
        .copied()
        .collect::<Vec<_>>()
        .join("\n");
    let chars: Vec<char> = limited.chars().collect();
    if chars.len() > SUMMARY_MAX_CHARS || lines.len() > SUMMARY_MAX_LINES {
        let mut s: String = chars.into_iter().take(SUMMARY_MAX_CHARS - 1).collect();
        s.push('…');
        s
    } else {
        limited
    }
}

fn normalize_outcome(
    raw_stdout: &str,
    raw_stderr: &str,
    raw_exit_code: Option<i32>,
    raw_error: Option<&str>,
) -> NormalizedOutcome {
    let clean_stdout = redact_text(raw_stdout);
    let clean_stderr = redact_text(raw_stderr);
    let clean_error = raw_error.map(redact_text).or_else(|| {
        raw_exit_code.filter(|code| *code < 0).map(|_| {
            "SSH channel closed without an exit status; remote outcome is unknown".to_string()
        })
    });

    // Russh uses -1 as a sentinel when ExitStatus was never received.
    let exit_code = raw_exit_code.filter(|c| *c >= 0);

    let (stdout, stdout_truncated) = truncate_utf8_bytes(&clean_stdout, MAX_STDOUT_BYTES);
    let (stderr, stderr_truncated) = truncate_utf8_bytes(&clean_stderr, MAX_STDERR_BYTES);
    let (error, error_truncated) = match clean_error {
        Some(err) if !err.trim().is_empty() => {
            let (t, tr) = truncate_utf8_bytes(&err, MAX_ERROR_BYTES);
            (Some(t), tr)
        }
        _ => (None, false),
    };
    let truncated = stdout_truncated || stderr_truncated || error_truncated;
    let summary = build_concise_summary(&stdout, &stderr, error.as_deref(), exit_code, truncated);

    NormalizedOutcome {
        stdout,
        stderr,
        exit_code,
        error,
        stdout_truncated,
        stderr_truncated,
        truncated,
        summary,
    }
}

fn sanitize_error_message(error: &str) -> String {
    let redacted = redact_text(error);
    let (bounded, truncated) = truncate_utf8_bytes(&redacted, MAX_ERROR_BYTES);
    if truncated {
        format!("{}\n[error truncated at {} bytes]", bounded, MAX_ERROR_BYTES)
    } else {
        bounded
    }
}

fn format_mcp_tool_text(outcome: &NormalizedOutcome) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !outcome.stdout.is_empty() {
        let mut s = outcome.stdout.clone();
        if outcome.stdout_truncated {
            s.push_str(&format!("\n[stdout truncated at {} bytes]", MAX_STDOUT_BYTES));
        }
        parts.push(s);
    }
    if !outcome.stderr.is_empty() {
        let mut s = if parts.is_empty() {
            outcome.stderr.clone()
        } else {
            format!("[stderr]\n{}", outcome.stderr)
        };
        if outcome.stderr_truncated {
            s.push_str(&format!("\n[stderr truncated at {} bytes]", MAX_STDERR_BYTES));
        }
        parts.push(s);
    }
    if let Some(ref err) = outcome.error {
        parts.push(format!("[error] {}", err));
    }
    let combined = parts.join("\n");
    let (bounded, truncated) = truncate_utf8_bytes(&combined, MAX_MCP_RESPONSE_BYTES);
    if truncated {
        format!("{}\n[output truncated at {} bytes]", bounded, MAX_MCP_RESPONSE_BYTES)
    } else {
        bounded
    }
}

fn validate_docker_container_name(value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 128
        || value.starts_with('.')
        || value.starts_with('-')
        || !value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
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

/// Strictly validate tool argument object: rejects non-objects and any unknown
/// keys (`additionalProperties: false`).
fn require_strict_object<'a>(
    args: &'a Value,
    allowed_keys: &[&str],
) -> Result<&'a serde_json::Map<String, Value>, String> {
    let map = args
        .as_object()
        .ok_or_else(|| "tool arguments must be a JSON object".to_string())?;
    for key in map.keys() {
        if !allowed_keys.contains(&key.as_str()) {
            return Err(format!("unknown argument: {}", key));
        }
    }
    Ok(map)
}

fn require_string_arg(
    map: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<String, String> {
    let value = map
        .get(key)
        .ok_or_else(|| format!("{} is required", key))?;
    let s = value
        .as_str()
        .ok_or_else(|| format!("{} must be a string", key))?;
    if s.trim().is_empty() {
        return Err(format!("{} is required", key));
    }
    Ok(s.to_string())
}

fn optional_u64_in_range(
    map: &serde_json::Map<String, Value>,
    key: &str,
    default: u64,
    min: u64,
    max: u64,
) -> Result<u64, String> {
    match map.get(key) {
        None => Ok(default),
        Some(value) => {
            let Some(n) = value.as_u64() else {
                return Err(format!("{} must be an integer between {} and {}", key, min, max));
            };
            if n < min || n > max {
                return Err(format!("{} must be between {} and {}", key, min, max));
            }
            Ok(n)
        }
    }
}

/// Unambiguous canonical hash binding tool name, target server identity
/// (serverId, host, port, username), and explicit field-named normalized
/// arguments. Prevents field-identity collisions and target swapping.
fn canonical_args_hash(
    tool: &str,
    connection: &Connection,
    normalized_args: BTreeMap<&str, Value>,
) -> String {
    let canonical = json!({
        "v": 2,
        "tool": tool,
        "target": {
            "serverId": connection.id,
            "host": connection.host,
            "port": connection.port,
            "username": connection.username,
        },
        "args": normalized_args,
    });
    sha256_hex(&canonical.to_string())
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
    let safe = sanitize_error_message(message);
    Json(json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": -32000, "message": safe }
    }))
    .into_response()
}

fn unauthorized(message: &str) -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({ "error": sanitize_error_message(message) })),
    )
        .into_response()
}

fn authenticate(ctx: &WebContext, headers: &HeaderMap) -> Result<McpToken, String> {
    let lock = TOKEN_LOCK.get_or_init(|| Mutex::new(()));
    let _guard = lock
        .lock()
        .map_err(|_| "token lock poisoned".to_string())?;
    let raw = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| {
            value
                .strip_prefix("Bearer ")
                .or_else(|| value.strip_prefix("bearer "))
        })
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "missing bearer token".to_string())?;
    let digest = sha256_hex(raw);
    let now = now_secs();
    let mut tokens = load_tokens(ctx)?;
    let index = tokens
        .iter()
        .position(|token| {
            token_is_active(token, now)
                && bool::from(token.token_hash.as_bytes().ct_eq(digest.as_bytes()))
        })
        .ok_or_else(|| "invalid or expired token".to_string())?;
    tokens[index].last_used_at = Some(now);
    save_tokens(ctx, &tokens)?;
    Ok(tokens[index].clone())
}

fn check_rate(token_id: &str) -> Result<(), String> {
    let map = RATE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = map
        .lock()
        .map_err(|_| "rate limiter unavailable".to_string())?;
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
    let mut guard = map
        .lock()
        .map_err(|_| "concurrency limiter unavailable".to_string())?;
    let count = guard.entry(token_id.to_string()).or_insert(0);
    if *count >= MAX_ACTIVE_PER_TOKEN {
        return Err("too many concurrent MCP requests for this token".into());
    }
    *count += 1;
    Ok(ActiveGuard {
        token_id: token_id.to_string(),
    })
}

fn server_by_id(ctx: &WebContext, server_id: &str) -> Result<Connection, String> {
    let conn = ctx
        .db
        .lock()
        .map_err(|_| "database lock poisoned".to_string())?;
    ConfigManager::list(&conn)
        .into_iter()
        .find(|connection| connection.id == server_id)
        .ok_or_else(|| "server not found".to_string())
}

pub(crate) fn ops_connection(ctx: &WebContext, server_id: &str) -> Result<Connection, String> {
    server_by_id(ctx, server_id)
}

/// Called while the operation transaction owns the database lock. No cached
/// token/grant can revive a revoked token or extend an expired one.
pub(crate) fn ops_token_active_conn(conn: &crate::db::SqliteConn, token_id: &str) -> Result<(), String> {
    let raw: Option<String> = conn.query_row("SELECT value FROM settings WHERE key=?1", [TOKENS_KEY], |r| r.get(0))
        .optional().map_err(|e| e.to_string())?;
    let tokens: Vec<McpToken> = serde_json::from_str(raw.as_deref().unwrap_or("[]")).map_err(|e| e.to_string())?;
    if tokens.iter().any(|t| t.id == token_id && token_is_active(t, now_secs())) { Ok(()) }
    else { Err("MCP token is revoked or expired".into()) }
}

pub(crate) fn ops_identity_conn(conn: &crate::db::SqliteConn, server_id: &str) -> Result<Value, String> {
    credentials::require_config_consistent(conn,server_id)?;
    let connection = ConfigManager::list(conn).into_iter().find(|c| c.id == server_id).ok_or("server not found")?;
    let endpoint = crate::db::KnownHostsManager::endpoint(&connection.host, connection.port);
    let mut stmt = conn.prepare("SELECT key_type,fingerprint FROM known_hosts WHERE host=?1 ORDER BY key_type")
        .map_err(|e| e.to_string())?;
    let keys: Vec<Value> = stmt.query_map([endpoint], |r| Ok(json!({"keyType": r.get::<_,String>(0)?, "fingerprint":r.get::<_,String>(1)?})))
        .map_err(|e| e.to_string())?.collect::<Result<_,_>>().map_err(|e| e.to_string())?;
    if keys.is_empty() { return Err("Trust this server's exact host and SSH port from a Web terminal before enabling operations".into()); }
    Ok(json!({"serverId": connection.id, "host": connection.host, "port": connection.port,
        "username": connection.username, "authType": connection.auth_type, "authMode":connection.auth_mode,
        "keyRef":connection.key_path, "hostKeys":keys}))
}

pub(crate) fn ops_identity(ctx: &WebContext, server_id: &str) -> Result<Value, String> {
    let conn = ctx.db.lock().map_err(|_| "database lock poisoned")?;
    ops_identity_conn(&conn, server_id)
}

pub(crate) async fn ops_remote_exec(ctx: &WebContext, server_id: &str, command: &str, timeout: u64) -> Result<(String,String,i32),String> {
    let identity = ops_identity(ctx, server_id)?;
    ops_remote_exec_bound(ctx, server_id, command, timeout, &identity).await
}

/// Internal adapter-only transport. Never registered as an MCP/Web command.
/// Uses the configured login account unchanged; sudo is exclusively the
/// adapter's explicit `sudo -n`, never the legacy password wrapper.
pub(crate) async fn ops_remote_exec_bound(ctx: &WebContext, server_id: &str, command: &str, timeout: u64, expected_identity: &Value) -> Result<(String,String,i32),String> {
    super::ops::recheck_dispatch(ctx)?;
    let (connection,password,passphrase,key_path) = {
        let _snapshot=credentials::config_snapshot_lock()?;
        // Read the identity and connection under the same lock so a concurrent
        // edit cannot redirect the credentials between these two reads.
        let connection={let conn = ctx.db.lock().map_err(|_| "database lock poisoned")?;
            if ops_identity_conn(&conn, server_id)? != *expected_identity {
                return Err("server identity changed; create a new plan".into());
            }
            ConfigManager::list(&conn).into_iter().find(|c| c.id == server_id)
                .ok_or("server not found")?};
        let password = credentials::store_get(server_id, CredKind::Password)?;
        let passphrase = credentials::store_get(server_id, CredKind::Passphrase)?;
        let key_path = resolve_key_path(ctx, &connection)?;
        (connection,password,passphrase,key_path)
    };
    let session_id = format!("ops-{}", uuid::Uuid::new_v4());
    let pins = expected_identity["hostKeys"].as_array().ok_or("Missing pinned host keys")?.iter()
        .filter_map(|k| k["fingerprint"].as_str().map(str::to_owned)).collect::<Vec<_>>();
    if pins.is_empty() { return Err("Missing pinned host keys".into()); }
    let connect = ssh::SshManager::do_connect_with_pins(session_id.clone(), connection.host.clone(), connection.port,
        connection.username.clone(), password, key_path, passphrase, "direct_root".into(), None, ctx.app.clone(), 120, 40, Some(pins));
    let result = async {
        let session = tokio::time::timeout(Duration::from_secs(20), connect).await
            .map_err(|_| "SSH connection timed out".to_string())??;
        ctx.ssh_mgr.lock().await.insert_session(session_id.clone(), session.clone(), ctx.app.clone());
        if ops_identity(ctx, server_id)? != *expected_identity { return Err("server identity changed during SSH setup".into()); }
        super::ops::recheck_dispatch(ctx)?;
        ssh::session_exec_with_output(&session, command, timeout.clamp(1, 1800)).await
    }.await;
    disconnect_server(ctx, &session_id).await;
    result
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
    Ok(config
        .get("keyPath")
        .and_then(Value::as_str)
        .map(str::to_string))
}

fn cleanup_pending_handshake_state(ctx: &WebContext, session_id: &str) {
    if let Ok(mut pending) = ctx.host_key_pending.lock() {
        pending.remove(session_id);
    }
    if let Ok(mut pending) = ctx.tfa_code_pending.lock() {
        pending.remove(session_id);
    }
}

/// Establish an isolated, temporary SSH session for one MCP tool call without
/// holding the global `SshManager` mutex across the TCP/SSH handshake.
async fn connect_server(ctx: &WebContext, connection: &Connection) -> Result<String, String> {
    if connection.auth_mode == "sudo" {
        return Err("MCP execution is disabled for sudo-mode connections in this phase; use a dedicated non-root account with an explicit command allowlist.".into());
    }
    let (password,passphrase,key_path)={
        let _snapshot=credentials::config_snapshot_lock()?;
        {let conn=ctx.db.lock().map_err(|_|"database lock poisoned")?;
            credentials::require_config_consistent(&conn,&connection.id)?;
            let current=ConfigManager::list(&conn).into_iter().find(|c|c.id==connection.id).ok_or("server not found")?;
            if current.host!=connection.host || current.port!=connection.port || current.username!=connection.username
                || current.auth_type!=connection.auth_type || current.auth_mode!=connection.auth_mode || current.key_path!=connection.key_path {
                return Err("Target server configuration changed; retry using its current authorization".into());
            }
        }
        (credentials::store_get(&connection.id, CredKind::Password)?,credentials::store_get(&connection.id, CredKind::Passphrase)?,resolve_key_path(ctx, connection)?)
    };
    let session_id = format!("mcp-{}", uuid::Uuid::new_v4());
    let app = ctx.app.clone();
    let sid = session_id.clone();
    let host = connection.host.clone();
    let username = connection.username.clone();
    let auth_mode = connection.auth_mode.clone();
    let port = connection.port;

    let connect_fut = ssh::SshManager::do_connect(
        sid,
        host,
        port,
        username,
        password,
        key_path,
        passphrase,
        auth_mode,
        None,
        app.clone(),
        120,
        40,
    );

    match tokio::time::timeout(Duration::from_secs(SSH_CONNECT_TIMEOUT_SECS), connect_fut).await {
        Ok(Ok(session)) => {
            let manager = ctx.ssh_mgr.lock().await;
            manager.insert_session(session_id.clone(), session, app);
            Ok(session_id)
        }
        Ok(Err(error)) => {
            cleanup_pending_handshake_state(ctx, &session_id);
            ctx.app.clear_output_buffer(&session_id);
            Err(error)
        }
        Err(_) => {
            cleanup_pending_handshake_state(ctx, &session_id);
            disconnect_server(ctx, &session_id).await;
            Err(
                "SSH connection timed out. A first-contact host key may need to be trusted from the LeePanel UI first."
                    .into(),
            )
        }
    }
}

/// Disconnect and remove a temporary MCP SSH session without holding the global
/// `SshManager` mutex across network shutdown.
async fn disconnect_server(ctx: &WebContext, session_id: &str) {
    cleanup_pending_handshake_state(ctx, session_id);
    ctx.app.clear_output_buffer(session_id);
    let removed = {
        let manager = ctx.ssh_mgr.lock().await;
        manager.cache.clear_session(session_id);
        manager.remove_session(session_id)
    };
    if let Some(session) = removed {
        let _ = tokio::time::timeout(Duration::from_secs(3), ssh::session_disconnect(&session)).await;
    }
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
    host: &str,
    username: &str,
    tool: &str,
    command: &str,
    result: &str,
    detail: &str,
) {
    if let Ok(conn) = ctx.db.lock() {
        let (safe_detail, _) = truncate_utf8_bytes(&redact_text(detail), MAX_ERROR_BYTES);
        let (safe_cmd, _) = truncate_utf8_bytes(&redact_text(command), MAX_COMMAND_BYTES);
        audit::audit_log(
            &conn,
            host,
            username,
            &format!("mcp:{}", tool),
            &safe_cmd,
            result,
            &safe_detail,
        );
    }
}

fn record_outcome(
    ctx: &WebContext,
    token: &McpToken,
    tool: &str,
    server_id: &str,
    server_name: &str,
    command: &str,
    outcome: &NormalizedOutcome,
    status: &str,
    approval: &str,
) -> Result<(), String> {
    let id = uuid::Uuid::new_v4().to_string();
    let has_details = !outcome.stdout.is_empty()
        || !outcome.stderr.is_empty()
        || outcome.error.is_some();
    let execution = McpExecution {
        id: id.clone(),
        token_id: token.id.clone(),
        token_name: token.name.clone(),
        tool: tool.to_string(),
        server_id: server_id.to_string(),
        server_name: server_name.to_string(),
        command: redact_text(command),
        result: outcome.summary.clone(),
        status: status.to_string(),
        approval: approval.to_string(),
        executed_at: iso8601(now_secs()),
        exit_code: outcome.exit_code,
        truncated: outcome.truncated,
        has_details,
    };
    let detail = if has_details {
        Some(McpExecutionDetail {
            id,
            stdout: outcome.stdout.clone(),
            stderr: outcome.stderr.clone(),
            exit_code: outcome.exit_code,
            error: outcome.error.clone(),
            truncated: outcome.truncated,
            stdout_truncated: outcome.stdout_truncated,
            stderr_truncated: outcome.stderr_truncated,
        })
    } else {
        None
    };
    save_execution_with_detail(ctx, execution, detail)
}

fn approval_matches(
    approval: &McpApproval,
    token_id: &str,
    tool: &str,
    server_id: &str,
    connection: &Connection,
    hash: &str,
    now: i64,
) -> bool {
    let target_matches = approval.target_host.is_empty()
        || (approval.target_host == connection.host
            && approval.target_port == connection.port
            && approval.target_username == connection.username);
    approval.token_id == token_id
        && approval.tool == tool
        && approval.server_id == server_id
        && target_matches
        && approval.args_hash == hash
        && approval.expires_at > now
}

/// Caller holds TOKEN_LOCK then AUTH_LOCK. Never trust the token or connection
/// snapshot captured before an asynchronous SSH handshake.
fn validate_current_authority(
    ctx: &WebContext,
    token: &McpToken,
    tool: &str,
    connection: &Connection,
) -> Result<McpAuthorization, String> {
    let now = now_secs();
    if !load_tokens(ctx)?.iter().any(|stored| stored.id == token.id && token_is_active(stored, now)) {
        return Err("MCP token is revoked or expired".into());
    }
    let authorizations = load_authorizations(ctx)?;
    let authorization = authorization_for(&authorizations, &token.id, &connection.id, tool, now)
        .ok_or("server/tool authorization was revoked or expired")?;
    let current = server_by_id(ctx, &connection.id)?;
    if current.host != connection.host
        || current.port != connection.port
        || current.username != connection.username
        || current.auth_mode != connection.auth_mode
        || authorization.host != current.host
        || authorization.username != current.username
    {
        return Err("target server configuration changed; review its authorization again".into());
    }
    Ok(authorization.clone())
}

fn recheck_execution_authority(
    ctx: &WebContext,
    token: &McpToken,
    tool: &str,
    connection: &Connection,
) -> Result<(), String> {
    let _tokens = TOKEN_LOCK.get_or_init(|| Mutex::new(())).lock()
        .map_err(|_| "token lock poisoned".to_string())?;
    let _authorizations = AUTH_LOCK.get_or_init(|| Mutex::new(())).lock()
        .map_err(|_| "authorization lock poisoned".to_string())?;
    validate_current_authority(ctx, token, tool, connection).map(|_| ())
}

/// Recheck the current approval policy at dispatch, while holding the same
/// locks as authorization updates. The pre-handshake grant may have allowed
/// this read-only command without approval before an administrator tightened it.
fn recheck_unapproved_ssh_exec_authority(
    ctx: &WebContext,
    token: &McpToken,
    connection: &Connection,
) -> Result<(), String> {
    let _tokens = TOKEN_LOCK.get_or_init(|| Mutex::new(())).lock()
        .map_err(|_| "token lock poisoned".to_string())?;
    let _authorizations = AUTH_LOCK.get_or_init(|| Mutex::new(())).lock()
        .map_err(|_| "authorization lock poisoned".to_string())?;
    let current = validate_current_authority(ctx, token, "ssh_exec", connection)?;
    if current.require_approval || current.command_policy == "approval-required" {
        return Err("server/tool authorization now requires human approval; retry to request approval".into());
    }
    if !matches!(current.command_policy.as_str(), "read-only" | "allowlist") {
        return Err("unknown command policy; denying execution".into());
    }
    Ok(())
}

enum ApprovalClaim {
    Approved(String),
    Pending(String),
}

/// Linearization point for an approved command after its SSH handshake. A
/// claimed record is still revocable; only this transition commits dispatch.
fn consume_claimed_approval(
    ctx: &WebContext,
    token: &McpToken,
    tool: &str,
    connection: &Connection,
    hash: &str,
    approval_id: &str,
) -> Result<(), String> {
    let _tokens = TOKEN_LOCK.get_or_init(|| Mutex::new(())).lock()
        .map_err(|_| "token lock poisoned".to_string())?;
    let _authorizations = AUTH_LOCK.get_or_init(|| Mutex::new(())).lock()
        .map_err(|_| "authorization lock poisoned".to_string())?;
    let _approvals = APPROVAL_LOCK.get_or_init(|| Mutex::new(())).lock()
        .map_err(|_| "approval lock poisoned".to_string())?;
    validate_current_authority(ctx, token, tool, connection)?;
    let now = now_secs();
    let mut approvals = load_approvals(ctx)?;
    let claimed = approvals.iter_mut().find(|item| item.id == approval_id)
        .ok_or("approval is no longer available")?;
    if claimed.status != "claimed"
        || !approval_matches(claimed, &token.id, tool, &connection.id, connection, hash, now)
    {
        return Err("approval expired, was revoked, or was already consumed".into());
    }
    claimed.status = "used".to_string();
    claimed.decided_at = Some(now);
    save_approvals(ctx, &approvals)
}

/// Claim or create an approval while holding one process-wide lock. Approved
/// records are marked claimed before any network work, so two concurrent calls
/// cannot execute the same approval and a failed execution does not make it
/// replayable.
fn claim_approval(
    ctx: &WebContext,
    token: &McpToken,
    tool: &str,
    connection: &Connection,
    command: &str,
    hash: &str,
) -> Result<ApprovalClaim, String> {
    let _tokens = TOKEN_LOCK.get_or_init(|| Mutex::new(())).lock()
        .map_err(|_| "token lock poisoned".to_string())?;
    let _authorizations = AUTH_LOCK.get_or_init(|| Mutex::new(())).lock()
        .map_err(|_| "authorization lock poisoned".to_string())?;
    let lock = APPROVAL_LOCK.get_or_init(|| Mutex::new(()));
    let _guard = lock
        .lock()
        .map_err(|_| "approval lock poisoned".to_string())?;
    validate_current_authority(ctx, token, tool, connection)?;
    let now = now_secs();
    let mut approvals = load_approvals(ctx)?;
    if let Some(existing) = approvals.iter_mut().find(|item| {
        item.status == "approved"
            && approval_matches(item, &token.id, tool, &connection.id, connection, hash, now)
    }) {
        existing.status = "claimed".to_string();
        existing.decided_at = Some(now);
        let id = existing.id.clone();
        save_approvals(ctx, &approvals)?;
        return Ok(ApprovalClaim::Approved(id));
    }
    if let Some(existing) = approvals.iter().find(|item| {
        item.status == "pending"
            && approval_matches(item, &token.id, tool, &connection.id, connection, hash, now)
    }) {
        return Ok(ApprovalClaim::Pending(existing.id.clone()));
    }
    let approval = McpApproval {
        id: uuid::Uuid::new_v4().to_string(),
        token_id: token.id.clone(),
        token_name: token.name.clone(),
        tool: tool.to_string(),
        server_id: connection.id.clone(),
        target_host: connection.host.clone(),
        target_port: connection.port,
        target_username: connection.username.clone(),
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

fn record_denied_or_error(
    ctx: &WebContext,
    token: &McpToken,
    tool: &str,
    server_id: &str,
    server_name: &str,
    host: &str,
    username: &str,
    command: &str,
    status: &str,
    approval: &str,
    error_message: &str,
) -> Value {
    let outcome = normalize_outcome("", "", None, Some(error_message));
    audit_mcp(ctx, host, username, tool, command, status, &outcome.summary);
    let _ = record_outcome(
        ctx,
        token,
        tool,
        server_id,
        server_name,
        command,
        &outcome,
        status,
        approval,
    );
    json_text(format_mcp_tool_text(&outcome), true)
}

async fn tool_ssh_list_servers(
    ctx: &WebContext,
    token: &McpToken,
    args: &Value,
) -> Result<Value, String> {
    let _ = require_strict_object(args, &[])?;
    let now = now_secs();
    let authorizations = load_authorizations(ctx)?;
    let has_list_grant = authorizations.iter().any(|auth| {
        auth.token_id == token.id
            && authorization_active(auth, now)
            && auth.tools.iter().any(|t| t == "ssh_list_servers")
    });
    if !has_list_grant {
        return Ok(record_denied_or_error(
            ctx,
            token,
            "ssh_list_servers",
            "",
            "",
            "mcp",
            &token.name,
            "ssh_list_servers",
            "denied",
            "not-required",
            "server/tool is not authorized for this MCP client",
        ));
    }
    let connections: HashMap<String, Connection> = {
        let conn = ctx
            .db
            .lock()
            .map_err(|_| "database lock poisoned".to_string())?;
        ConfigManager::list(&conn)
            .into_iter()
            .map(|c| (c.id.clone(), c))
            .collect()
    };
    let mut seen = HashSet::new();
    let mut servers = Vec::new();
    for auth in authorizations {
        if auth.token_id == token.id
            && authorization_active(&auth, now)
            && auth.tools.iter().any(|t| t == "ssh_list_servers")
            && seen.insert(auth.server_id.clone())
        {
            if let Some(conn) = connections.get(&auth.server_id) {
                servers.push(json!({
                    "serverId": conn.id,
                    "name": conn.name,
                    "host": conn.host,
                    "username": conn.username,
                    "tools": auth.tools
                }));
            }
        }
    }
    let payload = json!({ "servers": servers });
    let serialized = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| payload.to_string());
    let outcome = normalize_outcome(&serialized, "", None, None);
    audit_mcp(
        ctx,
        "mcp",
        &token.name,
        "ssh_list_servers",
        "ssh_list_servers",
        "success",
        &format!("count={}", servers.len()),
    );
    record_outcome(
        ctx,
        token,
        "ssh_list_servers",
        "",
        "authorized-servers",
        "ssh_list_servers",
        &outcome,
        "success",
        "not-required",
    )?;
    Ok(json_content(payload, false))
}

async fn tool_ssh_get_status(
    ctx: &WebContext,
    token: &McpToken,
    args: &Value,
) -> Result<Value, String> {
    let map = require_strict_object(args, &["serverId"])?;
    let server_id = require_string_arg(map, "serverId")?;
    let cmd = "uptime; free -m; df -h";
    let now = now_secs();
    let authorizations = load_authorizations(ctx)?;
    if authorization_for(&authorizations, &token.id, &server_id, "ssh_get_status", now).is_none() {
        return Ok(record_denied_or_error(
            ctx,
            token,
            "ssh_get_status",
            &server_id,
            &server_id,
            "mcp",
            &token.name,
            cmd,
            "denied",
            "not-required",
            "server/tool is not authorized for this MCP client",
        ));
    }
    let connection = server_by_id(ctx, &server_id)?;
    recheck_execution_authority(ctx, token, "ssh_get_status", &connection)?;
    let session_id = match connect_server(ctx, &connection).await {
        Ok(sid) => sid,
        Err(err) => {
            return Ok(record_denied_or_error(
                ctx,
                token,
                "ssh_get_status",
                &server_id,
                &connection.name,
                &connection.host,
                &connection.username,
                cmd,
                "failed",
                "not-required",
                &err,
            ));
        }
    };
    let result = async {
        recheck_execution_authority(ctx, token, "ssh_get_status", &connection)?;
        let session = session_for(ctx, &session_id).await?;
        ssh::session_exec_with_output(&session, cmd, SSH_COMMAND_TIMEOUT_SECS).await
    }
    .await;
    disconnect_server(ctx, &session_id).await;

    match result {
        Ok((stdout, stderr, code)) => {
            let outcome = normalize_outcome(&stdout, &stderr, Some(code), None);
            let is_err = outcome.exit_code != Some(0) || outcome.error.is_some();
            let status = if is_err { "failed" } else { "success" };
            audit_mcp(
                ctx,
                &connection.host,
                &connection.username,
                "ssh_get_status",
                cmd,
                status,
                &format!("exit={:?}", outcome.exit_code),
            );
            record_outcome(
                ctx,
                token,
                "ssh_get_status",
                &server_id,
                &connection.name,
                cmd,
                &outcome,
                status,
                "not-required",
            )?;
            Ok(json_text(format_mcp_tool_text(&outcome), is_err))
        }
        Err(err) => Ok(record_denied_or_error(
            ctx,
            token,
            "ssh_get_status",
            &server_id,
            &connection.name,
            &connection.host,
            &connection.username,
            cmd,
            "failed",
            "not-required",
            &err,
        )),
    }
}

async fn tool_ssh_exec(
    ctx: &WebContext,
    token: &McpToken,
    args: &Value,
) -> Result<Value, String> {
    let map = require_strict_object(args, &["serverId", "command", "timeoutSec"])?;
    let server_id = require_string_arg(map, "serverId")?;
    let raw_command = require_string_arg(map, "command")?;
    validate_command(&raw_command)?;
    let command = raw_command.trim().to_string();
    let timeout = optional_u64_in_range(map, "timeoutSec", 30, 1, 60)?;

    let now = now_secs();
    let authorizations = load_authorizations(ctx)?;
    let Some(authorization) =
        authorization_for(&authorizations, &token.id, &server_id, "ssh_exec", now)
    else {
        return Ok(record_denied_or_error(
            ctx,
            token,
            "ssh_exec",
            &server_id,
            &server_id,
            "mcp",
            &token.name,
            &command,
            "denied",
            "not-required",
            "server/tool is not authorized for this MCP client",
        ));
    };
    let connection = server_by_id(ctx, &server_id)?;
    recheck_execution_authority(ctx, token, "ssh_exec", &connection)?;
    let policy = authorization.command_policy.as_str();
    if !matches!(policy, "read-only" | "allowlist" | "approval-required") {
        return Ok(record_denied_or_error(
            ctx,
            token,
            "ssh_exec",
            &server_id,
            &connection.name,
            &connection.host,
            &connection.username,
            &command,
            "denied",
            "not-required",
            "unknown command policy; denying execution",
        ));
    }
    if !read_only_command_allowed(&command) {
        return Ok(record_denied_or_error(
            ctx,
            token,
            "ssh_exec",
            &server_id,
            &connection.name,
            &connection.host,
            &connection.username,
            &command,
            "denied",
            "not-required",
            "free-form ssh_exec is disabled; only the fixed read-only command set is allowed in this phase",
        ));
    }

    let mut norm_args = BTreeMap::new();
    norm_args.insert("serverId", Value::String(server_id.clone()));
    norm_args.insert("command", Value::String(command.clone()));
    norm_args.insert("timeoutSec", Value::from(timeout));
    let hash = canonical_args_hash("ssh_exec", &connection, norm_args);

    let needs_approval = authorization.require_approval || policy == "approval-required";
    let approval_id = if needs_approval {
        match claim_approval(ctx, token, "ssh_exec", &connection, &command, &hash)? {
            ApprovalClaim::Pending(id) => return Ok(approval_required_result(&id)),
            ApprovalClaim::Approved(id) => Some(id),
        }
    } else {
        None
    };
    let approval_label = if approval_id.is_some() { "approved" } else { "not-required" };

    let session_id = match connect_server(ctx, &connection).await {
        Ok(sid) => sid,
        Err(err) => {
            return Ok(record_denied_or_error(
                ctx,
                token,
                "ssh_exec",
                &server_id,
                &connection.name,
                &connection.host,
                &connection.username,
                &command,
                "failed",
                approval_label,
                &err,
            ));
        }
    };
    let result = async {
        let session = session_for(ctx, &session_id).await?;
        if let Some(id) = approval_id.as_deref() {
            consume_claimed_approval(ctx, token, "ssh_exec", &connection, &hash, id)?;
        } else {
            recheck_unapproved_ssh_exec_authority(ctx, token, &connection)?;
        }
        ssh::session_exec_with_output(&session, &command, timeout).await
    }
    .await;
    disconnect_server(ctx, &session_id).await;

    match result {
        Ok((stdout, stderr, code)) => {
            let outcome = normalize_outcome(&stdout, &stderr, Some(code), None);
            let is_err = outcome.exit_code != Some(0) || outcome.error.is_some();
            let status = if is_err { "failed" } else { "success" };
            audit_mcp(
                ctx,
                &connection.host,
                &connection.username,
                "ssh_exec",
                &command,
                status,
                &format!("exit={:?}", outcome.exit_code),
            );
            record_outcome(
                ctx,
                token,
                "ssh_exec",
                &server_id,
                &connection.name,
                &command,
                &outcome,
                status,
                approval_label,
            )?;
            Ok(json_text(format_mcp_tool_text(&outcome), is_err))
        }
        Err(err) => Ok(record_denied_or_error(
            ctx,
            token,
            "ssh_exec",
            &server_id,
            &connection.name,
            &connection.host,
            &connection.username,
            &command,
            "failed",
            approval_label,
            &err,
        )),
    }
}

async fn tool_docker_list(
    ctx: &WebContext,
    token: &McpToken,
    args: &Value,
) -> Result<Value, String> {
    let map = require_strict_object(args, &["serverId"])?;
    let server_id = require_string_arg(map, "serverId")?;
    let cmd = "docker ps -a";
    let now = now_secs();
    let authorizations = load_authorizations(ctx)?;
    if authorization_for(&authorizations, &token.id, &server_id, "docker_list", now).is_none() {
        return Ok(record_denied_or_error(
            ctx,
            token,
            "docker_list",
            &server_id,
            &server_id,
            "mcp",
            &token.name,
            cmd,
            "denied",
            "not-required",
            "server/tool is not authorized for this MCP client",
        ));
    }
    let connection = server_by_id(ctx, &server_id)?;
    recheck_execution_authority(ctx, token, "docker_list", &connection)?;
    let session_id = match connect_server(ctx, &connection).await {
        Ok(sid) => sid,
        Err(err) => {
            return Ok(record_denied_or_error(
                ctx,
                token,
                "docker_list",
                &server_id,
                &connection.name,
                &connection.host,
                &connection.username,
                cmd,
                "failed",
                "not-required",
                &err,
            ));
        }
    };
    let result = async {
        recheck_execution_authority(ctx, token, "docker_list", &connection)?;
        let session = session_for(ctx, &session_id).await?;
        let cache = cache_for(ctx).await?;
        server::docker_container_list(&session, &*cache, &session_id).await
    }
    .await;
    disconnect_server(ctx, &session_id).await;

    match result {
        Ok(containers) => {
            let body =
                serde_json::to_string_pretty(&containers).unwrap_or_else(|_| "[]".to_string());
            // Underlying helper does not return a raw exit code; keep None.
            let outcome = normalize_outcome(&body, "", None, None);
            audit_mcp(
                ctx,
                &connection.host,
                &connection.username,
                "docker_list",
                cmd,
                "success",
                &format!("containers={}", containers.len()),
            );
            record_outcome(
                ctx,
                token,
                "docker_list",
                &server_id,
                &connection.name,
                cmd,
                &outcome,
                "success",
                "not-required",
            )?;
            Ok(json_text(format_mcp_tool_text(&outcome), false))
        }
        Err(err) => Ok(record_denied_or_error(
            ctx,
            token,
            "docker_list",
            &server_id,
            &connection.name,
            &connection.host,
            &connection.username,
            cmd,
            "failed",
            "not-required",
            &err,
        )),
    }
}

async fn tool_docker_logs(
    ctx: &WebContext,
    token: &McpToken,
    args: &Value,
) -> Result<Value, String> {
    let map = require_strict_object(args, &["serverId", "container", "tail"])?;
    let server_id = require_string_arg(map, "serverId")?;
    let container = require_string_arg(map, "container")?;
    validate_docker_container_name(&container)?;
    let tail = optional_u64_in_range(map, "tail", 100, 1, 500)?;
    let cmd = format!("docker logs --tail {} {}", tail, container);

    let now = now_secs();
    let authorizations = load_authorizations(ctx)?;
    if authorization_for(&authorizations, &token.id, &server_id, "docker_logs", now).is_none() {
        return Ok(record_denied_or_error(
            ctx,
            token,
            "docker_logs",
            &server_id,
            &server_id,
            "mcp",
            &token.name,
            &cmd,
            "denied",
            "not-required",
            "server/tool is not authorized for this MCP client",
        ));
    }
    let connection = server_by_id(ctx, &server_id)?;
    recheck_execution_authority(ctx, token, "docker_logs", &connection)?;
    let session_id = match connect_server(ctx, &connection).await {
        Ok(sid) => sid,
        Err(err) => {
            return Ok(record_denied_or_error(
                ctx,
                token,
                "docker_logs",
                &server_id,
                &connection.name,
                &connection.host,
                &connection.username,
                &cmd,
                "failed",
                "not-required",
                &err,
            ));
        }
    };
    let result = async {
        recheck_execution_authority(ctx, token, "docker_logs", &connection)?;
        let session = session_for(ctx, &session_id).await?;
        ssh::session_exec_with_output(&session, &cmd, SSH_COMMAND_TIMEOUT_SECS).await
    }
    .await;
    disconnect_server(ctx, &session_id).await;

    match result {
        Ok((stdout, stderr, code)) => {
            let outcome = normalize_outcome(&stdout, &stderr, Some(code), None);
            let is_err = outcome.exit_code != Some(0) || outcome.error.is_some();
            let status = if is_err { "failed" } else { "success" };
            audit_mcp(
                ctx,
                &connection.host,
                &connection.username,
                "docker_logs",
                &cmd,
                status,
                &format!("exit={:?}", outcome.exit_code),
            );
            record_outcome(
                ctx,
                token,
                "docker_logs",
                &server_id,
                &connection.name,
                &cmd,
                &outcome,
                status,
                "not-required",
            )?;
            Ok(json_text(format_mcp_tool_text(&outcome), is_err))
        }
        Err(err) => Ok(record_denied_or_error(
            ctx,
            token,
            "docker_logs",
            &server_id,
            &connection.name,
            &connection.host,
            &connection.username,
            &cmd,
            "failed",
            "not-required",
            &err,
        )),
    }
}

async fn tool_docker_restart(
    ctx: &WebContext,
    token: &McpToken,
    args: &Value,
) -> Result<Value, String> {
    let map = require_strict_object(args, &["serverId", "container"])?;
    let server_id = require_string_arg(map, "serverId")?;
    let container = require_string_arg(map, "container")?;
    validate_docker_container_name(&container)?;
    let command = format!("docker restart {}", container);

    let now = now_secs();
    let authorizations = load_authorizations(ctx)?;
    if authorization_for(&authorizations, &token.id, &server_id, "docker_restart", now).is_none() {
        return Ok(record_denied_or_error(
            ctx,
            token,
            "docker_restart",
            &server_id,
            &server_id,
            "mcp",
            &token.name,
            &command,
            "denied",
            "not-required",
            "server/tool is not authorized for this MCP client",
        ));
    }
    let connection = server_by_id(ctx, &server_id)?;
    recheck_execution_authority(ctx, token, "docker_restart", &connection)?;

    let mut norm_args = BTreeMap::new();
    norm_args.insert("serverId", Value::String(server_id.clone()));
    norm_args.insert("container", Value::String(container.clone()));
    let hash = canonical_args_hash("docker_restart", &connection, norm_args);

    let approval_id = match claim_approval(ctx, token, "docker_restart", &connection, &command, &hash)? {
        ApprovalClaim::Pending(id) => return Ok(approval_required_result(&id)),
        ApprovalClaim::Approved(id) => id,
    };

    let session_id = match connect_server(ctx, &connection).await {
        Ok(sid) => sid,
        Err(err) => {
            return Ok(record_denied_or_error(
                ctx,
                token,
                "docker_restart",
                &server_id,
                &connection.name,
                &connection.host,
                &connection.username,
                &command,
                "failed",
                "approved",
                &err,
            ));
        }
    };
    let result = async {
        let session = session_for(ctx, &session_id).await?;
        consume_claimed_approval(ctx, token, "docker_restart", &connection, &hash, &approval_id)?;
        ssh::session_exec_with_output(&session, &command, SSH_COMMAND_TIMEOUT_SECS).await
    }
    .await;
    disconnect_server(ctx, &session_id).await;

    match result {
        Ok((stdout, stderr, code)) => {
            let outcome = normalize_outcome(&stdout, &stderr, Some(code), None);
            let is_err = outcome.exit_code != Some(0) || outcome.error.is_some();
            let status = if is_err { "failed" } else { "success" };
            audit_mcp(
                ctx,
                &connection.host,
                &connection.username,
                "docker_restart",
                &command,
                status,
                &format!("exit={:?}", outcome.exit_code),
            );
            record_outcome(
                ctx,
                token,
                "docker_restart",
                &server_id,
                &connection.name,
                &command,
                &outcome,
                status,
                "approved",
            )?;
            Ok(json_text(format_mcp_tool_text(&outcome), is_err))
        }
        Err(err) => Ok(record_denied_or_error(
            ctx,
            token,
            "docker_restart",
            &server_id,
            &connection.name,
            &connection.host,
            &connection.username,
            &command,
            "failed",
            "approved",
            &err,
        )),
    }
}

async fn tool_system_logs(
    ctx: &WebContext,
    token: &McpToken,
    args: &Value,
) -> Result<Value, String> {
    let map = require_strict_object(args, &["serverId", "lines"])?;
    let server_id = require_string_arg(map, "serverId")?;
    let lines = optional_u64_in_range(map, "lines", 100, 1, 500)?;
    let command = format!("journalctl -n {} --no-pager", lines);

    let now = now_secs();
    let authorizations = load_authorizations(ctx)?;
    if authorization_for(&authorizations, &token.id, &server_id, "system_logs", now).is_none() {
        return Ok(record_denied_or_error(
            ctx,
            token,
            "system_logs",
            &server_id,
            &server_id,
            "mcp",
            &token.name,
            &command,
            "denied",
            "not-required",
            "server/tool is not authorized for this MCP client",
        ));
    }
    let connection = server_by_id(ctx, &server_id)?;
    recheck_execution_authority(ctx, token, "system_logs", &connection)?;
    let session_id = match connect_server(ctx, &connection).await {
        Ok(sid) => sid,
        Err(err) => {
            return Ok(record_denied_or_error(
                ctx,
                token,
                "system_logs",
                &server_id,
                &connection.name,
                &connection.host,
                &connection.username,
                &command,
                "failed",
                "not-required",
                &err,
            ));
        }
    };
    let result = async {
        recheck_execution_authority(ctx, token, "system_logs", &connection)?;
        let session = session_for(ctx, &session_id).await?;
        ssh::session_exec_with_output(&session, &command, SSH_COMMAND_TIMEOUT_SECS).await
    }
    .await;
    disconnect_server(ctx, &session_id).await;

    match result {
        Ok((stdout, stderr, code)) => {
            let outcome = normalize_outcome(&stdout, &stderr, Some(code), None);
            let is_err = outcome.exit_code != Some(0) || outcome.error.is_some();
            let status = if is_err { "failed" } else { "success" };
            audit_mcp(
                ctx,
                &connection.host,
                &connection.username,
                "system_logs",
                &command,
                status,
                &format!("exit={:?}", outcome.exit_code),
            );
            record_outcome(
                ctx,
                token,
                "system_logs",
                &server_id,
                &connection.name,
                &command,
                &outcome,
                status,
                "not-required",
            )?;
            Ok(json_text(format_mcp_tool_text(&outcome), is_err))
        }
        Err(err) => Ok(record_denied_or_error(
            ctx,
            token,
            "system_logs",
            &server_id,
            &connection.name,
            &connection.host,
            &connection.username,
            &command,
            "failed",
            "not-required",
            &err,
        )),
    }
}

async fn call_tool(ctx: &WebContext, token: &McpToken, params: &Value) -> Result<Value, String> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or("tool name is required")?;
    let args = match params.get("arguments") {
        None | Some(Value::Null) => json!({}),
        Some(value) => value.clone(),
    };
    match name {
        "ssh_list_servers" => tool_ssh_list_servers(ctx, token, &args).await,
        "ssh_get_status" => tool_ssh_get_status(ctx, token, &args).await,
        "ssh_exec" => tool_ssh_exec(ctx, token, &args).await,
        "docker_list" => tool_docker_list(ctx, token, &args).await,
        "docker_logs" => tool_docker_logs(ctx, token, &args).await,
        "docker_restart" => tool_docker_restart(ctx, token, &args).await,
        "system_logs" => tool_system_logs(ctx, token, &args).await,
        "ops_capabilities" | "ops_plan" | "ops_plan_status" | "ops_cancel_plan" => {
            let result = super::ops::mcp_call(ctx, &token.id, &token.name, name, args).await?;
            Ok(json_content(result, false))
        }
        other => Err(format!("unknown tool: {}", other)),
    }
}

async fn tools_list(ctx: &WebContext, token: &McpToken) -> Result<Value, String> {
    let now = now_secs();
    let authorizations = load_authorizations(ctx)?;
    let allowed: HashSet<String> = authorizations
        .iter()
        .filter(|auth| auth.token_id == token.id && authorization_active(*auth, now))
        .flat_map(|auth| auth.tools.iter().cloned())
        .collect();
    let mut tools: Vec<Value> = tool_definitions()
        .into_iter()
        .filter(|tool| {
            tool.get("name")
                .and_then(Value::as_str)
                .map(|name| allowed.contains(name))
                .unwrap_or(false)
        })
        .collect();
    tools.extend(super::ops::mcp_tools(ctx, &token.id)?);
    Ok(json!({ "tools": tools }))
}

pub fn status(ctx: &WebContext) -> Result<Value, String> {
    let now = now_secs();
    let tokens = load_tokens(ctx)?;
    let active: Vec<&McpToken> = tokens
        .iter()
        .filter(|token| token_is_active(*token, now))
        .collect();
    let connected = active
        .iter()
        .filter(|token| token.last_used_at.map(|v| now - v <= 300).unwrap_or(false))
        .count();
    let last_connection = active.iter().filter_map(|token| token.last_used_at).max();
    let state = if active.is_empty() {
        "not_configured"
    } else {
        "running"
    };
    let executions: Vec<McpExecution> = load_executions(ctx)?
        .into_iter()
        .map(|mut exec| {
            // Ensure legacy stored records are also bounded & redacted in status().
            let safe = redact_text(&exec.result);
            exec.result = build_concise_summary(&safe, "", None, exec.exit_code, exec.truncated);
            exec.command = redact_text(&exec.command);
            exec
        })
        .collect();
    let approvals = load_approvals(ctx)?
        .into_iter()
        .filter(|item| item.status == "pending" && item.expires_at > now)
        .map(|item| {
            json!({
                "id": item.id,
                "tokenId": item.token_id,
                "tokenName": item.token_name,
                "tool": item.tool,
                "serverId": item.server_id,
                "command": item.command,
                "createdAt": iso8601(item.created_at),
                "expiresAt": iso8601(item.expires_at)
            })
        })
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

/// Authenticated read-only lookup for one execution's retained bounded detail.
/// Never re-executes any SSH tool or consumes any approval.
pub fn get_execution_detail(ctx: &WebContext, id: &str) -> Result<Value, String> {
    let trimmed = id.trim();
    if trimmed.is_empty() {
        return Err("execution id is required".into());
    }
    let lock = EXECUTION_LOCK.get_or_init(|| Mutex::new(()));
    let _guard = lock
        .lock()
        .map_err(|_| "execution lock poisoned".to_string())?;
    let details = load_execution_details(ctx)?;
    let detail = details
        .get(trimmed)
        .ok_or_else(|| "execution detail not found".to_string())?;
    // Defensive re-redaction on read.
    let safe_detail = McpExecutionDetail {
        id: detail.id.clone(),
        stdout: redact_text(&detail.stdout),
        stderr: redact_text(&detail.stderr),
        exit_code: detail.exit_code.filter(|c| *c >= 0),
        error: detail.error.as_deref().map(redact_text),
        truncated: detail.truncated,
        stdout_truncated: detail.stdout_truncated,
        stderr_truncated: detail.stderr_truncated,
    };
    serde_json::to_value(safe_detail).map_err(|e| format!("serialize detail: {}", e))
}

pub fn create_token(ctx: &WebContext, name: &str) -> Result<Value, String> {
    let lock = TOKEN_LOCK.get_or_init(|| Mutex::new(()));
    let _guard = lock
        .lock()
        .map_err(|_| "token lock poisoned".to_string())?;
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 64 {
        return Err("token name must be 1-64 characters".into());
    }
    let now = now_secs();
    let mut tokens = load_tokens(ctx)?;
    let active_count = tokens
        .iter()
        .filter(|token| token_is_active(token, now))
        .count();
    if active_count >= MAX_TOKENS {
        return Err(format!("at most {} active MCP tokens are allowed", MAX_TOKENS));
    }
    // Prune oldest revoked/expired tokens if historical storage grows too large
    // so revoking and rotating tokens never hits a permanent ceiling.
    while tokens.len() >= MAX_STORED_TOKENS {
        if let Some(pos) = tokens.iter().position(|t| !token_is_active(t, now)) {
            tokens.remove(pos);
        } else {
            break;
        }
    }
    let raw = random_token();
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
    let _token_guard = token_lock
        .lock()
        .map_err(|_| "token lock poisoned".to_string())?;
    let approval_lock = APPROVAL_LOCK.get_or_init(|| Mutex::new(()));
    let _approval_guard = approval_lock
        .lock()
        .map_err(|_| "approval lock poisoned".to_string())?;
    let now = now_secs();
    let mut tokens = load_tokens(ctx)?;
    let token = tokens
        .iter_mut()
        .find(|token| token.id == id)
        .ok_or("token not found")?;
    token.revoked_at = Some(now);
    let mut approvals = load_approvals(ctx)?;
    for approval in approvals
        .iter_mut()
        .filter(|item| item.token_id == id && matches!(item.status.as_str(), "pending" | "approved" | "claimed"))
    {
        approval.status = "denied".to_string();
        approval.decided_at = Some(now);
    }
    // Token revocation and all unexecuted operation authorizations are one
    // transaction; no concurrent approver can observe only half the change.
    let mut conn = ctx.db.lock().map_err(|_| "database lock poisoned")?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
    tx.execute("INSERT OR REPLACE INTO settings(key,value) VALUES(?1,?2)", rusqlite::params![TOKENS_KEY,serde_json::to_string(&tokens).map_err(|e| e.to_string())?]).map_err(|e| e.to_string())?;
    tx.execute("INSERT OR REPLACE INTO settings(key,value) VALUES(?1,?2)", rusqlite::params![APPROVALS_KEY,serde_json::to_string(&approvals).map_err(|e| e.to_string())?]).map_err(|e| e.to_string())?;
    super::ops::invalidate_token(&tx, id)?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(json!({ "ok": true }))
}

pub fn decide_approval(ctx: &WebContext, id: &str, approve: bool) -> Result<Value, String> {
    let token_lock = TOKEN_LOCK.get_or_init(|| Mutex::new(()));
    let _token_guard = token_lock
        .lock()
        .map_err(|_| "token lock poisoned".to_string())?;
    let auth_lock = AUTH_LOCK.get_or_init(|| Mutex::new(()));
    let _auth_guard = auth_lock
        .lock()
        .map_err(|_| "authorization lock poisoned".to_string())?;
    let lock = APPROVAL_LOCK.get_or_init(|| Mutex::new(()));
    let _guard = lock
        .lock()
        .map_err(|_| "approval lock poisoned".to_string())?;

    let now = now_secs();
    let mut approvals = load_approvals(ctx)?;
    let approval = approvals
        .iter_mut()
        .find(|item| item.id == id)
        .ok_or("approval not found")?;
    if approval.status != "pending" {
        return Err("approval is no longer pending".into());
    }
    if approval.expires_at <= now {
        approval.status = "expired".to_string();
        save_approvals(ctx, &approvals)?;
        return Err("approval expired".into());
    }

    if approve {
        // Verify token is still active, authorization still exists, and server
        // target has not changed since the approval was created.
        let tokens = load_tokens(ctx)?;
        let token_active = tokens
            .iter()
            .any(|t| t.id == approval.token_id && token_is_active(t, now));
        if !token_active {
            approval.status = "denied".to_string();
            approval.decided_at = Some(now);
            save_approvals(ctx, &approvals)?;
            return Err("MCP token is revoked or expired".into());
        }
        let authorizations = load_authorizations(ctx)?;
        if authorization_for(
            &authorizations,
            &approval.token_id,
            &approval.server_id,
            &approval.tool,
            now,
        )
        .is_none()
        {
            approval.status = "denied".to_string();
            approval.decided_at = Some(now);
            save_approvals(ctx, &approvals)?;
            return Err("server/tool authorization was revoked or expired".into());
        }
        let connection = match server_by_id(ctx, &approval.server_id) {
            Ok(c) => c,
            Err(err) => {
                approval.status = "denied".to_string();
                approval.decided_at = Some(now);
                save_approvals(ctx, &approvals)?;
                return Err(err);
            }
        };
        if !approval.target_host.is_empty()
            && (approval.target_host != connection.host
                || approval.target_port != connection.port
                || approval.target_username != connection.username)
        {
            approval.status = "denied".to_string();
            approval.decided_at = Some(now);
            save_approvals(ctx, &approvals)?;
            return Err("target server configuration changed since approval request".into());
        }
    }

    approval.status = if approve {
        "approved".to_string()
    } else {
        "denied".to_string()
    };
    approval.decided_at = Some(now);
    save_approvals(ctx, &approvals)?;
    Ok(json!({ "ok": true }))
}

pub async fn handler(
    State(state): State<std::sync::Arc<AppState>>,
    headers: HeaderMap,
    payload: Result<Json<UniqueJson>, JsonRejection>,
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
            Json(json!({ "error": sanitize_error_message(&error) })),
        )
            .into_response();
    }
    let Json(UniqueJson(body)) = match payload {
        Ok(payload) => payload,
        Err(_) => return jsonrpc_error(Value::Null, "invalid JSON-RPC body"),
    };
    let request: RpcRequest = match serde_json::from_value(body) {
        Ok(request) => request,
        Err(error) => {
            return jsonrpc_error(Value::Null, &format!("invalid JSON-RPC request: {}", error))
        }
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
                Err(error) => {
                    let safe_error = sanitize_error_message(&error);
                    Json(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": json_content(json!({ "error": safe_error }), true)
                    }))
                    .into_response()
                }
            }
        }
        other => jsonrpc_error(id, &format!("method not found: {}", other)),
    }
}

pub fn list_authorizations(ctx: &WebContext) -> Result<Value, String> {
    Ok(serde_json::to_value(load_authorizations(ctx)?).map_err(|e| e.to_string())?)
}

pub fn set_authorizations(ctx: &WebContext, value: Value) -> Result<Value, String> {
    let token_lock = TOKEN_LOCK.get_or_init(|| Mutex::new(()));
    let _token_guard = token_lock
        .lock()
        .map_err(|_| "token lock poisoned".to_string())?;
    let auth_lock = AUTH_LOCK.get_or_init(|| Mutex::new(()));
    let _auth_guard = auth_lock
        .lock()
        .map_err(|_| "authorization lock poisoned".to_string())?;
    let approval_lock = APPROVAL_LOCK.get_or_init(|| Mutex::new(()));
    let _approval_guard = approval_lock
        .lock()
        .map_err(|_| "approval lock poisoned".to_string())?;

    let mut authorizations: Vec<McpAuthorization> =
        serde_json::from_value(value).map_err(|e| format!("invalid authorizations: {}", e))?;
    let known_servers: HashMap<String, Connection> = {
        let conn = ctx
            .db
            .lock()
            .map_err(|_| "database lock poisoned".to_string())?;
        ConfigManager::list(&conn)
            .into_iter()
            .map(|item| (item.id.clone(), item))
            .collect()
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

    for authorization in &mut authorizations {
        if authorization.token_id.trim().is_empty()
            || !known_tokens.contains(&authorization.token_id)
        {
            return Err(format!(
                "unknown or revoked MCP token: {}",
                authorization.token_id
            ));
        }
        let Some(server) = known_servers.get(&authorization.server_id) else {
            return Err(format!("unknown server: {}", authorization.server_id));
        };
        if authorization.tools.is_empty()
            || !authorization
                .tools
                .iter()
                .all(|tool| known_tools.contains(tool))
        {
            return Err(format!(
                "invalid tool set for server: {}",
                authorization.server_id
            ));
        }
        if !matches!(
            authorization.command_policy.as_str(),
            "read-only" | "allowlist" | "approval-required"
        ) {
            return Err("invalid command policy".into());
        }
        if let Some(ref raw_exp) = authorization.expires_at {
            let trimmed = raw_exp.trim();
            if trimmed.is_empty() {
                authorization.expires_at = None;
            } else {
                let parsed = parse_rfc3339_epoch(trimmed)
                    .ok_or_else(|| format!("invalid expiresAt timestamp: {}", trimmed))?;
                if parsed <= now {
                    return Err("authorization expiresAt must be in the future".into());
                }
                authorization.expires_at = Some(iso8601(parsed));
            }
        }
        // Populate authoritative server metadata from SQLite so client input
        // cannot spoof host/username in authorization displays.
        authorization.server_name = server.name.clone();
        authorization.host = server.host.clone();
        authorization.username = server.username.clone();
    }

    save_json(ctx, AUTH_KEY, &authorizations)?;

    // Invalidate any pending or approved approvals whose grant was revoked.
    let mut approvals = load_approvals(ctx)?;
    let mut changed = false;
    for approval in approvals
        .iter_mut()
        .filter(|item| matches!(item.status.as_str(), "pending" | "approved" | "claimed"))
    {
        if authorization_for(
            &authorizations,
            &approval.token_id,
            &approval.server_id,
            &approval.tool,
            now,
        )
        .is_none()
        {
            approval.status = "denied".to_string();
            approval.decided_at = Some(now);
            changed = true;
        }
    }
    if changed {
        save_approvals(ctx, &approvals)?;
    }

    Ok(json!({ "ok": true }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex as StdMutex};
    use rusqlite::Connection as SqliteConn;
    use tokio::sync::Mutex as AsyncMutex;

    use crate::runtime::AppHandle;
    use crate::ssh::SshManager;
    use crate::tunnel::TunnelManager;
    use crate::{HostKeyPending, TfaCodePending};

    fn test_ctx() -> WebContext {
        let conn = SqliteConn::open_in_memory().expect("in-memory sqlite");
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS connections (
                 id TEXT PRIMARY KEY, name TEXT NOT NULL, host TEXT NOT NULL, port INTEGER NOT NULL,
                 username TEXT NOT NULL, auth_type TEXT NOT NULL, key_path TEXT, password TEXT,
                 passphrase TEXT, remember_me INTEGER NOT NULL DEFAULT 0,
                 has_password INTEGER NOT NULL DEFAULT 0,
                 has_passphrase INTEGER NOT NULL DEFAULT 0,
                 auth_mode TEXT NOT NULL DEFAULT 'direct_root',
                 sudo_password_mode TEXT NOT NULL DEFAULT 'ask',
                 has_sudo_password INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS op_log (
                 id INTEGER PRIMARY KEY AUTOINCREMENT, ts INTEGER NOT NULL, server_host TEXT NOT NULL,
                 server_username TEXT NOT NULL, op TEXT NOT NULL, command TEXT NOT NULL,
                 result TEXT NOT NULL, detail TEXT NOT NULL
             );",
        )
        .expect("schema");
        let db = Arc::new(StdMutex::new(conn));
        let ssh_mgr = Arc::new(AsyncMutex::new(SshManager::new()));
        let tunnel_mgr = Arc::new(AsyncMutex::new(TunnelManager::new()));
        let host_key_pending: HostKeyPending = Arc::new(StdMutex::new(HashMap::new()));
        let tfa_code_pending: TfaCodePending = Arc::new(StdMutex::new(HashMap::new()));
        let app = AppHandle::new(
            db.clone(),
            ssh_mgr.clone(),
            tunnel_mgr.clone(),
            host_key_pending.clone(),
            tfa_code_pending.clone(),
        );
        WebContext {
            db,
            ssh_mgr,
            tunnel_mgr,
            host_key_pending,
            tfa_code_pending,
            app,
            data_dir: PathBuf::from("."),
        }
    }

    fn insert_server(ctx: &WebContext, id: &str, host: &str, port: u16, username: &str) -> Connection {
        let connection = Connection {
            id: id.to_string(),
            name: format!("Server {}", id),
            host: host.to_string(),
            port,
            username: username.to_string(),
            auth_type: "password".to_string(),
            key_path: None,
            password: None,
            passphrase: None,
            remember_me: false,
            has_password: Some(false),
            has_passphrase: Some(false),
            auth_mode: "direct_root".to_string(),
            sudo_password_mode: "ask".to_string(),
            sudo_password: None,
            has_sudo_password: Some(false),
        };
        let conn = ctx.db.lock().unwrap();
        ConfigManager::save(&conn, &connection).expect("save server");
        connection
    }

    #[test]
    fn epoch_is_formatted_as_utc() {
        assert_eq!(iso8601(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso8601(86_400), "1970-01-02T00:00:00Z");
    }

    #[test]
    fn rfc3339_expiry_parser_rejects_garbage_and_handles_offsets() {
        assert_eq!(parse_rfc3339_epoch("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_rfc3339_epoch("1970-01-01T08:00:00+08:00"), Some(0));
        assert_eq!(parse_rfc3339_epoch("2026-12-01T12:00:00.123Z"), parse_rfc3339_epoch("2026-12-01T12:00:00Z"));
        assert_eq!(parse_rfc3339_epoch("never"), None);
        assert_eq!(parse_rfc3339_epoch("zzzz-99-99"), None);
        assert_eq!(parse_rfc3339_epoch("2026-02-30T00:00:00Z"), None);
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
    fn docker_container_name_rejects_option_injection() {
        assert!(validate_docker_container_name("nginx_1-app").is_ok());
        assert!(validate_docker_container_name("-f").is_err());
        assert!(validate_docker_container_name("--help").is_err());
        assert!(validate_docker_container_name(".hidden").is_err());
        assert!(validate_docker_container_name("a;rm -rf /").is_err());
    }

    #[test]
    fn sensitive_lines_pem_and_mcp_tokens_are_redacted() {
        assert_eq!(redact_text("password=hunter2\nuptime"), "[redacted]\nuptime");
        assert_eq!(redact_text("Bearer abc.def"), "[redacted]");
        let pem = concat!(
            "header\n-----BEGIN ",
            "RSA ",
            "PRIVATE KEY-----\nSUPER_SECRET_LINE\n-----END ",
            "RSA ",
            "PRIVATE KEY-----\nfooter"
        );
        let out = redact_text(pem);
        assert!(!out.contains("SUPER_SECRET_LINE"));
        assert!(out.contains("header"));
        assert!(out.contains("footer"));

        let unterminated = concat!(
            "ok\n-----BEGIN ",
            "OPENSSH ",
            "PRIVATE KEY-----\nTRUNCATED_SECRET_BODY"
        );
        let out2 = redact_text(unterminated);
        assert!(!out2.contains("TRUNCATED_SECRET_BODY"));
        assert!(out2.contains("ok"));

        let raw_tok = "leaked mcp_ABCDEF1234567890 in stderr";
        let out3 = redact_text(raw_tok);
        assert!(!out3.contains("mcp_ABCDEF1234567890"));
        assert!(out3.contains("[redacted]"));
    }

    #[test]
    fn approval_hash_prevents_field_collision_and_binds_target() {
        let ctx = test_ctx();
        let conn_a = insert_server(&ctx, "s1", "10.0.0.1", 22, "ops");
        let conn_b = insert_server(&ctx, "s1", "10.0.0.2", 22, "ops");

        let mut exec_args = BTreeMap::new();
        exec_args.insert("serverId", json!("s1"));
        exec_args.insert("command", json!("uptime"));

        let mut container_args = BTreeMap::new();
        container_args.insert("serverId", json!("s1"));
        container_args.insert("container", json!("uptime"));

        // Different field names with identical values MUST NOT collide.
        assert_ne!(
            canonical_args_hash("ssh_exec", &conn_a, exec_args.clone()),
            canonical_args_hash("ssh_exec", &conn_a, container_args)
        );
        // Same tool & args against a modified server host MUST NOT match.
        assert_ne!(
            canonical_args_hash("ssh_exec", &conn_a, exec_args.clone()),
            canonical_args_hash("ssh_exec", &conn_b, exec_args)
        );
    }

    #[test]
    fn strict_arg_validation_rejects_unknown_fields_and_bad_types() {
        let bad_extra = json!({ "serverId": "s1", "command": "uptime", "extra": "sneaky" });
        assert!(require_strict_object(&bad_extra, &["serverId", "command", "timeoutSec"]).is_err());

        let bad_timeout = json!({ "serverId": "s1", "command": "uptime", "timeoutSec": "30" });
        let map = require_strict_object(&bad_timeout, &["serverId", "command", "timeoutSec"]).unwrap();
        assert!(optional_u64_in_range(map, "timeoutSec", 30, 1, 60).is_err());

        let out_of_range = json!({ "serverId": "s1", "command": "uptime", "timeoutSec": 999 });
        let map2 = require_strict_object(&out_of_range, &["serverId", "command", "timeoutSec"]).unwrap();
        assert!(optional_u64_in_range(map2, "timeoutSec", 30, 1, 60).is_err());
    }

    #[test]
    fn duplicate_json_fields_are_rejected_before_values_can_be_overwritten() {
        for raw in [
            r#"{"method":"tools/call","method":"ping"}"#,
            r#"{"params":{"arguments":{"serverId":"s1","serverId":"s2"}}}"#,
            r#"{"params":{"arguments":{"container":"web","\u0063ontainer":"db"}}}"#,
            r#"{"params":[{"port":22,"port":23}]}"#,
        ] {
            assert!(serde_json::from_str::<UniqueJson>(raw).is_err(), "{raw}");
        }
        let decoded = serde_json::from_str::<UniqueJson>(
            r#"{"a":[null,true,false,-2,3,1.5,"ok"],"nested":{"a":1}}"#,
        ).unwrap();
        assert_eq!(decoded.0["a"][5], json!(1.5));
        assert_eq!(decoded.0["nested"]["a"], json!(1));
    }

    #[tokio::test]
    async fn mcp_client_cannot_call_administrator_approval_or_arbitrary_shell() {
        let ctx = test_ctx();
        let connection = insert_server(&ctx, "s1", "127.0.0.1", 1, "ops");
        let token_id = create_token(&ctx, "untrusted-client").unwrap()["id"].clone();
        let token = load_tokens(&ctx).unwrap().into_iter().next().unwrap();
        set_authorizations(&ctx, json!([{
            "tokenId": token_id, "serverId": connection.id, "serverName": "s1", "host": "", "username": "",
            "tools": ["ssh_exec"], "commandPolicy": "approval-required", "requireApproval": true, "expiresAt": null
        }])).unwrap();
        for name in ["approve", "execute", "ai_terminal_approve", "ops_approve", "ops_execute"] {
            assert!(call_tool(&ctx, &token, &json!({"name": name, "arguments": {"id": "x"}})).await.is_err());
        }
        let result = call_tool(&ctx, &token, &json!({
            "name": "ssh_exec", "arguments": {"serverId": "s1", "command": "sh -c id"}
        })).await.unwrap();
        assert_eq!(result["isError"], json!(true));
        assert!(load_approvals(&ctx).unwrap().is_empty());
        let logs: i64 = ctx.db.lock().unwrap().query_row("SELECT COUNT(*) FROM op_log", [], |row| row.get(0)).unwrap();
        assert_eq!(logs, 1, "denial must be audited against the production schema");
    }

    #[test]
    fn approval_claim_revalidates_revocation_expiry_and_target_after_snapshot() {
        let ctx = test_ctx();
        let connection = insert_server(&ctx, "s1", "10.0.0.1", 22, "ops");
        let created = create_token(&ctx, "claim-validation").unwrap();
        let token = load_tokens(&ctx).unwrap().into_iter().next().unwrap();
        let grant = json!([{
            "tokenId": created["id"], "serverId": "s1", "serverName": "s1",
            "host": "10.0.0.1", "username": "ops", "tools": ["docker_restart"],
            "commandPolicy": "approval-required", "requireApproval": true, "expiresAt": null
        }]);
        set_authorizations(&ctx, grant.clone()).unwrap();
        let claim = || claim_approval(&ctx, &token, "docker_restart", &connection, "docker restart web", "hash");
        let id = match claim().unwrap() {
            ApprovalClaim::Pending(id) => id,
            _ => panic!("first claim must need approval"),
        };
        decide_approval(&ctx, &id, true).unwrap();

        // Authorization can expire between authentication and the atomic claim.
        let mut expired = load_authorizations(&ctx).unwrap();
        expired[0].expires_at = Some(iso8601(now_secs() - 1));
        save_json(&ctx, AUTH_KEY, &expired).unwrap();
        assert!(claim().is_err());
        assert_eq!(load_approvals(&ctx).unwrap()[0].status, "approved");

        set_authorizations(&ctx, grant.clone()).unwrap();
        insert_server(&ctx, "s1", "10.0.0.2", 22, "ops");
        assert!(claim().is_err());
        insert_server(&ctx, "s1", "10.0.0.1", 22, "ops");

        set_authorizations(&ctx, json!([])).unwrap();
        assert!(claim().is_err());
        set_authorizations(&ctx, grant).unwrap();
        revoke_token(&ctx, &token.id).unwrap();
        assert!(claim().is_err());
        assert!(recheck_execution_authority(&ctx, &token, "docker_restart", &connection).is_err());
    }

    #[test]
    fn unapproved_exec_rechecks_policy_tightened_after_initial_authorization() {
        let ctx = test_ctx();
        let connection = insert_server(&ctx, "s1", "10.0.0.1", 22, "ops");
        let token_id = create_token(&ctx, "policy-change").unwrap()["id"].clone();
        let token = load_tokens(&ctx).unwrap().into_iter().next().unwrap();
        let initial_grant = json!([{
            "tokenId": token_id, "serverId": "s1", "serverName": "s1", "host": "", "username": "",
            "tools": ["ssh_exec"], "commandPolicy": "read-only", "requireApproval": false, "expiresAt": null
        }]);
        for (policy, require_approval) in [("read-only", true), ("approval-required", false)] {
            set_authorizations(&ctx, initial_grant.clone()).unwrap();
            assert!(recheck_unapproved_ssh_exec_authority(&ctx, &token, &connection).is_ok());
            let snapshot = load_authorizations(&ctx).unwrap();
            assert!(!snapshot[0].require_approval);
            assert_eq!(snapshot[0].command_policy, "read-only");

            // Simulate the administrator updating the grant during SSH setup.
            // The token, tool and server remain authorized, but approval is now
            // required. Presence-only authorization must not permit dispatch.
            let mut tightened = initial_grant.clone();
            tightened[0]["commandPolicy"] = json!(policy);
            tightened[0]["requireApproval"] = json!(require_approval);
            set_authorizations(&ctx, tightened).unwrap();
            assert!(recheck_execution_authority(&ctx, &token, "ssh_exec", &connection).is_ok());
            assert!(recheck_unapproved_ssh_exec_authority(&ctx, &token, &connection)
                .unwrap_err().contains("requires human approval"));
        }
        // An unknown persisted policy also fails closed at the dispatch check.
        let mut invalid = load_authorizations(&ctx).unwrap();
        invalid[0].command_policy = "unknown".into();
        invalid[0].require_approval = false;
        save_json(&ctx, AUTH_KEY, &invalid).unwrap();
        assert!(recheck_unapproved_ssh_exec_authority(&ctx, &token, &connection)
            .unwrap_err().contains("unknown command policy"));
    }

    #[test]
    fn one_token_keeps_independent_grants_for_multiple_servers() {
        let ctx = test_ctx();
        let first = insert_server(&ctx, "s1", "10.0.0.1", 22, "ops");
        let second = insert_server(&ctx, "s2", "10.0.0.2", 2222, "ops");
        let token_id = create_token(&ctx, "multi-server").unwrap()["id"].clone();
        let token = load_tokens(&ctx).unwrap().into_iter().next().unwrap();
        set_authorizations(&ctx, json!([
            {"tokenId": token_id, "serverId": "s1", "serverName": "s1", "host": "", "username": "",
             "tools": ["docker_restart"], "commandPolicy": "approval-required", "requireApproval": true, "expiresAt": null},
            {"tokenId": token_id, "serverId": "s2", "serverName": "s2", "host": "", "username": "",
             "tools": ["ssh_get_status"], "commandPolicy": "read-only", "requireApproval": false, "expiresAt": null}
        ])).unwrap();
        assert_eq!(load_authorizations(&ctx).unwrap().len(), 2);
        assert!(recheck_execution_authority(&ctx, &token, "docker_restart", &first).is_ok());
        assert!(recheck_execution_authority(&ctx, &token, "ssh_get_status", &second).is_ok());
        assert!(recheck_execution_authority(&ctx, &token, "docker_restart", &second).is_err());
    }

    #[test]
    fn claimed_approval_expires_or_stays_revoked_across_regrant_before_dispatch() {
        let ctx = test_ctx();
        let connection = insert_server(&ctx, "s1", "10.0.0.1", 22, "ops");
        let token_id = create_token(&ctx, "handshake-race").unwrap()["id"].clone();
        let token = load_tokens(&ctx).unwrap().into_iter().next().unwrap();
        let grant = json!([{
            "tokenId": token_id, "serverId": "s1", "serverName": "s1", "host": "", "username": "",
            "tools": ["docker_restart"], "commandPolicy": "approval-required", "requireApproval": true, "expiresAt": null
        }]);
        set_authorizations(&ctx, grant.clone()).unwrap();
        let create_claim = || {
            let id = match claim_approval(&ctx, &token, "docker_restart", &connection, "docker restart web", "hash").unwrap() {
                ApprovalClaim::Pending(id) => id,
                _ => panic!("expected fresh approval"),
            };
            decide_approval(&ctx, &id, true).unwrap();
            match claim_approval(&ctx, &token, "docker_restart", &connection, "docker restart web", "hash").unwrap() {
                ApprovalClaim::Approved(claimed) => assert_eq!(claimed, id),
                _ => panic!("expected claimed approval"),
            }
            id
        };
        let expired_id = create_claim();
        let mut rows = load_approvals(&ctx).unwrap();
        rows.iter_mut().find(|row| row.id == expired_id).unwrap().expires_at = now_secs() - 1;
        save_approvals(&ctx, &rows).unwrap();
        assert!(consume_claimed_approval(&ctx, &token, "docker_restart", &connection, "hash", &expired_id).is_err());

        let revoked_id = create_claim();
        set_authorizations(&ctx, json!([])).unwrap();
        set_authorizations(&ctx, grant).unwrap();
        assert!(consume_claimed_approval(&ctx, &token, "docker_restart", &connection, "hash", &revoked_id).is_err());

        let valid_id = create_claim();
        consume_claimed_approval(&ctx, &token, "docker_restart", &connection, "hash", &valid_id).unwrap();
        assert!(consume_claimed_approval(&ctx, &token, "docker_restart", &connection, "hash", &valid_id).is_err());
    }

    #[test]
    fn output_normalization_separates_stdout_stderr_preserves_utf8_and_unknown_exit() {
        let huge_stdout = "😀".repeat(12_000); // 48 KiB > 32 KiB stdout cap
        let stderr = "stderr warning: password=secret\nreal diagnostic line";
        let outcome = normalize_outcome(&huge_stdout, stderr, Some(-1), None);

        assert!(outcome.stdout_truncated);
        assert!(!outcome.stderr_truncated);
        assert!(outcome.truncated);
        assert!(outcome.stdout.len() <= MAX_STDOUT_BYTES);
        assert_eq!(outcome.exit_code, None); // -1 must become None, never 0
        assert!(outcome.error.as_deref().unwrap().contains("outcome is unknown"));
        assert!(!outcome.stderr.contains("secret"));
        assert!(outcome.stderr.contains("real diagnostic line"));
        assert!(outcome.summary.chars().count() <= SUMMARY_MAX_CHARS);
        assert!(outcome.summary.lines().count() <= SUMMARY_MAX_LINES);
    }

    #[test]
    fn status_excludes_detail_and_detail_endpoint_returns_bounded_record() {
        let ctx = test_ctx();
        let created = create_token(&ctx, "Codex").unwrap();
        let token = load_tokens(&ctx).unwrap().into_iter().next().unwrap();
        let big_out = "line\n".repeat(1000);
        let outcome = normalize_outcome(&big_out, "err line\n", Some(2), None);
        record_outcome(
            &ctx,
            &token,
            "ssh_exec",
            "s1",
            "Server 1",
            "uptime",
            &outcome,
            "failed",
            "approved",
        )
        .unwrap();

        let st = status(&ctx).unwrap();
        let exec = &st["executions"][0];
        let exec_id = exec["id"].as_str().unwrap();
        assert_eq!(exec["exitCode"], json!(2));
        assert_eq!(exec["hasDetails"], json!(true));
        assert!(exec.get("stdout").is_none());
        assert!(exec.get("stderr").is_none());
        assert!(exec.get("error").is_none());
        assert!(exec["result"].as_str().unwrap().lines().count() <= SUMMARY_MAX_LINES);
        // Failed execution summary prioritizes stderr!
        assert!(exec["result"].as_str().unwrap().contains("err line"));

        let detail = get_execution_detail(&ctx, exec_id).unwrap();
        assert_eq!(detail["id"], json!(exec_id));
        assert_eq!(detail["exitCode"], json!(2));
        assert_eq!(detail["stderr"], json!("err line"));
        assert!(detail["stdout"].as_str().unwrap().len() > 1000);
        assert!(!created["token"].as_str().unwrap().is_empty());
    }

    #[test]
    fn token_rotation_after_revocation_and_approval_invalidation() {
        let ctx = test_ctx();
        let conn = insert_server(&ctx, "s1", "10.0.0.1", 22, "ops");

        // Create and revoke MAX_TOKENS + 2 tokens to verify rotation never hits a permanent cap.
        for i in 0..(MAX_TOKENS + 2) {
            let tok = create_token(&ctx, &format!("rot-{}", i)).unwrap();
            let id = tok["id"].as_str().unwrap();
            revoke_token(&ctx, id).unwrap();
        }
        let active_tok = create_token(&ctx, "active-after-rotation").unwrap();
        let active_id = active_tok["id"].as_str().unwrap().to_string();

        set_authorizations(
            &ctx,
            json!([{
                "tokenId": active_id,
                "serverId": "s1",
                "serverName": "spoofed",
                "host": "evil.example",
                "username": "root",
                "tools": ["ssh_exec", "docker_restart"],
                "commandPolicy": "approval-required",
                "requireApproval": true,
                "expiresAt": iso8601(now_secs() + 3600)
            }]),
        )
        .unwrap();

        // Authoritative DB host/username must overwrite client-supplied values.
        let saved_auths = load_authorizations(&ctx).unwrap();
        assert_eq!(saved_auths[0].host, "10.0.0.1");
        assert_eq!(saved_auths[0].username, "ops");

        // Create approval, approve it, then verify single-use replay prevention & double-decide rejection.
        let tok_row = load_tokens(&ctx)
            .unwrap()
            .into_iter()
            .find(|t| t.id == active_id)
            .unwrap();
        let mut norm = BTreeMap::new();
        norm.insert("serverId", json!("s1"));
        norm.insert("command", json!("uptime"));
        norm.insert("timeoutSec", json!(30));
        let hash = canonical_args_hash("ssh_exec", &conn, norm);

        let approval_id = match claim_approval(&ctx, &tok_row, "ssh_exec", &conn, "uptime", &hash).unwrap() {
            ApprovalClaim::Pending(id) => id,
            ApprovalClaim::Approved(_) => panic!("must be pending first"),
        };
        decide_approval(&ctx, &approval_id, true).unwrap();
        // Second decide must fail.
        assert!(decide_approval(&ctx, &approval_id, true).is_err());

        // First claim consumes approval; second claim cannot replay it.
        assert!(matches!(
            claim_approval(&ctx, &tok_row, "ssh_exec", &conn, "uptime", &hash).unwrap(),
            ApprovalClaim::Approved(_)
        ));
        assert!(matches!(
            claim_approval(&ctx, &tok_row, "ssh_exec", &conn, "uptime", &hash).unwrap(),
            ApprovalClaim::Pending(_)
        ));

        // Revoking token denies both pending AND already-approved approvals.
        let pending_id = match claim_approval(&ctx, &tok_row, "ssh_exec", &conn, "uptime", &hash).unwrap() {
            ApprovalClaim::Pending(id) => id,
            _ => panic!("expected pending"),
        };
        decide_approval(&ctx, &pending_id, true).unwrap();
        revoke_token(&ctx, &active_id).unwrap();
        let approvals = load_approvals(&ctx).unwrap();
        let revoked_entry = approvals.iter().find(|a| a.id == pending_id).unwrap();
        assert_eq!(revoked_entry.status, "denied");
    }

    #[tokio::test]
    async fn ssh_list_servers_requires_explicit_tool_grant() {
        let ctx = test_ctx();
        insert_server(&ctx, "s1", "10.0.0.1", 22, "ops");
        let tok = create_token(&ctx, "no-list").unwrap();
        let tok_id = tok["id"].as_str().unwrap().to_string();

        // Grant only docker_list, NOT ssh_list_servers.
        set_authorizations(
            &ctx,
            json!([{
                "tokenId": tok_id,
                "serverId": "s1",
                "serverName": "Server s1",
                "host": "10.0.0.1",
                "username": "ops",
                "tools": ["docker_list"],
                "commandPolicy": "read-only",
                "requireApproval": false,
                "expiresAt": null
            }]),
        )
        .unwrap();

        let tok_row = load_tokens(&ctx).unwrap().into_iter().next().unwrap();
        let res = call_tool(&ctx, &tok_row, &json!({ "name": "ssh_list_servers", "arguments": {} }))
            .await
            .unwrap();
        assert_eq!(res["isError"], json!(true));
    }

    #[test]
    fn set_authorizations_rejects_malformed_or_past_expires_at() {
        let ctx = test_ctx();
        insert_server(&ctx, "s1", "10.0.0.1", 22, "ops");
        let tok = create_token(&ctx, "exp-check").unwrap();
        let tok_id = tok["id"].as_str().unwrap().to_string();

        let bad_fmt = set_authorizations(
            &ctx,
            json!([{
                "tokenId": tok_id,
                "serverId": "s1",
                "serverName": "s1",
                "host": "10.0.0.1",
                "username": "ops",
                "tools": ["ssh_list_servers"],
                "commandPolicy": "read-only",
                "requireApproval": false,
                "expiresAt": "never"
            }]),
        );
        assert!(bad_fmt.is_err());

        let past = set_authorizations(
            &ctx,
            json!([{
                "tokenId": tok_id,
                "serverId": "s1",
                "serverName": "s1",
                "host": "10.0.0.1",
                "username": "ops",
                "tools": ["ssh_list_servers"],
                "commandPolicy": "read-only",
                "requireApproval": false,
                "expiresAt": "2020-01-01T00:00:00Z"
            }]),
        );
        assert!(past.is_err());
    }

    #[test]
    fn concurrent_decide_and_claim_allow_only_single_winner_and_handler_errors_redact() {
        let ctx = test_ctx();
        let conn = insert_server(&ctx, "s1", "10.0.0.1", 22, "ops");
        let tok = create_token(&ctx, "race").unwrap();
        let tok_id = tok["id"].as_str().unwrap().to_string();
        set_authorizations(
            &ctx,
            json!([{
                "tokenId": tok_id,
                "serverId": "s1",
                "serverName": "s1",
                "host": "10.0.0.1",
                "username": "ops",
                "tools": ["docker_restart"],
                "commandPolicy": "approval-required",
                "requireApproval": true,
                "expiresAt": null
            }]),
        )
        .unwrap();
        let tok_row = load_tokens(&ctx).unwrap().into_iter().next().unwrap();
        let mut norm = BTreeMap::new();
        norm.insert("serverId", json!("s1"));
        norm.insert("container", json!("web"));
        let hash = canonical_args_hash("docker_restart", &conn, norm);

        let approval_id = match claim_approval(&ctx, &tok_row, "docker_restart", &conn, "docker restart web", &hash).unwrap() {
            ApprovalClaim::Pending(id) => id,
            _ => panic!("expected pending"),
        };

        // Concurrent decide_approval calls: exactly one succeeds.
        let ctx1 = ctx.clone();
        let ctx2 = ctx.clone();
        let aid1 = approval_id.clone();
        let aid2 = approval_id.clone();
        let t1 = std::thread::spawn(move || decide_approval(&ctx1, &aid1, true));
        let t2 = std::thread::spawn(move || decide_approval(&ctx2, &aid2, true));
        let r1 = t1.join().unwrap();
        let r2 = t2.join().unwrap();
        assert_eq!((r1.is_ok() as u8) + (r2.is_ok() as u8), 1);

        // Concurrent claim_approval calls: exactly one gets Approved, the other gets Pending.
        let ctx1 = ctx.clone();
        let ctx2 = ctx.clone();
        let tok1 = tok_row.clone();
        let tok2 = tok_row.clone();
        let c1 = conn.clone();
        let c2 = conn.clone();
        let h1 = hash.clone();
        let h2 = hash.clone();
        let t1 = std::thread::spawn(move || claim_approval(&ctx1, &tok1, "docker_restart", &c1, "docker restart web", &h1).unwrap());
        let t2 = std::thread::spawn(move || claim_approval(&ctx2, &tok2, "docker_restart", &c2, "docker restart web", &h2).unwrap());
        let wins = matches!(t1.join().unwrap(), ApprovalClaim::Approved(_)) as u8
            + matches!(t2.join().unwrap(), ApprovalClaim::Approved(_)) as u8;
        assert_eq!(wins, 1);

        // Error sanitizer redacts secrets and caps size.
        let raw_err = format!(
            "failed with password=supersecret Bearer tok123\n{}",
            "x".repeat(MAX_ERROR_BYTES + 500)
        );
        let safe_err = sanitize_error_message(&raw_err);
        assert!(!safe_err.contains("supersecret"));
        assert!(!safe_err.contains("tok123"));
        assert!(safe_err.contains("truncated"));
    }

    #[tokio::test]
    async fn connect_server_does_not_hold_global_ssh_lock_during_handshake() {
        // Bind a local listener that accepts TCP and stalls the SSH banner,
        // proving `ssh_mgr` stays unlocked for interactive panel operations.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let accept_task = tokio::spawn(async move {
            let (_sock, _) = listener.accept().await.unwrap();
            tokio::time::sleep(Duration::from_secs(5)).await;
        });

        let ctx = test_ctx();
        let conn = insert_server(&ctx, "stall", "127.0.0.1", port, "ops");
        let ctx_bg = ctx.clone();
        let conn_bg = conn.clone();
        let connect_task = tokio::spawn(async move {
            let _ = connect_server(&ctx_bg, &conn_bg).await;
        });

        // Give connect_server time to enter TCP/SSH handshake.
        tokio::time::sleep(Duration::from_millis(100)).await;
        let lock_res = tokio::time::timeout(Duration::from_millis(200), ctx.ssh_mgr.lock()).await;
        assert!(
            lock_res.is_ok(),
            "global ssh_mgr lock must not be held during MCP SSH handshake"
        );
        connect_task.abort();
        accept_task.abort();
    }
}
