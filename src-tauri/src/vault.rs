//! Server-side encrypted credential vault (web/Docker build).
//!
//! Replaces the desktop OS keyring. Secrets are encrypted with
//! XChaCha20-Poly1305 under a 32-byte master key:
//!   - `LEEPANEL_MASTER_KEY` (base64 or hex), or
//!   - `LEEPANEL_MASTER_KEY_FILE` (default: `<data_dir>/master.key`,
//!     auto-generated with 0600 permissions on first start).
//!
//! Ciphertext format stored in SQLite: `v1:<base64(nonce || ciphertext+tag)>`.
//! The associated data binds each secret to its `config_id:kind` identifier,
//! so rows cannot be swapped between connections.
//!
//! The master key MUST be backed up together with `data.db`; losing it makes
//! saved SSH credentials unrecoverable (the connections themselves remain).

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::{engine::general_purpose::STANDARD as B64, Engine};
use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305, XNonce};
use rand::RngCore;
use rusqlite::{params, Connection, OptionalExtension};

const NONCE_LEN: usize = 24;
const TAG_LEN: usize = 16;
const MASTER_KEY_LEN: usize = 32;

struct Vault {
    conn: Mutex<Connection>,
    cipher: XChaCha20Poly1305,
}

static VAULT: OnceLock<Vault> = OnceLock::new();

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn decode_master_key(raw: &str) -> Result<[u8; MASTER_KEY_LEN], String> {
    let trimmed = raw.trim();
    if let Ok(bytes) = B64.decode(trimmed) {
        if bytes.len() == MASTER_KEY_LEN {
            let mut key = [0u8; MASTER_KEY_LEN];
            key.copy_from_slice(&bytes);
            return Ok(key);
        }
    }
    if let Ok(bytes) = hex::decode(trimmed) {
        if bytes.len() == MASTER_KEY_LEN {
            let mut key = [0u8; MASTER_KEY_LEN];
            key.copy_from_slice(&bytes);
            return Ok(key);
        }
    }
    if trimmed.as_bytes().len() == MASTER_KEY_LEN {
        let mut key = [0u8; MASTER_KEY_LEN];
        key.copy_from_slice(trimmed.as_bytes());
        return Ok(key);
    }
    Err("master key must be 32 bytes (base64, hex, or raw text)".into())
}

fn key_path(data_dir: &Path) -> PathBuf {
    if let Ok(p) = std::env::var("LEEPANEL_MASTER_KEY_FILE") {
        if !p.trim().is_empty() {
            return PathBuf::from(p.trim());
        }
    }
    data_dir.join("master.key")
}

fn load_or_create_key(data_dir: &Path) -> Result<[u8; MASTER_KEY_LEN], String> {
    if let Ok(raw) = std::env::var("LEEPANEL_MASTER_KEY") {
        if !raw.trim().is_empty() {
            return decode_master_key(&raw);
        }
    }

    let path = key_path(data_dir);
    if path.exists() {
        let raw = std::fs::read_to_string(&path)
            .map_err(|e| format!("Failed to read master key {}: {}", path.display(), e))?;
        return decode_master_key(&raw);
    }

    let mut key = [0u8; MASTER_KEY_LEN];
    rand::thread_rng().fill_bytes(&mut key);
    let encoded = B64.encode(key);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create key directory {}: {}", parent.display(), e))?;
    }
    std::fs::write(&path, format!("{}\n", encoded))
        .map_err(|e| format!("Failed to write master key {}: {}", path.display(), e))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    log::warn!(
        "Generated new credential master key at {}. BACK THIS FILE UP: without it saved SSH credentials cannot be decrypted.",
        path.display()
    );
    Ok(key)
}

/// Initialize the vault. Idempotent; must be called once before
/// `credentials::store_get/store_set` in the web build.
pub fn init(data_dir: &Path) -> Result<(), String> {
    if VAULT.get().is_some() {
        return Ok(());
    }
    std::fs::create_dir_all(data_dir)
        .map_err(|e| format!("Failed to create data dir {}: {}", data_dir.display(), e))?;
    let key = load_or_create_key(data_dir)?;
    let cipher = XChaCha20Poly1305::new_from_slice(&key)
        .map_err(|e| format!("Invalid master key: {}", e))?;
    let conn = Connection::open(data_dir.join("data.db"))
        .map_err(|e| format!("Failed to open vault database: {}", e))?;
    conn.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA busy_timeout=5000;
         CREATE TABLE IF NOT EXISTS app_secrets (
             id TEXT PRIMARY KEY,
             value TEXT NOT NULL,
             updated_at INTEGER NOT NULL
         );",
    )
    .map_err(|e| format!("Failed to initialize vault schema: {}", e))?;
    VAULT
        .set(Vault {
            conn: Mutex::new(conn),
            cipher,
        })
        .map_err(|_| "Credential vault already initialized".to_string())?;
    Ok(())
}

pub fn available() -> bool {
    VAULT.get().is_some()
}

fn secret_id(config_id: &str, kind: &str) -> String {
    format!("{}:{}", config_id, kind)
}

pub fn store_set(config_id: &str, kind: &str, secret: &str) -> Result<(), String> {
    let vault = VAULT.get().ok_or_else(|| "credential vault not initialized".to_string())?;
    let id = secret_id(config_id, kind);

    let mut nonce_bytes = [0u8; NONCE_LEN];
    rand::thread_rng().fill_bytes(&mut nonce_bytes);
    let nonce = XNonce::from_slice(&nonce_bytes);
    let ciphertext = vault
        .cipher
        .encrypt(
            nonce,
            Payload {
                msg: secret.as_bytes(),
                aad: id.as_bytes(),
            },
        )
        .map_err(|e| format!("Failed to encrypt credential: {}", e))?;

    let mut blob = Vec::with_capacity(NONCE_LEN + ciphertext.len());
    blob.extend_from_slice(&nonce_bytes);
    blob.extend_from_slice(&ciphertext);
    let value = format!("v1:{}", B64.encode(blob));

    let conn = vault
        .conn
        .lock()
        .map_err(|_| "vault lock poisoned".to_string())?;
    conn.execute(
        "INSERT INTO app_secrets (id, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(id) DO UPDATE SET value=excluded.value, updated_at=excluded.updated_at",
        params![id, value, now()],
    )
    .map_err(|e| format!("Failed to store credential: {}", e))?;
    Ok(())
}

pub fn store_get(config_id: &str, kind: &str) -> Result<Option<String>, String> {
    let vault = VAULT.get().ok_or_else(|| "credential vault not initialized".to_string())?;
    let id = secret_id(config_id, kind);
    let conn = vault
        .conn
        .lock()
        .map_err(|_| "vault lock poisoned".to_string())?;
    let row: Option<String> = conn
        .query_row("SELECT value FROM app_secrets WHERE id = ?1", [&id], |r| r.get(0))
        .optional()
        .map_err(|e| format!("Failed to read credential: {}", e))?;
    drop(conn);

    let Some(encoded) = row else {
        return Ok(None);
    };
    let b64 = encoded
        .strip_prefix("v1:")
        .ok_or_else(|| "unsupported credential format (expected v1:)".to_string())?;
    let raw = B64
        .decode(b64)
        .map_err(|e| format!("Corrupt credential encoding: {}", e))?;
    if raw.len() < NONCE_LEN + TAG_LEN {
        return Err("Corrupt credential: too short".into());
    }
    let (nonce_bytes, ciphertext) = raw.split_at(NONCE_LEN);
    let nonce = XNonce::from_slice(nonce_bytes);
    let plaintext = vault
        .cipher
        .decrypt(
            nonce,
            Payload {
                msg: ciphertext,
                aad: id.as_bytes(),
            },
        )
        .map_err(|_| {
            "Failed to decrypt credential (master key changed or data corrupted)".to_string()
        })?;
    String::from_utf8(plaintext)
        .map(Some)
        .map_err(|e| format!("Credential is not valid UTF-8: {}", e))
}

pub fn store_delete_single(config_id: &str, kind: &str) -> Result<(), String> {
    let vault = VAULT.get().ok_or_else(|| "credential vault not initialized".to_string())?;
    let id = secret_id(config_id, kind);
    let conn = vault
        .conn
        .lock()
        .map_err(|_| "vault lock poisoned".to_string())?;
    conn.execute("DELETE FROM app_secrets WHERE id = ?1", [&id])
        .map_err(|e| format!("Failed to delete credential: {}", e))?;
    Ok(())
}

pub fn store_delete(config_id: &str) -> Result<(), String> {
    for kind in ["password", "passphrase", "sudo_password"] {
        store_delete_single(config_id, kind)?;
    }
    Ok(())
}
