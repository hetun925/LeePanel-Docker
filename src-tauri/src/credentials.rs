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

/// Keep connection metadata and its external credential store one observable
/// snapshot. Acquire this before either the app database or credential vault;
/// never retain the guard across an await or SSH handshake.
static CONFIG_SNAPSHOT_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
const CONFIG_PENDING_PREFIX:&str="credentials.config_update_pending:";

pub fn config_snapshot_lock()->Result<std::sync::MutexGuard<'static,()>,String> {
    CONFIG_SNAPSHOT_LOCK.lock().map_err(|_|"Connection credential snapshot lock poisoned".into())
}

pub fn require_config_consistent(conn:&rusqlite::Connection,id:&str)->Result<(),String> {
    if config_update_pending(conn,id)? {return Err("Connection credential update was interrupted; explicitly re-enter or clear its credentials before connecting".into());}
    Ok(())
}

fn config_update_pending(conn:&rusqlite::Connection,id:&str)->Result<bool,String> {
    conn.query_row("SELECT EXISTS(SELECT 1 FROM settings WHERE key=?1)",[format!("{CONFIG_PENDING_PREFIX}{id}")],|row|row.get(0))
        .map_err(|_|"Cannot verify connection credential consistency".to_string())
}

/// A vault write and connection metadata update use separate storage handles.
/// Persist a fail-closed marker before either changes, and remove it only once
/// both complete. A storage error or process crash cannot expose new secrets
/// with an old target after restart. The encryption format is unchanged.
pub fn update_config_snapshot<T>(db:&crate::DbPool,id:&str,update:impl FnOnce(bool)->Result<T,String>)->Result<T,String> {
    let _snapshot=config_snapshot_lock()?;
    let marker=format!("{CONFIG_PENDING_PREFIX}{id}");
    let repair={let conn=db.lock().map_err(|_|"database lock poisoned")?;
        let repair=config_update_pending(&conn,id)?;
        conn.execute("INSERT OR REPLACE INTO settings(key,value) VALUES(?1,'pending')",[&marker])
            .map_err(|_|"Cannot safely begin connection credential update".to_string())?;repair};
    let value=update(repair)?;
    {let conn=db.lock().map_err(|_|"database lock poisoned")?;
        conn.execute("DELETE FROM settings WHERE key=?1",[&marker])
            .map_err(|_|"Connection update is saved but consistency could not be confirmed; save it again".to_string())?;}
    Ok(value)
}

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

#[cfg(test)]
mod snapshot_tests {
    use super::*;
    use std::sync::{Arc,Mutex,mpsc};
    use std::time::Duration;

    fn memory_db()->crate::DbPool {
        let conn=rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE settings(key TEXT PRIMARY KEY,value TEXT); CREATE TABLE targets(id TEXT PRIMARY KEY,host TEXT); INSERT INTO targets VALUES('server','old-target');").unwrap();
        Arc::new(Mutex::new(conn))
    }

    #[test]
    fn snapshot_reader_cannot_observe_new_credentials_with_old_target() {
        let db=memory_db();let secret=Arc::new(Mutex::new("old-secret".to_string()));
        let (changed_tx,changed_rx)=mpsc::channel();let (release_tx,release_rx)=mpsc::channel();
        let writer_db=db.clone();let writer_secret=secret.clone();
        let writer=std::thread::spawn(move||update_config_snapshot(&writer_db,"server",|repair| {
            assert!(!repair);*writer_secret.lock().unwrap()="new-secret".into();
            changed_tx.send(()).unwrap();release_rx.recv().unwrap();
            writer_db.lock().unwrap().execute("UPDATE targets SET host='new-target' WHERE id='server'",[]).map_err(|e|e.to_string())?;
            Ok(())
        }));
        changed_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let reader_db=db.clone();let reader_secret=secret.clone();
        let (enter_tx,enter_rx)=mpsc::channel();let (snapshot_tx,snapshot_rx)=mpsc::channel();
        let reader=std::thread::spawn(move|| {
            enter_tx.send(()).unwrap();let _snapshot=config_snapshot_lock().unwrap();
            let conn=reader_db.lock().unwrap();require_config_consistent(&conn,"server").unwrap();
            let host:String=conn.query_row("SELECT host FROM targets WHERE id='server'",[],|r|r.get(0)).unwrap();
            let secret=reader_secret.lock().unwrap().clone();snapshot_tx.send((host,secret)).unwrap();
        });
        enter_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(snapshot_rx.recv_timeout(Duration::from_millis(100)).is_err());
        release_tx.send(()).unwrap();writer.join().unwrap().unwrap();
        assert_eq!(snapshot_rx.recv_timeout(Duration::from_secs(2)).unwrap(),("new-target".into(),"new-secret".into()));reader.join().unwrap();
    }

    #[test]
    fn failed_metadata_update_stays_blocked_after_reopen_until_explicit_repair() {
        let path=std::env::temp_dir().join(format!("leepanel-config-snapshot-{}.db",uuid::Uuid::new_v4()));
        let conn=rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE settings(key TEXT PRIMARY KEY,value TEXT); CREATE TABLE targets(id TEXT PRIMARY KEY,host TEXT); INSERT INTO targets VALUES('server','old-target'); CREATE TRIGGER fail_metadata BEFORE UPDATE ON targets BEGIN SELECT RAISE(ABORT,'fixture metadata failure'); END;").unwrap();
        let db=Arc::new(Mutex::new(conn));let secret=Mutex::new("old-secret".to_string());
        let result=update_config_snapshot(&db,"server",|repair| {
            assert!(!repair);*secret.lock().unwrap()="new-secret".into();
            db.lock().unwrap().execute("UPDATE targets SET host='new-target' WHERE id='server'",[]).map_err(|e|e.to_string())?;Ok(())
        });
        assert!(result.is_err());assert_eq!(*secret.lock().unwrap(),"new-secret");
        assert!(require_config_consistent(&db.lock().unwrap(),"server").is_err());drop(db);
        let reopened=Arc::new(Mutex::new(rusqlite::Connection::open(&path).unwrap()));
        assert!(require_config_consistent(&reopened.lock().unwrap(),"server").is_err());
        // A failed repair attempt cannot clear the persisted safety marker.
        assert!(update_config_snapshot(&reopened,"server",|repair|->Result<(),String>{assert!(repair);Err("explicit credential replacement required".into())}).is_err());
        assert!(require_config_consistent(&reopened.lock().unwrap(),"server").is_err());
        update_config_snapshot(&reopened,"server",|repair| {
            assert!(repair);*secret.lock().unwrap()="confirmed-secret".into();
            let conn=reopened.lock().unwrap();conn.execute_batch("DROP TRIGGER fail_metadata; UPDATE targets SET host='confirmed-target' WHERE id='server';").map_err(|e|e.to_string())?;Ok(())
        }).unwrap();
        require_config_consistent(&reopened.lock().unwrap(),"server").unwrap();drop(reopened);std::fs::remove_file(path).unwrap();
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
