//! Runtime abstraction: the shared core (ssh/server/tunnel/ssl) is written
//! against a very small slice of Tauri's AppHandle API (emit + state registry).
//!
//! - `desktop` feature: re-export the real Tauri types; zero-cost, original
//!   desktop application keeps working unchanged.
//! - `web` feature: a headless implementation backed by an in-process event
//!   bus and a typed state registry, so the same core code compiles without
//!   Tauri/GTK/WebView dependencies.

#[cfg(feature = "desktop")]
pub use tauri::{AppHandle, Emitter, Manager, State};

#[cfg(feature = "web")]
pub use crate::runtime_web::{AppHandle, Emitter, Manager, State};
