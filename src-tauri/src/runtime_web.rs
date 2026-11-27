//! Headless replacement for the Tauri `AppHandle` surface used by the shared
//! core modules.
//!
//! Only two capabilities are needed by `ssh.rs`, `server.rs`, `tunnel.rs` and
//! `ssl_cert.rs`:
//!   1. `emit(event, payload)` — broadcast UI progress events.
//!   2. `state::<T>()` / `try_state::<T>()` — access the shared application
//!      state (SQLite pool, SSH manager, tunnel manager, pending dialogs).
//!
//! The web server subscribes to the broadcast channel and fans events out to
//! authenticated WebSocket clients.

use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::ops::Deref;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;
use serde_json::Value;
use tokio::sync::broadcast;
use tokio::sync::Mutex as AsyncMutex;

use crate::tunnel::TunnelManager;
use crate::ssh::SshManager;
use crate::{DbPool, HostKeyPending, TfaCodePending};

/// Maximum bytes kept per SSH session for terminal replay when a browser
/// attaches/re-attaches to an existing session.
const SSH_OUTPUT_BUFFER_LIMIT: usize = 256 * 1024;

#[derive(Clone)]
pub struct AppHandle {
    inner: Arc<Inner>,
}

struct Inner {
    /// TypeId -> leaked, process-lifetime state value.
    /// The registry is immutable after construction, so the `'static`
    /// references stay valid for as long as any AppHandle exists.
    states: HashMap<TypeId, &'static (dyn Any + Send + Sync)>,
    events: broadcast::Sender<Value>,
    output_buffers: Mutex<HashMap<String, String>>,
    dropped_events: AtomicU64,
}

impl AppHandle {
    /// Build the headless handle and register all state types the shared core
    /// asks for. Values are intentionally leaked: they live for the whole
    /// server process, exactly like Tauri-managed state.
    pub fn new(
        db: DbPool,
        ssh_mgr: Arc<AsyncMutex<SshManager>>,
        tunnel_mgr: Arc<AsyncMutex<TunnelManager>>,
        host_key_pending: HostKeyPending,
        tfa_code_pending: TfaCodePending,
    ) -> Self {
        let mut states: HashMap<TypeId, &'static (dyn Any + Send + Sync)> = HashMap::new();
        let mut register = |value: Box<dyn Any + Send + Sync>| {
            let leaked: &'static (dyn Any + Send + Sync) = Box::leak(value);
            states.insert((*leaked).type_id(), leaked);
        };
        register(Box::new(db));
        register(Box::new(ssh_mgr));
        register(Box::new(tunnel_mgr));
        register(Box::new(host_key_pending));
        register(Box::new(tfa_code_pending));

        // 4096 slots is plenty for UI progress events; terminal traffic uses a
        // separate replay buffer and clients are expected to consume promptly.
        let (events, _) = broadcast::channel(4096);

        Self {
            inner: Arc::new(Inner {
                states,
                events,
                output_buffers: Mutex::new(HashMap::new()),
                dropped_events: AtomicU64::new(0),
            }),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Value> {
        self.inner.events.subscribe()
    }

    /// Recent terminal output for a session (used by /api/ws attach).
    pub fn recent_output(&self, session_id: &str) -> Option<String> {
        self.inner
            .output_buffers
            .lock()
            .ok()
            .and_then(|m| m.get(session_id).cloned())
    }

    pub fn dropped_events(&self) -> u64 {
        self.inner.dropped_events.load(Ordering::Relaxed)
    }
}

pub trait Emitter {
    fn emit<S: Serialize + Clone>(&self, event: &str, payload: S) -> Result<(), String>;
}

impl Emitter for AppHandle {
    fn emit<S: Serialize + Clone>(&self, event: &str, payload: S) -> Result<(), String> {
        let payload = serde_json::to_value(payload)
            .map_err(|err| format!("event payload serialize failed: {}", err))?;

        // Keep a bounded replay buffer for terminal output. The desktop app
        // owns xterm.js state; the web version may reattach after a page
        // refresh / WS reconnect, so replaying recent bytes restores context.
        if event == "ssh-output" {
            if let Some(sid) = payload.get("sessionId").and_then(|v| v.as_str()) {
                if let Some(data) = payload.get("data").and_then(|v| v.as_str()) {
                    if let Ok(mut buffers) = self.inner.output_buffers.lock() {
                        let buf = buffers.entry(sid.to_owned()).or_default();
                        buf.push_str(data);
                        if buf.len() > SSH_OUTPUT_BUFFER_LIMIT {
                            let mut cut = buf.len() - SSH_OUTPUT_BUFFER_LIMIT;
                            while cut < buf.len() && !buf.is_char_boundary(cut) {
                                cut += 1;
                            }
                            buf.drain(0..cut);
                        }
                    }
                }
            }
        }

        let message = serde_json::json!({ "event": event, "payload": payload });
        if self.inner.events.send(message).is_err() {
            // No active WS clients — normal when the browser is closed.
            self.inner.dropped_events.fetch_add(1, Ordering::Relaxed);
        }
        Ok(())
    }
}

pub trait Manager {
    fn state<T: Send + Sync + 'static>(&self) -> State<'_, T>;
    fn try_state<T: Send + Sync + 'static>(&self) -> Option<State<'_, T>>;
}

impl Manager for AppHandle {
    fn state<T: Send + Sync + 'static>(&self) -> State<'_, T> {
        self.try_state::<T>().expect("state not managed")
    }

    fn try_state<T: Send + Sync + 'static>(&self) -> Option<State<'_, T>> {
        self.inner
            .states
            .get(&TypeId::of::<T>())
            .and_then(|any| any.downcast_ref::<T>())
            .map(State)
    }
}

/// Mirror of `tauri::State` (only `inner()` / `Deref` are used by the core).
pub struct State<'r, T: Send + Sync + 'static>(&'r T);

impl<'r, T: Send + Sync + 'static> State<'r, T> {
    pub fn inner(&self) -> &'r T {
        self.0
    }
}

impl<'r, T: Send + Sync + 'static> Deref for State<'r, T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.0
    }
}
