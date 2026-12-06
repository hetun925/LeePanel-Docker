//! Login-owned Web SSH session lifecycle and browser recovery registry.
//!
//! Each authenticated Web login session (identified by its `token_hash`) owns
//! its own SSH sessions. Page reloads within the same login discover and
//! reattach already-live backend shells via `ssh_sessions_list` without
//! reconnecting, re-sending input, or persisting any SSH credentials.
//! Different logins (even with the same admin username) are strictly isolated
//! across `/api/invoke`, `/api/ws`, and `/api/transfer/*`.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{Map, Value};

use crate::ssh::{self, SshManager};
use crate::WebContext;

use super::auth::Auth;
use super::keys;

const DEFAULT_DETACH_TTL_SECS: u64 = 30 * 60;
const DEFAULT_IDLE_TTL_SECS: u64 = 2 * 60 * 60;
const MAX_SESSIONS_PER_OWNER: usize = 32;

fn env_secs(name: &str, default: u64) -> Duration {
    let secs = std::env::var(name)
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(default);
    Duration::from_secs(secs)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionState {
    Connecting,
    Live,
    Retired,
}

#[derive(Debug, Clone)]
pub struct SessionMeta {
    pub config_id: Option<String>,
    pub name: Option<String>,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth_mode: String,
    pub cols: u32,
    pub rows: u32,
}

#[derive(Debug, Clone)]
struct OwnedSession {
    session_id: String,
    owner_token_hash: String,
    meta: SessionMeta,
    state: SessionState,
    generation: u64,
    last_activity: Instant,
    detached_since: Option<Instant>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoredSessionDescriptor {
    pub session_id: String,
    pub config_id: Option<String>,
    pub name: Option<String>,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth_mode: String,
    pub cols: u32,
    pub rows: u32,
    pub output: String,
    pub output_sequence: u64,
}

struct RegistryInner {
    sessions: HashMap<String, OwnedSession>,
    active_ws: HashMap<String, usize>,
    tunnel_owners: HashMap<String, String>,
    retired_owners: HashSet<String>,
    next_generation: u64,
}

pub struct WebSessionRegistry {
    inner: Mutex<RegistryInner>,
    detach_ttl: Duration,
    idle_ttl: Duration,
}

impl WebSessionRegistry {
    pub fn new() -> Self {
        Self::with_ttls(
            env_secs("LEEPANEL_SSH_DETACH_TTL_SECS", DEFAULT_DETACH_TTL_SECS),
            env_secs("LEEPANEL_SSH_IDLE_TTL_SECS", DEFAULT_IDLE_TTL_SECS),
        )
    }

    pub fn with_ttls(detach_ttl: Duration, idle_ttl: Duration) -> Self {
        Self {
            inner: Mutex::new(RegistryInner {
                sessions: HashMap::new(),
                active_ws: HashMap::new(),
                tunnel_owners: HashMap::new(),
                retired_owners: HashSet::new(),
                next_generation: 1,
            }),
            detach_ttl,
            idle_ttl,
        }
    }

    /// Reserve a session ID under `owner_token_hash` BEFORE the SSH handshake
    /// starts, so TOFU host-key and 2FA callbacks are strictly bound to the
    /// initiating login and a concurrent logout can abort activation.
    pub fn reserve_connecting(
        &self,
        owner_token_hash: &str,
        session_id: String,
        meta: SessionMeta,
    ) -> Result<u64, String> {
        let mut inner = self.inner.lock().map_err(|_| "session registry poisoned")?;
        if inner.retired_owners.contains(owner_token_hash) {
            return Err("Web login session has been logged out".to_string());
        }
        let active_count = inner
            .sessions
            .values()
            .filter(|s| s.owner_token_hash == owner_token_hash && s.state != SessionState::Retired)
            .count();
        if active_count >= MAX_SESSIONS_PER_OWNER {
            return Err(format!(
                "At most {} concurrent SSH sessions are allowed per login",
                MAX_SESSIONS_PER_OWNER
            ));
        }
        let generation = inner.next_generation;
        inner.next_generation = inner.next_generation.saturating_add(1);
        let now = Instant::now();
        let has_ws = inner.active_ws.get(owner_token_hash).copied().unwrap_or(0) > 0;
        inner.sessions.insert(
            session_id.clone(),
            OwnedSession {
                session_id,
                owner_token_hash: owner_token_hash.to_string(),
                meta,
                state: SessionState::Connecting,
                generation,
                last_activity: now,
                detached_since: if has_ws { None } else { Some(now) },
            },
        );
        Ok(generation)
    }

    /// Promote a reserved session to `Live` only if its generation still
    /// matches and neither the session nor its owner was retired during handshake.
    pub fn activate_live(&self, session_id: &str, generation: u64) -> Result<(), String> {
        let mut inner = self.inner.lock().map_err(|_| "session registry poisoned")?;
        let Some(entry) = inner.sessions.get_mut(session_id) else {
            return Err("Session retired before handshake completed".to_string());
        };
        if entry.generation != generation || entry.state != SessionState::Connecting {
            return Err("Session retired before handshake completed".to_string());
        }
        let owner = entry.owner_token_hash.clone();
        if inner.retired_owners.contains(&owner) {
            inner.sessions.remove(session_id);
            return Err("Web login session expired during handshake".to_string());
        }
        let has_ws = inner.active_ws.get(&owner).copied().unwrap_or(0) > 0;
        if let Some(entry) = inner.sessions.get_mut(session_id) {
            entry.state = SessionState::Live;
            entry.last_activity = Instant::now();
            entry.detached_since = if has_ws { None } else { Some(Instant::now()) };
        }
        Ok(())
    }

    /// Authoritatively retire one session immediately (before slow remote close).
    pub fn retire_session(&self, ctx: &WebContext, session_id: &str) -> bool {
        let removed = self
            .inner
            .lock()
            .ok()
            .and_then(|mut inner| inner.sessions.remove(session_id))
            .is_some();
        if let Ok(mut pending) = ctx.host_key_pending.lock() {
            pending.remove(session_id);
        }
        if let Ok(mut pending) = ctx.tfa_code_pending.lock() {
            pending.remove(session_id);
        }
        ctx.app.clear_output_buffer(session_id);
        removed
    }

    /// Check whether `session_id` is owned by `owner_token_hash` in either
    /// `Connecting` or `Live` state (for handshake callbacks and disconnect).
    pub fn is_owned_by(&self, session_id: &str, owner_token_hash: &str) -> bool {
        self.inner
            .lock()
            .ok()
            .and_then(|inner| {
                inner.sessions.get(session_id).map(|s| {
                    s.owner_token_hash == owner_token_hash && s.state != SessionState::Retired
                })
            })
            .unwrap_or(false)
    }

    /// Check whether `session_id` is `Live` and owned by `owner_token_hash`,
    /// refreshing `last_activity` on success.
    pub fn is_live_owned_by(&self, session_id: &str, owner_token_hash: &str) -> bool {
        self.inner
            .lock()
            .ok()
            .map(|mut inner| {
                if let Some(entry) = inner.sessions.get_mut(session_id) {
                    if entry.owner_token_hash == owner_token_hash
                        && entry.state == SessionState::Live
                    {
                        entry.last_activity = Instant::now();
                        return true;
                    }
                }
                false
            })
            .unwrap_or(false)
    }

    /// Return the owning login `token_hash` for an active/connecting SSH session.
    pub fn owner_of_session(&self, session_id: &str) -> Option<String> {
        self.inner.lock().ok().and_then(|inner| {
            inner
                .sessions
                .get(session_id)
                .filter(|s| s.state != SessionState::Retired)
                .map(|s| s.owner_token_hash.clone())
        })
    }

    pub fn update_pty_size(&self, session_id: &str, cols: u32, rows: u32) {
        if let Ok(mut inner) = self.inner.lock() {
            if let Some(entry) = inner.sessions.get_mut(session_id) {
                entry.meta.cols = cols;
                entry.meta.rows = rows;
                entry.last_activity = Instant::now();
            }
        }
    }

    pub fn ws_connected(&self, owner_token_hash: &str) {
        if let Ok(mut inner) = self.inner.lock() {
            let count = inner
                .active_ws
                .entry(owner_token_hash.to_string())
                .or_insert(0);
            *count = count.saturating_add(1);
            let now = Instant::now();
            for entry in inner.sessions.values_mut() {
                if entry.owner_token_hash == owner_token_hash {
                    entry.detached_since = None;
                    entry.last_activity = now;
                }
            }
        }
    }

    pub fn ws_disconnected(&self, owner_token_hash: &str) {
        if let Ok(mut inner) = self.inner.lock() {
            let became_zero = if let Some(count) = inner.active_ws.get_mut(owner_token_hash) {
                *count = count.saturating_sub(1);
                *count == 0
            } else {
                false
            };
            if became_zero {
                inner.active_ws.remove(owner_token_hash);
                let now = Instant::now();
                for entry in inner.sessions.values_mut() {
                    if entry.owner_token_hash == owner_token_hash
                        && entry.detached_since.is_none()
                    {
                        entry.detached_since = Some(now);
                    }
                }
            }
        }
    }

    pub fn register_tunnel(&self, tunnel_id: String, owner_token_hash: &str) {
        if let Ok(mut inner) = self.inner.lock() {
            inner
                .tunnel_owners
                .insert(tunnel_id, owner_token_hash.to_string());
        }
    }

    pub fn remove_tunnel(&self, tunnel_id: &str) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.tunnel_owners.remove(tunnel_id);
        }
    }

    pub fn tunnel_owner_of(&self, tunnel_id: &str) -> Option<String> {
        self.inner
            .lock()
            .ok()
            .and_then(|inner| inner.tunnel_owners.get(tunnel_id).cloned())
    }

    /// Check whether the current login may inspect/mutate `tunnel_id`.
    /// Rejects any tunnel registered to another login or currently running
    /// under an SSH session not owned by `owner_token_hash`.
    pub async fn can_access_tunnel(
        &self,
        ctx: &WebContext,
        tunnel_id: &str,
        owner_token_hash: &str,
    ) -> bool {
        if let Some(owner) = self.tunnel_owner_of(tunnel_id) {
            if owner != owner_token_hash {
                return false;
            }
        }
        let active_sid = {
            let tm = ctx.tunnel_mgr.lock().await;
            tm.get_tunnel(tunnel_id).await.map(|info| info.session_id)
        };
        if let Some(sid) = active_sid {
            if !sid.is_empty() && !self.is_live_owned_by(&sid, owner_token_hash) {
                return false;
            }
        }
        true
    }

    /// Retire and close every SSH session and tunnel belonging to a logged-out
    /// or expired Web login.
    pub async fn retire_owner(&self, ctx: &WebContext, owner_token_hash: &str) {
        let session_ids: Vec<String> = {
            let Ok(mut inner) = self.inner.lock() else {
                return;
            };
            inner.retired_owners.insert(owner_token_hash.to_string());
            inner.active_ws.remove(owner_token_hash);
            let ids: Vec<String> = inner
                .sessions
                .iter()
                .filter(|(_, s)| s.owner_token_hash == owner_token_hash)
                .map(|(id, _)| id.clone())
                .collect();
            for id in &ids {
                inner.sessions.remove(id);
            }
            inner
                .tunnel_owners
                .retain(|_, owner| owner != owner_token_hash);
            // Bound tombstone memory.
            if inner.retired_owners.len() > 4096 {
                inner.retired_owners.clear();
                inner.retired_owners.insert(owner_token_hash.to_string());
            }
            ids
        };

        for sid in session_ids {
            self.cleanup_retired_session_resources(ctx, &sid).await;
        }
    }

    async fn cleanup_retired_session_resources(&self, ctx: &WebContext, session_id: &str) {
        if let Ok(mut pending) = ctx.host_key_pending.lock() {
            pending.remove(session_id);
        }
        if let Ok(mut pending) = ctx.tfa_code_pending.lock() {
            pending.remove(session_id);
        }
        ctx.app.clear_output_buffer(session_id);

        let removed_session = {
            let mgr = ctx.ssh_mgr.lock().await;
            mgr.cache.clear_session(session_id);
            mgr.remove_session(session_id)
        };
        if let Some(session) = removed_session {
            let _ = tokio::time::timeout(
                Duration::from_secs(3),
                ssh::session_disconnect(&session),
            )
            .await;
        }
        ctx.tunnel_mgr
            .lock()
            .await
            .close_session_tunnels(session_id)
            .await;
    }

    /// Discover already-live SSH sessions owned by `owner_token_hash`.
    /// Read-only with respect to SSH transport (never connects or sends input);
    /// automatically retires expired or dead sessions so no phantom tabs appear.
    pub async fn list_live_for_owner(
        &self,
        ctx: &WebContext,
        auth: &Auth,
        owner_token_hash: &str,
    ) -> Vec<RestoredSessionDescriptor> {
        if !auth.session_exists_by_hash(owner_token_hash) {
            self.retire_owner(ctx, owner_token_hash).await;
            return Vec::new();
        }

        let now = Instant::now();
        let candidates: Vec<OwnedSession> = {
            let Ok(inner) = self.inner.lock() else {
                return Vec::new();
            };
            inner
                .sessions
                .values()
                .filter(|s| s.owner_token_hash == owner_token_hash && s.state == SessionState::Live)
                .cloned()
                .collect()
        };

        let mut expired_or_dead = Vec::new();
        let mut live = Vec::new();

        for entry in candidates {
            let idle_expired = now.duration_since(entry.last_activity) > self.idle_ttl;
            let detach_expired = entry
                .detached_since
                .map(|at| now.duration_since(at) > self.detach_ttl)
                .unwrap_or(false);
            if idle_expired || detach_expired {
                expired_or_dead.push(entry.session_id);
                continue;
            }

            let session_alive = {
                let mgr = ctx.ssh_mgr.lock().await;
                mgr.get_session(&entry.session_id)
                    .map(|s| s.is_alive())
                    .unwrap_or(false)
            };
            if !session_alive {
                expired_or_dead.push(entry.session_id);
                continue;
            }

            let (output, output_sequence) =
                ctx.app.recent_output_with_sequence(&entry.session_id);
            live.push((entry, output, output_sequence));
        }

        for sid in expired_or_dead {
            self.retire_session(ctx, &sid);
            self.cleanup_retired_session_resources(ctx, &sid).await;
        }

        if let Ok(mut inner) = self.inner.lock() {
            let refreshed = Instant::now();
            for (entry, _, _) in &live {
                if let Some(slot) = inner.sessions.get_mut(&entry.session_id) {
                    slot.last_activity = refreshed;
                }
            }
        }

        live.sort_by_key(|(entry, _, _)| entry.generation);
        live.into_iter()
            .map(|(entry, output, output_sequence)| RestoredSessionDescriptor {
                session_id: entry.session_id,
                config_id: entry.meta.config_id,
                name: entry.meta.name,
                host: entry.meta.host,
                port: entry.meta.port,
                username: entry.meta.username,
                auth_mode: entry.meta.auth_mode,
                cols: entry.meta.cols,
                rows: entry.meta.rows,
                output,
                output_sequence,
            })
            .collect()
    }

    /// Periodic background reaper: cleans up sessions whose Web login expired,
    /// whose detach or idle TTL elapsed, or whose remote SSH shell died.
    pub async fn reap_expired(&self, ctx: &WebContext, auth: &Auth) {
        let now = Instant::now();
        let snapshot: Vec<OwnedSession> = {
            let Ok(inner) = self.inner.lock() else {
                return;
            };
            inner.sessions.values().cloned().collect()
        };

        let mut dead_owners = HashSet::new();
        let mut dead_sessions = Vec::new();

        for entry in snapshot {
            if !auth.session_exists_by_hash(&entry.owner_token_hash) {
                dead_owners.insert(entry.owner_token_hash);
                continue;
            }
            if entry.state != SessionState::Live {
                continue;
            }
            let idle_expired = now.duration_since(entry.last_activity) > self.idle_ttl;
            let detach_expired = entry
                .detached_since
                .map(|at| now.duration_since(at) > self.detach_ttl)
                .unwrap_or(false);
            if idle_expired || detach_expired {
                dead_sessions.push(entry.session_id);
                continue;
            }
            let alive = {
                let mgr = ctx.ssh_mgr.lock().await;
                mgr.get_session(&entry.session_id)
                    .map(|s| s.is_alive())
                    .unwrap_or(false)
            };
            if !alive {
                dead_sessions.push(entry.session_id);
            }
        }

        for owner in dead_owners {
            self.retire_owner(ctx, &owner).await;
        }
        for sid in dead_sessions {
            self.retire_session(ctx, &sid);
            self.cleanup_retired_session_resources(ctx, &sid).await;
        }
    }

    /// Web-owned `ssh_connect`: reserves ownership before handshake so TOFU
    /// host-key and 2FA callbacks are login-isolated, performs the network
    /// handshake outside the global `SshManager` lock, and refuses activation
    /// if the owner logged out mid-handshake.
    pub async fn connect_owned(
        &self,
        ctx: &WebContext,
        owner_token_hash: &str,
        mut config: Value,
    ) -> Result<String, String> {
        let requested_target=config.clone();
        keys::resolve_config_key_path(ctx, &mut config)?;

        let session_id = uuid::Uuid::new_v4().to_string();
        let host = config["host"].as_str().unwrap_or("").to_string();
        let port = config["port"].as_u64().unwrap_or(22) as u16;
        let username = config["username"].as_str().unwrap_or("").to_string();
        let config_id = config["configId"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string);
        let name = config["name"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .or_else(|| {
                let cid = config_id.as_deref()?;
                let conn = ctx.db.lock().ok()?;
                crate::config::ConfigManager::list(&conn)
                    .into_iter()
                    .find(|c| c.id == cid)
                    .map(|c| c.name)
            });

        let mut password = config["password"]
            .as_str()
            .map(|s| s.to_string())
            .filter(|p| !p.is_empty());
        let key_path = config["keyPath"].as_str().map(|s| s.to_string());
        let mut passphrase = config["passphrase"]
            .as_str()
            .map(|s| s.to_string())
            .filter(|p| !p.is_empty());
        let cols = config["cols"].as_u64().unwrap_or(80) as u32;
        let rows = config["rows"].as_u64().unwrap_or(24) as u32;
        let auth_mode = config["authMode"]
            .as_str()
            .unwrap_or("direct_root")
            .to_string();
        let mut sudo_password: Option<String> = None;
        if let Some(cid)=config_id.as_deref() {
            let _snapshot=crate::credentials::config_snapshot_lock()?;
            {let conn=ctx.db.lock().map_err(|_|"database lock poisoned")?;
                crate::credentials::require_config_consistent(&conn,cid)?;}
            let stored_password=if password.is_none(){crate::credentials::store_get(cid,crate::credentials::CredKind::Password)?}else{None};
            let stored_passphrase=if passphrase.is_none(){crate::credentials::store_get(cid,crate::credentials::CredKind::Passphrase)?}else{None};
            if auth_mode=="sudo" && config["sudoPasswordMode"].as_str().unwrap_or("ask")=="keyring" {
                sudo_password=crate::credentials::store_get(cid,crate::credentials::CredKind::SudoPassword)?;
            }
            if stored_password.is_some() || stored_passphrase.is_some() || sudo_password.is_some() {
                let conn=ctx.db.lock().map_err(|_|"database lock poisoned")?;
                crate::commands::ssh::require_saved_target(&conn,cid,&requested_target)?;
            }
            if password.is_none(){password=stored_password;}
            if passphrase.is_none(){passphrase=stored_passphrase;}
        }

        let meta = SessionMeta {
            config_id,
            name,
            host: host.clone(),
            port,
            username: username.clone(),
            auth_mode: auth_mode.clone(),
            cols,
            rows,
        };
        let generation = self.reserve_connecting(owner_token_hash, session_id.clone(), meta)?;

        let session = match SshManager::do_connect(
            session_id.clone(),
            host,
            port,
            username,
            password,
            key_path,
            passphrase,
            auth_mode,
            sudo_password,
            ctx.app.clone(),
            cols,
            rows,
        )
        .await
        {
            Ok(session) => session,
            Err(err) => {
                self.retire_session(ctx, &session_id);
                return Err(err);
            }
        };

        if let Err(err) = self.activate_live(&session_id, generation) {
            let _ = tokio::time::timeout(
                Duration::from_secs(3),
                ssh::session_disconnect(&session),
            )
            .await;
            self.retire_session(ctx, &session_id);
            return Err(err);
        }

        {
            let mgr = ctx.ssh_mgr.lock().await;
            mgr.insert_session(session_id.clone(), session, ctx.app.clone());
        }
        Ok(session_id)
    }

    /// Web-owned `ssh_disconnect`: verifies ownership, retires authoritatively
    /// first (so a concurrent refresh never restores a disconnected shell),
    /// then performs the remote disconnect and tunnel cleanup.
    pub async fn disconnect_owned(
        &self,
        ctx: &WebContext,
        owner_token_hash: &str,
        session_id: &str,
    ) -> Result<(), String> {
        if !self.is_owned_by(session_id, owner_token_hash) {
            return Err("Session not found or not owned by current login".to_string());
        }
        self.retire_session(ctx, session_id);
        self.cleanup_retired_session_resources(ctx, session_id).await;
        Ok(())
    }

    /// Web-owned `ssh_reconnect`: verifies ownership, retires the old session,
    /// establishes a replacement SSH connection outside the global lock with a
    /// fresh session ID, and returns the new session ID.
    pub async fn reconnect_owned(
        &self,
        ctx: &WebContext,
        owner_token_hash: &str,
        old_session_id: &str,
    ) -> Result<String, String> {
        let old_entry = {
            let inner = self.inner.lock().map_err(|_| "session registry poisoned")?;
            inner
                .sessions
                .get(old_session_id)
                .filter(|s| {
                    s.owner_token_hash == owner_token_hash && s.state != SessionState::Retired
                })
                .cloned()
                .ok_or_else(|| "Session not found or not owned by current login".to_string())?
        };

        let (info, sudo_password) = {
            let mgr = ctx.ssh_mgr.lock().await;
            let session = mgr.get_session(old_session_id)?;
            let info = session.connect_info.clone();
            let sudo_pw = session.sudo_password.lock().await.clone();
            (info, sudo_pw)
        };

        self.retire_session(ctx, old_session_id);
        self.cleanup_retired_session_resources(ctx, old_session_id)
            .await;

        let new_session_id = uuid::Uuid::new_v4().to_string();
        let generation =
            self.reserve_connecting(owner_token_hash, new_session_id.clone(), old_entry.meta)?;

        let connect_fut = SshManager::do_connect(
            new_session_id.clone(),
            info.host,
            info.port,
            info.username,
            info.password,
            info.key_path,
            info.passphrase,
            info.auth_mode,
            sudo_password,
            ctx.app.clone(),
            info.cols,
            info.rows,
        );
        let session = match tokio::time::timeout(Duration::from_secs(120), connect_fut).await {
            Ok(Ok(session)) => session,
            Ok(Err(err)) => {
                self.retire_session(ctx, &new_session_id);
                return Err(err);
            }
            Err(_) => {
                self.retire_session(ctx, &new_session_id);
                return Err("Reconnect timed out (120s)".to_string());
            }
        };

        if let Err(err) = self.activate_live(&new_session_id, generation) {
            let _ = tokio::time::timeout(
                Duration::from_secs(3),
                ssh::session_disconnect(&session),
            )
            .await;
            self.retire_session(ctx, &new_session_id);
            return Err(err);
        }

        {
            let mgr = ctx.ssh_mgr.lock().await;
            mgr.insert_session(new_session_id.clone(), session, ctx.app.clone());
        }
        Ok(new_session_id)
    }

    #[cfg(test)]
    pub fn test_force_timestamps(
        &self,
        session_id: &str,
        last_activity: Instant,
        detached_since: Option<Instant>,
    ) {
        if let Ok(mut inner) = self.inner.lock() {
            if let Some(entry) = inner.sessions.get_mut(session_id) {
                entry.last_activity = last_activity;
                entry.detached_since = detached_since;
            }
        }
    }
}

/// Extract a string argument supporting both snake_case and camelCase keys.
pub fn extract_arg_str(map: &Map<String, Value>, snake: &str, camel: &str) -> Option<String> {
    map.get(snake)
        .or_else(|| map.get(camel))
        .and_then(Value::as_str)
        .map(str::to_string)
}

pub fn extract_arg_string_list(map: &Map<String, Value>, key: &str) -> Vec<String> {
    map.get(key)
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Returns true if a WebSocket event should be forwarded to `owner_token_hash`.
pub fn should_forward_ws_event(
    registry: &WebSessionRegistry,
    owner_token_hash: &str,
    message: &Value,
) -> bool {
    let event = message
        .get("event")
        .and_then(Value::as_str)
        .unwrap_or("");
    let payload = message.get("payload");

    if event == "ssh-closed" {
        if let Some(sid) = payload.and_then(Value::as_str) {
            return registry.owner_of_session(sid).as_deref() == Some(owner_token_hash);
        }
        return false;
    }

    if let Some(sid) = payload
        .and_then(|p| p.get("sessionId").or_else(|| p.get("session_id")))
        .and_then(Value::as_str)
    {
        return registry.owner_of_session(sid).as_deref() == Some(owner_token_hash);
    }

    if matches!(
        event,
        "ssh-output"
            | "ssh-disconnected"
            | "host-key-confirm"
            | "host-key-changed"
            | "tfa-code-request"
            | "copy-progress"
            | "archive-progress"
            | "download-progress"
            | "upload-progress"
            | "upload-file-done"
            | "upload-file-error"
            | "save-local-progress"
    ) {
        return false;
    }

    if matches!(event, "tunnel-status" | "tunnel-created" | "tunnel-error") {
        if let Some(tid) = payload
            .and_then(|p| p.get("tunnelId").or_else(|| p.get("tunnel_id")))
            .and_then(Value::as_str)
        {
            return registry.tunnel_owner_of(tid).as_deref() == Some(owner_token_hash);
        }
        return false;
    }

    true
}

/// Spawn the background reaper that periodically retires expired/dead Web SSH sessions.
pub fn spawn_reaper(ctx: WebContext, auth: Arc<Auth>, registry: Arc<WebSessionRegistry>) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(30));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            interval.tick().await;
            registry.reap_expired(&ctx, &auth).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::Mutex as StdMutex;

    use axum::body::Bytes;
    use axum::extract::{Query, State};
    use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
    use axum::Json;
    use rusqlite::Connection as SqliteConn;
    use serde_json::json;
    use tokio::sync::Mutex as AsyncMutex;

    use crate::runtime::{AppHandle, Emitter};
    use crate::ssh::SshManager;
    use crate::tunnel::TunnelManager;
    use crate::web::{api, auth, transfer, AppState};
    use crate::{HostKeyPending, TfaCodePending};

    fn test_app_state(detach_ttl: Duration, idle_ttl: Duration) -> Arc<AppState> {
        let conn = SqliteConn::open_in_memory().expect("in-memory sqlite");
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS connections (
                 id TEXT PRIMARY KEY, name TEXT NOT NULL, host TEXT NOT NULL, port INTEGER NOT NULL,
                 username TEXT NOT NULL, auth_type TEXT NOT NULL, key_path TEXT, password TEXT,
                 passphrase TEXT, remember_me INTEGER NOT NULL DEFAULT 0,
                 auth_mode TEXT NOT NULL DEFAULT 'direct_root',
                 sudo_password_mode TEXT NOT NULL DEFAULT 'ask'
             );
             CREATE TABLE IF NOT EXISTS op_log (
                 id INTEGER PRIMARY KEY AUTOINCREMENT, ts INTEGER NOT NULL, host TEXT NOT NULL,
                 username TEXT NOT NULL, action TEXT NOT NULL, target TEXT NOT NULL,
                 result TEXT NOT NULL, detail TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS tunnels (
                 id TEXT PRIMARY KEY, server_key TEXT NOT NULL, tunnel_type TEXT NOT NULL,
                 local_host TEXT NOT NULL, local_port INTEGER NOT NULL,
                 remote_host TEXT NOT NULL, remote_port INTEGER NOT NULL,
                 created_at INTEGER NOT NULL, note TEXT NOT NULL DEFAULT ''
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
        let ctx = WebContext {
            db: db.clone(),
            ssh_mgr,
            tunnel_mgr,
            host_key_pending,
            tfa_code_pending,
            app,
            data_dir: PathBuf::from("."),
        };
        let auth = auth::init_with_password(db, false, "TestAdminPass123!").expect("auth init");
        let web_sessions = Arc::new(WebSessionRegistry::with_ttls(detach_ttl, idle_ttl));
        Arc::new(AppState {
            ctx,
            auth,
            web_sessions,
            allowed_origins: vec![],
            trust_proxy: false,
            static_dir: PathBuf::from("."),
        })
    }

    fn auth_headers(token: &str, csrf: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            HeaderValue::from_str(&format!("{}={}", auth::SESSION_COOKIE, token)).unwrap(),
        );
        headers.insert("x-csrf-token", HeaderValue::from_str(csrf).unwrap());
        headers
    }

    fn sample_meta() -> SessionMeta {
        SessionMeta {
            config_id: Some("cfg-1".to_string()),
            name: Some("ProdBox".to_string()),
            host: "127.0.0.1".to_string(),
            port: 2222,
            username: "root".to_string(),
            auth_mode: "direct_root".to_string(),
            cols: 80,
            rows: 24,
        }
    }

    #[tokio::test]
    async fn web_invoke_rejects_unowned_sessions_before_command_execution() {
        let state = test_app_state(Duration::from_secs(600), Duration::from_secs(600));
        let (tok_a, _csrf_a) = state.auth.create_session("admin", "127.0.0.1", "ua-a").unwrap();
        let (tok_b, csrf_b) = state.auth.create_session("admin", "127.0.0.1", "ua-b").unwrap();
        let owner_a = state.auth.find_session(&tok_a).unwrap().token_hash;

        let gen = state
            .web_sessions
            .reserve_connecting(&owner_a, "sid-a".to_string(), sample_meta())
            .unwrap();
        state.web_sessions.activate_live("sid-a", gen).unwrap();

        let resp = api::invoke(
            State(state.clone()),
            auth_headers(&tok_b, &csrf_b),
            Ok(Json(crate::web::mcp::UniqueJson(json!({
                "command": "ssh_input",
                "args": { "sessionId": "sid-a", "data": "id\n" },
            })))),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);

        // Also reject unowned tunnel access for same-username different login.
        state
            .web_sessions
            .register_tunnel("tun-a".to_string(), &owner_a);
        let tun_resp = api::invoke(
            State(state.clone()),
            auth_headers(&tok_b, &csrf_b),
            Ok(Json(crate::web::mcp::UniqueJson(json!({
                "command": "tunnel_close",
                "args": { "tunnelId": "tun-a" },
            })))),
        )
        .await;
        assert_eq!(tun_resp.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn transfer_routes_reject_unowned_sessions_before_file_or_database_io() {
        let state = test_app_state(Duration::from_secs(600), Duration::from_secs(600));
        let (tok_a, _csrf_a) = state.auth.create_session("admin", "127.0.0.1", "ua-a").unwrap();
        let (tok_b, csrf_b) = state.auth.create_session("admin", "127.0.0.1", "ua-b").unwrap();
        let owner_a = state.auth.find_session(&tok_a).unwrap().token_hash;

        let gen = state
            .web_sessions
            .reserve_connecting(&owner_a, "sid-a".to_string(), sample_meta())
            .unwrap();
        state.web_sessions.activate_live("sid-a", gen).unwrap();

        let up = transfer::upload_chunk(
            State(state.clone()),
            auth_headers(&tok_b, &csrf_b),
            Query(transfer::UploadQuery {
                session_id: "sid-a".to_string(),
                remote_path: "/tmp/test.txt".to_string(),
                offset: 0,
            }),
            Bytes::from_static(b"hello"),
        )
        .await;
        assert_eq!(up.status(), StatusCode::FORBIDDEN);

        let dl = transfer::download_file(
            State(state.clone()),
            auth_headers(&tok_b, &csrf_b),
            Query(transfer::DownloadQuery {
                session_id: "sid-a".to_string(),
                remote_path: "/etc/hostname".to_string(),
                file_name: None,
            }),
        )
        .await;
        assert_eq!(dl.status(), StatusCode::FORBIDDEN);

        let db_dl = transfer::download_db_backup(
            State(state.clone()),
            auth_headers(&tok_b, &csrf_b),
            Query(transfer::DbBackupQuery {
                session_id: "sid-a".to_string(),
                backup_filename: "dump.sql".to_string(),
            }),
        )
        .await;
        assert_eq!(db_dl.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn another_login_cannot_resolve_host_key_or_tfa_callbacks() {
        let state = test_app_state(Duration::from_secs(600), Duration::from_secs(600));
        let (tok_a, _csrf_a) = state.auth.create_session("admin", "127.0.0.1", "ua-a").unwrap();
        let (tok_b, csrf_b) = state.auth.create_session("admin", "127.0.0.1", "ua-b").unwrap();
        let owner_a = state.auth.find_session(&tok_a).unwrap().token_hash;

        state
            .web_sessions
            .reserve_connecting(&owner_a, "sid-handshake".to_string(), sample_meta())
            .unwrap();

        let (hk_tx, mut hk_rx) = tokio::sync::oneshot::channel();
        state
            .ctx
            .host_key_pending
            .lock()
            .unwrap()
            .insert("sid-handshake".to_string(), hk_tx);

        let (tfa_tx, mut tfa_rx) = tokio::sync::oneshot::channel();
        state
            .ctx
            .tfa_code_pending
            .lock()
            .unwrap()
            .insert("sid-handshake".to_string(), tfa_tx);

        let hk_resp = api::invoke(
            State(state.clone()),
            auth_headers(&tok_b, &csrf_b),
            Ok(Json(crate::web::mcp::UniqueJson(json!({
                "command": "ssh_confirm_host_key",
                "args": { "sessionId": "sid-handshake", "trusted": true },
            })))),
        )
        .await;
        assert_eq!(hk_resp.status(), StatusCode::FORBIDDEN);
        assert!(hk_rx.try_recv().is_err());

        let tfa_resp = api::invoke(
            State(state.clone()),
            auth_headers(&tok_b, &csrf_b),
            Ok(Json(crate::web::mcp::UniqueJson(json!({
                "command": "ssh_submit_tfa_code",
                "args": { "sessionId": "sid-handshake", "code": "123456" },
            })))),
        )
        .await;
        assert_eq!(tfa_resp.status(), StatusCode::FORBIDDEN);
        assert!(tfa_rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn restored_session_discovery_is_authenticated_empty_and_read_only() {
        let state = test_app_state(Duration::from_secs(600), Duration::from_secs(600));
        let (tok_a, csrf_a) = state.auth.create_session("admin", "127.0.0.1", "ua-a").unwrap();

        let anon = api::invoke(
            State(state.clone()),
            HeaderMap::new(),
            Ok(Json(crate::web::mcp::UniqueJson(json!({
                "command": "ssh_sessions_list",
                "args": {},
            })))),
        )
        .await;
        assert_eq!(anon.status(), StatusCode::UNAUTHORIZED);

        let resp = api::invoke(
            State(state.clone()),
            auth_headers(&tok_a, &csrf_a),
            Ok(Json(crate::web::mcp::UniqueJson(json!({
                "command": "ssh_sessions_list",
                "args": {},
            })))),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 65536).await.unwrap();
        let parsed: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(parsed, json!({ "ok": true, "data": [] }));
    }

    #[tokio::test]
    async fn delayed_handshake_after_logout_cannot_revive_retired_session() {
        let state = test_app_state(Duration::from_secs(600), Duration::from_secs(600));
        let (tok_a, _csrf_a) = state.auth.create_session("admin", "127.0.0.1", "ua-a").unwrap();
        let owner_a = state.auth.find_session(&tok_a).unwrap().token_hash;

        let gen = state
            .web_sessions
            .reserve_connecting(&owner_a, "sid-race".to_string(), sample_meta())
            .unwrap();
        state.web_sessions.retire_owner(&state.ctx, &owner_a).await;

        assert!(state.web_sessions.activate_live("sid-race", gen).is_err());
        assert!(!state.web_sessions.is_owned_by("sid-race", &owner_a));
    }

    #[tokio::test]
    async fn ws_event_filter_isolates_same_username_logins_and_sequences_output() {
        let state = test_app_state(Duration::from_secs(600), Duration::from_secs(600));
        let (tok_a, _) = state.auth.create_session("admin", "127.0.0.1", "ua-a").unwrap();
        let (tok_b, _) = state.auth.create_session("admin", "127.0.0.1", "ua-b").unwrap();
        let owner_a = state.auth.find_session(&tok_a).unwrap().token_hash;
        let owner_b = state.auth.find_session(&tok_b).unwrap().token_hash;

        let gen = state
            .web_sessions
            .reserve_connecting(&owner_a, "sid-a".to_string(), sample_meta())
            .unwrap();
        state.web_sessions.activate_live("sid-a", gen).unwrap();
        state
            .web_sessions
            .register_tunnel("tun-a".to_string(), &owner_a);

        let mut rx = state.ctx.app.subscribe();
        state
            .ctx
            .app
            .emit("ssh-output", json!({ "sessionId": "sid-a", "data": "hello 🌍" }))
            .unwrap();
        let msg = rx.recv().await.unwrap();
        assert_eq!(msg["payload"]["sequence"], json!(1));
        assert!(should_forward_ws_event(&state.web_sessions, &owner_a, &msg));
        assert!(!should_forward_ws_event(&state.web_sessions, &owner_b, &msg));

        let tun_evt = json!({
            "event": "tunnel-status",
            "payload": { "tunnelId": "tun-a", "status": "listening" }
        });
        assert!(should_forward_ws_event(&state.web_sessions, &owner_a, &tun_evt));
        assert!(!should_forward_ws_event(&state.web_sessions, &owner_b, &tun_evt));

        let unscoped_err = json!({
            "event": "upload-file-error",
            "payload": { "error": "boom" }
        });
        assert!(!should_forward_ws_event(&state.web_sessions, &owner_a, &unscoped_err));
        assert!(!should_forward_ws_event(&state.web_sessions, &owner_b, &unscoped_err));

        // Verify output buffer clears on manual retirement.
        let (out, seq) = state.ctx.app.recent_output_with_sequence("sid-a");
        assert_eq!(out, "hello 🌍");
        assert_eq!(seq, 1);
        state.web_sessions.retire_session(&state.ctx, "sid-a");
        assert_eq!(
            state.ctx.app.recent_output_with_sequence("sid-a"),
            (String::new(), 0)
        );
    }

    #[tokio::test]
    async fn expired_idle_and_detached_sessions_are_reaped() {
        let state = test_app_state(Duration::from_secs(5), Duration::from_secs(10));
        let (tok_a, _) = state.auth.create_session("admin", "127.0.0.1", "ua-a").unwrap();
        let owner_a = state.auth.find_session(&tok_a).unwrap().token_hash;

        let gen = state
            .web_sessions
            .reserve_connecting(&owner_a, "sid-exp".to_string(), sample_meta())
            .unwrap();
        state.web_sessions.activate_live("sid-exp", gen).unwrap();

        let past = Instant::now() - Duration::from_secs(30);
        state
            .web_sessions
            .test_force_timestamps("sid-exp", past, Some(past));
        state.web_sessions.reap_expired(&state.ctx, &state.auth).await;
        assert!(!state.web_sessions.is_owned_by("sid-exp", &owner_a));
    }
}

