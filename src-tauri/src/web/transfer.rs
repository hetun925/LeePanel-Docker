//! Binary transfer endpoints.
//!
//! The Tauri commands transport file payloads as `Vec<u8>` inside JSON, which
//! is fine for IPC but wasteful in a browser. These endpoints carry raw bytes
//! for SFTP chunk upload, SFTP download, database backup download and uploaded
//! private keys.

use std::sync::Arc;

use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::json;
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

use crate::runtime::Manager;
use crate::ssh::SshManager;

use super::{auth, keys, AppState};

fn mutation_session(state: &AppState, headers: &HeaderMap) -> Result<auth::SessionRow, Response> {
    let session = auth::require_session(&state.auth, headers)?;
    auth::require_csrf(&session, headers)?;
    if !auth::origin_allowed(&state.allowed_origins, headers, state.trust_proxy) {
        return Err(auth::json_error(
            StatusCode::FORBIDDEN,
            "来源校验失败 / Origin not allowed",
        ));
    }
    Ok(session)
}

#[derive(Debug, Deserialize)]
pub struct UploadQuery {
    #[serde(alias = "sessionId")]
    pub session_id: String,
    #[serde(alias = "remotePath")]
    pub remote_path: String,
    #[serde(default)]
    pub offset: u64,
}

/// `POST /api/transfer/upload` — raw SFTP chunk upload.
pub async fn upload_chunk(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<UploadQuery>,
    body: Bytes,
) -> Response {
    let session = match mutation_session(&state, &headers) {
        Ok(session) => session,
        Err(response) => return response,
    };
    if query.session_id.trim().is_empty() || query.remote_path.trim().is_empty() {
        return auth::json_error(StatusCode::BAD_REQUEST, "missing sessionId/remotePath");
    }
    if !state
        .web_sessions
        .is_live_owned_by(&query.session_id, &session.token_hash)
    {
        return auth::json_error(
            StatusCode::FORBIDDEN,
            "无权访问该 SSH 会话 / Session not owned by current login",
        );
    }
    if body.len() > super::MAX_CHUNK_BYTES {
        return auth::json_error(StatusCode::PAYLOAD_TOO_LARGE, "chunk too large");
    }

    let ssh_session = {
        let manager = state.ctx.ssh_mgr.lock().await;
        match manager.get_session(&query.session_id) {
            Ok(session) => session,
            Err(error) => return auth::json_error(StatusCode::BAD_REQUEST, error),
        }
    };
    match crate::ssh::session_upload_chunk(&ssh_session, &query.remote_path, &body, query.offset)
        .await
    {
        Ok(()) => Json(json!({ "ok": true, "written": body.len() })).into_response(),
        Err(e) => auth::json_error(StatusCode::BAD_REQUEST, e),
    }
}

#[derive(Debug, Deserialize)]
pub struct DownloadQuery {
    #[serde(alias = "sessionId")]
    pub session_id: String,
    #[serde(alias = "remotePath")]
    pub remote_path: String,
    #[serde(alias = "fileName", default)]
    pub file_name: Option<String>,
}

fn file_name_of(path: &str) -> String {
    path.rsplit('/')
        .find(|part| !part.is_empty())
        .unwrap_or("download")
        .to_string()
}

fn content_disposition(file_name: &str) -> String {
    let ascii: String = file_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mut encoded = String::new();
    for byte in file_name.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(*byte as char);
        } else {
            encoded.push_str(&format!("%{:02X}", byte));
        }
    }
    format!(
        "attachment; filename=\"{}\"; filename*=UTF-8''{}",
        ascii.replace('"', "_"),
        encoded
    )
}

/// `GET /api/transfer/download` — stream a remote file without buffering it all.
pub async fn download_file(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<DownloadQuery>,
) -> Response {
    let auth_session = match auth::require_session(&state.auth, &headers) {
        Ok(session) => session,
        Err(response) => return response,
    };
    if !state
        .web_sessions
        .is_live_owned_by(&query.session_id, &auth_session.token_hash)
    {
        return auth::json_error(
            StatusCode::FORBIDDEN,
            "无权访问该 SSH 会话 / Session not owned by current login",
        );
    }
    let session = {
        let manager = state.ctx.ssh_mgr.lock().await;
        match manager.get_session(&query.session_id) {
            Ok(session) => session,
            Err(e) => return auth::json_error(StatusCode::BAD_REQUEST, e),
        }
    };

    let stat = crate::ssh::session_stat_file(&session, &query.remote_path)
        .await
        .unwrap_or_else(|_| json!({}));
    if stat.get("exists").and_then(|v| v.as_bool()) == Some(false) {
        return auth::json_error(StatusCode::NOT_FOUND, "远程文件不存在 / Remote file not found");
    }
    if stat.get("isDir").and_then(|v| v.as_bool()) == Some(true) {
        return auth::json_error(StatusCode::BAD_REQUEST, "不能下载目录 / Cannot download a directory");
    }
    let size = stat.get("size").and_then(|v| v.as_u64());

    let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(8);
    let remote_path = query.remote_path.to_string();
    tokio::spawn(async move {
        use tokio::io::AsyncReadExt;

        let sftp = match crate::ssh::session_open_sftp(&session).await {
            Ok(sftp) => sftp,
            Err(e) => {
                let _ = tx
                    .send(Err(std::io::Error::new(
                        std::io::ErrorKind::Other,
                        format!("SFTP open failed: {}", e),
                    )))
                    .await;
                return;
            }
        };
        let mut file = match sftp.open(&remote_path).await {
            Ok(file) => file,
            Err(e) => {
                let _ = tx
                    .send(Err(std::io::Error::new(
                        std::io::ErrorKind::Other,
                        format!("SFTP open failed: {}", e),
                    )))
                    .await;
                return;
            }
        };
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            match file.read(&mut buffer).await {
                Ok(0) => break,
                Ok(n) => {
                    if tx
                        .send(Ok(Bytes::copy_from_slice(&buffer[..n])))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                Err(e) => {
                    let _ = tx
                        .send(Err(std::io::Error::new(
                            std::io::ErrorKind::Other,
                            format!("SFTP read failed: {}", e),
                        )))
                        .await;
                    break;
                }
            }
        }
    });

    let file_name = query
        .file_name
        .as_deref()
        .filter(|value| !value.trim().is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| file_name_of(&query.remote_path));

    let mut response = Response::new(Body::from_stream(ReceiverStream::new(rx)));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    if let Ok(value) = HeaderValue::from_str(&content_disposition(&file_name)) {
        response.headers_mut().insert(header::CONTENT_DISPOSITION, value);
    }
    if let Some(size) = size {
        if let Ok(value) = HeaderValue::from_str(&size.to_string()) {
            response.headers_mut().insert(header::CONTENT_LENGTH, value);
        }
    }
    response
}

#[derive(Debug, Deserialize)]
pub struct DbBackupQuery {
    #[serde(alias = "sessionId")]
    pub session_id: String,
    #[serde(alias = "backupFilename")]
    pub backup_filename: String,
}

/// `GET /api/transfer/db-backup` — download a server-side database backup.
pub async fn download_db_backup(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<DbBackupQuery>,
) -> Response {
    let auth_session = match auth::require_session(&state.auth, &headers) {
        Ok(session) => session,
        Err(response) => return response,
    };
    if !state
        .web_sessions
        .is_live_owned_by(&query.session_id, &auth_session.token_hash)
    {
        return auth::json_error(
            StatusCode::FORBIDDEN,
            "无权访问该 SSH 会话 / Session not owned by current login",
        );
    }
    let result = crate::commands::server::server_download_db_backup(
        state.ctx.app.state::<Arc<tokio::sync::Mutex<SshManager>>>(),
        &query.session_id,
        &query.backup_filename,
    )
    .await;
    match result {
        Ok(bytes) => {
            let file_name = file_name_of(&query.backup_filename);
            let mut response = Response::new(Body::from(bytes));
            response.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/octet-stream"),
            );
            if let Ok(value) = HeaderValue::from_str(&content_disposition(&file_name)) {
                response.headers_mut().insert(header::CONTENT_DISPOSITION, value);
            }
            response
        }
        Err(e) => auth::json_error(StatusCode::BAD_REQUEST, e),
    }
}

#[derive(Debug, Deserialize)]
pub struct DbImportQuery {
    #[serde(alias = "sessionId")]
    pub session_id: String,
    #[serde(alias = "dbName")]
    pub db_name: String,
    #[serde(alias = "dbUser")]
    pub db_user: String,
    #[serde(alias = "fileName")]
    pub file_name: String,
}

/// `POST /api/transfer/db-import` — import a SQL dump uploaded as raw bytes.
///
/// The database password travels in `X-Db-Password` (or base64 in
/// `X-Db-Password-B64`), never in the URL, so it does not end up in proxy or
/// access logs.
pub async fn import_database(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<DbImportQuery>,
    body: Bytes,
) -> Response {
    let auth_session = match mutation_session(&state, &headers) {
        Ok(session) => session,
        Err(response) => return response,
    };
    if !state
        .web_sessions
        .is_live_owned_by(&query.session_id, &auth_session.token_hash)
    {
        return auth::json_error(
            StatusCode::FORBIDDEN,
            "无权访问该 SSH 会话 / Session not owned by current login",
        );
    }
    if body.is_empty() {
        return auth::json_error(StatusCode::BAD_REQUEST, "导入文件为空 / Empty SQL file");
    }
    let password = if let Some(encoded) = headers
        .get("x-db-password-b64")
        .and_then(|value| value.to_str().ok())
    {
        use base64::Engine;
        match base64::engine::general_purpose::STANDARD.decode(encoded.trim()) {
            Ok(bytes) => match String::from_utf8(bytes) {
                Ok(value) => value,
                Err(_) => {
                    return auth::json_error(
                        StatusCode::BAD_REQUEST,
                        "X-Db-Password-B64 不是有效的 UTF-8",
                    )
                }
            },
            Err(_) => {
                return auth::json_error(
                    StatusCode::BAD_REQUEST,
                    "X-Db-Password-B64 不是有效的 base64",
                )
            }
        }
    } else if let Some(value) = headers.get("x-db-password") {
        match value.to_str() {
            Ok(value) => value.to_string(),
            Err(_) => {
                return auth::json_error(
                    StatusCode::BAD_REQUEST,
                    "数据库密码包含非 ASCII 字符，请改用 X-Db-Password-B64",
                )
            }
        }
    } else {
        return auth::json_error(
            StatusCode::BAD_REQUEST,
            "缺少 X-Db-Password 头 / Missing X-Db-Password header",
        );
    };

    let result = crate::commands::server::server_import_database_from_file_bytes(
        state.ctx.app.state::<Arc<tokio::sync::Mutex<SshManager>>>(),
        &query.session_id,
        &query.db_name,
        &query.db_user,
        &password,
        &query.file_name,
        body.to_vec(),
    )
    .await;
    match result {
        Ok(message) => Json(json!({ "ok": true, "data": message })).into_response(),
        Err(e) => auth::json_error(StatusCode::BAD_REQUEST, e),
    }
}

#[derive(Debug, Deserialize)]
pub struct KeyQuery {
    #[serde(default)]
    pub name: Option<String>,
}

/// `POST /api/keys` — store an uploaded private key encrypted, return a ref.
pub async fn upload_key(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<KeyQuery>,
    body: Bytes,
) -> Response {
    if let Err(response) = mutation_session(&state, &headers) {
        return response;
    }
    if body.is_empty() || body.len() > super::MAX_KEY_BYTES {
        return auth::json_error(StatusCode::BAD_REQUEST, "私钥文件为空或过大 / Empty or oversized key");
    }
    // The same staging endpoint serves SSH private keys and SSL certificate
    // files picked via the dialog shim. Both are stored encrypted; only a value
    // later used as `ssh_connect.key_path` is materialized for russh.
    let content = match std::str::from_utf8(&body) {
        Ok(text) => text,
        Err(_) => {
            return auth::json_error(
                StatusCode::BAD_REQUEST,
                "所选文件必须是文本格式（PEM/OpenSSH 私钥或证书）/ File must be text",
            )
        }
    };
    if content.contains('\0') {
        return auth::json_error(
            StatusCode::BAD_REQUEST,
            "所选文件不是文本文件 / Not a text file",
        );
    }
    match keys::store_key(content) {
        Ok(reference) => Json(json!({
            "ok": true,
            "ref": reference,
            "name": query.name.unwrap_or_else(|| "key".into()),
        }))
        .into_response(),
        Err(e) => auth::json_error(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

/// `GET /api/keys/{id}` — return a stored key so the certificate file picker
/// shim can read it back as text.
pub async fn get_key(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Err(response) = auth::require_session(&state.auth, &headers).map(|_| ()) {
        return response;
    }
    if !keys::valid_id(&id) {
        return auth::json_error(StatusCode::BAD_REQUEST, "invalid key id");
    }
    match keys::load_key(&id) {
        Ok(Some(content)) => {
            let mut response = Response::new(Body::from(content));
            response.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            );
            response
        }
        Ok(None) => auth::json_error(StatusCode::NOT_FOUND, "key not found"),
        Err(e) => auth::json_error(StatusCode::BAD_REQUEST, e),
    }
}
