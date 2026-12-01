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
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use serde_json::Value;
use tokio::sync::broadcast;
use tokio::sync::Mutex as AsyncMutex;

use crate::ssh::SshManager;
use crate::tunnel::TunnelManager;
use crate::{DbPool, HostKeyPending, TfaCodePending};

/// Maximum bytes kept per SSH session for terminal replay when a browser
/// attaches/re-attaches to an existing session.
pub const SSH_OUTPUT_BUFFER_LIMIT: usize = 256 * 1024;

#[derive(Default, Clone)]
struct OutputBuffer {
    text: String,
    sequence: u64,
}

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
    output_buffers: Mutex<HashMap<String, OutputBuffer>>,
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
            .and_then(|m| m.get(session_id).map(|buf| buf.text.clone()))
    }

    /// Recent terminal output and monotonic sequence watermark for ordered,
    /// deduplicated replay on browser reload.
    pub fn recent_output_with_sequence(&self, session_id: &str) -> (String, u64) {
        self.inner
            .output_buffers
            .lock()
            .ok()
            .and_then(|m| m.get(session_id).map(|buf| (buf.text.clone(), buf.sequence)))
            .unwrap_or_else(|| (String::new(), 0))
    }

    /// Remove any retained replay buffer when a session is retired.
    pub fn clear_output_buffer(&self, session_id: &str) {
        if let Ok(mut buffers) = self.inner.output_buffers.lock() {
            buffers.remove(session_id);
        }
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
        let mut payload = serde_json::to_value(payload)
            .map_err(|err| format!("event payload serialize failed: {}", err))?;

        // Keep a bounded, sequenced replay buffer for terminal output. The
        // desktop app owns xterm.js state; the web version reattaches after a
        // page refresh / WS reconnect, so replaying recent bytes with a
        // monotonic sequence restores context without duplicate output.
        if event == "ssh-output" {
            let sid = payload
                .get("sessionId")
                .and_then(|v| v.as_str())
                .map(str::to_owned);
            let data = payload
                .get("data")
                .and_then(|v| v.as_str())
                .map(str::to_owned);
            if let (Some(sid), Some(data)) = (sid, data) {
                if let Ok(mut buffers) = self.inner.output_buffers.lock() {
                    let entry = buffers.entry(sid).or_default();
                    entry.sequence = entry.sequence.saturating_add(1);
                    entry.text.push_str(&data);
                    if entry.text.len() > SSH_OUTPUT_BUFFER_LIMIT {
                        let mut cut = entry.text.len() - SSH_OUTPUT_BUFFER_LIMIT;
                        while cut < entry.text.len() && !entry.text.is_char_boundary(cut) {
                            cut += 1;
                        }
                        entry.text.drain(0..cut);
                    }
                    let seq = entry.sequence;
                    if let Some(obj) = payload.as_object_mut() {
                        obj.insert("sequence".to_string(), Value::from(seq));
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
