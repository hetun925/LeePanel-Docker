//! Browser-uploaded private keys.
//!
//! The browser cannot hand a local filesystem path to the server, so the file
//! picker shim uploads key material to `POST /api/keys`. The content is stored
//! encrypted in the credential vault and referenced as `vault-key:<id>`.
//! Right before an SSH connection the key is materialized into a private
//! temporary file (0600) that russh can read; the file is removed on shutdown.

use std::path::PathBuf;

use rand::RngCore;
use serde_json::Value;

use crate::WebContext;

pub const KEY_REF_PREFIX: &str = "vault-key:";
const VAULT_OWNER: &str = "web-keys";

fn key_dir() -> PathBuf {
    std::env::temp_dir().join("leepanel-keys")
}

pub fn is_key_ref(value: &str) -> bool {
    value.starts_with(KEY_REF_PREFIX)
}

pub fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.chars().all(|c| c.is_ascii_hexdigit())
}

pub fn store_key(content: &str) -> Result<String, String> {
    let mut bytes = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut bytes);
    let id = hex::encode(bytes);
    crate::vault::store_set(VAULT_OWNER, &format!("key:{}", id), content)?;
    Ok(format!("{}{}", KEY_REF_PREFIX, id))
}

pub fn load_key(id: &str) -> Result<Option<String>, String> {
    if !valid_id(id) {
        return Err("invalid key reference".into());
    }
    crate::vault::store_get(VAULT_OWNER, &format!("key:{}", id))
}

/// Replace `vault-key:<id>` in an `ssh_connect` config with a temporary file
/// path that the SSH core can read. Plain path inputs are left untouched.
pub fn resolve_config_key_path(ctx: &WebContext, config: &mut Value) -> Result<(), String> {
    let _ = ctx;
    let Some(object) = config.as_object_mut() else {
        return Err("ssh_connect config must be an object".into());
    };
    let (field, reference) = if let Some(value) = object.get("key_path").and_then(Value::as_str) {
        ("key_path", value.to_string())
    } else if let Some(value) = object.get("keyPath").and_then(Value::as_str) {
        ("keyPath", value.to_string())
    } else {
        return Ok(());
    };

    let Some(id) = reference.strip_prefix(KEY_REF_PREFIX) else {
        return Ok(());
    };
    if !valid_id(id) {
        return Err("invalid key reference".into());
    }
    let content = load_key(id)?
        .ok_or_else(|| "SSH 私钥不存在或已被删除，请重新选择私钥文件".to_string())?;

    let dir = key_dir();
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("Failed to create key temp dir {}: {}", dir.display(), e))?;
    let path = dir.join(format!("{}.pem", id));
    // Create with restrictive permissions from the very first byte; a
    // write-then-chmod sequence would leave a short world-readable window.
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&path)
            .map_err(|e| format!("Failed to materialize key file: {}", e))?;
        file.write_all(content.as_bytes())
            .map_err(|e| format!("Failed to materialize key file: {}", e))?;
    }
    #[cfg(not(unix))]
    {
        std::fs::write(&path, content.as_bytes())
            .map_err(|e| format!("Failed to materialize key file: {}", e))?;
    }
    object.insert(
        field.to_string(),
        Value::String(path.to_string_lossy().to_string()),
    );
    log::info!("Materialized vault SSH key {} for a connection", id);
    Ok(())
}

/// Best-effort removal of plaintext key material when the server stops.
pub fn cleanup_materialized_keys() {
    let dir = key_dir();
    if dir.exists() {
        match std::fs::remove_dir_all(&dir) {
            Ok(()) => log::info!("Removed materialized SSH keys at {}", dir.display()),
            Err(e) => log::warn!("Failed to remove key temp dir {}: {}", dir.display(), e),
        }
    }
}
