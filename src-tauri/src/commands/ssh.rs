use std::sync::Arc;
use crate::runtime::Emitter;
use crate::runtime::Manager;
use tokio::sync::Mutex as AsyncMutex;
use crate::ssh::{self, SshManager};
use crate::server;
use crate::tunnel::TunnelManager;
use crate::HostKeyPending;

/// Saved secrets may only be used with the metadata they belong to. Call
/// while holding the credential snapshot lock, before any network operation.
pub(crate) fn require_saved_target(conn:&rusqlite::Connection,id:&str,config:&serde_json::Value)->Result<(),String> {
    let saved=crate::config::ConfigManager::list(conn).into_iter().find(|c|c.id==id)
        .ok_or("Saved SSH target no longer exists; reload its configuration")?;
    let requested_key_path=config["keyPath"].as_str().filter(|s|!s.is_empty());
    let requested_auth_type=if requested_key_path.is_some(){"key"}else{"password"};
    if saved.host!=config["host"].as_str().unwrap_or("")
        || u64::from(saved.port)!=config["port"].as_u64().unwrap_or(22)
        || saved.username!=config["username"].as_str().unwrap_or("")
        || saved.auth_type!=requested_auth_type
        || saved.auth_mode!=config["authMode"].as_str().unwrap_or("direct_root")
        || saved.sudo_password_mode!=config["sudoPasswordMode"].as_str().unwrap_or("ask")
        || saved.key_path.as_deref().filter(|s|!s.is_empty())!=requested_key_path {
        return Err("Saved SSH target changed; reload before using its stored credentials".into());
    }
    Ok(())
}

/// Resolve a pending first-contact host-key confirmation from the SSH handshake.
/// The frontend shows the fingerprint dialog and calls this with `trusted`.
#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_confirm_host_key(
    pending: crate::runtime::State<'_, HostKeyPending>,
    session_id: String,
    trusted: bool,
) -> Result<(), String> {
    let sender = pending
        .lock()
        .unwrap()
        .remove(&session_id)
        .ok_or_else(|| "No pending host key confirmation for this session".to_string())?;
    sender
        .send(trusted)
        .map_err(|_| "Host key confirmation channel closed".to_string())
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_connect(
    ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>,
    app: crate::runtime::AppHandle,
    config: serde_json::Value,
) -> Result<String, String> {
    let session_id = uuid::Uuid::new_v4().to_string();
    let host = config["host"].as_str().unwrap_or("").to_string();
    let port = config["port"].as_u64().unwrap_or(22) as u16;
    let username = config["username"].as_str().unwrap_or("").to_string();
    // 会话级凭据：前端显式传入时优先（新建/编辑后未落钥匙串的临时凭据）
    let mut password = config["password"].as_str().map(|s| s.to_string())
        .filter(|p| !p.is_empty());
    let key_path = config["keyPath"].as_str().map(|s| s.to_string());
    // ponytail: empty passphrase means "no passphrase" — must be None, not Some("")
    let mut passphrase = config["passphrase"].as_str().map(|s| s.to_string())
        .filter(|p| !p.is_empty());
    let cols = config["cols"].as_u64().unwrap_or(80) as u32;
    let rows = config["rows"].as_u64().unwrap_or(24) as u32;
    // 权限模型 v8：连接模式 + sudo 密码（auth_mode='sudo' 且 sudo_password_mode='keyring' 时
    // 从系统钥匙串自动加载到会话缓存；ask 模式由前端在首次 sudo 时弹窗输入）
    let auth_mode = config["authMode"].as_str().unwrap_or("direct_root").to_string();
    let mut sudo_password: Option<String> = None;
    if let Some(cid)=config["configId"].as_str().filter(|id|!id.trim().is_empty()) {
        let _snapshot=crate::credentials::config_snapshot_lock()?;
        let db=app.state::<crate::DbPool>();
        {let conn=db.lock().map_err(|_|"database lock poisoned")?;
            crate::credentials::require_config_consistent(&conn,cid)?;}
        let stored_password=if password.is_none(){crate::credentials::store_get(cid,crate::credentials::CredKind::Password)?}else{None};
        let stored_passphrase=if passphrase.is_none(){crate::credentials::store_get(cid,crate::credentials::CredKind::Passphrase)?}else{None};
        if auth_mode=="sudo" && config["sudoPasswordMode"].as_str().unwrap_or("ask")=="keyring" {
            sudo_password=crate::credentials::store_get(cid,crate::credentials::CredKind::SudoPassword)?;
        }
        if stored_password.is_some() || stored_passphrase.is_some() || sudo_password.is_some() {
            let conn=db.lock().map_err(|_|"database lock poisoned")?;
            require_saved_target(&conn,cid,&config)?;
        }
        if password.is_none(){password=stored_password;}
        if passphrase.is_none(){passphrase=stored_passphrase;}
    }
    // ponytail: network operations without lock — only acquire briefly to insert session
    let session = SshManager::do_connect(session_id.clone(), host, port, username, password, key_path, passphrase, auth_mode, sudo_password, app.clone(), cols, rows).await?;
    let mgr = ssh_mgr.lock().await;
    mgr.insert_session(session_id.clone(), session, app);
    drop(mgr);
    Ok(session_id)
}

/// 动态 2FA（v10）：认证中服务器要求验证码时，前端弹窗输入后调用本命令回传。
/// 会话级 pending 由 do_connect 认证流程注册（TfaCodePending，同 host key TOFU 模式）。
#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_submit_tfa_code(
    pending: crate::runtime::State<'_, crate::TfaCodePending>,
    session_id: String,
    code: String,
) -> Result<(), String> {
    let sender = pending
        .lock()
        .unwrap()
        .remove(&session_id)
        .ok_or_else(|| "No pending verification code request for this session".to_string())?;
    sender
        .send(code)
        .map_err(|_| "Verification code request already closed".to_string())
}

/// 动态 2FA（v10）：用户在前端弹窗主动取消（点 × / 取消）时调用，
/// drop pending sender 使 oneshot 立即返回 RecvError，请求方认证流程立即失败（不再等 120s 超时）。
#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_cancel_tfa_code(
    pending: crate::runtime::State<'_, crate::TfaCodePending>,
    session_id: String,
) -> Result<(), String> {
    if pending.lock().unwrap().remove(&session_id).is_none() {
        return Err("No pending verification code request for this session".to_string());
    }
    Ok(())
}

/// 权限模型 v8：设置会话级 sudo 密码（ask 模式弹窗输入后调用）。
/// `remember=true` 时同时写入系统钥匙串（需 config_id）。
#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_set_sudo_password(
    ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>,
    session_id: String,
    password: String,
    config_id: Option<String>,
    remember: bool,
) -> Result<(), String> {
    let mgr = ssh_mgr.lock().await;
    mgr.set_sudo_password(&session_id, password, config_id, remember).await
}

/// 权限模型 v8：生成 `/etc/sudoers.d/leepanel` 白名单配置文本（用户粘贴到服务器部署）。
#[cfg_attr(feature = "desktop", tauri::command)]
pub fn ssh_generate_sudoers(username: String) -> String {
    crate::permissions::sudoers_config(&username)
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_input(
    ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>,
    session_id: &str,
    data: &str,
) -> Result<(), String> {
    // ponytail: extract session quickly, release lock before network operations
    let mgr = ssh_mgr.lock().await;
    let _session = mgr.get_session(session_id)?;
    drop(mgr);
    _session.input_tx.send(data.as_bytes().to_vec()).await.map_err(|_| "Failed to send input".to_string())
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_resize(
    ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>,
    session_id: &str,
    cols: u32,
    rows: u32,
) -> Result<(), String> {
    let mgr = ssh_mgr.lock().await;
    let _session = mgr.get_session(session_id)?;
    drop(mgr);
    _session.resize_tx.send((cols, rows)).await.map_err(|_| "Failed to send resize".to_string())
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_disconnect(
    ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>,
    tunnel_mgr: crate::runtime::State<'_, Arc<AsyncMutex<TunnelManager>>>,
    session_id: &str,
) -> Result<(), String> {
    // ponytail: timeout on lock acquisition — if another op holds the lock for 3s, force disconnect locally
    match tokio::time::timeout(std::time::Duration::from_secs(3), ssh_mgr.lock()).await {
        Ok(mgr) => {
            mgr.cache.clear_session(session_id);
            let session = mgr.get_session(session_id).ok();
            drop(mgr);
            if let Some(ref s) = session {
                ssh::session_disconnect(s).await.ok();
            }
            let mgr = ssh_mgr.lock().await;
            mgr.remove_session(session_id);
            drop(mgr);
            // Close all tunnels for this session
            tunnel_mgr.lock().await.close_session_tunnels(session_id).await;
            Ok(())
        }
        Err(_) => {
            eprintln!("ssh_disconnect: lock timeout, forcing session removal for {}", session_id);
            Ok(())
        }
    }
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_get_cwd(ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>, session_id: &str) -> Result<String, String> {
    let mgr = ssh_mgr.lock().await; let session = mgr.get_session(session_id)?; drop(mgr);
    ssh::session_open_channel_and_exec(&session, "pwd", 5).await
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_list_dir(ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>, session_id: &str, path: &str) -> Result<String, String> {
    let mgr = ssh_mgr.lock().await; let session = mgr.get_session(session_id)?; drop(mgr);
    ssh::session_list_dir(&session, path).await
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_stat_file(ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>, session_id: &str, path: &str) -> Result<serde_json::Value, String> {
    let mgr = ssh_mgr.lock().await; let session = mgr.get_session(session_id)?; drop(mgr);
    ssh::session_stat_file(&session, path).await
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_read_file(ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>, session_id: &str, path: &str) -> Result<String, String> {
    let mgr = ssh_mgr.lock().await; let session = mgr.get_session(session_id)?; drop(mgr);
    ssh::session_read_file(&session, path).await
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_write_file(ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>, session_id: &str, path: &str, content: &str) -> Result<(), String> {
    let mgr = ssh_mgr.lock().await; let session = mgr.get_session(session_id)?; drop(mgr);
    ssh::session_write_file(&session, path, content).await
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_delete_file(ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>, session_id: &str, path: &str, is_dir: bool) -> Result<String, String> {
    let mgr = ssh_mgr.lock().await; let session = mgr.get_session(session_id)?; drop(mgr);
    ssh::session_delete_file(&session, path, is_dir).await
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_delete_files_batch(ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>, session_id: &str, paths: Vec<String>, is_dir: bool) -> Result<String, String> {
    let mgr = ssh_mgr.lock().await; let session = mgr.get_session(session_id)?; drop(mgr);
    ssh::session_delete_files_batch(&session, &paths, is_dir).await
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_create_dir(ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>, session_id: &str, path: &str) -> Result<(), String> {
    let mgr = ssh_mgr.lock().await; let session = mgr.get_session(session_id)?; drop(mgr);
    ssh::session_create_dir(&session, path).await
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_rename_file(ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>, session_id: &str, old_path: &str, new_path: &str) -> Result<(), String> {
    let mgr = ssh_mgr.lock().await; let session = mgr.get_session(session_id)?; drop(mgr);
    ssh::session_rename_file(&session, old_path, new_path).await
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_rename_files_batch(ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>, session_id: &str, renames: Vec<(String, String)>) -> Result<(), String> {
    let mgr = ssh_mgr.lock().await; let session = mgr.get_session(session_id)?; drop(mgr);
    ssh::session_rename_files_batch(&session, &renames).await
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_copy_files_batch(ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>, session_id: &str, sources: Vec<String>, dest_dir: &str, is_move: bool) -> Result<String, String> {
    let mgr = ssh_mgr.lock().await; let session = mgr.get_session(session_id)?; drop(mgr);
    ssh::session_copy_files_batch(&session, &sources, dest_dir, is_move).await
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_set_permissions_batch(ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>, session_id: &str, paths: Vec<String>, mode: &str) -> Result<(), String> {
    let mgr = ssh_mgr.lock().await; let session = mgr.get_session(session_id)?; drop(mgr);
    ssh::session_set_permissions_batch(&session, &paths, mode).await
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_copy_file(ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>, app: crate::runtime::AppHandle, session_id: &str, src: &str, dst: &str) -> Result<(), String> {
    let mgr = ssh_mgr.lock().await; let session = mgr.get_session(session_id)?; drop(mgr);
    ssh::session_copy_file(&session, session_id, src, dst, &app).await
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_copy_dir(ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>, app: crate::runtime::AppHandle, session_id: &str, src: &str, dst: &str) -> Result<(), String> {
    let mgr = ssh_mgr.lock().await; let session = mgr.get_session(session_id)?; drop(mgr);
    ssh::session_copy_dir(&session, session_id, src, dst, &app).await
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_set_permissions(ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>, session_id: &str, path: &str, mode: &str) -> Result<(), String> {
    let mgr = ssh_mgr.lock().await; let session = mgr.get_session(session_id)?; drop(mgr);
    ssh::session_set_permissions(&session, path, mode).await
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_check_space(ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>, session_id: &str, path: &str) -> Result<String, String> {
    let mgr = ssh_mgr.lock().await; let session = mgr.get_session(session_id)?; drop(mgr);
    ssh::session_check_space(&session, path).await
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_upload(ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>, app: crate::runtime::AppHandle, session_id: &str, remote_path: &str, data: Vec<u8>) -> Result<(), String> {
    let mgr = ssh_mgr.lock().await;
    mgr.upload(session_id, remote_path, &data, &app).await
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_upload_chunk(ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>, session_id: &str, remote_path: &str, data: Vec<u8>, offset: u64) -> Result<(), String> {
    // ponytail: release SshManager lock before I/O — uses cached SFTP session
    let session = { let mgr = ssh_mgr.lock().await; mgr.get_session(session_id)? };
    ssh::session_upload_chunk(&session, remote_path, &data, offset).await
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_sftp_reset(ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>, session_id: &str) -> Result<(), String> {
    let mgr = ssh_mgr.lock().await;
    mgr.sftp_reset(session_id);
    Ok(())
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_upload_files_batch(ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>, app: crate::runtime::AppHandle, session_id: &str, files: Vec<(String, Vec<u8>)>) -> Result<u32, String> {
    // ponytail: get session under lock, then release lock for all I/O
    let session = { let mgr = ssh_mgr.lock().await; mgr.get_session(session_id)? };
    let sftp = ssh::session_open_sftp(&session).await?;
    let semaphore = Arc::new(tokio::sync::Semaphore::new(3));
    let mut handles = vec![];
    for (remote_path, data) in files {
        let sftp = sftp.clone(); let sem = semaphore.clone(); let app = app.clone(); let sid = session_id.to_string();
        handles.push(tokio::spawn(async move {
            let _permit = sem.acquire().await.unwrap();
            use tokio::io::AsyncWriteExt;
            let mut file = sftp.create(&remote_path).await.map_err(|e| format!("Failed to create {}: {}", remote_path, e))?;
            file.write_all(&data).await.map_err(|e| format!("Write failed for {}: {}", remote_path, e))?;
            file.shutdown().await.map_err(|e| format!("Finalize failed for {}: {}", remote_path, e))?;
            let _ = app.emit("upload-file-done", serde_json::json!({"sessionId": sid, "remotePath": remote_path}));
            Ok::<(), String>(())
        }));
    }
    let mut success = 0u32;
    for h in handles {
        match h.await {
            Ok(Ok(())) => success += 1,
            Ok(Err(e)) => { let _ = app.emit("upload-file-error", serde_json::json!({"sessionId": session_id, "error": e})); }
            Err(e) => { let _ = app.emit("upload-file-error", serde_json::json!({"sessionId": session_id, "error": e.to_string()})); }
        }
    }
    Ok(success)
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_create_dirs_batch(ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>, session_id: &str, paths: Vec<String>) -> Result<(), String> {
    // ponytail: release lock before SSH exec
    let session = { let mgr = ssh_mgr.lock().await; mgr.get_session(session_id)? };
    if paths.is_empty() { return Ok(()); }
    let escaped: Vec<String> = paths.iter().map(|p| format!("'{}'", p.replace('\'', "'\\''"))).collect();
    let cmd = format!("mkdir -p -- {}", escaped.join(" "));
    let (_, stderr, exit_code) = ssh::session_exec_with_output(&session, &cmd, 30).await?;
    if exit_code != 0 { return Err(format!("mkdir -p failed: {}", stderr)); }
    Ok(())
}

// ponytail: execute arbitrary SSH command — used for tar extraction after batch upload
#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_exec(ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>, session_id: &str, command: &str) -> Result<(String, String, i32), String> {
    let session = { let mgr = ssh_mgr.lock().await; mgr.get_session(session_id)? };
    ssh::session_exec_with_output(&session, command, 60).await
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_download_file(ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>, app: crate::runtime::AppHandle, session_id: &str, url: &str, dest: &str) -> Result<(), String> {
    let mgr = ssh_mgr.lock().await;
    mgr.download_file(session_id, url, dest, &app).await
}

#[cfg(feature = "desktop")]
#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_download_to_local(ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>, app: crate::runtime::AppHandle, session_id: &str, remote_path: &str, file_name: &str) -> Result<String, String> {
    let mgr = ssh_mgr.lock().await; let session = mgr.get_session(session_id)?; drop(mgr);
    ssh::session_download_to_local(&session, remote_path, file_name, &app, session_id).await
}

#[cfg(feature = "desktop")]
#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_save_as_local(ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>, app: crate::runtime::AppHandle, session_id: &str, remote_path: &str, file_name: &str) -> Result<String, String> {
    use tauri_plugin_dialog::DialogExt;
    let (tx, rx) = tokio::sync::oneshot::channel::<Option<tauri_plugin_dialog::FilePath>>();
    let dialog = app.dialog().file();
    dialog.set_file_name(file_name).save_file(move |path| { let _ = tx.send(path); });
    let local_path = match rx.await.map_err(|_| "Dialog cancelled")? {
        Some(p) => p,
        None => return Err("Save cancelled".to_string()),
    };
    let local_str = local_path.to_string();
    // ponytail: grab session then release lock — don't hold global mutex during transfer
    let mgr = ssh_mgr.lock().await; let session = mgr.get_session(session_id)?; drop(mgr);
    // Create transfer control for pause/stop support
    let ctrl = Arc::new(ssh::TransferControl { paused: std::sync::atomic::AtomicBool::new(false), stopped: std::sync::atomic::AtomicBool::new(false) });
    { let mgr = ssh_mgr.lock().await; *mgr.transfer_ctrl.lock().unwrap() = Some(ctrl.clone()); }
    let result = ssh::session_stream_file_to_local(&session, remote_path, &local_str, &app, session_id, ctrl).await;
    { let mgr = ssh_mgr.lock().await; *mgr.transfer_ctrl.lock().unwrap() = None; }
    result?;
    Ok(local_str)
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_save_pause(ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>) -> Result<(), String> {
    let mgr = ssh_mgr.lock().await;
    if let Some(ctrl) = mgr.transfer_ctrl.lock().unwrap().as_ref() {
        ctrl.paused.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    Ok(())
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_save_resume(ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>) -> Result<(), String> {
    let mgr = ssh_mgr.lock().await;
    if let Some(ctrl) = mgr.transfer_ctrl.lock().unwrap().as_ref() {
        ctrl.paused.store(false, std::sync::atomic::Ordering::Relaxed);
    }
    Ok(())
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_save_stop(ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>) -> Result<(), String> {
    let mgr = ssh_mgr.lock().await;
    if let Some(ctrl) = mgr.transfer_ctrl.lock().unwrap().as_ref() {
        ctrl.stopped.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    Ok(())
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_compress(ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>, app: crate::runtime::AppHandle, session_id: &str, paths: Vec<String>, output: &str, format: &str) -> Result<(), String> {
    let mgr = ssh_mgr.lock().await;
    mgr.compress(session_id, &paths, output, format, &app).await
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_extract(ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>, app: crate::runtime::AppHandle, session_id: &str, archive_path: &str, dest_dir: &str) -> Result<(), String> {
    let mgr = ssh_mgr.lock().await;
    mgr.extract(session_id, archive_path, dest_dir, &app).await
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_reconnect(
    ssh_mgr: crate::runtime::State<'_, Arc<AsyncMutex<SshManager>>>,
    tunnel_mgr: crate::runtime::State<'_, Arc<AsyncMutex<TunnelManager>>>,
    app: crate::runtime::AppHandle,
    session_id: &str,
) -> Result<(), String> {
    // Close all tunnels for this session (old connection is being dropped)
    tunnel_mgr.lock().await.close_session_tunnels(session_id).await;
    // ponytail: reconnect modifies sessions map, needs mgr lock briefly for disconnect/connect
    let mgr = ssh_mgr.lock().await;
    mgr.reconnect(session_id, app).await
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn ssh_generate_keypair(algorithm: String, passphrase: Option<String>) -> Result<server::SshKeyPair, String> {
    let alg = algorithm;
    let pp = passphrase;
    tokio::task::spawn_blocking(move || server::generate_ssh_keypair(&alg, pp.as_deref()))
        .await
        .map_err(|e| format!("Task join error: {}", e))?
}

#[cfg(feature = "desktop")]
#[cfg_attr(feature = "desktop", tauri::command)]
pub async fn save_key_to_local(app: crate::runtime::AppHandle, content: &str, file_name: &str) -> Result<String, String> {
    use tauri_plugin_dialog::DialogExt;
    let (tx, rx) = tokio::sync::oneshot::channel::<Option<tauri_plugin_dialog::FilePath>>();
    let dialog = app.dialog().file();
    dialog.set_file_name(file_name).save_file(move |path| { let _ = tx.send(path); });
    let local_path = match rx.await.map_err(|_| "Dialog cancelled")? {
        Some(p) => p,
        None => return Err("Save cancelled".to_string()),
    };
    let local_str = local_path.to_string();
    std::fs::write(&local_str, content).map_err(|e| format!("Failed to write key: {}", e))?;
    #[cfg(unix)]
    { use std::os::unix::fs::PermissionsExt; let _ = std::fs::set_permissions(&local_str, std::fs::Permissions::from_mode(0o600)); }
    Ok(local_str)
}

#[cfg(test)]
mod saved_target_tests {
    use super::require_saved_target;
    use crate::config::{ConfigManager, Connection};
    use serde_json::json;

    fn fixture_db() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE connections (
                id TEXT PRIMARY KEY, name TEXT NOT NULL, host TEXT NOT NULL, port INTEGER NOT NULL,
                username TEXT NOT NULL, auth_type TEXT NOT NULL, key_path TEXT, password TEXT,
                passphrase TEXT, remember_me INTEGER NOT NULL, has_password INTEGER,
                has_passphrase INTEGER, auth_mode TEXT NOT NULL, sudo_password_mode TEXT NOT NULL,
                has_sudo_password INTEGER
            )",
        )
        .unwrap();
        let connection = Connection {
            id: "server".into(),
            name: "server".into(),
            host: "192.0.2.10".into(),
            port: 2222,
            username: "ops".into(),
            auth_type: "key".into(),
            key_path: Some("/home/ops/id_ed25519".into()),
            password: None,
            passphrase: None,
            sudo_password: None,
            remember_me: true,
            has_password: Some(false),
            has_passphrase: Some(true),
            auth_mode: "direct_root".into(),
            sudo_password_mode: "ask".into(),
            has_sudo_password: Some(false),
        };
        ConfigManager::save(&conn, &connection).unwrap();
        conn
    }

    #[test]
    fn stored_credentials_require_the_complete_saved_target_identity() {
        let conn = fixture_db();
        let request = json!({
            "host": "192.0.2.10",
            "port": 2222,
            "username": "ops",
            "keyPath": "/home/ops/id_ed25519",
            "authMode": "direct_root",
            "sudoPasswordMode": "ask"
        });
        require_saved_target(&conn, "server", &request).unwrap();

        let mut changed = request.clone();
        changed["host"] = json!("192.0.2.11");
        assert!(require_saved_target(&conn, "server", &changed).is_err());

        let mut changed = request.clone();
        changed["port"] = json!(22);
        assert!(require_saved_target(&conn, "server", &changed).is_err());

        let mut changed = request.clone();
        changed["username"] = json!("root");
        assert!(require_saved_target(&conn, "server", &changed).is_err());

        let mut changed = request.clone();
        changed["authMode"] = json!("sudo");
        assert!(require_saved_target(&conn, "server", &changed).is_err());

        let mut changed = request.clone();
        changed["sudoPasswordMode"] = json!("keyring");
        assert!(require_saved_target(&conn, "server", &changed).is_err());

        let mut changed = request.clone();
        changed["keyPath"] = json!("/home/ops/other_key");
        assert!(require_saved_target(&conn, "server", &changed).is_err());

        let mut changed = request;
        changed.as_object_mut().unwrap().remove("keyPath");
        assert!(require_saved_target(&conn, "server", &changed).is_err());
    }
}
