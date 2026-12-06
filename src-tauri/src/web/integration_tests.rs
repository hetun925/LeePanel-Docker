//! Real loopback SSH2 + HTTP/WebSocket + MCP end-to-end integration tests.
//!
//! Spins up:
//! 1. An ephemeral `russh::server` SSH2 server on `127.0.0.1:0` with a runtime-
//!    generated Ed25519 host key, runtime-generated password, stateful PTY
//!    interactive shell (tracking auth/PTY/shell/run_once counts and shell PID),
//!    and exec support for all seven MCP tools.
//! 2. The real Axum web router (`build_router`) on `127.0.0.1:0` backed by an
//!    isolated temporary SQLite database and credential vault.
//!
//! Zero production files, databases, keys, or remote hosts are ever touched.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use async_trait::async_trait;
use russh::server::{Auth as SshAuth, Handler as ServerHandler, Msg, Session as ServerSession};
use russh::{Channel, ChannelId, CryptoVec, Pty};
use russh_sftp::protocol::{FileAttributes, Handle as SftpHandle, OpenFlags, Status as SftpStatus, StatusCode};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex as AsyncMutex, Notify};

use crate::config::{ConfigManager, Connection};
use crate::db::KnownHostsManager;
use crate::runtime::AppHandle;
use crate::ssh::SshManager;
use crate::tunnel::TunnelManager;
use crate::web::{auth, build_router, mcp, sessions::WebSessionRegistry, AppState};
use crate::{HostKeyPending, TfaCodePending, WebContext};

struct FixtureMetrics {
    auth_count: AtomicUsize,
    pty_count: AtomicUsize,
    shell_count: AtomicUsize,
    run_once_count: AtomicUsize,
    restart_count: AtomicUsize,
    uptime_count: AtomicUsize,
    pause_next_auth: AtomicBool,
    auth_paused: Notify,
    resume_auth: Notify,
    // -2: normal fixture, -1: omit SSH exit-status, >=0: force that status.
    docker_exit_override: AtomicI32,
    next_shell_pid: AtomicUsize,
    sftp_files: StdMutex<HashMap<String, Vec<u8>>>,
}

impl FixtureMetrics {
    fn new() -> Self {
        Self {
            auth_count: AtomicUsize::new(0),
            pty_count: AtomicUsize::new(0),
            shell_count: AtomicUsize::new(0),
            run_once_count: AtomicUsize::new(0),
            restart_count: AtomicUsize::new(0),
            uptime_count: AtomicUsize::new(0),
            pause_next_auth: AtomicBool::new(false),
            auth_paused: Notify::new(),
            resume_auth: Notify::new(),
            docker_exit_override: AtomicI32::new(-2),
            next_shell_pid: AtomicUsize::new(1000),
            sftp_files: StdMutex::new(HashMap::new()),
        }
    }
}

struct FixtureSshHandler {
    expected_user: String,
    expected_password: String,
    metrics: Arc<FixtureMetrics>,
    shell_pid: usize,
    env_vars: HashMap<String, String>,
    line_buf: String,
    channels: HashMap<ChannelId, Channel<Msg>>,
    sftp_channels: std::collections::HashSet<ChannelId>,
}

/// In-memory backing store, but actual SFTP packets over the loopback SSH2
/// connection. APPEND deliberately ignores the client's offset as a real
/// server does, so this fixture detects regressions to append-based retries.
struct FixtureSftpHandler {
    metrics: Arc<FixtureMetrics>,
    handles: HashMap<String, (String, bool)>,
}

fn sftp_ok(id: u32) -> SftpStatus {
    SftpStatus { id, status_code: StatusCode::Ok, error_message: String::new(), language_tag: "en".into() }
}

impl russh_sftp::server::Handler for FixtureSftpHandler {
    type Error = StatusCode;

    fn unimplemented(&self) -> Self::Error { StatusCode::OpUnsupported }

    async fn open(&mut self, id: u32, filename: String, flags: OpenFlags, _attrs: FileAttributes) -> Result<SftpHandle, Self::Error> {
        let mut files = self.metrics.sftp_files.lock().unwrap();
        if !files.contains_key(&filename) && !flags.contains(OpenFlags::CREATE) {
            return Err(StatusCode::NoSuchFile);
        }
        let data = files.entry(filename.clone()).or_default();
        if flags.contains(OpenFlags::TRUNCATE) { data.clear(); }
        let handle = uuid::Uuid::new_v4().to_string();
        self.handles.insert(handle.clone(), (filename, flags.contains(OpenFlags::APPEND)));
        Ok(SftpHandle { id, handle })
    }

    async fn write(&mut self, id: u32, handle: String, offset: u64, data: Vec<u8>) -> Result<SftpStatus, Self::Error> {
        let (filename, append) = self.handles.get(&handle).ok_or(StatusCode::Failure)?;
        let mut files = self.metrics.sftp_files.lock().unwrap();
        let file = files.get_mut(filename).ok_or(StatusCode::NoSuchFile)?;
        let start = if *append { file.len() } else { usize::try_from(offset).map_err(|_| StatusCode::Failure)? };
        let end = start.checked_add(data.len()).filter(|end| *end <= 1024 * 1024).ok_or(StatusCode::Failure)?;
        if file.len() < end { file.resize(end, 0); }
        file[start..end].copy_from_slice(&data);
        Ok(sftp_ok(id))
    }

    async fn close(&mut self, id: u32, handle: String) -> Result<SftpStatus, Self::Error> {
        self.handles.remove(&handle).ok_or(StatusCode::Failure)?;
        Ok(sftp_ok(id))
    }
}

#[async_trait]
impl ServerHandler for FixtureSshHandler {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<SshAuth, Self::Error> {
        if user == self.expected_user && password == self.expected_password {
            self.metrics.auth_count.fetch_add(1, Ordering::SeqCst);
            if self.metrics.pause_next_auth.swap(false, Ordering::SeqCst) {
                self.metrics.auth_paused.notify_one();
                tokio::time::timeout(Duration::from_secs(10), self.metrics.resume_auth.notified())
                    .await.expect("fixture SSH authentication must be resumed");
            }
            Ok(SshAuth::Accept)
        } else {
            Ok(SshAuth::Reject {
                proceed_with_methods: None,
            })
        }
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        _session: &mut ServerSession,
    ) -> Result<bool, Self::Error> {
        self.channels.insert(channel.id(), channel);
        Ok(true)
    }

    async fn subsystem_request(&mut self, channel: ChannelId, name: &str, session: &mut ServerSession) -> Result<(), Self::Error> {
        if name == "sftp" {
            if let Some(stream) = self.channels.remove(&channel) {
                self.sftp_channels.insert(channel);
                session.channel_success(channel);
                russh_sftp::server::run(stream.into_stream(), FixtureSftpHandler {
                    metrics: self.metrics.clone(), handles: HashMap::new(),
                }).await;
            } else {
                session.channel_failure(channel);
            }
        } else {
            session.channel_failure(channel);
        }
        Ok(())
    }

    async fn pty_request(
        &mut self,
        channel: ChannelId,
        _term: &str,
        _col_width: u32,
        _row_height: u32,
        _pix_width: u32,
        _pix_height: u32,
        _modes: &[(Pty, u32)],
        session: &mut ServerSession,
    ) -> Result<(), Self::Error> {
        self.metrics.pty_count.fetch_add(1, Ordering::SeqCst);
        session.channel_success(channel);
        Ok(())
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut ServerSession,
    ) -> Result<(), Self::Error> {
        self.channels.remove(&channel);
        self.metrics.shell_count.fetch_add(1, Ordering::SeqCst);
        self.shell_pid = self.metrics.next_shell_pid.fetch_add(1, Ordering::SeqCst) + 1;
        session.channel_success(channel);
        let banner = format!("FIXTURE_SHELL_READY PID={}\r\n$ ", self.shell_pid);
        session.data(channel, CryptoVec::from(banner.into_bytes()));
        Ok(())
    }

    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut ServerSession,
    ) -> Result<(), Self::Error> {
        if self.sftp_channels.contains(&channel) { return Ok(()); }
        let text = String::from_utf8_lossy(data);
        for ch in text.chars() {
            if ch == '\r' || ch == '\n' {
                let raw_cmd = std::mem::take(&mut self.line_buf);
                // Strip any terminal CSI escape sequences (e.g. bracketed paste / focus / DA replies)
                let mut cmd = String::with_capacity(raw_cmd.len());
                let mut chars = raw_cmd.chars().peekable();
                while let Some(c) = chars.next() {
                    if c == '\x1b' {
                        if chars.peek() == Some(&'[') {
                            chars.next();
                            for esc in chars.by_ref() {
                                if ('@'..='~').contains(&esc) {
                                    break;
                                }
                            }
                        }
                        continue;
                    }
                    if !c.is_control() {
                        cmd.push(c);
                    }
                }
                let cmd = cmd.trim().to_string();
                if cmd.is_empty() {
                    session.data(channel, CryptoVec::from(b"\r\n$ ".to_vec()));
                    continue;
                }
                let mut reply = String::new();
                for part in cmd.split("&&") {
                    let p = part.trim();
                    if let Some(rest) = p.strip_prefix("export ") {
                        if let Some((k, v)) = rest.split_once('=') {
                            self.env_vars.insert(k.trim().to_string(), v.trim().to_string());
                        }
                    } else if p == "run_once" {
                        let count = self.metrics.run_once_count.fetch_add(1, Ordering::SeqCst) + 1;
                        reply.push_str(&format!("RUN_ONCE_COUNT={}\r\n", count));
                    } else if p == "show_state" {
                        let marker = self
                            .env_vars
                            .get("RELOAD_MARKER")
                            .cloned()
                            .unwrap_or_else(|| "NONE".to_string());
                        reply.push_str(&format!(
                            "STATE_PID={} STATE_MARKER={}\r\n",
                            self.shell_pid, marker
                        ));
                    } else if let Some(msg) = p.strip_prefix("echo ") {
                        reply.push_str(&format!("{}\r\n", msg));
                    } else {
                        reply.push_str(&format!("RAN:{}\r\n", p));
                    }
                }
                reply.push_str("$ ");
                session.data(channel, CryptoVec::from(reply.into_bytes()));
            } else {
                self.line_buf.push(ch);
            }
        }
        Ok(())
    }

    async fn exec_request(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut ServerSession,
    ) -> Result<(), Self::Error> {
        self.channels.remove(&channel);
        let cmd = String::from_utf8_lossy(data).trim().to_string();
        session.channel_success(channel);

        let forced_docker_exit = self.metrics.docker_exit_override.load(Ordering::SeqCst);
        if forced_docker_exit >= -1 && cmd.starts_with("docker ") {
            // Supply syntactically valid partial list output even on failure:
            // callers must check the SSH result rather than assume data = success.
            let partial = if cmd.starts_with("docker ps ") {
                "abc123|||web|||nginx:1|||Up|||running|||80/tcp|||2026-12-05\n"
            } else if cmd.starts_with("docker images ") {
                "abc123|||nginx|||1|||10MB|||2026-12-05\n"
            } else {
                "partial Docker output\n"
            };
            session.data(channel, CryptoVec::from(partial.as_bytes().to_vec()));
            if forced_docker_exit >= 0 {
                session.exit_status_request(channel, forced_docker_exit as u32);
            }
            session.eof(channel);
            session.close(channel);
            return Ok(());
        }

        let (stdout, stderr, exit_code): (String, String, u32) =
            if cmd.starts_with("uptime; free -m; df -h") {
                (
                    "up 10 days\nMem: 4096 total\npassword=STATUS_SECRET_SHOULD_REDACT\n/dev/sda1 20%\n"
                        .to_string(),
                    String::new(),
                    0,
                )
            } else if cmd == "uptime" {
                self.metrics.uptime_count.fetch_add(1, Ordering::SeqCst);
                // Produce > 40 KiB UTF-8 stdout + stderr + secret to test separate
                // budgets, truncation flags, and redaction end-to-end.
                let mut big = String::from("up 42 days\npassword=EXEC_SECRET_999\n");
                big.push_str(&"😀".repeat(11_000)); // 44 KiB UTF-8
                (
                    big,
                    "stderr diagnostic line\nBearer MCP_STDERR_SECRET_123\n".to_string(),
                    0,
                )
            } else if cmd == "id" {
                ("uid=1000(fixture)\n".to_string(), "minor warn\n".to_string(), 7)
            } else if cmd.starts_with("docker ps -a --format") {
                (
                    "abc123def456|||demo-nginx|||nginx:1.27|||Up 3 hours|||running|||80/tcp|||2026-11-30\n"
                        .to_string(),
                    String::new(),
                    0,
                )
            } else if cmd.starts_with("docker logs --tail ") {
                (
                    "nginx started ok\nAPI_KEY=DOCKER_LOG_SECRET\nrequest 200\n".to_string(),
                    "stderr notice\n".to_string(),
                    0,
                )
            } else if cmd.starts_with("docker restart ") {
                let count = self.metrics.restart_count.fetch_add(1, Ordering::SeqCst) + 1;
                (format!("restarted count={}\n", count), String::new(), 0)
            } else if cmd.starts_with("journalctl -n ") {
                (
                    concat!(
                        "Dec 01 kernel: ok\n-----BEGIN ",
                        "RSA ",
                        "PRIVATE KEY-----\nJOURNAL_PEM_SECRET\n-----END ",
                        "RSA ",
                        "PRIVATE KEY-----\nDec 01 systemd: ready\n"
                    )
                    .to_string(),
                    String::new(),
                    0,
                )
            } else {
                (String::new(), format!("unsupported fixture command: {}", cmd), 1)
            };

        if !stdout.is_empty() {
            session.data(channel, CryptoVec::from(stdout.into_bytes()));
        }
        if !stderr.is_empty() {
            session.extended_data(channel, 1, CryptoVec::from(stderr.into_bytes()));
        }
        session.exit_status_request(channel, exit_code);
        session.eof(channel);
        session.close(channel);
        Ok(())
    }
}

struct FixtureSshServer {
    port: u16,
    username: String,
    password: String,
    host_key_type: String,
    host_key_fingerprint: String,
    host_key_blob: String,
    metrics: Arc<FixtureMetrics>,
    _task: tokio::task::JoinHandle<()>,
}

async fn start_fixture_ssh_server() -> FixtureSshServer {
    use russh_keys::PublicKeyBase64;
    let key = russh_keys::key::KeyPair::generate_ed25519().expect("ed25519 key");
    let pubkey = key.clone_public_key().expect("public key");
    let host_key_type = pubkey.name().to_string();
    let host_key_fingerprint = pubkey.fingerprint();
    let host_key_blob = pubkey.public_key_base64();

    let mut cfg = russh::server::Config::default();
    cfg.auth_rejection_time = Duration::from_millis(20);
    cfg.keys.push(key);
    let config = Arc::new(cfg);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let username = "fixture".to_string();
    let password = format!("pw_{}", uuid::Uuid::new_v4());
    let metrics = Arc::new(FixtureMetrics::new());

    let u = username.clone();
    let p = password.clone();
    let m = metrics.clone();
    let task = tokio::spawn(async move {
        while let Ok((stream, _peer)) = listener.accept().await {
            let cfg = config.clone();
            let handler = FixtureSshHandler {
                expected_user: u.clone(),
                expected_password: p.clone(),
                metrics: m.clone(),
                shell_pid: 0,
                env_vars: HashMap::new(),
                line_buf: String::new(),
                channels: HashMap::new(),
                sftp_channels: std::collections::HashSet::new(),
            };
            tokio::spawn(async move {
                let _ = russh::server::run_stream(cfg, stream, handler).await;
            });
        }
    });

    FixtureSshServer {
        port,
        username,
        password,
        host_key_type,
        host_key_fingerprint,
        host_key_blob,
        metrics,
        _task: task,
    }
}

struct RunningWebServer {
    addr: SocketAddr,
    admin_password: String,
    state: Arc<AppState>,
    _data_dir: PathBuf,
    _task: tokio::task::JoinHandle<()>,
}

async fn start_web_server(static_dir: PathBuf) -> RunningWebServer {
    let data_dir = std::env::temp_dir().join(format!("leepanel-itest-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&data_dir).unwrap();
    let _ = crate::vault::init(&data_dir);
    mcp::init();

    let admin_password = format!("Adm!{}", uuid::Uuid::new_v4());
    let db = Arc::new(crate::db::init_db_at(&data_dir.join("data.db")).unwrap());
    let auth = auth::init_with_password(db.clone(), false, &admin_password).unwrap();
    let ssh_mgr = Arc::new(AsyncMutex::new(SshManager::new()));
    let tunnel_mgr = Arc::new(AsyncMutex::new(TunnelManager::new()));
    let host_key_pending: HostKeyPending = Arc::new(StdMutex::new(HashMap::new()));
    let tfa_code_pending: TfaCodePending = Arc::new(StdMutex::new(HashMap::new()));
    let app = AppHandle::new(
        db.clone(),
        ssh_mgr.clone(),
        tunnel_mgr.clone(),
        host_key_pending.clone(),
        tfa_code_pending.clone(),
    );
    let ctx = WebContext {
        db: db.clone(),
        ssh_mgr,
        tunnel_mgr,
        host_key_pending,
        tfa_code_pending,
        app,
        data_dir: data_dir.clone(),
    };
    super::ops::init(&ctx).unwrap();
    let web_sessions = Arc::new(WebSessionRegistry::new());
    let state = Arc::new(AppState {
        ctx,
        auth,
        web_sessions,
        allowed_origins: vec![],
        trust_proxy: false,
        static_dir,
    });
    let router = build_router(state.clone(), false);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    });

    RunningWebServer {
        addr,
        admin_password,
        state,
        _data_dir: data_dir,
        _task: task,
    }
}

struct HttpReply {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

async fn http_request(
    addr: SocketAddr,
    method: &str,
    path: &str,
    extra_headers: &[(&str, &str)],
    body: Option<&str>,
) -> HttpReply {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let payload = body.unwrap_or("");
    let mut req = format!(
        "{} {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nAccept-Encoding: identity\r\n",
        method, path, addr
    );
    for (k, v) in extra_headers {
        req.push_str(&format!("{}: {}\r\n", k, v));
    }
    if body.is_some() {
        req.push_str("Content-Type: application/json\r\n");
        req.push_str(&format!("Content-Length: {}\r\n", payload.len()));
    }
    req.push_str("\r\n");
    req.push_str(payload);
    stream.write_all(req.as_bytes()).await.unwrap();

    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.unwrap();
    let raw = String::from_utf8_lossy(&buf);
    let (head, rest) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    let mut lines = head.lines();
    let status_line = lines.next().unwrap_or("HTTP/1.1 500");
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(500);
    let mut headers = Vec::new();
    let mut chunked = false;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let kl = k.trim().to_ascii_lowercase();
            let vl = v.trim().to_string();
            if kl == "transfer-encoding" && vl.to_ascii_lowercase().contains("chunked") {
                chunked = true;
            }
            headers.push((kl, vl));
        }
    }
    let body = if chunked {
        decode_chunked(rest)
    } else {
        rest.to_string()
    };
    HttpReply {
        status,
        headers,
        body,
    }
}

fn decode_chunked(input: &str) -> String {
    let mut out = String::new();
    let mut rest = input;
    while let Some((size_hex, after)) = rest.split_once("\r\n") {
        let Ok(len) = usize::from_str_radix(size_hex.trim(), 16) else {
            break;
        };
        if len == 0 {
            break;
        }
        if after.len() < len {
            out.push_str(after);
            break;
        }
        out.push_str(&after[..len]);
        rest = after[len..].strip_prefix("\r\n").unwrap_or(&after[len..]);
    }
    out
}

async fn login_web(addr: SocketAddr, password: &str) -> (String, String) {
    let body = json!({ "password": password }).to_string();
    let reply = http_request(addr, "POST", "/api/auth/login", &[], Some(&body)).await;
    assert_eq!(reply.status, 200, "login failed: {}", reply.body);
    let cookie = reply
        .headers
        .iter()
        .find(|(k, _)| k == "set-cookie")
        .map(|(_, v)| v.split(';').next().unwrap().to_string())
        .expect("session cookie");
    let parsed: Value = serde_json::from_str(&reply.body).unwrap();
    let csrf = parsed["csrfToken"].as_str().unwrap().to_string();
    (cookie, csrf)
}

async fn upload_binary_chunk(addr: SocketAddr, cookie: &str, csrf: &str, sid: &str, offset: u64, bytes: &[u8]) -> u16 {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let head = format!(
        "POST /api/transfer/upload?sessionId={}&remotePath=%2Fupload.bin&offset={} HTTP/1.1\r\nHost: {}\r\nCookie: {}\r\nX-CSRF-Token: {}\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        sid, offset, addr, cookie, csrf, bytes.len(),
    );
    stream.write_all(head.as_bytes()).await.unwrap();
    stream.write_all(bytes).await.unwrap();
    let mut response = Vec::new();
    tokio::time::timeout(Duration::from_secs(15), stream.read_to_end(&mut response)).await.unwrap().unwrap();
    let response = String::from_utf8_lossy(&response);
    response.split_whitespace().nth(1).unwrap().parse().unwrap()
}

async fn invoke_web(
    addr: SocketAddr,
    cookie: &str,
    csrf: &str,
    command: &str,
    args: Value,
) -> (u16, Value) {
    let body = json!({ "command": command, "args": args }).to_string();
    let reply = http_request(
        addr,
        "POST",
        "/api/invoke",
        &[("Cookie", cookie), ("X-CSRF-Token", csrf)],
        Some(&body),
    )
    .await;
    let parsed: Value = serde_json::from_str(&reply.body).unwrap_or(json!({ "raw": reply.body }));
    (reply.status, parsed)
}

#[tokio::test]
async fn ops_admin_http_requires_session_csrf_origin_and_unique_fields() {
    let web = start_web_server(PathBuf::from("nonexistent")).await;
    let body = r#"{"command":"ops_set_enabled","args":{"enabled":true}}"#;
    assert_eq!(http_request(web.addr, "POST", "/api/invoke", &[], Some(body)).await.status, 401);
    let (cookie, csrf) = login_web(web.addr, &web.admin_password).await;
    assert_eq!(http_request(web.addr, "POST", "/api/invoke", &[("Cookie", &cookie)], Some(body)).await.status, 403);
    assert_eq!(http_request(web.addr, "POST", "/api/invoke", &[("Cookie", &cookie), ("X-CSRF-Token", &csrf), ("Origin", "https://untrusted.invalid")], Some(body)).await.status, 403);
    for invalid in [
        r#"{"command":"ops_overview","command":"ops_set_enabled","args":{"enabled":true}}"#,
        r#"{"command":"ops_set_enabled","args":{"enabled":false,"enabled":true}}"#,
        r#"{"command":"ops_set_enabled","args":{"enabled":true},"extra":true}"#,
    ] {
        let response = http_request(web.addr, "POST", "/api/invoke", &[("Cookie", &cookie), ("X-CSRF-Token", &csrf)], Some(invalid)).await;
        assert_eq!(response.status, 400, "Ambiguous input must fail before dispatch");
    }
    let (_, overview) = invoke_web(web.addr, &cookie, &csrf, "ops_overview", json!({})).await;
    assert_eq!(overview["data"]["enabled"], false);
    let (status, enabled) = invoke_web(web.addr, &cookie, &csrf, "ops_set_enabled", json!({"enabled":true})).await;
    assert_eq!(status, 200);
    assert_eq!(enabled["data"]["enabled"], true);
    web._task.abort();
}

#[tokio::test]
async fn ops_transport_requires_exact_port_and_pinned_key_before_authentication() {
    let ssh = start_fixture_ssh_server().await;
    let web = start_web_server(PathBuf::from("nonexistent")).await;
    let id = format!("ops-pins-{}", uuid::Uuid::new_v4());
    {
        let conn = web.state.ctx.db.lock().unwrap();
        let connection: Connection = serde_json::from_value(json!({
            "id":id,"name":"Pinned fixture","host":"127.0.0.1","port":ssh.port,
            "username":ssh.username,"auth_type":"password"
        })).unwrap();
        ConfigManager::save(&conn, &connection).unwrap();
        // Legacy host-only records and another port cannot authorize this endpoint.
        KnownHostsManager::insert(&conn, "127.0.0.1", &ssh.host_key_type, &ssh.host_key_fingerprint, &ssh.host_key_blob, 1).unwrap();
        KnownHostsManager::insert(&conn, "[127.0.0.1]:22", &ssh.host_key_type, &ssh.host_key_fingerprint, &ssh.host_key_blob, 1).unwrap();
    }
    crate::credentials::store_set(&id, crate::credentials::CredKind::Password, &ssh.password).unwrap();
    assert!(mcp::ops_identity(&web.state.ctx, &id).is_err());
    {
        let conn = web.state.ctx.db.lock().unwrap();
        KnownHostsManager::insert(&conn, &KnownHostsManager::endpoint("127.0.0.1", ssh.port), &ssh.host_key_type, "incorrect-pinned-fingerprint", "", 1).unwrap();
    }
    let wrong_identity = mcp::ops_identity(&web.state.ctx, &id).unwrap();
    assert!(mcp::ops_remote_exec_bound(&web.state.ctx, &id, "uptime", 5, &wrong_identity).await.is_err());
    assert_eq!(ssh.metrics.auth_count.load(Ordering::SeqCst), 0);
    {
        let conn = web.state.ctx.db.lock().unwrap();
        KnownHostsManager::insert(&conn, &KnownHostsManager::endpoint("127.0.0.1", ssh.port), &ssh.host_key_type, &ssh.host_key_fingerprint, &ssh.host_key_blob, 1).unwrap();
    }
    // A changed trust record also invalidates the previously captured identity.
    assert!(mcp::ops_remote_exec_bound(&web.state.ctx, &id, "uptime", 5, &wrong_identity).await.is_err());
    assert_eq!(ssh.metrics.auth_count.load(Ordering::SeqCst), 0);
    let identity = mcp::ops_identity(&web.state.ctx, &id).unwrap();
    let (_, _, code) = mcp::ops_remote_exec_bound(&web.state.ctx, &id, "uptime", 5, &identity).await.unwrap();
    assert_eq!(code, 0);
    assert_eq!(ssh.metrics.auth_count.load(Ordering::SeqCst), 1);
    web._task.abort();
    ssh._task.abort();
}

#[tokio::test]
async fn binary_http_sftp_upload_retry_preserves_offset_and_session_ownership() {
    let ssh = start_fixture_ssh_server().await;
    let web = start_web_server(PathBuf::from("nonexistent")).await;
    {
        let conn = web.state.ctx.db.lock().unwrap();
        KnownHostsManager::insert(&conn, &KnownHostsManager::endpoint("127.0.0.1", ssh.port), &ssh.host_key_type, &ssh.host_key_fingerprint, &ssh.host_key_blob, 1).unwrap();
    }
    let (cookie, csrf) = login_web(web.addr, &web.admin_password).await;
    let (other_cookie, other_csrf) = login_web(web.addr, &web.admin_password).await;
    let (status, connection) = invoke_web(web.addr, &cookie, &csrf, "ssh_connect", json!({
        "config": { "host": "127.0.0.1", "port": ssh.port, "username": ssh.username,
            "password": ssh.password, "authMode": "direct_root", "cols": 80, "rows": 24 }
    })).await;
    assert_eq!(status, 200, "{connection}");
    let sid = connection["data"].as_str().unwrap();
    let first = [0, 255, 128, 1];
    let second = [3, 0, 254, 127];
    let tail = [9, 8, 7];
    assert_eq!(upload_binary_chunk(web.addr, &cookie, &csrf, sid, 0, &first).await, 200);
    assert_eq!(upload_binary_chunk(web.addr, &cookie, &csrf, sid, 4, &second).await, 200);
    // A lost HTTP response makes the client repeat this exact chunk. The
    // actual SFTP server must observe offset=4 and overwrite, not append.
    assert_eq!(upload_binary_chunk(web.addr, &cookie, &csrf, sid, 4, &second).await, 200);
    assert_eq!(upload_binary_chunk(web.addr, &cookie, &csrf, sid, 8, &tail).await, 200);
    let expected = [first.as_slice(), second.as_slice(), tail.as_slice()].concat();
    assert_eq!(ssh.metrics.sftp_files.lock().unwrap().get("/upload.bin").unwrap(), &expected);
    assert_eq!(upload_binary_chunk(web.addr, &other_cookie, &other_csrf, sid, 0, b"wrong owner").await, 403);
    assert_eq!(upload_binary_chunk(web.addr, &cookie, "invalid-csrf", sid, 0, b"bad csrf").await, 403);
    assert_eq!(ssh.metrics.sftp_files.lock().unwrap().get("/upload.bin").unwrap(), &expected);
    let _ = invoke_web(web.addr, &cookie, &csrf, "ssh_disconnect", json!({"sessionId": sid})).await;
    web._task.abort();
    ssh._task.abort();
}

#[tokio::test]
async fn real_ssh_session_recovery_and_isolation_e2e() {
    let ssh = start_fixture_ssh_server().await;
    let web = start_web_server(PathBuf::from("nonexistent")).await;

    // Pre-trust loopback host key in known_hosts just as after first-contact TOFU.
    {
        let conn = web.state.ctx.db.lock().unwrap();
        KnownHostsManager::insert(
            &conn,
            &KnownHostsManager::endpoint("127.0.0.1", ssh.port),
            &ssh.host_key_type,
            &ssh.host_key_fingerprint,
            &ssh.host_key_blob,
            1,
        )
        .unwrap();
    }

    let (cookie_a, csrf_a) = login_web(web.addr, &web.admin_password).await;
    let (cookie_b, csrf_b) = login_web(web.addr, &web.admin_password).await;

    // 1. Connect real SSH2 session under Login A.
    let (status, connect_resp) = invoke_web(
        web.addr,
        &cookie_a,
        &csrf_a,
        "ssh_connect",
        json!({
            "config": {
                "configId": "srv-loopback",
                "name": "LoopbackSSH",
                "host": "127.0.0.1",
                "port": ssh.port,
                "username": ssh.username,
                "password": ssh.password,
                "cols": 80,
                "rows": 24,
                "authMode": "direct_root"
            }
        }),
    )
    .await;
    assert_eq!(status, 200, "ssh_connect failed: {}", connect_resp);
    let sid = connect_resp["data"].as_str().unwrap().to_string();
    // Wait for server-side PTY + shell_request handshake and initial shell banner
    // (russh queues request_pty/request_shell asynchronously on the channel).
    for _ in 0..40 {
        let (out, _) = web.state.ctx.app.recent_output_with_sequence(&sid);
        if out.contains("FIXTURE_SHELL_READY") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(ssh.metrics.auth_count.load(Ordering::SeqCst), 1);
    assert_eq!(ssh.metrics.pty_count.load(Ordering::SeqCst), 1);
    assert_eq!(ssh.metrics.shell_count.load(Ordering::SeqCst), 1);

    // 2. Execute command #1 in the live interactive shell (sets shell state + increments run_once).
    let (s_in, _) = invoke_web(
        web.addr,
        &cookie_a,
        &csrf_a,
        "ssh_input",
        json!({
            "sessionId": sid,
            "data": "export RELOAD_MARKER=SURVIVED_925 && run_once && show_state\r"
        }),
    )
    .await;
    assert_eq!(s_in, 200);

    // Wait for output to be captured into the backend replay buffer.
    let mut output_before = String::new();
    for _ in 0..40 {
        let (out, _seq) = web.state.ctx.app.recent_output_with_sequence(&sid);
        if out.contains("STATE_MARKER=SURVIVED_925") {
            output_before = out;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        output_before.contains("STATE_PID=1001 STATE_MARKER=SURVIVED_925"),
        "expected initial shell output, got: {}",
        output_before
    );
    assert_eq!(ssh.metrics.run_once_count.load(Ordering::SeqCst), 1);

    // 3. Simulate browser page reload under Login A: call ONLY `ssh_sessions_list`.
    let (s_list, list_resp) =
        invoke_web(web.addr, &cookie_a, &csrf_a, "ssh_sessions_list", json!({})).await;
    assert_eq!(s_list, 200);
    let list = list_resp["data"].as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["sessionId"], json!(sid));
    assert_eq!(list[0]["configId"], json!("srv-loopback"));
    assert!(list[0]["output"].as_str().unwrap().contains("SURVIVED_925"));
    assert!(list[0]["outputSequence"].as_u64().unwrap() >= 1);
    // Must never leak password/credentials in recovery descriptor.
    let serialized_list = list_resp.to_string();
    assert!(!serialized_list.contains(&ssh.password));
    // Must NOT have created a second SSH connection, PTY, shell, or re-run the command!
    assert_eq!(ssh.metrics.auth_count.load(Ordering::SeqCst), 1);
    assert_eq!(ssh.metrics.pty_count.load(Ordering::SeqCst), 1);
    assert_eq!(ssh.metrics.shell_count.load(Ordering::SeqCst), 1);
    assert_eq!(ssh.metrics.run_once_count.load(Ordering::SeqCst), 1);

    // 4. Execute command #2 on the recovered SAME shell -> proves same PID & env survived!
    let (s_in2, _) = invoke_web(
        web.addr,
        &cookie_a,
        &csrf_a,
        "ssh_input",
        json!({ "sessionId": sid, "data": "echo AFTER_RELOAD && show_state\r" }),
    )
    .await;
    assert_eq!(s_in2, 200);
    let mut output_after = String::new();
    for _ in 0..40 {
        let (out, _) = web.state.ctx.app.recent_output_with_sequence(&sid);
        if out.contains("AFTER_RELOAD") && out.matches("STATE_PID=1001 STATE_MARKER=SURVIVED_925").count() >= 2 {
            output_after = out;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        output_after.matches("STATE_PID=1001 STATE_MARKER=SURVIVED_925").count() >= 2,
        "recovered shell did not preserve PID/state: {}",
        output_after
    );

    // 5. Same-username Login B is strictly isolated: sees empty list & gets 403 on invoke/transfer.
    let (s_list_b, list_b) =
        invoke_web(web.addr, &cookie_b, &csrf_b, "ssh_sessions_list", json!({})).await;
    assert_eq!(s_list_b, 200);
    assert_eq!(list_b["data"], json!([]));

    let (s_hijack, _) = invoke_web(
        web.addr,
        &cookie_b,
        &csrf_b,
        "ssh_input",
        json!({ "sessionId": sid, "data": "echo HIJACK\r" }),
    )
    .await;
    assert_eq!(s_hijack, 403);

    let dl_hijack = http_request(
        web.addr,
        "GET",
        &format!("/api/transfer/download?sessionId={}&remotePath=/etc/hosts", sid),
        &[("Cookie", &cookie_b)],
        None,
    )
    .await;
    assert_eq!(dl_hijack.status, 403);

    // 6. Manual disconnect -> must NOT restore after reload!
    let (s_disc, _) = invoke_web(
        web.addr,
        &cookie_a,
        &csrf_a,
        "ssh_disconnect",
        json!({ "sessionId": sid }),
    )
    .await;
    assert_eq!(s_disc, 200);
    let (_, list_after_disc) =
        invoke_web(web.addr, &cookie_a, &csrf_a, "ssh_sessions_list", json!({})).await;
    assert_eq!(list_after_disc["data"], json!([]));

    // 7. Connect a second session under Login A, then logout -> session retired immediately!
    let (s_c2, c2_resp) = invoke_web(
        web.addr,
        &cookie_a,
        &csrf_a,
        "ssh_connect",
        json!({
            "config": {
                "configId": "srv-loopback",
                "name": "LoopbackSSH",
                "host": "127.0.0.1",
                "port": ssh.port,
                "username": ssh.username,
                "password": ssh.password,
                "cols": 80,
                "rows": 24,
                "authMode": "direct_root"
            }
        }),
    )
    .await;
    assert_eq!(s_c2, 200);
    let sid2 = c2_resp["data"].as_str().unwrap().to_string();
    let logout_reply = http_request(
        web.addr,
        "POST",
        "/api/auth/logout",
        &[("Cookie", &cookie_a), ("X-CSRF-Token", &csrf_a)],
        Some("{}"),
    )
    .await;
    assert_eq!(logout_reply.status, 200);
    assert!(web.state.ctx.ssh_mgr.lock().await.get_session(&sid2).is_err());

    let (s_after_logout, _) =
        invoke_web(web.addr, &cookie_a, &csrf_a, "ssh_sessions_list", json!({})).await;
    assert_eq!(s_after_logout, 401);
}

#[tokio::test]
async fn real_ssh_mcp_seven_tools_approval_truncation_redaction_e2e() {
    let ssh = start_fixture_ssh_server().await;
    let web = start_web_server(PathBuf::from("nonexistent")).await;

    // Trust loopback host key & save server connection with vaulted password.
    {
        let conn = web.state.ctx.db.lock().unwrap();
        KnownHostsManager::insert(
            &conn,
            &KnownHostsManager::endpoint("127.0.0.1", ssh.port),
            &ssh.host_key_type,
            &ssh.host_key_fingerprint,
            &ssh.host_key_blob,
            1,
        )
        .unwrap();
        ConfigManager::save(
            &conn,
            &Connection {
                id: "srv-mcp".to_string(),
                name: "McpFixture".to_string(),
                host: "127.0.0.1".to_string(),
                port: ssh.port,
                username: ssh.username.clone(),
                auth_type: "password".to_string(),
                key_path: None,
                password: None,
                passphrase: None,
                remember_me: true,
                has_password: Some(true),
                has_passphrase: Some(false),
                auth_mode: "direct_root".to_string(),
                sudo_password_mode: "ask".to_string(),
                sudo_password: None,
                has_sudo_password: Some(false),
            },
        )
        .unwrap();
    }
    crate::credentials::store_set("srv-mcp", crate::credentials::CredKind::Password, &ssh.password)
        .unwrap();

    let (cookie, csrf) = login_web(web.addr, &web.admin_password).await;

    // Create MCP token and authorize all 7 tools.
    let (s_tok, tok_resp) = invoke_web(
        web.addr,
        &cookie,
        &csrf,
        "ai_terminal_create_token",
        json!({ "name": "IntegrationClient" }),
    )
    .await;
    assert_eq!(s_tok, 200);
    let token_id = tok_resp["data"]["id"].as_str().unwrap().to_string();
    let raw_token = tok_resp["data"]["token"].as_str().unwrap().to_string();
    let bearer = format!("Bearer {}", raw_token);

    let (s_auth, _) = invoke_web(
        web.addr,
        &cookie,
        &csrf,
        "ai_terminal_authorizations_set",
        json!({
            "authorizations": [{
                "tokenId": token_id,
                "serverId": "srv-mcp",
                "serverName": "McpFixture",
                "host": "127.0.0.1",
                "username": ssh.username,
                "tools": [
                    "ssh_list_servers",
                    "ssh_get_status",
                    "ssh_exec",
                    "docker_list",
                    "docker_logs",
                    "docker_restart",
                    "system_logs"
                ],
                "commandPolicy": "approval-required",
                "requireApproval": true,
                "expiresAt": null
            }]
        }),
    )
    .await;
    assert_eq!(s_auth, 200);

    let call_mcp = |id: u32, name: &str, arguments: Value| {
        let addr = web.addr;
        let authz = bearer.clone();
        let name = name.to_string();
        async move {
            let body = json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "tools/call",
                "params": { "name": name, "arguments": arguments }
            })
            .to_string();
            let reply = http_request(
                addr,
                "POST",
                "/api/mcp",
                &[("Authorization", &authz)],
                Some(&body),
            )
            .await;
            let parsed: Value = serde_json::from_str(&reply.body).unwrap();
            (reply.status, parsed)
        }
    };

    // Tool 1: ssh_list_servers
    let (st1, r1) = call_mcp(1, "ssh_list_servers", json!({})).await;
    assert_eq!(st1, 200);
    assert_eq!(r1["result"]["isError"], json!(false));
    assert!(r1["result"]["content"][0]["text"].as_str().unwrap().contains("srv-mcp"));
    assert!(!r1.to_string().contains(&ssh.password));

    // Reject extra unknown argument on ssh_exec.
    let (st_extra, r_extra) = call_mcp(
        2,
        "ssh_exec",
        json!({ "serverId": "srv-mcp", "command": "uptime", "extraField": "bad" }),
    )
    .await;
    assert_eq!(st_extra, 200);
    assert_eq!(r_extra["result"]["isError"], json!(true));
    assert!(r_extra["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("unknown argument"));

    // Tool 2: ssh_get_status (redacts password line)
    let (st2, r2) = call_mcp(3, "ssh_get_status", json!({ "serverId": "srv-mcp" })).await;
    assert_eq!(st2, 200);
    assert_eq!(r2["result"]["isError"], json!(false));
    let txt2 = r2["result"]["content"][0]["text"].as_str().unwrap();
    assert!(txt2.contains("up 10 days"));
    assert!(!txt2.contains("STATUS_SECRET_SHOULD_REDACT"));

    // Tool 3: ssh_exec (requires approval -> approve -> executes with >40 KiB UTF-8 stdout + stderr + secrets -> replay blocked)
    let (st3a, r3a) = call_mcp(
        4,
        "ssh_exec",
        json!({ "serverId": "srv-mcp", "command": "uptime" }),
    )
    .await;
    assert_eq!(st3a, 200);
    let pending_json: Value =
        serde_json::from_str(r3a["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(pending_json["status"], json!("pending_approval"));
    let approval_id = pending_json["approvalId"].as_str().unwrap().to_string();

    let (s_app, _) = invoke_web(
        web.addr,
        &cookie,
        &csrf,
        "ai_terminal_approve",
        json!({ "id": approval_id }),
    )
    .await;
    assert_eq!(s_app, 200);

    let (st3b, r3b) = call_mcp(
        5,
        "ssh_exec",
        json!({ "serverId": "srv-mcp", "command": "uptime" }),
    )
    .await;
    assert_eq!(st3b, 200);
    assert_eq!(r3b["result"]["isError"], json!(false));
    let txt3b = r3b["result"]["content"][0]["text"].as_str().unwrap();
    assert!(txt3b.contains("stdout truncated"));
    assert!(txt3b.contains("stderr diagnostic line"));
    assert!(!txt3b.contains("EXEC_SECRET_999"));
    assert!(!txt3b.contains("MCP_STDERR_SECRET_123"));

    // Replay same call: MUST require a NEW approval!
    let (st3c, r3c) = call_mcp(
        6,
        "ssh_exec",
        json!({ "serverId": "srv-mcp", "command": "uptime" }),
    )
    .await;
    assert_eq!(st3c, 200);
    let replay_json: Value =
        serde_json::from_str(r3c["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(replay_json["status"], json!("pending_approval"));

    // Tool 4: docker_list
    let (st4, r4) = call_mcp(7, "docker_list", json!({ "serverId": "srv-mcp" })).await;
    assert_eq!(st4, 200);
    assert!(r4["result"]["content"][0]["text"].as_str().unwrap().contains("demo-nginx"));

    // Tool 5: docker_logs
    let (st5, r5) = call_mcp(
        8,
        "docker_logs",
        json!({ "serverId": "srv-mcp", "container": "demo-nginx", "tail": 50 }),
    )
    .await;
    assert_eq!(st5, 200);
    let txt5 = r5["result"]["content"][0]["text"].as_str().unwrap();
    assert!(txt5.contains("nginx started ok"));
    assert!(!txt5.contains("DOCKER_LOG_SECRET"));

    // Tool 6: docker_restart (requires approval -> approve -> restarts ONCE)
    let (st6a, r6a) = call_mcp(
        9,
        "docker_restart",
        json!({ "serverId": "srv-mcp", "container": "demo-nginx" }),
    )
    .await;
    assert_eq!(st6a, 200);
    let p6: Value =
        serde_json::from_str(r6a["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let app6 = p6["approvalId"].as_str().unwrap().to_string();
    let (s_app6, _) = invoke_web(
        web.addr,
        &cookie,
        &csrf,
        "ai_terminal_approve",
        json!({ "id": app6 }),
    )
    .await;
    assert_eq!(s_app6, 200);
    let (st6b, r6b) = call_mcp(
        10,
        "docker_restart",
        json!({ "serverId": "srv-mcp", "container": "demo-nginx" }),
    )
    .await;
    assert_eq!(st6b, 200);
    assert!(r6b["result"]["content"][0]["text"].as_str().unwrap().contains("restarted count=1"));
    assert_eq!(ssh.metrics.restart_count.load(Ordering::SeqCst), 1);

    // Tool 7: system_logs (PEM private key block redacted completely)
    let (st7, r7) = call_mcp(
        11,
        "system_logs",
        json!({ "serverId": "srv-mcp", "lines": 20 }),
    )
    .await;
    assert_eq!(st7, 200);
    let txt7 = r7["result"]["content"][0]["text"].as_str().unwrap();
    assert!(txt7.contains("systemd: ready"));
    assert!(!txt7.contains("JOURNAL_PEM_SECRET"));

    // Verify status() returns concise summaries only and ai_terminal_execution_get returns full detail.
    let (s_st, st_resp) = invoke_web(
        web.addr,
        &cookie,
        &csrf,
        "ai_terminal_status",
        json!({}),
    )
    .await;
    assert_eq!(s_st, 200);
    let execs = st_resp["data"]["executions"].as_array().unwrap();
    let uptime_exec = execs
        .iter()
        .find(|e| e["tool"] == "ssh_exec" && e["command"] == "uptime")
        .expect("uptime execution record");
    assert_eq!(uptime_exec["truncated"], json!(true));
    assert_eq!(uptime_exec["hasDetails"], json!(true));
    assert_eq!(uptime_exec["exitCode"], json!(0));
    assert!(uptime_exec.get("stdout").is_none());
    assert!(uptime_exec["result"].as_str().unwrap().chars().count() <= 512);

    let exec_id = uptime_exec["id"].as_str().unwrap();
    let (s_det, det_resp) = invoke_web(
        web.addr,
        &cookie,
        &csrf,
        "ai_terminal_execution_get",
        json!({ "id": exec_id }),
    )
    .await;
    assert_eq!(s_det, 200);
    assert_eq!(det_resp["data"]["id"], json!(exec_id));
    assert_eq!(det_resp["data"]["stdoutTruncated"], json!(true));
    assert_eq!(det_resp["data"]["stderrTruncated"], json!(false));
    assert!(det_resp["data"]["stderr"]
        .as_str()
        .unwrap()
        .contains("stderr diagnostic line"));
    assert!(!det_resp.to_string().contains("EXEC_SECRET_999"));
    assert!(!det_resp.to_string().contains("MCP_STDERR_SECRET_123"));

    // Tightening approval policy while SSH authentication is in flight must
    // stop the previously unapproved request before any remote exec occurs.
    for (policy, require_approval) in [("read-only", true), ("approval-required", false)] {
        let mut grant = json!({
            "authorizations": [{
                "tokenId": token_id, "serverId": "srv-mcp", "serverName": "McpFixture",
                "host": "127.0.0.1", "username": ssh.username, "tools": ["ssh_exec"],
                "commandPolicy": "read-only", "requireApproval": false, "expiresAt": null
            }]
        });
        let (granted, _) = invoke_web(web.addr, &cookie, &csrf, "ai_terminal_authorizations_set", grant.clone()).await;
        assert_eq!(granted, 200);
        let exec_count = ssh.metrics.uptime_count.load(Ordering::SeqCst);
        ssh.metrics.pause_next_auth.store(true, Ordering::SeqCst);
        let in_flight = tokio::spawn(call_mcp(20, "ssh_exec", json!({ "serverId": "srv-mcp", "command": "uptime" })));
        tokio::time::timeout(Duration::from_secs(5), ssh.metrics.auth_paused.notified())
            .await.expect("MCP request must reach paused SSH authentication");

        grant["authorizations"][0]["commandPolicy"] = json!(policy);
        grant["authorizations"][0]["requireApproval"] = json!(require_approval);
        let (updated, _) = invoke_web(web.addr, &cookie, &csrf, "ai_terminal_authorizations_set", grant).await;
        assert_eq!(updated, 200);
        ssh.metrics.resume_auth.notify_one();

        let (status, response) = tokio::time::timeout(Duration::from_secs(5), in_flight)
            .await.expect("MCP request must finish after SSH resumes").unwrap();
        assert_eq!(status, 200);
        assert_eq!(response["result"]["isError"], json!(true));
        assert!(response["result"]["content"][0]["text"].as_str().unwrap().contains("requires human approval"));
        assert_eq!(ssh.metrics.uptime_count.load(Ordering::SeqCst), exec_count,
            "a grant tightened during authentication must prevent remote command dispatch");

        let (_, retry) = call_mcp(21, "ssh_exec", json!({ "serverId": "srv-mcp", "command": "uptime" })).await;
        let pending: Value = serde_json::from_str(retry["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(pending["status"], json!("pending_approval"));
        assert_eq!(ssh.metrics.uptime_count.load(Ordering::SeqCst), exec_count);
    }

    // Revoke token -> subsequent MCP call must return 401.
    let (s_rev, _) = invoke_web(
        web.addr,
        &cookie,
        &csrf,
        "ai_terminal_revoke_token",
        json!({ "id": token_id }),
    )
    .await;
    assert_eq!(s_rev, 200);
    let (st_after_rev, _) = call_mcp(12, "ssh_list_servers", json!({})).await;
    assert_eq!(st_after_rev, 401);
}

/// Real headless Chrome browser reload acceptance test (opt-in via
/// `LEEPANEL_CHROME_E2E=1` so headless CI runners without Chrome stay green).
#[tokio::test]
async fn real_chrome_browser_reload_ssh_and_ai_terminal_e2e() {
    if std::env::var("LEEPANEL_CHROME_E2E").ok().as_deref() != Some("1") {
        return;
    }
    let script = std::env::var("LEEPANEL_CHROME_E2E_SCRIPT")
        .expect("LEEPANEL_CHROME_E2E_SCRIPT must point to the browser acceptance runner");
    let dist_dir = std::env::var("LEEPANEL_DIST_DIR")
        .map(PathBuf::from)
        .expect("LEEPANEL_DIST_DIR must point to compiled dist/");

    let ssh = start_fixture_ssh_server().await;
    let web = start_web_server(dist_dir).await;

    // Pre-trust loopback host key & save loopback server in SQLite/vault so
    // the browser clicks Connect directly from the sidebar.
    {
        let conn = web.state.ctx.db.lock().unwrap();
        KnownHostsManager::insert(
            &conn,
            &KnownHostsManager::endpoint("127.0.0.1", ssh.port),
            &ssh.host_key_type,
            &ssh.host_key_fingerprint,
            &ssh.host_key_blob,
            1,
        )
        .unwrap();
        ConfigManager::save(
            &conn,
            &Connection {
                id: "srv-browser".to_string(),
                name: "BrowserFixture".to_string(),
                host: "127.0.0.1".to_string(),
                port: ssh.port,
                username: ssh.username.clone(),
                auth_type: "password".to_string(),
                key_path: None,
                password: None,
                passphrase: None,
                remember_me: true,
                has_password: Some(true),
                has_passphrase: Some(false),
                auth_mode: "direct_root".to_string(),
                sudo_password_mode: "ask".to_string(),
                sudo_password: None,
                has_sudo_password: Some(false),
            },
        )
        .unwrap();
    }
    crate::credentials::store_set(
        "srv-browser",
        crate::credentials::CredKind::Password,
        &ssh.password,
    )
    .unwrap();

    // Seed one truncated MCP execution record so the browser also verifies AI
    // Terminal summary + lazy detail expansion/collapse end-to-end.
    let created_tok = mcp::create_token(&web.state.ctx, "BrowserMcp").unwrap();
    let tok_id = created_tok["id"].as_str().unwrap().to_string();
    let raw_tok = created_tok["token"].as_str().unwrap().to_string();
    mcp::set_authorizations(
        &web.state.ctx,
        json!([{
            "tokenId": tok_id,
            "serverId": "srv-browser",
            "serverName": "BrowserFixture",
            "host": "127.0.0.1",
            "username": ssh.username,
            "tools": ["ssh_exec", "ssh_list_servers"],
            "commandPolicy": "read-only",
            "requireApproval": false,
            "expiresAt": null
        }]),
    )
    .unwrap();
    let mcp_body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": "ssh_exec", "arguments": { "serverId": "srv-browser", "command": "uptime" } }
    })
    .to_string();
    let mcp_reply = http_request(
        web.addr,
        "POST",
        "/api/mcp",
        &[("Authorization", &format!("Bearer {}", raw_tok))],
        Some(&mcp_body),
    )
    .await;
    assert_eq!(mcp_reply.status, 200);

    // Run real headless Chrome CDP script against http://127.0.0.1:<port>/
    let output = tokio::process::Command::new("node")
        .arg(&script)
        .env("LEEPANEL_BASE_URL", format!("http://{}", web.addr))
        .env("LEEPANEL_ADMIN_PASSWORD", &web.admin_password)
        .output()
        .await
        .expect("run node browser E2E script");

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "Browser E2E failed (exit {:?}):\nSTDOUT:\n{}\nSTDERR:\n{}",
        output.status.code(),
        stdout,
        stderr
    );
    println!("{}", stdout);

    // Authoritative server-side SSH2 counters prove real reload did NOT open a
    // second interactive SSH session, PTY, or re-run the pre-reload command!
    // (1 connection from the seeded MCP ssh_exec + 1 interactive browser SSH session)
    assert_eq!(
        ssh.metrics.auth_count.load(Ordering::SeqCst),
        2,
        "expected exactly 1 MCP auth + 1 browser SSH auth (no reconnect on reload)"
    );
    assert_eq!(
        ssh.metrics.pty_count.load(Ordering::SeqCst),
        2,
        "expected exactly 1 MCP PTY + 1 browser PTY (no extra PTY on reload)"
    );
    assert_eq!(
        ssh.metrics.shell_count.load(Ordering::SeqCst),
        2,
        "expected exactly 1 MCP shell + 1 browser shell (no extra shell on reload)"
    );
    assert_eq!(
        ssh.metrics.run_once_count.load(Ordering::SeqCst),
        1,
        "browser reload must never re-execute the prior command"
    );
}

#[tokio::test]
async fn real_ssh_docker_rejects_missing_status_and_failed_partial_output() {
    let ssh = start_fixture_ssh_server().await;
    let web = start_web_server(PathBuf::from("nonexistent")).await;
    {
        let conn = web.state.ctx.db.lock().unwrap();
        KnownHostsManager::insert(&conn, &KnownHostsManager::endpoint("127.0.0.1", ssh.port), &ssh.host_key_type,
            &ssh.host_key_fingerprint, &ssh.host_key_blob, 1).unwrap();
    }
    let (cookie, csrf) = login_web(web.addr, &web.admin_password).await;
    let (status, connected) = invoke_web(web.addr, &cookie, &csrf, "ssh_connect", json!({
        "config": { "configId": "srv-docker-status", "name": "Docker fixture",
            "host": "127.0.0.1", "port": ssh.port, "username": ssh.username,
            "password": ssh.password, "cols": 80, "rows": 24, "authMode": "direct_root" }
    })).await;
    assert_eq!(status, 200, "{connected}");
    let sid = connected["data"].as_str().unwrap();
    let calls = [
        ("server_docker_container_list", json!({})),
        ("server_docker_image_list", json!({})),
        ("server_docker_container_action", json!({"containerId":"web", "action":"restart"})),
        ("server_docker_container_remove", json!({"containerId":"web", "force":false})),
        ("server_docker_container_logs", json!({"containerId":"web", "lines":10})),
        ("server_docker_image_remove", json!({"imageId":"nginx:1"})),
        ("server_docker_container_commit", json!({"containerId":"web", "imageName":"app:1",
            "message":"", "mode":"direct", "exportCmd":"", "exportExpose":""})),
        ("server_docker_image_pull", json!({"imageName":"nginx:1"})),
        ("server_docker_image_load", json!({"filePath":"/tmp/fixture.tar"})),
        ("server_docker_image_run", json!({"imageName":"nginx:1", "runArgs":"-d"})),
    ];
    for forced in [-1, 7, 0] {
        ssh.metrics.docker_exit_override.store(forced, Ordering::SeqCst);
        for (command, original_args) in &calls {
            let mut args = original_args.clone();
            args["sessionId"] = json!(sid);
            let (status, result) = invoke_web(web.addr, &cookie, &csrf, command, args).await;
            if forced == 0 {
                assert_eq!(status, 200, "{command}: {result}");
            } else {
                assert_eq!(status, 400, "{command} must reject exit {forced}: {result}");
                let error = result["error"].as_str().unwrap();
                assert!(error.contains(if forced < 0 { "outcome is unknown" } else { "exit 7" }), "{command}: {error}");
            }
        }
        for command in ["server_docker_container_batch_action", "server_docker_container_batch_remove"] {
            let (status, result) = invoke_web(web.addr, &cookie, &csrf, command,
                json!({"sessionId":sid, "containerIds":["web"], "action":"restart", "force":false})).await;
            assert_eq!(status, 200, "{command}: {result}");
            assert_eq!(result["data"][0]["ok"], json!(forced == 0), "{command}: {result}");
        }
    }
    invoke_web(web.addr, &cookie, &csrf, "ssh_disconnect", json!({"sessionId":sid})).await;
    ssh._task.abort();
    web._task.abort();
}
