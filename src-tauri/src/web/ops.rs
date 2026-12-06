//! Persisted, administrator-approved operations. MCP can propose and inspect;
//! only the authenticated Web route may approve and start a worker.
use std::collections::HashSet;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection as SqliteConn, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::WebContext;
use super::{mcp, ops_adapter};

const TOOLS: &[&str] = &["ops_capabilities", "ops_plan", "ops_plan_status", "ops_cancel_plan"];
const OPERATIONS: &[&str] = &["package.install", "package.refresh", "docker.install", "firewall.rule.add", "firewall.enable", "service.restart", "service.reload"];
const PLAN_TTL: i64 = 600;
const MAX_PENDING: i64 = 50;
const MAX_OUTPUT: usize = 24 * 1024;
tokio::task_local! { static EXECUTION_PLAN: String; }
tokio::task_local! { static PREPARATION_AUTHORIZATION: PreparationAuthorization; }

/// Read-only preparation may span several SSH connections. Bind every dispatch
/// to the authorization seen before preparation, rather than merely checking
/// again after the final probe has already run.
#[derive(Clone)]
enum PreparationAuthorization {
    Grant {
        token_id: String,
        server_id: String,
        tool: String,
        operation: Option<String>,
        revision: i64,
        identity: Value,
        require_enabled: bool,
    },
    ApprovedPlan(String),
}

impl PreparationAuthorization {
    fn for_grant(token_id:&str, server_id:&str, tool:&str, operation:Option<&str>, grant:&Grant, require_enabled:bool)->Self {
        Self::Grant { token_id:token_id.into(), server_id:server_id.into(), tool:tool.into(), operation:operation.map(str::to_owned),
            revision:grant.revision, identity:grant.identity.clone(), require_enabled }
    }

    fn recheck(&self,conn:&SqliteConn)->Result<(),String> {
        match self {
            Self::Grant{token_id,server_id,tool,operation,revision,identity,require_enabled:enabled}=>{
                if *enabled { require_enabled(conn)?; }
                let current=grant(conn,token_id,server_id,tool,operation.as_deref())?;
                if current.revision!=*revision || !equal_json(&current.identity,identity) {
                    return Err("Management authorization changed during preparation; create a new plan".into());
                }
                Ok(())
            }
            Self::ApprovedPlan(id)=>{
                let plan=read_plan(conn,id)?;
                if plan.status!="approved" { return Err("Approval was canceled or expired during preparation".into()); }
                validate_plan(conn,&plan,true)
            }
        }
    }
}

fn now() -> i64 { SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64 }
fn sql_error(e: rusqlite::Error) -> String { format!("operations storage: {e}") }
fn decode<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, String> {
    // Decoder diagnostics may quote untrusted values, including a mistakenly
    // pasted credential. Do not persist those values in the denial audit.
    serde_json::from_value(value).map_err(|_| "invalid operation arguments: unknown fields, missing fields or incorrect types".into())
}
fn bounded(value: &str, max: usize) -> String {
    let value = mcp::redact_text(value);
    if value.len() <= max { return value; }
    let mut end = max;
    while !value.is_char_boundary(end) { end -= 1; }
    format!("{}\n[output truncated]", &value[..end])
}
fn json_string<T: Serialize>(value: &T) -> Result<String, String> { serde_json::to_string(value).map_err(|e| e.to_string()) }
fn canonical(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let sorted: std::collections::BTreeMap<_, _> = map.iter().map(|(k,v)| (k.clone(), canonical(v))).collect();
            serde_json::to_value(sorted).expect("JSON map")
        }
        Value::Array(values) => Value::Array(values.iter().map(canonical).collect()),
        value => value.clone(),
    }
}
fn equal_json(a: &Value, b: &Value) -> bool { canonical(a) == canonical(b) }

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GrantInput {
    token_id: String,
    server_id: String,
    tools: Vec<String>,
    operations: Vec<String>,
    risk_ceiling: String,
    expires_at: i64,
    allow_plan: bool,
}
#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
struct Grant {
    #[serde(flatten)]
    input: GrantInput,
    identity: Value,
    revision: i64,
}
#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
struct Plan {
    id: String,
    token_id: String,
    token_name: String,
    server_id: String,
    server_name: String,
    identity: Value,
    operation: String,
    operation_version: u32,
    parameters: Value,
    risk: String,
    precheck: Value,
    steps: Vec<String>,
    impact: String,
    privileged: bool,
    estimated_seconds: u64,
    rollback: String,
    created_at: i64,
    expires_at: i64,
    hash: String,
    grant_revision: i64,
    request_id: Option<String>,
    status: String,
    approved_by: Option<String>,
    started_at: Option<i64>,
    finished_at: Option<i64>,
    progress: String,
    stdout: String,
    stderr: String,
    exit_code: Option<i32>,
    rollback_status: String,
    uncertain: bool,
}

impl Plan {
    fn integrity(&self) -> Result<String, String> {
        let input = json!({
            "domain":"leepanel.ops.plan.v1", "id":self.id, "tokenId":self.token_id,"tokenName":self.token_name,
            "serverId":self.server_id,"serverName":self.server_name, "identity":self.identity, "operation":self.operation,
            "operationVersion":self.operation_version, "parameters":self.parameters,
            "risk":self.risk, "precheck":self.precheck, "steps":self.steps,
            "impact":self.impact, "privileged":self.privileged, "rollback":self.rollback,
            "estimatedSeconds":self.estimated_seconds, "grantRevision":self.grant_revision,
            "createdAt":self.created_at, "expiresAt":self.expires_at, "requestId":self.request_id
        });
        Ok(hex::encode(Sha256::digest(json_string(&canonical(&input))?.as_bytes())))
    }
}

fn exists(conn: &SqliteConn) -> bool {
    conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='ops_plans')", [], |r| r.get::<_, bool>(0)).unwrap_or(false)
}

/// Separate additive schema, deliberately independent of legacy schema 10.
/// Call once during server startup, before accepting requests.
pub fn init(ctx: &WebContext) -> Result<(), String> {
    let mut conn = ctx.db.lock().map_err(|_| "database lock poisoned")?;
    migrate(&mut conn)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(sql_error)?;
    tx.execute("UPDATE ops_plans SET status='canceled',progress='Approval interrupted by server restart; create a new plan',finished_at=?1 WHERE status='approved'", [now()]).map_err(sql_error)?;
    let interrupted = tx.execute("UPDATE ops_plans SET status='failed',uncertain=1,progress='Server restarted during execution; remote outcome unknown. Further writes to this server are blocked pending investigation.',finished_at=?1 WHERE status IN ('executing','rollback_pending')", [now()]).map_err(sql_error)?;
    if interrupted > 0 { audit(&tx, "system", "restart_recovery", None, "Remote outcomes unknown; write leases retained")?; }
    tx.commit().map_err(sql_error)
}

fn migrate(conn: &mut SqliteConn) -> Result<(), String> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(sql_error)?;
    let version: Option<String> = tx.query_row("SELECT value FROM settings WHERE key='ops.schema.version'", [], |r| r.get(0)).optional().map_err(sql_error)?;
    if version.as_deref().is_some_and(|v| v != "1") { return Err("Unknown operations schema version; refusing migration".into()); }
    tx.execute_batch("CREATE TABLE IF NOT EXISTS ops_config(id INTEGER PRIMARY KEY CHECK(id=1),enabled INTEGER NOT NULL CHECK(enabled IN(0,1)),revision INTEGER NOT NULL);
        INSERT OR IGNORE INTO ops_config VALUES(1,0,0);
        CREATE TABLE IF NOT EXISTS ops_grants(token_id TEXT NOT NULL,server_id TEXT NOT NULL,revision INTEGER NOT NULL,body TEXT NOT NULL,PRIMARY KEY(token_id,server_id));
        CREATE TABLE IF NOT EXISTS ops_plans(
          id TEXT PRIMARY KEY,token_id TEXT NOT NULL,server_id TEXT NOT NULL,request_id TEXT,
          hash TEXT NOT NULL,payload TEXT NOT NULL,status TEXT NOT NULL,expires_at INTEGER NOT NULL,
          approved_by TEXT,started_at INTEGER,finished_at INTEGER,progress TEXT NOT NULL DEFAULT '',
          stdout TEXT NOT NULL DEFAULT '',stderr TEXT NOT NULL DEFAULT '',exit_code INTEGER,
          rollback_status TEXT NOT NULL DEFAULT 'not_required',uncertain INTEGER NOT NULL DEFAULT 0,
          UNIQUE(token_id,request_id));
        CREATE UNIQUE INDEX IF NOT EXISTS ops_server_lease ON ops_plans(server_id)
          WHERE status IN('approved','executing','rollback_pending') OR uncertain=1;
        CREATE INDEX IF NOT EXISTS ops_plan_token ON ops_plans(token_id,status);
        CREATE TABLE IF NOT EXISTS ops_audit(id INTEGER PRIMARY KEY AUTOINCREMENT,ts INTEGER NOT NULL,actor TEXT NOT NULL,action TEXT NOT NULL,plan_id TEXT,detail TEXT NOT NULL);
        INSERT OR REPLACE INTO settings(key,value) VALUES('ops.schema.version','1');").map_err(sql_error)?;
    tx.commit().map_err(sql_error)
}

fn audit(conn: &SqliteConn, actor: &str, action: &str, plan_id: Option<&str>, detail: &str) -> Result<(), String> {
    conn.execute("INSERT INTO ops_audit(ts,actor,action,plan_id,detail) VALUES(?1,?2,?3,?4,?5)",
        params![now(), bounded(actor,256), action, plan_id, bounded(detail,2048)]).map_err(sql_error)?;
    Ok(())
}

/// Must be called inside the same transaction which revokes the MCP token.
pub fn invalidate_token(conn: &SqliteConn, token_id: &str) -> Result<(), String> {
    if !exists(conn) { return Ok(()); }
    conn.execute("DELETE FROM ops_grants WHERE token_id=?1", [token_id]).map_err(sql_error)?;
    conn.execute("UPDATE ops_plans SET status='canceled',progress='Token revoked',finished_at=?2 WHERE token_id=?1 AND status IN('pending_approval','approved')", params![token_id,now()]).map_err(sql_error)?;
    audit(conn, "administrator", "token_revoked", None, "Unused plans invalidated; active remote work is not automatically canceled")
}

fn enabled(conn: &SqliteConn) -> Result<bool, String> {
    conn.query_row("SELECT enabled FROM ops_config WHERE id=1", [], |r| r.get(0)).map_err(sql_error)
}
fn require_enabled(conn: &SqliteConn) -> Result<(), String> {
    if !enabled(conn)? { return Err("AI management is disabled by the administrator".into()); }
    Ok(())
}
fn expire(conn: &SqliteConn) -> Result<(), String> {
    conn.execute("UPDATE ops_plans SET status='expired',finished_at=?1,progress='Approval expired' WHERE status IN('pending_approval','approved') AND expires_at<=?1", [now()]).map_err(sql_error)?;
    Ok(())
}
fn grant(conn: &SqliteConn, token: &str, server: &str, tool: &str, operation: Option<&str>) -> Result<Grant, String> {
    mcp::ops_token_active_conn(conn, token)?;
    let text: String = conn.query_row("SELECT body FROM ops_grants WHERE token_id=?1 AND server_id=?2", params![token,server], |r| r.get(0)).optional().map_err(sql_error)?
        .ok_or("Token has no management authorization for this server")?;
    let grant: Grant = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    if grant.input.expires_at <= now() { return Err("Management authorization expired".into()); }
    if !grant.input.tools.iter().any(|t| t == tool) { return Err("Management tool is not authorized".into()); }
    if let Some(operation) = operation {
        if !grant.input.allow_plan || !grant.input.operations.iter().any(|o| o == operation) {
            return Err("Read-only or unauthorized management operation".into());
        }
    }
    if !equal_json(&grant.identity, &mcp::ops_identity_conn(conn, server)?) {
        return Err("Server identity changed; administrator must renew its management authorization".into());
    }
    Ok(grant)
}
fn risk_allowed(risk: &str, ceiling: &str) -> bool {
    matches!((risk, ceiling), ("medium","medium") | ("medium","high") | ("high","high"))
}
fn authorized_capabilities(mut value:Value,current:&Grant)->Value {
    let operations=value["supportedOperations"].as_array().cloned().unwrap_or_default();
    let operations=operations.into_iter().filter(|operation| {
        let Some(operation)=operation.as_str() else {return false;};
        let risk=if operation.starts_with("firewall."){"high"}else{"medium"};
        current.input.allow_plan && current.input.tools.iter().any(|tool|tool=="ops_plan")
            && current.input.operations.iter().any(|allowed|allowed==operation)
            && risk_allowed(risk,&current.input.risk_ceiling)
    }).collect::<Vec<_>>();
    value["supportedOperations"]=json!(operations);
    value["authorization"]=json!({"allowPlan":current.input.allow_plan,"riskCeiling":current.input.risk_ceiling,"expiresAt":current.input.expires_at});
    value
}
fn validate_plan(conn: &SqliteConn, plan: &Plan, check_expiry: bool) -> Result<(), String> {
    require_enabled(conn)?;
    if plan.hash != plan.integrity()? { return Err("Plan integrity verification failed".into()); }
    if check_expiry && plan.expires_at <= now() { return Err("Plan approval expired".into()); }
    let current = grant(conn, &plan.token_id, &plan.server_id, "ops_plan", Some(&plan.operation))?;
    if current.revision != plan.grant_revision || !equal_json(&current.identity, &plan.identity) {
        return Err("Management authorization changed; create a new plan".into());
    }
    if !risk_allowed(&plan.risk, &current.input.risk_ceiling) { return Err("Operation exceeds authorized risk level".into()); }
    Ok(())
}

fn read_plan(conn: &SqliteConn, id: &str) -> Result<Plan, String> {
    let row = conn.query_row("SELECT payload,hash,status,approved_by,started_at,finished_at,progress,stdout,stderr,exit_code,rollback_status,uncertain FROM ops_plans WHERE id=?1", [id], |r| {
        Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,Option<String>>(3)?,
        r.get::<_,Option<i64>>(4)?,r.get::<_,Option<i64>>(5)?,r.get::<_,String>(6)?,r.get::<_,String>(7)?,r.get::<_,String>(8)?,
        r.get::<_,Option<i32>>(9)?,r.get::<_,String>(10)?,r.get::<_,bool>(11)?))
    }).optional().map_err(sql_error)?.ok_or("Operation plan not found")?;
    let mut plan: Plan = serde_json::from_str(&row.0).map_err(|e| e.to_string())?;
    plan.hash=row.1; plan.status=row.2; plan.approved_by=row.3; plan.started_at=row.4; plan.finished_at=row.5;
    plan.progress=row.6; plan.stdout=row.7; plan.stderr=row.8; plan.exit_code=row.9; plan.rollback_status=row.10; plan.uncertain=row.11;
    Ok(plan)
}
fn plan_value(plan: Plan) -> Result<Value, String> { serde_json::to_value(plan).map_err(|e|e.to_string()) }
fn ids(conn: &SqliteConn, sql: &str) -> Result<Vec<String>, String> {
    let mut stmt=conn.prepare(sql).map_err(sql_error)?;
    let rows=stmt.query_map([], |r|r.get(0)).map_err(sql_error)?;
    rows.collect::<Result<Vec<_>,_>>().map_err(sql_error)
}
fn overview(ctx: &WebContext) -> Result<Value, String> {
    let conn=ctx.db.lock().map_err(|_|"database lock poisoned")?;
    expire(&conn)?;
    let mut stmt=conn.prepare("SELECT body FROM ops_grants ORDER BY token_id,server_id").map_err(sql_error)?;
    let grants=stmt.query_map([], |r|r.get::<_,String>(0)).map_err(sql_error)?.collect::<Result<Vec<_>,_>>().map_err(sql_error)?;
    let grants=grants.iter().map(|s|serde_json::from_str::<Value>(s).map_err(|e|e.to_string())).collect::<Result<Vec<_>,_>>()?;
    let plans=ids(&conn,"SELECT id FROM ops_plans ORDER BY rowid DESC LIMIT 200")?.iter().map(|id|{
        let mut plan=read_plan(&conn,id)?;
        // The list is polled frequently. Full output is available via plan_get.
        plan.stdout.clear();plan.stderr.clear();plan.precheck=Value::Null;
        Ok(plan)
    }).collect::<Result<Vec<_>,String>>()?;
    let count=|status:&str|->Result<i64,String>{conn.query_row("SELECT COUNT(*) FROM ops_plans WHERE status=?1",[status],|r|r.get(0)).map_err(sql_error)};
    let revision:i64=conn.query_row("SELECT revision FROM ops_config WHERE id=1",[],|r|r.get(0)).map_err(sql_error)?;
    Ok(json!({"enabled":enabled(&conn)?,"grantsRevision":revision,"grants":grants,"plans":plans,"operations":OPERATIONS,
        "counts":{"pending":count("pending_approval")?,"executing":count("approved")?+count("executing")?+count("rollback_pending")?,"succeeded":count("succeeded")?,"failed":count("failed")?}}))
}

#[derive(Deserialize)] #[serde(rename_all="camelCase",deny_unknown_fields)] struct ServerArgs { server_id:String }
#[derive(Deserialize)] #[serde(rename_all="camelCase",deny_unknown_fields)] struct PlanArgs { plan_id:String }
#[derive(Deserialize)] #[serde(rename_all="camelCase",deny_unknown_fields)] struct ProposeArgs { server_id:String, operation:String, parameters:Value, request_id:Option<String> }
#[derive(Deserialize)] #[serde(rename_all="camelCase",deny_unknown_fields)] struct DecideArgs { plan_id:String, hash:String, approve:bool, confirm_target:Option<String> }
#[derive(Deserialize)] #[serde(rename_all="camelCase",deny_unknown_fields)] struct GrantsArgs { grants:Vec<GrantInput>,expected_revision:i64 }
#[derive(Deserialize)] #[serde(deny_unknown_fields)] struct EnabledArgs { enabled:bool }
#[derive(Deserialize)] #[serde(deny_unknown_fields)] struct EmptyArgs {}

#[cfg(test)]
fn replace_grants(ctx:&WebContext, actor:&str, inputs:Vec<GrantInput>)->Result<(),String> {
    replace_grants_checked(ctx,actor,inputs,None)
}
fn replace_grants_checked(ctx:&WebContext, actor:&str, inputs:Vec<GrantInput>,expected_revision:Option<i64>)->Result<(),String> {
    if inputs.len()>128 { return Err("At most 128 management server grants are allowed".into()); }
    let mut conn=ctx.db.lock().map_err(|_|"database lock poisoned")?;
    let tx=conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(sql_error)?;
    let revision:i64=tx.query_row("SELECT revision+1 FROM ops_config WHERE id=1",[],|r|r.get(0)).map_err(sql_error)?;
    if expected_revision.is_some_and(|expected|expected!=revision-1) {return Err("Management grants changed in another session; refresh before saving".into());}
    let mut keys=HashSet::new(); let mut grants=Vec::new();
    for mut input in inputs {
        if !keys.insert((input.token_id.clone(),input.server_id.clone())) { return Err("Duplicate token/server grant".into()); }
        if !matches!(input.risk_ceiling.as_str(),"medium"|"high") { return Err("Invalid risk ceiling".into()); }
        if input.tools.is_empty() || input.tools.iter().any(|t|!TOOLS.contains(&t.as_str())) { return Err("Unknown or empty management tools".into()); }
        if input.operations.iter().any(|o|!OPERATIONS.contains(&o.as_str())) { return Err("Unknown management operation".into()); }
        let unique_tools:HashSet<_>=input.tools.iter().collect(); let unique_ops:HashSet<_>=input.operations.iter().collect();
        if unique_tools.len()!=input.tools.len() || unique_ops.len()!=input.operations.len() { return Err("Duplicate management permission".into()); }
        if input.allow_plan && (!input.tools.iter().any(|t|t=="ops_plan") || input.operations.is_empty()) { return Err("Planning requires an explicit tool and operation grant".into()); }
        if !input.allow_plan && !input.operations.is_empty() { return Err("Read-only grants cannot include write operations".into()); }
        input.tools.sort(); input.operations.sort();
        // Saving another server's grant must not silently trust a changed
        // endpoint/host key for an unchanged row. Renew this row explicitly
        // (for example by changing its expiry) to authorize its current identity.
        // Unchanged expired rows likewise stay expired.
        let prior:Option<String>=tx.query_row("SELECT body FROM ops_grants WHERE token_id=?1 AND server_id=?2",params![input.token_id,input.server_id],|r|r.get(0)).optional().map_err(sql_error)?;
        let prior=prior.map(|raw|serde_json::from_str::<Grant>(&raw).map_err(|e|e.to_string())).transpose()?;
        if prior.as_ref().is_some_and(|g|g.input==input) {
            grants.push(Grant{input,identity:prior.unwrap().identity,revision});continue;
        }
        if input.expires_at<=now() || input.expires_at>now()+30*24*3600 { return Err("Grant expiry must be within the next 30 days".into()); }
        mcp::ops_token_active_conn(&tx,&input.token_id)?;
        let identity=mcp::ops_identity_conn(&tx,&input.server_id)?;
        grants.push(Grant{input,identity,revision});
    }
    tx.execute("DELETE FROM ops_grants",[]).map_err(sql_error)?;
    for grant in grants { tx.execute("INSERT INTO ops_grants(token_id,server_id,revision,body) VALUES(?1,?2,?3,?4)",params![grant.input.token_id,grant.input.server_id,revision,json_string(&grant)?]).map_err(sql_error)?; }
    tx.execute("UPDATE ops_config SET revision=?1 WHERE id=1",[revision]).map_err(sql_error)?;
    tx.execute("UPDATE ops_plans SET status='canceled',progress='Management grants changed; create a new plan',finished_at=?1 WHERE status IN('pending_approval','approved')",[now()]).map_err(sql_error)?;
    audit(&tx,actor,"grants_replaced",None,"Explicit token/server/tool/operation/risk/expiry grants replaced; unused plans invalidated")?;
    tx.commit().map_err(sql_error)
}

async fn propose(ctx:&WebContext, token:&str, token_name:&str, mut args:ProposeArgs)->Result<Value,String> {
    if !OPERATIONS.contains(&args.operation.as_str()) { return Err("Unknown or prohibited operation".into()); }
    if !args.parameters.is_object() { return Err("Operation parameters must be an object".into()); }
    if json_string(&args.parameters)?.len()>16*1024 { return Err("Operation parameters too large".into()); }
    args.parameters=ops_adapter::normalize_parameters(&args.operation,&args.parameters)?;
    if args.request_id.as_ref().is_some_and(|id|uuid::Uuid::parse_str(id).is_err()) { return Err("requestId must be a UUID".into()); }
    let original_grant={ let conn=ctx.db.lock().map_err(|_|"database lock poisoned")?;
        require_enabled(&conn)?; let original_grant=grant(&conn,token,&args.server_id,"ops_plan",Some(&args.operation))?;
        expire(&conn)?;
        if let Some(ref request_id)=args.request_id {
            let existing:Option<String>=conn.query_row("SELECT id FROM ops_plans WHERE token_id=?1 AND request_id=?2",params![token,request_id],|r|r.get(0)).optional().map_err(sql_error)?;
            if let Some(id)=existing { let plan=read_plan(&conn,&id)?;
                if plan.server_id!=args.server_id || plan.operation!=args.operation || !equal_json(&plan.parameters,&args.parameters) { return Err("requestId already belongs to different parameters".into()); }
                return plan_value(plan);
            }
        }
        original_grant
    };
    let authorization=PreparationAuthorization::for_grant(token,&args.server_id,"ops_plan",Some(&args.operation),&original_grant,true);
    let prepared=PREPARATION_AUTHORIZATION.scope(authorization,ops_adapter::prepare(ctx,&args.server_id,&args.operation,&args.parameters)).await?;
    let connection=mcp::ops_connection(ctx,&args.server_id)?;
    if !risk_allowed(&prepared.risk,&original_grant.input.risk_ceiling) { return Err("Operation exceeds authorized risk level".into()); }
    let created=now();
    let mut plan=Plan{
        id:uuid::Uuid::new_v4().to_string(),token_id:token.to_string(),token_name:bounded(token_name,128),
        server_id:args.server_id,server_name:bounded(&connection.name,256),identity:original_grant.identity,
        operation:args.operation,operation_version:1,parameters:prepared.parameters,risk:prepared.risk,precheck:prepared.precheck,
        steps:prepared.steps.iter().map(|s|bounded(s,4096)).collect(),impact:bounded(&prepared.impact,4096),privileged:prepared.privileged,
        estimated_seconds:prepared.estimated_seconds,rollback:bounded(&prepared.rollback,2048),created_at:created,
        expires_at:(created+PLAN_TTL).min(original_grant.input.expires_at),hash:String::new(),grant_revision:original_grant.revision,
        request_id:args.request_id,status:"pending_approval".into(),approved_by:None,started_at:None,finished_at:None,
        progress:"Awaiting Web administrator approval".into(),stdout:String::new(),stderr:String::new(),exit_code:None,rollback_status:"not_required".into(),uncertain:false,
    };
    plan.hash=plan.integrity()?;
    let mut conn=ctx.db.lock().map_err(|_|"database lock poisoned")?;
    let tx=conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(sql_error)?;
    expire(&tx)?; validate_plan(&tx,&plan,true)?;
    let pending:i64=tx.query_row("SELECT COUNT(*) FROM ops_plans WHERE status IN('pending_approval','approved')",[],|r|r.get(0)).map_err(sql_error)?;
    if pending>=MAX_PENDING { return Err("Too many pending management plans".into()); }
    let busy:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM ops_plans WHERE server_id=?1 AND (status IN('approved','executing','rollback_pending') OR uncertain=1))",[&plan.server_id],|r|r.get(0)).map_err(sql_error)?;
    if busy { return Err("Server has an active operation or an unresolved remote outcome; new writes are blocked".into()); }
    if let Some(ref request_id)=plan.request_id {
        let existing:Option<String>=tx.query_row("SELECT id FROM ops_plans WHERE token_id=?1 AND request_id=?2",params![token,request_id],|r|r.get(0)).optional().map_err(sql_error)?;
        if let Some(id)=existing { let old=read_plan(&tx,&id)?;
            if old.server_id!=plan.server_id || old.operation!=plan.operation || !equal_json(&old.parameters,&plan.parameters) { return Err("requestId conflicts with an existing plan".into()); }
            return plan_value(old);
        }
    }
    let payload=json_string(&plan)?;
    if payload.len()>64*1024 { return Err("Plan exceeds storage/output limit".into()); }
    tx.execute("INSERT INTO ops_plans(id,token_id,server_id,request_id,hash,payload,status,expires_at,progress) VALUES(?1,?2,?3,?4,?5,?6,'pending_approval',?7,?8)",
        params![plan.id,plan.token_id,plan.server_id,plan.request_id,plan.hash,payload,plan.expires_at,plan.progress]).map_err(sql_error)?;
    audit(&tx,token,"plan_created",Some(&plan.id),&plan.operation)?;
    tx.commit().map_err(sql_error)?; plan_value(plan)
}

fn decide(ctx:&WebContext,actor:&str,args:DecideArgs)->Result<Plan,String> {
    let mut conn=ctx.db.lock().map_err(|_|"database lock poisoned")?;
    let tx=conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(sql_error)?;
    expire(&tx)?; let plan=read_plan(&tx,&args.plan_id)?;
    if plan.status!="pending_approval" { return Err("Plan is not pending approval; it cannot be executed again".into()); }
    if args.hash!=plan.hash || plan.hash!=plan.integrity()? { return Err("Plan changed or integrity check failed; reload its details".into()); }
    if args.approve {
        validate_plan(&tx,&plan,true)?;
        if plan.risk=="high" && args.confirm_target.as_deref()!=Some(&plan.server_id) { return Err("High-risk approval requires confirming the target server ID".into()); }
        let updated=tx.execute("UPDATE ops_plans SET status='approved',approved_by=?2,progress='Approved; rechecking environment before execution' WHERE id=?1 AND status='pending_approval' AND hash=?3 AND expires_at>?4",params![plan.id,bounded(actor,256),plan.hash,now()]).map_err(|_|"Server already has an active or unresolved operation".to_string())?;
        if updated!=1 { return Err("Plan approval already consumed or expired".into()); }
    } else {
        tx.execute("UPDATE ops_plans SET status='rejected',approved_by=?2,finished_at=?3,progress='Rejected by Web administrator' WHERE id=?1 AND status='pending_approval'",params![plan.id,bounded(actor,256),now()]).map_err(sql_error)?;
    }
    audit(&tx,actor,if args.approve{"plan_approved"}else{"plan_rejected"},Some(&plan.id),&plan.operation)?;
    let result=read_plan(&tx,&plan.id)?;
    tx.commit().map_err(sql_error)?; Ok(result)
}

fn finish(ctx:&WebContext,id:&str,result:Result<ops_adapter::RunResult,String>)->Result<(),String> {
    let mut conn=ctx.db.lock().map_err(|_|"database lock poisoned")?;
    let tx=conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(sql_error)?;
    let plan=read_plan(&tx,id)?;
    if !matches!(plan.status.as_str(),"executing"|"rollback_pending") { return Err("Execution no longer owns this plan".into()); }
    let (status,code,stdout,stderr,rollback,uncertain)=match result {
        Ok(result)=>{
            let status=if result.success && !result.uncertain && result.exit_code==Some(0){"succeeded"}
                else if result.rollback_status=="rolled_back" && !result.uncertain {"rolled_back"} else {"failed"};
            (status,result.exit_code,result.stdout,result.stderr,result.rollback_status,result.uncertain)
        }
        Err(error)=>("failed",None,String::new(),error,"unknown".into(),true),
    };
    let progress=if uncertain{"Remote outcome uncertain; further writes to this server are blocked. Inspect remote jobs before recovery."}
        else if status=="succeeded"{"Completed and verified"}else if status=="rolled_back"{"Operation failed; previous firewall configuration restored"}else{"Operation failed; inspect the result for partial changes"};
    tx.execute("UPDATE ops_plans SET status=?2,finished_at=?3,progress=?4,stdout=?5,stderr=?6,exit_code=?7,rollback_status=?8,uncertain=?9 WHERE id=?1 AND status IN('executing','rollback_pending')",
        params![id,status,now(),progress,bounded(&stdout,MAX_OUTPUT),bounded(&stderr,MAX_OUTPUT),code,rollback,uncertain]).map_err(sql_error)?;
    audit(&tx,"executor",status,Some(id),progress)?; tx.commit().map_err(sql_error)
}

fn cancel_before_execution(ctx:&WebContext,id:&str,error:&str)->Result<(),String> {
    let mut conn=ctx.db.lock().map_err(|_|"database lock poisoned")?;
    let tx=conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(sql_error)?;
    tx.execute("UPDATE ops_plans SET status='canceled',finished_at=?2,progress=?3 WHERE id=?1 AND status='approved'",params![id,now(),bounded(error,2048)]).map_err(sql_error)?;
    audit(&tx,"executor","precheck_canceled",Some(id),error)?;
    tx.commit().map_err(sql_error)
}

async fn run(ctx:WebContext,plan:Plan) {
    // Read-only prechecks have their own authorization context. The executing
    // lease is acquired only after these checks complete; canceled approvals
    // must nevertheless stop every subsequent preparation dispatch.
    let checked=PREPARATION_AUTHORIZATION.scope(PreparationAuthorization::ApprovedPlan(plan.id.clone()),
        ops_adapter::prepare(&ctx,&plan.server_id,&plan.operation,&plan.parameters)).await;
    let precheck=match checked {
        Ok(current)=>current,
        Err(error)=>{let _=cancel_before_execution(&ctx,&plan.id,&error);return;}
    };
    if !equal_json(&plan.precheck,&precheck.precheck) || !equal_json(&plan.parameters,&precheck.parameters)
        || plan.risk!=precheck.risk || plan.steps!=precheck.steps || plan.privileged!=precheck.privileged {
        let _=cancel_before_execution(&ctx,&plan.id,"Environment or execution steps changed; create a new plan and approve it again");return;
    }
    let begin=(||->Result<(),String>{
        let mut conn=ctx.db.lock().map_err(|_|"database lock poisoned")?;
        let tx=conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(sql_error)?;
        let current=read_plan(&tx,&plan.id)?; validate_plan(&tx,&current,true)?;
        let changed=tx.execute("UPDATE ops_plans SET status='executing',started_at=?2,progress='Executing approved operation; package operations cannot be safely canceled' WHERE id=?1 AND status='approved' AND hash=?3",params![plan.id,now(),plan.hash]).map_err(sql_error)?;
        if changed!=1 { return Err("Approval was canceled or already consumed".into()); }
        audit(&tx,"executor","execution_started",Some(&plan.id),&plan.operation)?;
        tx.commit().map_err(sql_error)
    })();
    if let Err(error)=begin { let _=cancel_before_execution(&ctx,&plan.id,&error);return; }
    let result=EXECUTION_PLAN.scope(plan.id.clone(),ops_adapter::execute(&ctx,&plan.server_id,&plan.operation,&plan.parameters,&plan.precheck)).await;
    if let Err(error)=finish(&ctx,&plan.id,result) { log::error!("Cannot persist operation outcome: {}",bounded(&error,512)); }
}

/// Called by the SSH helper immediately before sending each exec request.
/// This prevents revocation or emergency stop during a handshake from silently
/// allowing the next remote command. Already-dispatched commands cannot be
/// canceled safely, and remain represented as executing/unknown until checked.
pub fn recheck_dispatch(ctx:&WebContext)->Result<(),String> {
    let conn=ctx.db.lock().map_err(|_|"database lock poisoned")?;
    if let Ok(authorization)=PREPARATION_AUTHORIZATION.try_with(Clone::clone) {
        authorization.recheck(&conn)?;
    }
    let Ok(id)=EXECUTION_PLAN.try_with(Clone::clone) else { return Ok(()); };
    let plan=read_plan(&conn,&id)?;
    if !matches!(plan.status.as_str(),"executing"|"rollback_pending") { return Err("Operation no longer owns its execution lease".into()); }
    validate_plan(&conn,&plan,false)
}

/// Records actual adapter steps; never invents percentage completion. This is
/// a no-op for read-only preparation outside an approved execution worker.
pub fn report_progress(ctx:&WebContext,message:&str)->Result<(),String> {
    let Ok(id)=EXECUTION_PLAN.try_with(Clone::clone) else {return Ok(());};
    let mut conn=ctx.db.lock().map_err(|_|"database lock poisoned")?;
    let tx=conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(sql_error)?;
    let changed=tx.execute("UPDATE ops_plans SET progress=?2 WHERE id=?1 AND status='executing'",params![id,bounded(message,2048)]).map_err(sql_error)?;
    if changed!=1 {return Err("Operation execution lease is no longer active".into());}
    audit(&tx,"executor","step_started",Some(&id),message)?;
    tx.commit().map_err(sql_error)
}

/// The independent remote timer owns recovery. Keep the server lease while
/// this worker observes its result; a restart must never replay the change.
pub fn report_rollback_pending(ctx:&WebContext)->Result<(),String> {
    let id=EXECUTION_PLAN.try_with(Clone::clone).map_err(|_|"Missing approved execution context")?;
    let mut conn=ctx.db.lock().map_err(|_|"database lock poisoned")?;
    let tx=conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(sql_error)?;
    let changed=tx.execute("UPDATE ops_plans SET status='rollback_pending',rollback_status='rollback_pending',progress='Separate SSH verification failed; autonomous rollback timer remains armed. Waiting for verified recovery.' WHERE id=?1 AND status='executing'",[&id]).map_err(sql_error)?;
    if changed!=1 {return Err("Operation execution lease is no longer active".into());}
    audit(&tx,"executor","rollback_pending",Some(&id),"Autonomous timer owns recovery; no new writes or automatic retries")?;
    tx.commit().map_err(sql_error)
}

fn cancel(ctx:&WebContext,actor:&str,id:&str,token:Option<&str>)->Result<Value,String> {
    let mut conn=ctx.db.lock().map_err(|_|"database lock poisoned")?;
    let tx=conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(sql_error)?;
    expire(&tx)?; let plan=read_plan(&tx,id)?;
    if let Some(token)=token {
        if plan.token_id!=token { return Err("Operation plan not found".into()); }
        grant(&tx,token,&plan.server_id,"ops_cancel_plan",None)?;
    }
    if !matches!(plan.status.as_str(),"pending_approval"|"approved") { return Err("Only unexecuted plans can be canceled; package operations may continue remotely".into()); }
    tx.execute("UPDATE ops_plans SET status='canceled',progress='Canceled before execution',finished_at=?2 WHERE id=?1 AND status IN('pending_approval','approved')",params![id,now()]).map_err(sql_error)?;
    audit(&tx,actor,"plan_canceled",Some(id),"Canceled before execution")?;
    let result=read_plan(&tx,id)?;tx.commit().map_err(sql_error)?;plan_value(result)
}

pub async fn admin_call(ctx:&WebContext,actor:&str,command:&str,args:Value)->Result<Value,String> {
    if actor.is_empty() {return Err("Authenticated Web administrator required".into());}
    let result=admin_call_inner(ctx,actor,command,args).await;
    if let Ok(conn)=ctx.db.lock(){match &result {
        Ok(_)=>{let _=audit(&conn,actor,"admin_request",None,command);},
        Err(error)=>{let _=audit(&conn,actor,"admin_request_denied",None,error);},
    }}
    result
}
async fn admin_call_inner(ctx:&WebContext,actor:&str,command:&str,args:Value)->Result<Value,String> {
    match command {
        "ops_overview"=>{let _:EmptyArgs=decode(args)?;overview(ctx)}
        "ops_grants_set"=>{let args:GrantsArgs=decode(args)?;replace_grants_checked(ctx,actor,args.grants,Some(args.expected_revision))?;overview(ctx)}
        "ops_set_enabled"=>{
            let args:EnabledArgs=decode(args)?;
            {let mut conn=ctx.db.lock().map_err(|_|"database lock poisoned")?;
                let tx=conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(sql_error)?;
                tx.execute("UPDATE ops_config SET enabled=?1 WHERE id=1",[args.enabled]).map_err(sql_error)?;
                if !args.enabled {tx.execute("UPDATE ops_plans SET status='canceled',finished_at=?1,progress='Emergency stop: unused approval invalidated' WHERE status IN('pending_approval','approved')",[now()]).map_err(sql_error)?;}
                audit(&tx,actor,if args.enabled{"enabled"}else{"emergency_stop"},None,"Executing package jobs cannot be safely interrupted; subsequent command dispatch is blocked when disabled")?;
                tx.commit().map_err(sql_error)?;
            } overview(ctx)
        }
        "ops_capabilities_get"=>{let args:ServerArgs=decode(args)?;ops_adapter::capabilities(ctx,&args.server_id).await}
        "ops_plan_get"=>{let args:PlanArgs=decode(args)?;let conn=ctx.db.lock().map_err(|_|"database lock poisoned")?;expire(&conn)?;plan_value(read_plan(&conn,&args.plan_id)?)}
        "ops_plan_decide"=>{
            let args:DecideArgs=decode(args)?;let execute=args.approve;let plan=decide(ctx,actor,args)?;
            let value=plan_value(plan.clone())?;
            if execute {tokio::spawn(run(ctx.clone(),plan));} Ok(value)
        }
        "ops_plan_cancel"=>{let args:PlanArgs=decode(args)?;cancel(ctx,actor,&args.plan_id,None)}
        _=>Err("Unknown management administrator command".into()),
    }
}

pub async fn mcp_call(ctx:&WebContext,token_id:&str,token_name:&str,tool:&str,args:Value)->Result<Value,String> {
    let result=mcp_call_inner(ctx,token_id,token_name,tool,args).await;
    if let Ok(conn)=ctx.db.lock(){match &result {
        Ok(_)=>{let _=audit(&conn,token_id,"mcp_request",None,tool);},
        Err(error)=>{let _=audit(&conn,token_id,"mcp_request_denied",None,error);},
    }}
    result
}
async fn mcp_call_inner(ctx:&WebContext,token_id:&str,token_name:&str,tool:&str,args:Value)->Result<Value,String> {
    match tool {
        "ops_capabilities"=>{
            let args:ServerArgs=decode(args)?;
            let authorization={let conn=ctx.db.lock().map_err(|_|"database lock poisoned")?;
                let current=grant(&conn,token_id,&args.server_id,tool,None)?;
                PreparationAuthorization::for_grant(token_id,&args.server_id,tool,None,&current,false)};
            let value=PREPARATION_AUTHORIZATION.scope(authorization.clone(),ops_adapter::capabilities(ctx,&args.server_id)).await?;
            let conn=ctx.db.lock().map_err(|_|"database lock poisoned")?;
            authorization.recheck(&conn)?;
            let current=grant(&conn,token_id,&args.server_id,tool,None)?;
            Ok(authorized_capabilities(value,&current))
        }
        "ops_plan"=>propose(ctx,token_id,token_name,decode(args)?).await,
        "ops_plan_status"=>{
            let args:PlanArgs=decode(args)?;let conn=ctx.db.lock().map_err(|_|"database lock poisoned")?;expire(&conn)?;
            let plan=read_plan(&conn,&args.plan_id)?;
            if plan.token_id!=token_id {return Err("Operation plan not found".into());}
            grant(&conn,token_id,&plan.server_id,tool,None)?;plan_value(plan)
        }
        "ops_cancel_plan"=>{let args:PlanArgs=decode(args)?;cancel(ctx,token_id,&args.plan_id,Some(token_id))}
        _=>Err("Unknown management MCP tool; approval and execution require a Web administrator".into()),
    }
}

pub fn mcp_tools(ctx:&WebContext,token_id:&str)->Result<Vec<Value>,String> {
    let conn=ctx.db.lock().map_err(|_|"database lock poisoned")?;
    if !exists(&conn) {return Ok(Vec::new());}
    mcp::ops_token_active_conn(&conn,token_id)?;
    let mut stmt=conn.prepare("SELECT body FROM ops_grants WHERE token_id=?1").map_err(sql_error)?;
    let bodies=stmt.query_map([token_id],|r|r.get::<_,String>(0)).map_err(sql_error)?.collect::<Result<Vec<_>,_>>().map_err(sql_error)?;
    let mut allowed=HashSet::new();
    for body in bodies {let g:Grant=serde_json::from_str(&body).map_err(|e|e.to_string())?;
        for tool in &g.input.tools {if grant(&conn,token_id,&g.input.server_id,tool,None).is_ok(){allowed.insert(tool.clone());}}
    }
    let schema=|properties:Value,required:Vec<&str>|json!({"type":"object","properties":properties,"required":required,"additionalProperties":false});
    let definitions=vec![
        json!({"name":"ops_capabilities","description":"Read the explicitly authorized server's detected management capabilities. Does not modify the server.","inputSchema":schema(json!({"serverId":{"type":"string"}}),vec!["serverId"])}),
        json!({"name":"ops_plan","description":"Prepare a structured operation for human approval in LeePanel. Cannot approve or execute. All parameters are strictly validated; no shell or script input.","inputSchema":plan_schema()}),
        json!({"name":"ops_plan_status","description":"Read a plan and its durable execution result for this token and server.","inputSchema":schema(json!({"planId":{"type":"string","format":"uuid"}}),vec!["planId"])}),
        json!({"name":"ops_cancel_plan","description":"Cancel an unexecuted plan belonging to this token. Running package jobs cannot be safely canceled.","inputSchema":schema(json!({"planId":{"type":"string","format":"uuid"}}),vec!["planId"])}),
    ];
    Ok(definitions.into_iter().filter(|d|allowed.contains(d["name"].as_str().unwrap_or(""))).collect())
}

fn plan_schema()->Value {
    let object=|properties:Value,required:Vec<&str>|json!({"type":"object","properties":properties,"required":required,"additionalProperties":false});
    let empty=object(json!({}),vec![]);
    let package=object(json!({"name":{"type":"string","maxLength":128},"version":{"type":"string","maxLength":128}}),vec!["name","version"]);
    let variants=OPERATIONS.iter().map(|operation|{
        let parameters=match *operation {
            "package.install"=>object(json!({"packages":{"type":"array","minItems":1,"maxItems":20,"uniqueItems":true,"items":package}}),vec!["packages"]),
            "service.restart"|"service.reload"=>object(json!({"unit":{"type":"string","maxLength":128}}),vec!["unit"]),
            "firewall.enable"=>object(json!({"manager":{"enum":["ufw","firewalld"]}}),vec!["manager"]),
            "firewall.rule.add"=>object(json!({"manager":{"enum":["ufw","firewalld"]},"port":{"type":"integer","minimum":1,"maximum":65535},"protocol":{"enum":["tcp","udp"]},"sourceCidr":{"type":"string","maxLength":64}}),vec!["manager","port","protocol","sourceCidr"]),
            _=>empty.clone(),
        };
        object(json!({"serverId":{"type":"string","maxLength":256},"operation":{"const":operation},"parameters":parameters,"requestId":{"type":"string","format":"uuid"}}),vec!["serverId","operation","parameters"])
    }).collect::<Vec<_>>();
    json!({"type":"object","oneOf":variants})
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::{Arc,Mutex};
    use crate::config::{ConfigManager,Connection};
    use crate::db::KnownHostsManager;
    use crate::runtime::AppHandle;
    use crate::ssh::SshManager;
    use crate::tunnel::TunnelManager;

    struct Fixture { dir:PathBuf, ctx:WebContext, token:String }
    impl Drop for Fixture {fn drop(&mut self){let _=std::fs::remove_dir_all(&self.dir);}}
    fn context(db:Arc<Mutex<SqliteConn>>,dir:PathBuf)->WebContext {
        let ssh_mgr=Arc::new(tokio::sync::Mutex::new(SshManager::new()));
        let tunnel_mgr=Arc::new(tokio::sync::Mutex::new(TunnelManager::new()));
        let host_key_pending=Arc::new(Mutex::new(std::collections::HashMap::new()));
        let tfa_code_pending=Arc::new(Mutex::new(std::collections::HashMap::new()));
        let app=AppHandle::new(db.clone(),ssh_mgr.clone(),tunnel_mgr.clone(),host_key_pending.clone(),tfa_code_pending.clone());
        WebContext{db,ssh_mgr,tunnel_mgr,host_key_pending,tfa_code_pending,app,data_dir:dir}
    }
    fn fixture()->Fixture {
        let dir=std::env::temp_dir().join(format!("leepanel-ops-test-{}",uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let ctx=context(Arc::new(crate::db::init_db_at(&dir.join("data.db")).unwrap()),dir.clone());
        init(&ctx).unwrap();
        {let conn=ctx.db.lock().unwrap();
            for id in ["a","b"] {
                let c=Connection{id:id.into(),name:format!("Server {id}"),host:format!("{id}.example"),port:2222,username:"ops".into(),auth_type:"password".into(),key_path:None,password:None,passphrase:None,sudo_password:None,remember_me:false,has_password:Some(false),has_passphrase:Some(false),auth_mode:"direct_root".into(),sudo_password_mode:"ask".into(),has_sudo_password:Some(false)};
                ConfigManager::save(&conn,&c).unwrap();
                KnownHostsManager::insert(&conn,&KnownHostsManager::endpoint(&c.host,c.port),"ssh-ed25519","test-fingerprint","test-public-key",now()).unwrap();
            }
        }
        let token=mcp::create_token(&ctx,"ops fixture").unwrap()["id"].as_str().unwrap().to_string();
        Fixture{dir,ctx,token}
    }
    fn grant_input(token:&str,server:&str)->GrantInput {
        GrantInput{token_id:token.into(),server_id:server.into(),tools:TOOLS.iter().map(|s|s.to_string()).collect(),operations:OPERATIONS.iter().map(|s|s.to_string()).collect(),risk_ceiling:"high".into(),expires_at:now()+3600,allow_plan:true}
    }
    fn enable(f:&Fixture) {
        let conn=f.ctx.db.lock().unwrap();conn.execute("UPDATE ops_config SET enabled=1",[]).unwrap();
    }
    fn seed(f:&Fixture,server:&str)->Plan {
        let conn=f.ctx.db.lock().unwrap();
        let g=grant(&conn,&f.token,server,"ops_plan",Some("service.reload")).unwrap();
        let mut p=Plan{id:uuid::Uuid::new_v4().to_string(),token_id:f.token.clone(),token_name:"fixture".into(),server_id:server.into(),server_name:format!("Server {server}"),identity:g.identity,operation:"service.reload".into(),operation_version:1,parameters:json!({"unit":"example.service"}),risk:"medium".into(),precheck:json!({"checked":"fixture"}),steps:vec!["reload example.service".into()],impact:"reload fixture".into(),privileged:true,estimated_seconds:30,rollback:"none".into(),created_at:now(),expires_at:now()+600,hash:String::new(),grant_revision:g.revision,request_id:None,status:"pending_approval".into(),approved_by:None,started_at:None,finished_at:None,progress:"Awaiting approval".into(),stdout:String::new(),stderr:String::new(),exit_code:None,rollback_status:"not_required".into(),uncertain:false};
        p.hash=p.integrity().unwrap();
        conn.execute("INSERT INTO ops_plans(id,token_id,server_id,hash,payload,status,expires_at,progress) VALUES(?1,?2,?3,?4,?5,'pending_approval',?6,?7)",params![p.id,p.token_id,p.server_id,p.hash,json_string(&p).unwrap(),p.expires_at,p.progress]).unwrap();p
    }
    fn approval(p:&Plan)->DecideArgs {DecideArgs{plan_id:p.id.clone(),hash:p.hash.clone(),approve:true,confirm_target:Some(p.server_id.clone())}}

    #[test]
    fn additive_migration_is_idempotent_preserves_credentials_and_rolls_back_failure() {
        let f=fixture();let mut conn=f.ctx.db.lock().unwrap();
        conn.execute("INSERT INTO settings VALUES('fixture.ciphertext','opaque-vault-bytes')",[]).unwrap();
        let before:i64=conn.query_row("SELECT rootpage FROM sqlite_master WHERE name='connections'",[],|r|r.get(0)).unwrap();
        migrate(&mut conn).unwrap();migrate(&mut conn).unwrap();
        assert_eq!(conn.query_row("SELECT rootpage FROM sqlite_master WHERE name='connections'",[],|r|r.get::<_,i64>(0)).unwrap(),before);
        assert_eq!(conn.query_row("SELECT value FROM settings WHERE key='fixture.ciphertext'",[],|r|r.get::<_,String>(0)).unwrap(),"opaque-vault-bytes");
        assert_eq!(conn.query_row("SELECT value FROM settings WHERE key='schema_version'",[],|r|r.get::<_,String>(0)).unwrap(),"10");
        conn.execute("UPDATE settings SET value='99' WHERE key='ops.schema.version'",[]).unwrap();
        assert!(migrate(&mut conn).is_err());
        let mut broken=SqliteConn::open_in_memory().unwrap();
        broken.execute_batch("CREATE TABLE settings(key TEXT PRIMARY KEY,value TEXT); CREATE TABLE ops_plans(wrong TEXT);").unwrap();
        assert!(migrate(&mut broken).is_err());
        assert_eq!(broken.query_row("SELECT COUNT(*) FROM sqlite_master WHERE name='ops_config'",[],|r|r.get::<_,i64>(0)).unwrap(),0);
        assert_eq!(broken.query_row("SELECT COUNT(*) FROM settings WHERE key='ops.schema.version'",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    }

    #[test]
    fn immutable_hash_covers_target_parameters_and_precheck_field_names() {
        let f=fixture();replace_grants(&f.ctx,"admin",vec![grant_input(&f.token,"a")]).unwrap();enable(&f);
        let p=seed(&f,"a");
        for value in [json!({"unit":"other.service"}),json!({"other":"example.service"})] {
            let mut changed=p.clone();changed.parameters=value;assert_ne!(changed.integrity().unwrap(),p.hash);
        }
        let mut changed=p.clone();changed.server_id="b".into();assert_ne!(changed.integrity().unwrap(),p.hash);
        let mut changed=p.clone();changed.precheck=json!({"changed":"fixture"});assert_ne!(changed.integrity().unwrap(),p.hash);
        let mut changed=p.clone();changed.identity["port"]=json!(22);assert_ne!(changed.integrity().unwrap(),p.hash);
        let mut changed=p.clone();changed.parameters=json!({"unit":"different.service"});
        f.ctx.db.lock().unwrap().execute("UPDATE ops_plans SET payload=?1 WHERE id=?2",params![json_string(&changed).unwrap(),p.id]).unwrap();
        assert!(decide(&f.ctx,"admin",approval(&p)).unwrap_err().contains("integrity"));
    }

    #[test]
    fn concurrent_approval_has_one_winner_across_database_connections() {
        let f=fixture();replace_grants(&f.ctx,"admin",vec![grant_input(&f.token,"a")]).unwrap();enable(&f);
        let p=seed(&f,"a");let barrier=Arc::new(std::sync::Barrier::new(2));
        let handles=(0..2).map(|_|{
            let db=SqliteConn::open(f.dir.join("data.db")).unwrap();db.busy_timeout(std::time::Duration::from_secs(2)).unwrap();
            let ctx=context(Arc::new(Mutex::new(db)),f.dir.clone());let barrier=barrier.clone();let p=p.clone();
            std::thread::spawn(move||{barrier.wait();decide(&ctx,"admin",approval(&p)).is_ok()})
        }).collect::<Vec<_>>();
        assert_eq!(handles.into_iter().map(|h|usize::from(h.join().unwrap())).sum::<usize>(),1);
        assert!(decide(&f.ctx,"admin",approval(&p)).is_err());
    }

    #[test]
    fn revoked_grant_identity_change_and_expiry_prevent_approval() {
        let f=fixture();let input=grant_input(&f.token,"a");replace_grants(&f.ctx,"admin",vec![input.clone()]).unwrap();enable(&f);
        let p=seed(&f,"a");replace_grants(&f.ctx,"admin",vec![input]).unwrap();
        assert!(decide(&f.ctx,"admin",approval(&p)).is_err());
        let p=seed(&f,"a");f.ctx.db.lock().unwrap().execute("UPDATE connections SET port=2223 WHERE id='a'",[]).unwrap();
        assert!(decide(&f.ctx,"admin",approval(&p)).is_err());
        f.ctx.db.lock().unwrap().execute("UPDATE connections SET port=2222 WHERE id='a'",[]).unwrap();
        let p=seed(&f,"a");f.ctx.db.lock().unwrap().execute("UPDATE ops_plans SET expires_at=?1 WHERE id=?2",params![now()-1,p.id]).unwrap();
        assert!(decide(&f.ctx,"admin",approval(&p)).is_err());
        let p=seed(&f,"a");mcp::revoke_token(&f.ctx,&f.token).unwrap();
        assert!(decide(&f.ctx,"admin",approval(&p)).is_err());
        assert_eq!(read_plan(&f.ctx.db.lock().unwrap(),&p.id).unwrap().status,"canceled");
    }

    #[tokio::test]
    async fn read_only_unauthorized_extra_fields_and_mcp_self_approval_are_rejected() {
        let f=fixture();enable(&f);
        let args=json!({"serverId":"a","operation":"service.reload","parameters":{"unit":"nginx.service"}});
        assert!(mcp_call(&f.ctx,&f.token,"fixture","ops_plan",args.clone()).await.is_err());
        let mut input=grant_input(&f.token,"a");input.allow_plan=false;input.operations.clear();
        replace_grants(&f.ctx,"admin",vec![input]).unwrap();
        assert!(mcp_call(&f.ctx,&f.token,"fixture","ops_plan",args.clone()).await.unwrap_err().contains("Read-only"));
        let mut extra=args.clone();extra["shell"]=json!("id");
        assert!(mcp_call(&f.ctx,&f.token,"fixture","ops_plan",extra).await.unwrap_err().contains("unknown field"));
        assert!(mcp_call(&f.ctx,&f.token,"fixture","ops_approve",json!({})).await.is_err());
        assert!(mcp_call(&f.ctx,&f.token,"fixture","ops_execute",json!({})).await.is_err());
        let mut forbidden=args;forbidden["operation"]=json!("shell.exec");
        assert!(mcp_call(&f.ctx,&f.token,"fixture","ops_plan",forbidden).await.is_err());
        assert!(admin_call(&f.ctx,"","ops_set_enabled",json!({"enabled":true})).await.is_err());
    }

    #[tokio::test]
    async fn emergency_stop_invalidates_approved_plan_and_dispatch_after_handshake() {
        let f=fixture();replace_grants(&f.ctx,"admin",vec![grant_input(&f.token,"a")]).unwrap();enable(&f);
        let p=seed(&f,"a");decide(&f.ctx,"admin",approval(&p)).unwrap();
        admin_call(&f.ctx,"admin","ops_set_enabled",json!({"enabled":false})).await.unwrap();
        assert_eq!(read_plan(&f.ctx.db.lock().unwrap(),&p.id).unwrap().status,"canceled");
        enable(&f);let p=seed(&f,"a");decide(&f.ctx,"admin",approval(&p)).unwrap();
        f.ctx.db.lock().unwrap().execute("UPDATE ops_plans SET status='executing' WHERE id=?1",[&p.id]).unwrap();
        EXECUTION_PLAN.scope(p.id.clone(),async {
            assert!(recheck_dispatch(&f.ctx).is_ok());
            admin_call(&f.ctx,"admin","ops_set_enabled",json!({"enabled":false})).await.unwrap();
            assert!(recheck_dispatch(&f.ctx).is_err());
        }).await;
        assert_eq!(read_plan(&f.ctx.db.lock().unwrap(),&p.id).unwrap().status,"executing");
    }

    #[tokio::test]
    async fn preparation_dispatch_rechecks_revocation_identity_and_exact_grant_revision() {
        let f=fixture();let input=grant_input(&f.token,"a");replace_grants(&f.ctx,"admin",vec![input.clone()]).unwrap();enable(&f);
        let authorization={let conn=f.ctx.db.lock().unwrap();
            let current=grant(&conn,&f.token,"a","ops_plan",Some("service.reload")).unwrap();
            PreparationAuthorization::for_grant(&f.token,"a","ops_plan",Some("service.reload"),&current,true)};
        PREPARATION_AUTHORIZATION.scope(authorization.clone(),async {
            assert!(recheck_dispatch(&f.ctx).is_ok());
            // Even replacing an identical grant is a revocation of the old
            // request context. A renewed grant cannot revive that request.
            replace_grants(&f.ctx,"admin",vec![input.clone()]).unwrap();
            assert!(recheck_dispatch(&f.ctx).unwrap_err().contains("changed"));
        }).await;
        let authorization={let conn=f.ctx.db.lock().unwrap();
            let current=grant(&conn,&f.token,"a","ops_plan",Some("service.reload")).unwrap();
            PreparationAuthorization::for_grant(&f.token,"a","ops_plan",Some("service.reload"),&current,true)};
        PREPARATION_AUTHORIZATION.scope(authorization.clone(),async {
            f.ctx.db.lock().unwrap().execute("UPDATE connections SET port=2223 WHERE id='a'",[]).unwrap();
            assert!(recheck_dispatch(&f.ctx).is_err());
            f.ctx.db.lock().unwrap().execute("UPDATE connections SET port=2222 WHERE id='a'",[]).unwrap();
            admin_call(&f.ctx,"admin","ops_set_enabled",json!({"enabled":false})).await.unwrap();
            assert!(recheck_dispatch(&f.ctx).unwrap_err().contains("disabled"));
            enable(&f);
            mcp::revoke_token(&f.ctx,&f.token).unwrap();
            assert!(recheck_dispatch(&f.ctx).is_err());
        }).await;
    }

    #[tokio::test]
    async fn approved_preparation_requires_an_unexpired_uncanceled_approval_before_dispatch() {
        let f=fixture();replace_grants(&f.ctx,"admin",vec![grant_input(&f.token,"a")]).unwrap();enable(&f);
        let p=seed(&f,"a");decide(&f.ctx,"admin",approval(&p)).unwrap();
        PREPARATION_AUTHORIZATION.scope(PreparationAuthorization::ApprovedPlan(p.id.clone()),async {
            // Preparation intentionally precedes the executing state.
            assert!(recheck_dispatch(&f.ctx).is_ok());
            cancel(&f.ctx,"admin",&p.id,None).unwrap();
            assert!(recheck_dispatch(&f.ctx).is_err());
        }).await;
        let p=seed(&f,"a");decide(&f.ctx,"admin",approval(&p)).unwrap();
        PREPARATION_AUTHORIZATION.scope(PreparationAuthorization::ApprovedPlan(p.id.clone()),async {
            f.ctx.db.lock().unwrap().execute("UPDATE ops_plans SET expires_at=?1 WHERE id=?2",params![now()-1,p.id]).unwrap();
            expire(&f.ctx.db.lock().unwrap()).unwrap();
            assert!(recheck_dispatch(&f.ctx).is_err());
        }).await;
    }

    #[tokio::test]
    async fn read_requests_are_audited_without_recording_untrusted_arguments() {
        let f=fixture();replace_grants(&f.ctx,"admin",vec![grant_input(&f.token,"a")]).unwrap();enable(&f);
        let p=seed(&f,"a");
        admin_call(&f.ctx,"admin","ops_overview",json!({})).await.unwrap();
        mcp_call(&f.ctx,&f.token,"fixture","ops_plan_status",json!({"planId":p.id})).await.unwrap();
        assert!(mcp_call(&f.ctx,&f.token,"fixture","ops_plan_status",json!({"planId":"password=do-not-audit-this-value","secret":"do-not-audit-this-value"})).await.is_err());
        let conn=f.ctx.db.lock().unwrap();
        let mut statement=conn.prepare("SELECT action,detail FROM ops_audit WHERE action IN ('admin_request','mcp_request','mcp_request_denied') ORDER BY id").unwrap();
        let entries=statement.query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?))).unwrap().collect::<Result<Vec<_>,_>>().unwrap();
        assert!(entries.iter().any(|(action,detail)|action=="admin_request" && detail=="ops_overview"));
        assert!(entries.iter().any(|(action,detail)|action=="mcp_request" && detail=="ops_plan_status"));
        assert!(entries.iter().any(|(action,_)|action=="mcp_request_denied"));
        assert!(!format!("{entries:?}").contains("do-not-audit-this-value"));
    }

    #[test]
    fn server_leases_isolate_targets_and_uncertain_outcome_blocks_further_writes() {
        let f=fixture();replace_grants(&f.ctx,"admin",vec![grant_input(&f.token,"a"),grant_input(&f.token,"b")]).unwrap();enable(&f);
        let a=seed(&f,"a");let a2=seed(&f,"a");let b=seed(&f,"b");
        decide(&f.ctx,"admin",approval(&a)).unwrap();
        assert!(decide(&f.ctx,"admin",approval(&a2)).is_err());
        decide(&f.ctx,"admin",approval(&b)).unwrap();
        f.ctx.db.lock().unwrap().execute("UPDATE ops_plans SET status='executing' WHERE id=?1",[&a.id]).unwrap();
        finish(&f.ctx,&a.id,Err("SSH disconnected; password=secret-fixture".into())).unwrap();
        let result=read_plan(&f.ctx.db.lock().unwrap(),&a.id).unwrap();
        assert!(result.uncertain);assert!(!result.stderr.contains("secret-fixture"));
        assert!(decide(&f.ctx,"admin",approval(&a2)).is_err());
    }

    #[tokio::test]
    async fn observed_rollback_releases_lease_only_after_verified_recovery() {
        let f=fixture();replace_grants(&f.ctx,"admin",vec![grant_input(&f.token,"a")]).unwrap();enable(&f);
        let a=seed(&f,"a");let a2=seed(&f,"a");
        decide(&f.ctx,"admin",approval(&a)).unwrap();
        f.ctx.db.lock().unwrap().execute("UPDATE ops_plans SET status='executing' WHERE id=?1",[&a.id]).unwrap();
        EXECUTION_PLAN.scope(a.id.clone(),async {
            report_rollback_pending(&f.ctx).unwrap();
            assert_eq!(read_plan(&f.ctx.db.lock().unwrap(),&a.id).unwrap().status,"rollback_pending");
            assert!(decide(&f.ctx,"admin",approval(&a2)).is_err());
            assert!(recheck_dispatch(&f.ctx).is_ok());
            finish(&f.ctx,&a.id,Ok(ops_adapter::RunResult{success:false,exit_code:Some(0),stdout:String::new(),stderr:"Separate SSH failed; remote timer verified recovery".into(),rollback_status:"rolled_back".into(),uncertain:false})).unwrap();
        }).await;
        let recovered=read_plan(&f.ctx.db.lock().unwrap(),&a.id).unwrap();
        assert_eq!(recovered.status,"rolled_back");assert!(!recovered.uncertain);
        decide(&f.ctx,"admin",approval(&a2)).unwrap();
        f.ctx.db.lock().unwrap().execute("UPDATE ops_plans SET status='executing' WHERE id=?1",[&a2.id]).unwrap();
        EXECUTION_PLAN.scope(a2.id.clone(),async {
            report_rollback_pending(&f.ctx).unwrap();
            finish(&f.ctx,&a2.id,Ok(ops_adapter::RunResult{success:false,exit_code:None,stdout:String::new(),stderr:"Backup verification failed".into(),rollback_status:"rollback_failed".into(),uncertain:true})).unwrap();
        }).await;
        let failed=read_plan(&f.ctx.db.lock().unwrap(),&a2.id).unwrap();
        assert_eq!(failed.status,"failed");assert!(failed.uncertain);assert_eq!(failed.rollback_status,"rollback_failed");
        let a3=seed(&f,"a");assert!(decide(&f.ctx,"admin",approval(&a3)).is_err());
    }

    #[test]
    fn restart_and_backup_restore_keep_plans_but_never_reexecute() {
        let f=fixture();replace_grants(&f.ctx,"admin",vec![grant_input(&f.token,"a")]).unwrap();enable(&f);
        let p=seed(&f,"a");decide(&f.ctx,"admin",approval(&p)).unwrap();
        f.ctx.db.lock().unwrap().execute("UPDATE ops_plans SET status='executing',started_at=?2 WHERE id=?1",params![p.id,now()]).unwrap();
        let backup=f.dir.join("backup.db");
        f.ctx.db.lock().unwrap().execute("VACUUM INTO ?1",[backup.to_str().unwrap()]).unwrap();
        let restored=context(Arc::new(crate::db::init_db_at(&backup).unwrap()),f.dir.clone());
        init(&restored).unwrap();
        let result=read_plan(&restored.db.lock().unwrap(),&p.id).unwrap();
        assert_eq!(result.status,"failed");assert!(result.uncertain);assert_eq!(result.hash,p.hash);
        init(&restored).unwrap();
        assert_eq!(read_plan(&restored.db.lock().unwrap(),&p.id).unwrap().hash,p.hash);
        assert!(decide(&restored,"admin",approval(&p)).is_err());
    }

    #[test]
    fn grants_reject_stale_editor_revision_and_preserve_unchanged_expired_rows() {
        let f=fixture();
        let input=grant_input(&f.token,"a");
        replace_grants_checked(&f.ctx,"admin",vec![input.clone()],Some(0)).unwrap();
        assert!(replace_grants_checked(&f.ctx,"other admin",vec![],Some(0)).unwrap_err().contains("another session"));
        assert_eq!(overview(&f.ctx).unwrap()["grants"].as_array().unwrap().len(),1);
        // Simulate time passing without sleeping or changing a global clock.
        let mut expired={let conn=f.ctx.db.lock().unwrap();grant(&conn,&f.token,"a","ops_capabilities",None).unwrap()};
        expired.input.expires_at=now()-1;
        f.ctx.db.lock().unwrap().execute("UPDATE ops_grants SET body=?1 WHERE server_id='a'",[json_string(&expired).unwrap()]).unwrap();
        replace_grants_checked(&f.ctx,"admin",vec![expired.input.clone(),grant_input(&f.token,"b")],Some(1)).unwrap();
        let conn=f.ctx.db.lock().unwrap();
        assert!(grant(&conn,&f.token,"a","ops_capabilities",None).unwrap_err().contains("expired"));
        assert!(grant(&conn,&f.token,"b","ops_capabilities",None).is_ok());
    }

    #[test]
    fn editing_another_server_does_not_retrust_an_unchanged_grants_changed_identity() {
        let f=fixture();let a=grant_input(&f.token,"a");
        replace_grants(&f.ctx,"admin",vec![a.clone()]).unwrap();
        let old_identity={let conn=f.ctx.db.lock().unwrap();grant(&conn,&f.token,"a","ops_capabilities",None).unwrap().identity};
        {let conn=f.ctx.db.lock().unwrap();
            conn.execute("UPDATE connections SET port=2223 WHERE id='a'",[]).unwrap();
            KnownHostsManager::insert(&conn,&KnownHostsManager::endpoint("a.example",2223),"ssh-ed25519","replacement-fingerprint","replacement-public-key",now()).unwrap();}
        replace_grants(&f.ctx,"admin",vec![a.clone(),grant_input(&f.token,"b")]).unwrap();
        {let conn=f.ctx.db.lock().unwrap();
            assert!(grant(&conn,&f.token,"a","ops_capabilities",None).unwrap_err().contains("identity changed"));
            let raw:String=conn.query_row("SELECT body FROM ops_grants WHERE server_id='a'",[],|r|r.get(0)).unwrap();
            assert_eq!(serde_json::from_str::<Grant>(&raw).unwrap().identity,old_identity);
            assert!(grant(&conn,&f.token,"b","ops_capabilities",None).is_ok());}
        let mut renewed=a;renewed.expires_at+=60;
        replace_grants(&f.ctx,"admin",vec![renewed,grant_input(&f.token,"b")]).unwrap();
        assert_eq!(grant(&f.ctx.db.lock().unwrap(),&f.token,"a","ops_capabilities",None).unwrap().identity["port"],2223);
    }

    #[test]
    fn risk_limit_and_cross_server_approval_hash_are_enforced() {
        let f=fixture();let mut restricted=grant_input(&f.token,"a");restricted.risk_ceiling="medium".into();
        replace_grants(&f.ctx,"admin",vec![restricted,grant_input(&f.token,"b")]).unwrap();enable(&f);
        let mut a=seed(&f,"a");let b=seed(&f,"b");
        let mut wrong=approval(&b);wrong.hash=a.hash.clone();
        assert!(decide(&f.ctx,"admin",wrong).is_err());
        a.risk="high".into();a.hash=a.integrity().unwrap();
        f.ctx.db.lock().unwrap().execute("UPDATE ops_plans SET payload=?1,hash=?2 WHERE id=?3",params![json_string(&a).unwrap(),a.hash,a.id]).unwrap();
        assert!(decide(&f.ctx,"admin",approval(&a)).unwrap_err().contains("risk"));
    }

    #[test]
    fn mcp_capabilities_only_advertise_operations_authorized_for_that_grant() {
        let detected=json!({"supportedOperations":OPERATIONS,"system":{"id":"ubuntu"},"verification":"fixture"});
        let mut input=grant_input("fixture-token","a");
        input.operations=vec!["package.install".into(),"firewall.enable".into()];input.risk_ceiling="medium".into();
        let mut current=Grant{input,identity:json!({}),revision:1};
        let restricted=authorized_capabilities(detected.clone(),&current);
        assert_eq!(restricted["supportedOperations"],json!(["package.install"]));
        assert_eq!(restricted["system"],detected["system"]);
        current.input.risk_ceiling="high".into();
        assert_eq!(authorized_capabilities(detected.clone(),&current)["supportedOperations"],json!(["package.install","firewall.enable"]));
        current.input.allow_plan=false;
        assert_eq!(authorized_capabilities(detected.clone(),&current)["supportedOperations"],json!([]));
        current.input.allow_plan=true;current.input.tools.retain(|tool|tool!="ops_plan");
        assert_eq!(authorized_capabilities(detected,&current)["supportedOperations"],json!([]));
    }
}
