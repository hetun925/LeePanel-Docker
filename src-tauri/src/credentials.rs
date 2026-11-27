//! 凭据安全存储模块（双后端）。
//!
//! - `desktop`：系统钥匙串（keyring v3），保持原版行为。
//! - `web`：服务端加密保险库（XChaCha20-Poly1305，见 `vault.rs`），
//!   因为容器内没有桌面 Secret Service。
//!
//! 设计原则：
//! - 明文凭据只在本进程（Rust）内流转，不落 SQLite、不进前端。
//! - 每类凭据以 `config_id:kind` 标识；AAD 绑定该标识，防止密文行互换。
//! - `NoEntry` 视为“凭据不存在”（返回 None），不向上报错。

#[cfg(feature = "desktop")]
use keyring::Entry;
#[cfg(all(feature = "desktop", test))]
use std::collections::HashMap;
#[cfg(feature = "desktop")]
use std::sync::Mutex;
#[cfg(all(feature = "desktop", test))]
use std::sync::LazyLock;

/// 凭据种类
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CredKind {
    Password,
    Passphrase,
    /// sudo 密码（权限模型 v8）：仅存钥匙串/保险库，明文永不落库；
    /// auth_mode='sudo' 且 sudo_password_mode='keyring' 时连接自动加载到会话缓存。
    SudoPassword,
    /// 数据库面板保存的 MySQL 密码（Web 版）：vault 加密，SQLite 仅存标记。
    DbPassword,
}

impl CredKind {
    pub(crate) fn suffix(self) -> &'static str {
        match self {
            CredKind::Password => "password",
            CredKind::Passphrase => "passphrase",
            CredKind::SudoPassword => "sudo_password",
            CredKind::DbPassword => "db_password",
        }
    }
}

#[cfg(feature = "desktop")]
const SERVICE: &str = "leepanel";

/// keyring Entry 内部 store 不支持并发访问同一 credential，全局串行化。
#[cfg(feature = "desktop")]
static ENTRY_LOCK: Mutex<()> = Mutex::new(());

/// 测试用静态 mock 数据库：key = "{service}:{config_id}:{kind}"。
/// 不用 keyring 的 mock builder——它的每个 Entry 持有独立 store，
/// set 与 get 跨 Entry 不共享，roundtrip 无法通过。
#[cfg(all(feature = "desktop", test))]
static MOCK_DB: LazyLock<Mutex<HashMap<String, String>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[cfg(feature = "desktop")]
fn mock_key(config_id: &str, kind: CredKind) -> String {
    format!("{}:{}:{}", SERVICE, config_id, kind.suffix())
}

#[cfg(feature = "desktop")]
fn entry_for(config_id: &str, kind: CredKind) -> Result<Entry, String> {
    let user = format!("{}:{}", config_id, kind.suffix());
    Entry::new(SERVICE, &user).map_err(|e| format!("Failed to access system keyring: {}", e))
}

/// 保存凭据。空字符串视为“无凭据”，直接返回 Ok 不写入。
pub fn store_set(config_id: &str, kind: CredKind, secret: &str) -> Result<(), String> {
    if secret.is_empty() {
        return Ok(());
    }
    #[cfg(feature = "desktop")]
    {
        let _guard = ENTRY_LOCK.lock().unwrap();
        #[cfg(test)]
        {
            MOCK_DB
                .lock()
                .unwrap()
                .insert(mock_key(config_id, kind), secret.to_string());
            Ok(())
        }
        #[cfg(not(test))]
        {
            let entry = entry_for(config_id, kind)?;
            entry
                .set_password(secret)
                .map_err(|e| format!("Failed to save credential to system keyring: {}", e))
        }
    }
    #[cfg(feature = "web")]
    {
        crate::vault::store_set(config_id, kind.suffix(), secret)
    }
}

/// 读取凭据；不存在时返回 `Ok(None)`。
pub fn store_get(config_id: &str, kind: CredKind) -> Result<Option<String>, String> {
    #[cfg(feature = "desktop")]
    {
        let _guard = ENTRY_LOCK.lock().unwrap();
        #[cfg(test)]
        {
            Ok(MOCK_DB.lock().unwrap().get(&mock_key(config_id, kind)).cloned())
        }
        #[cfg(not(test))]
        {
            let entry = entry_for(config_id, kind)?;
            match entry.get_password() {
                Ok(pw) => Ok(Some(pw)),
                Err(keyring::Error::NoEntry) => Ok(None),
                Err(e) => Err(format!("Failed to read credential from system keyring: {}", e)),
            }
        }
    }
    #[cfg(feature = "web")]
    {
        crate::vault::store_get(config_id, kind.suffix())
    }
}

/// 删除某连接的单类凭据；不存在视为成功。
pub fn store_delete_single(config_id: &str, kind: CredKind) -> Result<(), String> {
    #[cfg(feature = "desktop")]
    {
        let _guard = ENTRY_LOCK.lock().unwrap();
        #[cfg(test)]
        {
            MOCK_DB.lock().unwrap().remove(&mock_key(config_id, kind));
            Ok(())
        }
        #[cfg(not(test))]
        {
            let entry = entry_for(config_id, kind)?;
            match entry.delete_credential() {
                Ok(()) => {}
                Err(keyring::Error::NoEntry) => {}
                Err(e) => {
                    return Err(format!(
                        "Failed to delete credential from system keyring: {}",
                        e
                    ))
                }
            }
            Ok(())
        }
    }
    #[cfg(feature = "web")]
    {
        crate::vault::store_delete_single(config_id, kind.suffix())
    }
}

/// 删除某连接的全部三类凭据；不存在视为成功。
pub fn store_delete(config_id: &str) -> Result<(), String> {
    #[cfg(feature = "desktop")]
    {
        let _guard = ENTRY_LOCK.lock().unwrap();
        for kind in [CredKind::Password, CredKind::Passphrase, CredKind::SudoPassword] {
            #[cfg(test)]
            {
                MOCK_DB.lock().unwrap().remove(&mock_key(config_id, kind));
            }
            #[cfg(not(test))]
            {
                let entry = entry_for(config_id, kind)?;
                match entry.delete_credential() {
                    Ok(()) => {}
                    Err(keyring::Error::NoEntry) => {}
                    Err(e) => {
                        return Err(format!(
                            "Failed to delete credential from system keyring: {}",
                            e
                        ))
                    }
                }
            }
        }
        Ok(())
    }
    #[cfg(feature = "web")]
    {
        crate::vault::store_delete(config_id)
    }
}

/// 探测凭据存储可用性。
pub fn store_available() -> bool {
    #[cfg(feature = "desktop")]
    {
        const PROBE_ID: &str = "__leepanel_probe__";
        let ok = store_set(PROBE_ID, CredKind::Password, "probe").is_ok()
            && store_get(PROBE_ID, CredKind::Password)
                .map(|v| v.as_deref() == Some("probe"))
                .unwrap_or(false);
        let _ = store_delete(PROBE_ID);
        ok
    }
    #[cfg(feature = "web")]
    {
        crate::vault::available()
    }
}

#[cfg(all(test, feature = "desktop"))]
mod tests {
    use super::*;

    // cfg(test) 下 store_set/get/delete 自动走静态 MOCK_DB，不触碰真实系统钥匙串。

    #[test]
    fn set_get_roundtrip() {
        store_set("c1", CredKind::Password, "secret").unwrap();
        assert_eq!(
            store_get("c1", CredKind::Password).unwrap(),
            Some("secret".to_string())
        );
        let _ = store_delete("c1");
    }

    #[test]
    fn get_missing_returns_none() {
        assert_eq!(store_get("no-such-id", CredKind::Password).unwrap(), None);
        assert_eq!(store_get("no-such-id", CredKind::Passphrase).unwrap(), None);
    }

    #[test]
    fn delete_removes_both_kinds() {
        store_set("c2", CredKind::Password, "pw").unwrap();
        store_set("c2", CredKind::Passphrase, "pp").unwrap();
        store_delete("c2").unwrap();
        assert_eq!(store_get("c2", CredKind::Password).unwrap(), None);
        assert_eq!(store_get("c2", CredKind::Passphrase).unwrap(), None);
    }

    #[test]
    fn delete_missing_is_ok() {
        store_delete("no-such-id").unwrap();
    }

    #[test]
    fn empty_secret_not_stored() {
        store_set("c3", CredKind::Password, "").unwrap();
        assert_eq!(store_get("c3", CredKind::Password).unwrap(), None);
    }

    #[test]
    fn passphrase_isolated_from_password() {
        store_set("c4", CredKind::Password, "pw").unwrap();
        assert_eq!(store_get("c4", CredKind::Passphrase).unwrap(), None);
        assert_eq!(store_get("c4", CredKind::Password).unwrap(), Some("pw".to_string()));
        let _ = store_delete("c4");
    }
}
