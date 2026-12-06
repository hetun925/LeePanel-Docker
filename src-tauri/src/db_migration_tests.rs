//! On-disk migration fixtures, independent of global vault and environment state.
use super::*;

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("leepanel-schema-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    fn db(&self) -> PathBuf { self.0.join("data.db") }
}
impl Drop for Fixture {
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
}

fn legacy(path: &std::path::Path) {
    let db = SqliteConn::open(path).unwrap();
    db.execute_batch(
        "CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);
         INSERT INTO settings VALUES('schema_version', '9');
         INSERT INTO settings VALUES('vault.fixture', 'v1:opaque-test-ciphertext');
         CREATE TABLE connections(
            id TEXT PRIMARY KEY, name TEXT NOT NULL, host TEXT NOT NULL,
            port INTEGER NOT NULL, username TEXT NOT NULL, auth_type TEXT NOT NULL,
            key_path TEXT, password TEXT, passphrase TEXT,
            remember_me INTEGER, has_password INTEGER, has_passphrase INTEGER,
            auth_mode TEXT NOT NULL, sudo_password_mode TEXT NOT NULL, has_sudo_password INTEGER,
            tfa_enabled INTEGER, tfa_type TEXT, preserved_extension TEXT);
         INSERT INTO connections VALUES(
            'server-a', 'fixture', '127.0.0.1', 2222, 'fixture-user', 'key',
            'vault-key:fixture', '', '', 1, 1, 1, 'direct_root', 'ask', 0, 1, 'totp', 'keep');
         CREATE INDEX fixture_connection_name ON connections(name);"
    ).unwrap();
}

fn assert_preserved(db: &SqliteConn) {
    let row: (String, u16, String, String, String, i64, i64) = db.query_row(
        "SELECT host, port, key_path, password, preserved_extension, has_password, has_passphrase FROM connections WHERE id='server-a'",
        [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
    ).unwrap();
    assert_eq!(row, ("127.0.0.1".into(), 2222, "vault-key:fixture".into(), "".into(), "keep".into(), 1, 1));
    assert_eq!(db.query_row("SELECT value FROM settings WHERE key='vault.fixture'", [], |r| r.get::<_, String>(0)).unwrap(), "v1:opaque-test-ciphertext");
    assert_eq!(db.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name='fixture_connection_name'", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
}

#[test]
fn legacy_upgrade_restart_and_cold_restore_preserve_connections_and_key_bytes() {
    let fixture = Fixture::new();
    legacy(&fixture.db());
    let key = fixture.0.join("master.key");
    std::fs::write(&key, b"migration-test-only-master-key-bytes").unwrap();
    let backup = fixture.0.join("before-upgrade.db");
    {
        let db = SqliteConn::open(fixture.db()).unwrap();
        db.execute("VACUUM INTO ?1", [backup.to_str().unwrap()]).unwrap();
    }
    for _ in 0..3 {
        let db = init_db_at(&fixture.db()).unwrap().into_inner().unwrap();
        assert_preserved(&db);
        assert_eq!(db.query_row("SELECT COUNT(*) FROM pragma_table_info('connections') WHERE name IN ('tfa_enabled','tfa_type')", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        assert_eq!(db.query_row("SELECT value FROM settings WHERE key='schema_version'", [], |r| r.get::<_, String>(0)).unwrap(), "10");
        assert_eq!(std::fs::read(&key).unwrap(), b"migration-test-only-master-key-bytes");
    }
    // Restore to a distinct path; never overwrite a live SQLite/WAL database.
    let restored = fixture.0.join("restored.db");
    std::fs::copy(&backup, &restored).unwrap();
    let old = SqliteConn::open(&restored).unwrap();
    assert_preserved(&old);
    assert_eq!(old.query_row("SELECT value FROM settings WHERE key='schema_version'", [], |r| r.get::<_, String>(0)).unwrap(), "9");
    drop(old);
    let restored = init_db_at(&restored).unwrap().into_inner().unwrap();
    assert_preserved(&restored);
}

#[test]
fn failed_second_ddl_rolls_back_first_ddl_and_version() {
    let fixture = Fixture::new();
    legacy(&fixture.db());
    {
        let db = SqliteConn::open(fixture.db()).unwrap();
        // Dropping tfa_enabled succeeds; dropping tfa_type must fail because
        // this view depends on it. The transaction must restore BOTH columns.
        db.execute_batch("CREATE VIEW fixture_dependency AS SELECT tfa_type FROM connections;").unwrap();
    }
    assert!(init_db_at(&fixture.db()).is_err());
    let db = SqliteConn::open(fixture.db()).unwrap();
    assert_preserved(&db);
    assert_eq!(db.query_row("SELECT COUNT(*) FROM pragma_table_info('connections') WHERE name IN ('tfa_enabled','tfa_type')", [], |r| r.get::<_, i64>(0)).unwrap(), 2);
    assert_eq!(db.query_row("SELECT value FROM settings WHERE key='schema_version'", [], |r| r.get::<_, String>(0)).unwrap(), "9");
    assert_eq!(db.query_row("SELECT COUNT(*) FROM sqlite_master WHERE name='op_log'", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    db.execute_batch("DROP VIEW fixture_dependency;").unwrap();
    drop(db);
    assert!(init_db_at(&fixture.db()).is_ok());
}

#[test]
fn abandoned_old_rebuild_is_preserved_for_manual_recovery() {
    let fixture = Fixture::new();
    legacy(&fixture.db());
    let db = SqliteConn::open(fixture.db()).unwrap();
    db.execute_batch("ALTER TABLE connections RENAME TO connections_tfa_v10;").unwrap();
    drop(db);
    assert!(init_db_at(&fixture.db()).unwrap_err().contains("Incomplete legacy"));
    let db = SqliteConn::open(fixture.db()).unwrap();
    assert_eq!(db.query_row("SELECT COUNT(*) FROM connections_tfa_v10", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    assert_eq!(db.query_row("SELECT COUNT(*) FROM sqlite_master WHERE name='connections'", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
}

#[test]
fn future_or_invalid_schema_is_not_downgraded() {
    for version in ["11", "bad-version", "-1"] {
        let fixture = Fixture::new();
        legacy(&fixture.db());
        let db = SqliteConn::open(fixture.db()).unwrap();
        db.execute("UPDATE settings SET value=?1 WHERE key='schema_version'", [version]).unwrap();
        drop(db);
        assert!(init_db_at(&fixture.db()).is_err());
        let db = SqliteConn::open(fixture.db()).unwrap();
        assert_preserved(&db);
        assert_eq!(db.query_row("SELECT value FROM settings WHERE key='schema_version'", [], |r| r.get::<_, String>(0)).unwrap(), version);
    }
}

#[test]
fn schema_ten_reopen_does_not_rebuild_connection_table() {
    let fixture = Fixture::new();
    legacy(&fixture.db());
    let db = init_db_at(&fixture.db()).unwrap().into_inner().unwrap();
    db.execute_batch("CREATE TRIGGER fixture_keep AFTER UPDATE OF name ON connections BEGIN SELECT 1; END;").unwrap();
    let root: i64 = db.query_row("SELECT rootpage FROM sqlite_master WHERE name='connections'", [], |r| r.get(0)).unwrap();
    drop(db);
    let db = init_db_at(&fixture.db()).unwrap().into_inner().unwrap();
    assert_preserved(&db);
    assert_eq!(db.query_row("SELECT rootpage FROM sqlite_master WHERE name='connections'", [], |r| r.get::<_, i64>(0)).unwrap(), root);
    assert_eq!(db.query_row("SELECT COUNT(*) FROM sqlite_master WHERE name='fixture_keep'", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
}

#[test]
fn oldest_schema_upgrade_preserves_legacy_rows_and_credential_contents() {
    let fixture = Fixture::new();
    let db = SqliteConn::open(fixture.db()).unwrap();
    db.execute_batch(
        "CREATE TABLE connections(id TEXT PRIMARY KEY, name TEXT NOT NULL,
            host TEXT NOT NULL, port INTEGER, username TEXT, auth_type TEXT,
            key_path TEXT, password TEXT);
         INSERT INTO connections VALUES('old', 'old server', '127.0.0.1', 2222,
            'fixture-user', 'password', NULL, 'legacy-test-value');
         CREATE TABLE sites(name TEXT); INSERT INTO sites VALUES('historical-site');"
    ).unwrap();
    drop(db);
    let db = init_db_at(&fixture.db()).unwrap().into_inner().unwrap();
    // This tests schema migration ONLY. Credential encryption still runs through
    // the unchanged vault migration during Web startup, before serving traffic.
    assert_eq!(db.query_row("SELECT password FROM connections WHERE id='old'", [], |r| r.get::<_, String>(0)).unwrap(), "legacy-test-value");
    assert_eq!(db.query_row("SELECT name FROM sites", [], |r| r.get::<_, String>(0)).unwrap(), "historical-site");
    assert_eq!(db.query_row("SELECT auth_mode FROM connections WHERE id='old'", [], |r| r.get::<_, String>(0)).unwrap(), "direct_root");
    assert_eq!(db.query_row("SELECT value FROM settings WHERE key='schema_version'", [], |r| r.get::<_, String>(0)).unwrap(), "10");
}
