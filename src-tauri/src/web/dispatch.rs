//! Generated command dispatcher: maps the original Tauri command surface
//! onto JSON HTTP calls. Do not edit by hand; regenerate with
//! tools/gen_web_dispatch.js when commands change.

#![allow(clippy::too_many_arguments)]

use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use tokio::sync::Mutex as AsyncMutex;

use crate::commands;
use crate::config::{Connection, Favorite, Settings};
use crate::runtime::Manager;
use crate::ssh::SshManager;
use crate::tunnel::TunnelManager;
use crate::{ssl_cert, DbPool, HostKeyPending, WebContext};

use super::mcp;

fn take<T: DeserializeOwned>(map: &Map<String, Value>, key: &str) -> Result<T, String> {
    let camel = camel_case(key);
    let value = map.get(key).or_else(|| map.get(&camel)).cloned();
    match value {
        Some(value) if !value.is_null() => serde_json::from_value(value)
            .map_err(|e| format!("invalid argument `{}`: {}", camel, e)),
        _ => Err(format!("missing argument: {}", camel)),
    }
}

fn take_opt<T: DeserializeOwned>(map: &Map<String, Value>, key: &str) -> Result<Option<T>, String> {
    let camel = camel_case(key);
    match map.get(key).or_else(|| map.get(&camel)).cloned() {
        None | Some(Value::Null) => Ok(None),
        Some(value) => serde_json::from_value(value)
            .map(Some)
            .map_err(|e| format!("invalid argument `{}`: {}", camel, e)),
    }
}

fn camel_case(key: &str) -> String {
    let mut out = String::with_capacity(key.len());
    let mut upper = false;
    for ch in key.chars() {
        if ch == '_' { upper = true; }
        else if upper { out.extend(ch.to_uppercase()); upper = false; }
        else { out.push(ch); }
    }
    out
}

pub async fn dispatch(ctx: &WebContext, command: &str, args: Value) -> Result<Value, String> {
    let map = args.as_object().cloned().unwrap_or_default();
    let _ = &map;
    match command {
        "audit_list" => {
            let arg0: i64 = take(&map, "limit")?;
            let result = commands::audit::audit_list(ctx.app.state::<DbPool>(), arg0);
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "audit_clear" => {
            let result = commands::audit::audit_clear(ctx.app.state::<DbPool>());
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "audit_count" => {
            let result = commands::audit::audit_count(ctx.app.state::<DbPool>());
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "clear_proxy_env" => {
            let result = commands::config::clear_proxy_env();
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "config_list" => {
            let result = commands::config::config_list(ctx.app.state::<DbPool>());
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "config_save" => {
            let arg0: Connection = take(&map, "connection")?;
            let result = commands::config::config_save(ctx.app.state::<DbPool>(), arg0);
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "config_delete" => {
            let arg0: String = take(&map, "id")?;
            let result = commands::config::config_delete(ctx.app.state::<DbPool>(), &arg0);
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "config_save_credentials" => {
            let arg0: String = take(&map, "id")?;
            let arg1: String = take(&map, "username")?;
            let arg2: String = take(&map, "auth_type")?;
            let arg3: Option<String> = take_opt(&map, "key_path")?;
            let arg4: Option<String> = take_opt(&map, "password")?;
            let arg5: Option<String> = take_opt(&map, "passphrase")?;
            let arg6: bool = take(&map, "remember_me")?;
            let result = commands::config::config_save_credentials(ctx.app.state::<DbPool>(), arg0, arg1, arg2, arg3, arg4, arg5, arg6);
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "settings_load" => {
            let result = commands::config::settings_load(ctx.app.state::<DbPool>());
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "settings_save" => {
            let arg0: Settings = take(&map, "settings")?;
            let result = commands::config::settings_save(ctx.app.state::<DbPool>(), arg0);
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "favorites_list" => {
            let result = commands::config::favorites_list(ctx.app.state::<DbPool>());
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "favorites_add" => {
            let arg0: Favorite = take(&map, "favorite")?;
            let result = commands::config::favorites_add(ctx.app.state::<DbPool>(), arg0);
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "favorites_remove" => {
            let arg0: String = take(&map, "path")?;
            let result = commands::config::favorites_remove(ctx.app.state::<DbPool>(), &arg0);
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "known_hosts_list" => {
            let result = commands::config::known_hosts_list(ctx.app.state::<DbPool>());
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "known_hosts_delete" => {
            let arg0: String = take(&map, "host")?;
            let arg1: String = take(&map, "key_type")?;
            let result = commands::config::known_hosts_delete(ctx.app.state::<DbPool>(), arg0, arg1);
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "known_hosts_add" => {
            let arg0: String = take(&map, "host")?;
            let arg1: String = take(&map, "key_type")?;
            let arg2: String = take(&map, "fingerprint")?;
            let result = commands::config::known_hosts_add(ctx.app.state::<DbPool>(), arg0, arg1, arg2);
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "known_hosts_import_from_ssh" => {
            let result = commands::config::known_hosts_import_from_ssh(ctx.app.state::<DbPool>());
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "get_data_dir" => {
            let result = commands::config::get_data_dir();
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "credential_set" => {
            let arg0: String = take(&map, "config_id")?;
            let arg1: String = take(&map, "kind")?;
            let arg2: String = take(&map, "secret")?;
            let result = commands::credentials::credential_set(arg0, arg1, arg2);
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "credential_get" => {
            let arg0: String = take(&map, "config_id")?;
            let arg1: String = take(&map, "kind")?;
            let result = commands::credentials::credential_get(arg0, arg1);
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "credential_delete" => {
            let arg0: String = take(&map, "config_id")?;
            let result = commands::credentials::credential_delete(arg0);
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "credential_delete_single" => {
            let arg0: String = take(&map, "config_id")?;
            let arg1: String = take(&map, "kind")?;
            let result = commands::credentials::credential_delete_single(arg0, arg1);
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "credential_available" => {
            let result = commands::credentials::credential_available();
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "credential_migration_count" => {
            let result = commands::credentials::credential_migration_count(ctx.app.state::<crate::DbPool>());
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "fb_favorites_list" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::fb::fb_favorites_list(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<DbPool>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "fb_favorites_add" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "path")?;
            let result = commands::fb::fb_favorites_add(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<DbPool>(), &arg0, &arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "fb_favorites_remove" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "path")?;
            let result = commands::fb::fb_favorites_remove(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<DbPool>(), &arg0, &arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "fb_cache_get" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "path")?;
            let result = commands::fb::fb_cache_get(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<DbPool>(), &arg0, &arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "fb_cache_put" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "path")?;
            let arg2: String = take(&map, "data")?;
            let arg3: u32 = take(&map, "file_count")?;
            let result = commands::fb::fb_cache_put(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<DbPool>(), &arg0, &arg1, &arg2, arg3).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "fb_cache_touch" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "path")?;
            let result = commands::fb::fb_cache_touch(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<DbPool>(), &arg0, &arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "fb_cache_clear_all" => {
            let result = commands::fb::fb_cache_clear_all(ctx.app.state::<DbPool>()).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "fb_cache_count" => {
            let result = commands::fb::fb_cache_count(ctx.app.state::<DbPool>()).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ui_state_get" => {
            let arg0: String = take(&map, "key")?;
            if arg0.starts_with("mcp.") {
                return Err("MCP state is managed by dedicated ai_terminal_* endpoints".to_string());
            }
            let result = commands::fb::ui_state_get(ctx.app.state::<DbPool>(), &arg0);
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ui_state_set" => {
            let arg0: String = take(&map, "key")?;
            let arg1: String = take(&map, "value")?;
            if arg0.starts_with("mcp.") {
                return Err("MCP state is managed by dedicated ai_terminal_* endpoints".to_string());
            }
            let result = commands::fb::ui_state_set(ctx.app.state::<DbPool>(), &arg0, &arg1);
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "port_list" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::port::port_list(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "port_query" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: u16 = take(&map, "port")?;
            let result = commands::port::port_query(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "port_kill" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: i32 = take(&map, "pid")?;
            let arg2: bool = take(&map, "force")?;
            let result = commands::port::port_kill(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<DbPool>(), &arg0, arg1, arg2).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_get_system_info" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server::server_get_system_info(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_get_service_statuses" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server::server_get_service_statuses(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_get_service_info" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "service")?;
            let result = commands::server::server_get_service_info(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_service_action" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "service")?;
            let arg2: String = take(&map, "action")?;
            let result = commands::server::server_service_action(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<DbPool>(), &arg0, &arg1, &arg2).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_read_remote_file" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "path")?;
            let result = commands::server::server_read_remote_file(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_write_remote_file" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "path")?;
            let arg2: String = take(&map, "content")?;
            let result = commands::server::server_write_remote_file(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1, &arg2).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_get_log_lines" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "path")?;
            let arg2: u32 = take(&map, "lines")?;
            let result = commands::server::server_get_log_lines(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1, arg2).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_test_nginx_config" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server::server_test_nginx_config(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_list_nginx_vhosts" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server::server_list_nginx_vhosts(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_find_mysql_service" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server::server_find_mysql_service(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_find_php_service" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server::server_find_php_service(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_find_php_fpm_config" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server::server_find_php_fpm_config(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_mysql_processes" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server::server_mysql_processes(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_mysql_query" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "query")?;
            let result = commands::server::server_mysql_query(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_list_databases" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server::server_list_databases(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_mysql_create_database" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "db_name")?;
            let arg2: String = take(&map, "db_user")?;
            let arg3: String = take(&map, "db_pass")?;
            let arg4: String = take(&map, "charset")?;
            let arg5: String = take(&map, "access_type")?;
            let arg6: String = take(&map, "allowed_ip")?;
            let result = commands::server::server_mysql_create_database(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1, &arg2, &arg3, &arg4, &arg5, &arg6).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_mysql_delete_database" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "db_name")?;
            let arg2: String = take(&map, "db_user")?;
            let result = commands::server::server_mysql_delete_database(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1, &arg2).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_mysql_clear_database" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "db_name")?;
            let result = commands::server::server_mysql_clear_database(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_mysql_change_db_access" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "db_name")?;
            let arg2: String = take(&map, "db_user")?;
            let arg3: String = take(&map, "db_pass")?;
            let arg4: String = take(&map, "access_type")?;
            let arg5: String = take(&map, "allowed_ip")?;
            let result = commands::server::server_mysql_change_db_access(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1, &arg2, &arg3, &arg4, &arg5).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_change_mysql_root_password" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "new_password")?;
            let result = commands::server::server_change_mysql_root_password(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_change_db_user_password" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "db_user")?;
            let arg2: String = take(&map, "new_password")?;
            let arg3: String = take(&map, "access_type")?;
            let arg4: String = take(&map, "allowed_ip")?;
            let result = commands::server::server_change_db_user_password(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1, &arg2, &arg3, &arg4).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_save_db_remark" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "db_name")?;
            let arg2: String = take(&map, "remark")?;
            let result = commands::server::server_save_db_remark(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1, &arg2).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_get_db_remarks" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server::server_get_db_remarks(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_save_db_credentials" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "db_name")?;
            let arg2: String = take(&map, "db_user")?;
            let arg3: String = take(&map, "password")?;
            let arg4: String = take(&map, "access_type")?;
            let arg5: String = take(&map, "allowed_ip")?;
            let result = commands::server::server_save_db_credentials(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1, &arg2, &arg3, &arg4, &arg5).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_get_db_credentials" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server::server_get_db_credentials(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_get_db_credential" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "db_name")?;
            let result = commands::server::server_get_db_credential(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_update_db_credential_password" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "db_name")?;
            let arg2: String = take(&map, "password")?;
            let result = commands::server::server_update_db_credential_password(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1, &arg2).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_backup_database" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "db_name")?;
            let arg2: String = take(&map, "db_user")?;
            let arg3: String = take(&map, "db_password")?;
            let result = commands::server::server_backup_database(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1, &arg2, &arg3).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_list_db_backups" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "db_name")?;
            let result = commands::server::server_list_db_backups(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_delete_db_backup" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "backup_filename")?;
            let result = commands::server::server_delete_db_backup(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_download_db_backup" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "backup_filename")?;
            let result = commands::server::server_download_db_backup(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_import_database_from_file" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "db_name")?;
            let arg2: String = take(&map, "db_user")?;
            let arg3: String = take(&map, "db_password")?;
            let arg4: String = take(&map, "sql_content")?;
            let result = commands::server::server_import_database_from_file(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1, &arg2, &arg3, &arg4).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_import_database_from_file_bytes" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "db_name")?;
            let arg2: String = take(&map, "db_user")?;
            let arg3: String = take(&map, "db_password")?;
            let arg4: String = take(&map, "file_name")?;
            let arg5: Vec<u8> = take(&map, "file_bytes")?;
            let result = commands::server::server_import_database_from_file_bytes(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1, &arg2, &arg3, &arg4, arg5).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_import_database_from_backup" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "db_name")?;
            let arg2: String = take(&map, "db_user")?;
            let arg3: String = take(&map, "db_password")?;
            let arg4: String = take(&map, "backup_filename")?;
            let result = commands::server::server_import_database_from_backup(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1, &arg2, &arg3, &arg4).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_redis_check_status" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server::server_redis_check_status(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_redis_get_version" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server::server_redis_get_version(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_redis_dbsize_all" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server::server_redis_dbsize_all(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_redis_scan_keys" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: u8 = take(&map, "db_index")?;
            let arg2: String = take(&map, "pattern")?;
            let arg3: String = take(&map, "search_type")?;
            let arg4: usize = take(&map, "cursor")?;
            let arg5: usize = take(&map, "count")?;
            let result = commands::server::server_redis_scan_keys(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, arg1, &arg2, &arg3, arg4, arg5).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_redis_set_key" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: u8 = take(&map, "db_index")?;
            let arg2: String = take(&map, "key")?;
            let arg3: String = take(&map, "value")?;
            let arg4: Option<i64> = take_opt(&map, "ttl")?;
            let result = commands::server::server_redis_set_key(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, arg1, &arg2, &arg3, arg4).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_redis_del_key" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: u8 = take(&map, "db_index")?;
            let arg2: Vec<String> = take(&map, "keys")?;
            let result = commands::server::server_redis_del_key(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, arg1, arg2).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_redis_flushdb" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: u8 = take(&map, "db_index")?;
            let result = commands::server::server_redis_flushdb(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_redis_save_backup" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server::server_redis_save_backup(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_redis_list_backups" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server::server_redis_list_backups(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_list_sites" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server_ops::server_list_sites(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<DbPool>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_create_site" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "domain")?;
            let arg2: String = take(&map, "root")?;
            let arg3: String = take(&map, "php_version")?;
            let arg4: String = take(&map, "running_dir")?;
            let arg5: bool = take(&map, "open_basedir")?;
            let arg6: bool = take(&map, "use_ssl")?;
            let arg7: bool = take(&map, "create_db")?;
            let arg8: String = take(&map, "db_name")?;
            let arg9: String = take(&map, "db_user")?;
            let arg10: String = take(&map, "db_pass")?;
            let result = commands::server_ops::server_create_site(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.clone(), &arg0, &arg1, &arg2, &arg3, &arg4, arg5, arg6, arg7, &arg8, &arg9, &arg10).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_toggle_site" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "config_path")?;
            let arg2: String = take(&map, "domain")?;
            let arg3: bool = take(&map, "enable")?;
            let result = commands::server_ops::server_toggle_site(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<DbPool>(), &arg0, &arg1, &arg2, arg3).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_delete_site" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "domain")?;
            let arg2: bool = take(&map, "remove_files")?;
            let result = commands::server_ops::server_delete_site(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<DbPool>(), &arg0, &arg1, arg2).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_update_site" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "old_domain")?;
            let arg2: String = take(&map, "new_domains")?;
            let arg3: String = take(&map, "new_root")?;
            let arg4: String = take(&map, "new_php_version")?;
            let arg5: String = take(&map, "index_files")?;
            let arg6: String = take(&map, "rewrite_rules")?;
            let arg7: String = take(&map, "config_path")?;
            let arg8: String = take(&map, "running_dir")?;
            let arg9: bool = take(&map, "open_basedir")?;
            let result = commands::server_ops::server_update_site(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1, &arg2, &arg3, &arg4, &arg5, &arg6, &arg7, &arg8, arg9).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_update_site_full" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "old_domain")?;
            let arg2: String = take(&map, "new_domains")?;
            let arg3: String = take(&map, "new_root")?;
            let arg4: String = take(&map, "new_php_version")?;
            let arg5: String = take(&map, "index_files")?;
            let arg6: String = take(&map, "rewrite_rules")?;
            let arg7: String = take(&map, "config_path")?;
            let arg8: String = take(&map, "running_dir")?;
            let arg9: bool = take(&map, "open_basedir")?;
            let arg10: bool = take(&map, "hotlink_enabled")?;
            let arg11: String = take(&map, "hotlink_extensions")?;
            let arg12: String = take(&map, "hotlink_allowed_domains")?;
            let arg13: String = take(&map, "hotlink_response")?;
            let arg14: bool = take(&map, "hotlink_allow_empty_referer")?;
            let arg15: bool = take(&map, "proxy_enabled")?;
            let arg16: String = take(&map, "proxy_path")?;
            let arg17: String = take(&map, "proxy_target")?;
            let arg18: bool = take(&map, "proxy_websocket")?;
            let arg19: bool = take(&map, "proxy_preserve_host")?;
            let result = commands::server_ops::server_update_site_full(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1, &arg2, &arg3, &arg4, &arg5, &arg6, &arg7, &arg8, arg9, arg10, &arg11, &arg12, &arg13, arg14, arg15, &arg16, &arg17, arg18, arg19).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_save_site_config" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "config_path")?;
            let arg2: String = take(&map, "config_content")?;
            let result = commands::server_ops::server_save_site_config(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1, &arg2).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_set_hotlink_protection" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "config_path")?;
            let arg2: bool = take(&map, "enabled")?;
            let arg3: String = take(&map, "extensions")?;
            let arg4: String = take(&map, "allowed_domains")?;
            let arg5: String = take(&map, "response_code")?;
            let arg6: bool = take(&map, "allow_empty_referer")?;
            let result = commands::server_ops::server_set_hotlink_protection(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1, arg2, &arg3, &arg4, &arg5, arg6).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_set_reverse_proxy" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "config_path")?;
            let arg2: bool = take(&map, "enabled")?;
            let arg3: String = take(&map, "proxy_path")?;
            let arg4: String = take(&map, "proxy_target")?;
            let arg5: bool = take(&map, "websocket")?;
            let arg6: bool = take(&map, "preserve_host")?;
            let result = commands::server_ops::server_set_reverse_proxy(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1, arg2, &arg3, &arg4, arg5, arg6).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_list_php_versions" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server_ops::server_list_php_versions(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_list_subdirs" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "path")?;
            let result = commands::server_ops::server_list_subdirs(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_setup_ssl" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "domain")?;
            let result = commands::server_ops::server_setup_ssl(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.clone(), &arg0, &arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_get_monitor_data" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server_ops::server_get_monitor_data(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_firewall_list" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server_ops::server_firewall_list(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_firewall_add" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "port")?;
            let arg2: String = take(&map, "protocol")?;
            let arg3: String = take(&map, "action")?;
            let arg4: Option<String> = take_opt(&map, "source")?;
            let result = commands::server_ops::server_firewall_add(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<DbPool>(), &arg0, &arg1, &arg2, &arg3, arg4.as_deref()).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_firewall_remove" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "port")?;
            let arg2: String = take(&map, "protocol")?;
            let arg3: String = take(&map, "action")?;
            let arg4: Option<String> = take_opt(&map, "source")?;
            let result = commands::server_ops::server_firewall_remove(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<DbPool>(), &arg0, &arg1, &arg2, &arg3, arg4.as_deref()).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_firewall_toggle" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: bool = take(&map, "enable")?;
            let result = commands::server_ops::server_firewall_toggle(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<DbPool>(), &arg0, arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_get_software_list" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server_ops::server_get_software_list(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_get_available_php_versions" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server_ops::server_get_available_php_versions(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_get_available_mysql_versions" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server_ops::server_get_available_mysql_versions(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_get_removable_sources" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server_ops::server_get_removable_sources(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_remove_sources" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: Vec<String> = take(&map, "source_names")?;
            let result = commands::server_ops::server_remove_sources(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_clean_and_update_sources" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server_ops::server_clean_and_update_sources(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.clone(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_add_source" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "name")?;
            let arg2: String = take(&map, "url")?;
            let arg3: Option<String> = take_opt(&map, "gpg_key")?;
            let arg4: Option<bool> = take_opt(&map, "allow_unsigned")?;
            let result = commands::server_ops::server_add_source(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1, &arg2, arg3.as_deref(), arg4).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_software_action" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "software")?;
            let arg2: String = take(&map, "action")?;
            let arg3: String = take(&map, "options")?;
            let arg4: String = take(&map, "display_name")?;
            let result = commands::server_ops::server_software_action(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<DbPool>(), ctx.app.clone(), &arg0, &arg1, &arg2, &arg3, &arg4).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_reboot" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: bool = take(&map, "force")?;
            let result = commands::server_ops::server_reboot(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<DbPool>(), &arg0, arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_get_uptime" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server_ops::server_get_uptime(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_deploy_pubkey" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "pubkey")?;
            let result = commands::server_ops::server_deploy_pubkey(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_get_ssh_auth_mode" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server_ops::server_get_ssh_auth_mode(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_set_ssh_auth_mode" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: bool = take(&map, "password_enabled")?;
            let arg2: bool = take(&map, "pubkey_enabled")?;
            let result = commands::server_ops::server_set_ssh_auth_mode(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, arg1, arg2).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_get_bbr_status" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server_ops::server_get_bbr_status(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_set_bbr_status" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: bool = take(&map, "enable")?;
            let result = commands::server_ops::server_set_bbr_status(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_get_gateway_ports_status" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server_ops::server_get_gateway_ports_status(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_set_gateway_ports" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: bool = take(&map, "enable")?;
            let result = commands::server_ops::server_set_gateway_ports(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_get_site_logs" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "domain")?;
            let result = commands::server_ops::server_get_site_logs(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_read_site_log" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "log_path")?;
            let arg2: usize = take(&map, "lines")?;
            let arg3: Option<String> = take_opt(&map, "date_from")?;
            let arg4: Option<String> = take_opt(&map, "date_to")?;
            let result = commands::server_ops::server_read_site_log(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1, arg2, arg3.as_deref(), arg4.as_deref()).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_check_docker" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server_ops::server_check_docker(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_install_docker" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: bool = take(&map, "use_mirror")?;
            let result = commands::server_ops::server_install_docker(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.clone(), &arg0, arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_uninstall_docker" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server_ops::server_uninstall_docker(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.clone(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_docker_container_list" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server_ops::server_docker_container_list(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_docker_container_action" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "container_id")?;
            let arg2: String = take(&map, "action")?;
            let result = commands::server_ops::server_docker_container_action(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<DbPool>(), &arg0, &arg1, &arg2).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_docker_container_remove" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "container_id")?;
            let arg2: bool = take(&map, "force")?;
            let result = commands::server_ops::server_docker_container_remove(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<DbPool>(), &arg0, &arg1, arg2).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_docker_container_batch_action" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: Vec<String> = take(&map, "container_ids")?;
            let arg2: String = take(&map, "action")?;
            let result = commands::server_ops::server_docker_container_batch_action(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, arg1, &arg2).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_docker_container_batch_remove" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: Vec<String> = take(&map, "container_ids")?;
            let arg2: bool = take(&map, "force")?;
            let result = commands::server_ops::server_docker_container_batch_remove(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, arg1, arg2).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_docker_container_logs" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "container_id")?;
            let arg2: usize = take(&map, "lines")?;
            let result = commands::server_ops::server_docker_container_logs(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1, arg2).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_docker_container_commit" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "container_id")?;
            let arg2: String = take(&map, "image_name")?;
            let arg3: String = take(&map, "message")?;
            let arg4: String = take(&map, "mode")?;
            let arg5: String = take(&map, "export_cmd")?;
            let arg6: String = take(&map, "export_expose")?;
            let result = commands::server_ops::server_docker_container_commit(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.clone(), &arg0, &arg1, &arg2, &arg3, &arg4, &arg5, &arg6).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_docker_image_list" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server_ops::server_docker_image_list(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_docker_image_pull" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "image_name")?;
            let result = commands::server_ops::server_docker_image_pull(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.clone(), &arg0, &arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_docker_image_remove" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "image_id")?;
            let result = commands::server_ops::server_docker_image_remove(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<DbPool>(), &arg0, &arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_docker_image_load" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "file_path")?;
            let result = commands::server_ops::server_docker_image_load(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.clone(), &arg0, &arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_docker_image_run" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "image_name")?;
            let arg2: String = take(&map, "run_args")?;
            let result = commands::server_ops::server_docker_image_run(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.clone(), &arg0, &arg1, &arg2).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_docker_get_mirror_config" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server_ops::server_docker_get_mirror_config(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_docker_set_mirror_config" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: Vec<String> = take(&map, "mirrors")?;
            let result = commands::server_ops::server_docker_set_mirror_config(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_cache_invalidate" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: Vec<String> = take(&map, "keys")?;
            let result = commands::server_ops::server_cache_invalidate(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "custom_software_list" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server_ops::custom_software_list(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<DbPool>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "custom_software_add" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "package_name")?;
            let arg2: String = take(&map, "display_name")?;
            let arg3: String = take(&map, "category")?;
            let result = commands::server_ops::custom_software_add(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<DbPool>(), &arg0, &arg1, &arg2, &arg3).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "custom_software_remove" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "package_name")?;
            let result = commands::server_ops::custom_software_remove(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<DbPool>(), &arg0, &arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "custom_software_action" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "package_name")?;
            let arg2: String = take(&map, "action")?;
            let arg3: String = take(&map, "display_name")?;
            let result = commands::server_ops::custom_software_action(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<DbPool>(), ctx.app.clone(), &arg0, &arg1, &arg2, &arg3).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_check_installation" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::server_ops::server_check_installation(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_confirm_host_key" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: bool = take(&map, "trusted")?;
            let result = commands::ssh::ssh_confirm_host_key(ctx.app.state::<HostKeyPending>(), arg0, arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_connect" => {
            let mut config: Value = take(&map, "config")?;
            crate::web::keys::resolve_config_key_path(ctx, &mut config)?;
            let result = commands::ssh::ssh_connect(ctx.app.state(), ctx.app.clone(), config).await?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_submit_tfa_code" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "code")?;
            let result = commands::ssh::ssh_submit_tfa_code(ctx.app.state::<crate::TfaCodePending>(), arg0, arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_cancel_tfa_code" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::ssh::ssh_cancel_tfa_code(ctx.app.state::<crate::TfaCodePending>(), arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_set_sudo_password" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "password")?;
            let arg2: Option<String> = take_opt(&map, "config_id")?;
            let arg3: bool = take(&map, "remember")?;
            let result = commands::ssh::ssh_set_sudo_password(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), arg0, arg1, arg2, arg3).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_generate_sudoers" => {
            let arg0: String = take(&map, "username")?;
            let result = commands::ssh::ssh_generate_sudoers(arg0);
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_input" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "data")?;
            let result = commands::ssh::ssh_input(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_resize" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: u32 = take(&map, "cols")?;
            let arg2: u32 = take(&map, "rows")?;
            let result = commands::ssh::ssh_resize(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, arg1, arg2).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_disconnect" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::ssh::ssh_disconnect(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<Arc<AsyncMutex<TunnelManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_get_cwd" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::ssh::ssh_get_cwd(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_list_dir" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "path")?;
            let result = commands::ssh::ssh_list_dir(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_stat_file" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "path")?;
            let result = commands::ssh::ssh_stat_file(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_read_file" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "path")?;
            let result = commands::ssh::ssh_read_file(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_write_file" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "path")?;
            let arg2: String = take(&map, "content")?;
            let result = commands::ssh::ssh_write_file(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1, &arg2).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_delete_file" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "path")?;
            let arg2: bool = take(&map, "is_dir")?;
            let result = commands::ssh::ssh_delete_file(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1, arg2).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_delete_files_batch" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: Vec<String> = take(&map, "paths")?;
            let arg2: bool = take(&map, "is_dir")?;
            let result = commands::ssh::ssh_delete_files_batch(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, arg1, arg2).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_create_dir" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "path")?;
            let result = commands::ssh::ssh_create_dir(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_rename_file" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "old_path")?;
            let arg2: String = take(&map, "new_path")?;
            let result = commands::ssh::ssh_rename_file(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1, &arg2).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_rename_files_batch" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: Vec<(String, String)> = take(&map, "renames")?;
            let result = commands::ssh::ssh_rename_files_batch(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_copy_files_batch" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: Vec<String> = take(&map, "sources")?;
            let arg2: String = take(&map, "dest_dir")?;
            let arg3: bool = take(&map, "is_move")?;
            let result = commands::ssh::ssh_copy_files_batch(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, arg1, &arg2, arg3).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_set_permissions_batch" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: Vec<String> = take(&map, "paths")?;
            let arg2: String = take(&map, "mode")?;
            let result = commands::ssh::ssh_set_permissions_batch(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, arg1, &arg2).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_copy_file" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "src")?;
            let arg2: String = take(&map, "dst")?;
            let result = commands::ssh::ssh_copy_file(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.clone(), &arg0, &arg1, &arg2).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_copy_dir" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "src")?;
            let arg2: String = take(&map, "dst")?;
            let result = commands::ssh::ssh_copy_dir(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.clone(), &arg0, &arg1, &arg2).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_set_permissions" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "path")?;
            let arg2: String = take(&map, "mode")?;
            let result = commands::ssh::ssh_set_permissions(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1, &arg2).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_check_space" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "path")?;
            let result = commands::ssh::ssh_check_space(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_upload" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "remote_path")?;
            let arg2: Vec<u8> = take(&map, "data")?;
            let result = commands::ssh::ssh_upload(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.clone(), &arg0, &arg1, arg2).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_upload_chunk" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "remote_path")?;
            let arg2: Vec<u8> = take(&map, "data")?;
            let arg3: u64 = take(&map, "offset")?;
            let result = commands::ssh::ssh_upload_chunk(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1, arg2, arg3).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_sftp_reset" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::ssh::ssh_sftp_reset(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_upload_files_batch" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: Vec<(String, Vec<u8>)> = take(&map, "files")?;
            let result = commands::ssh::ssh_upload_files_batch(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.clone(), &arg0, arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_create_dirs_batch" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: Vec<String> = take(&map, "paths")?;
            let result = commands::ssh::ssh_create_dirs_batch(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_exec" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "command")?;
            let result = commands::ssh::ssh_exec(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_download_file" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "url")?;
            let arg2: String = take(&map, "dest")?;
            let result = commands::ssh::ssh_download_file(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.clone(), &arg0, &arg1, &arg2).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_download_to_local" => {
            // Desktop-only: saves through the OS "Save as" dialog. In the web
            // build the browser shim downloads via /api/transfer/download.
            Err("ssh_download_to_local 仅在桌面版可用，Web 版请使用浏览器下载".into())
        }
        "ssh_save_pause" => {
            let result = commands::ssh::ssh_save_pause(ctx.app.state::<Arc<AsyncMutex<SshManager>>>()).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_save_resume" => {
            let result = commands::ssh::ssh_save_resume(ctx.app.state::<Arc<AsyncMutex<SshManager>>>()).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_save_stop" => {
            let result = commands::ssh::ssh_save_stop(ctx.app.state::<Arc<AsyncMutex<SshManager>>>()).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_compress" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: Vec<String> = take(&map, "paths")?;
            let arg2: String = take(&map, "output")?;
            let arg3: String = take(&map, "format")?;
            let result = commands::ssh::ssh_compress(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.clone(), &arg0, arg1, &arg2, &arg3).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_extract" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "archive_path")?;
            let arg2: String = take(&map, "dest_dir")?;
            let result = commands::ssh::ssh_extract(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.clone(), &arg0, &arg1, &arg2).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_reconnect" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::ssh::ssh_reconnect(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<Arc<AsyncMutex<TunnelManager>>>(), ctx.app.clone(), &arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ssh_generate_keypair" => {
            let arg0: String = take(&map, "algorithm")?;
            let arg1: Option<String> = take_opt(&map, "passphrase")?;
            let result = commands::ssh::ssh_generate_keypair(arg0, arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_ssl_site_infos" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: Vec<ssl_cert::SslTarget> = take(&map, "targets")?;
            let result = commands::ssl::server_ssl_site_infos(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_ssl_precheck" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "domain")?;
            let arg2: String = take(&map, "cert_pem")?;
            let arg3: String = take(&map, "key_pem")?;
            let arg4: Option<String> = take_opt(&map, "chain_pem")?;
            let arg5: Vec<String> = take(&map, "site_domains")?;
            let result = commands::ssl::server_ssl_precheck(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), &arg0, &arg1, &arg2, &arg3, arg4, arg5).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_ssl_install_custom" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "domain")?;
            let arg2: String = take(&map, "config_path")?;
            let arg3: String = take(&map, "cert_pem")?;
            let arg4: String = take(&map, "key_pem")?;
            let arg5: Option<String> = take_opt(&map, "chain_pem")?;
            let arg6: bool = take(&map, "stop_letsencrypt")?;
            let arg7: Vec<String> = take(&map, "site_domains")?;
            let result = commands::ssl::server_ssl_install_custom(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<DbPool>(), ctx.app.clone(), &arg0, &arg1, &arg2, &arg3, &arg4, arg5, arg6, arg7).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_ssl_generate_self_signed" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "domain")?;
            let arg2: String = take(&map, "config_path")?;
            let arg3: u32 = take(&map, "days")?;
            let arg4: Vec<String> = take(&map, "site_domains")?;
            let result = commands::ssl::server_ssl_generate_self_signed(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<DbPool>(), ctx.app.clone(), &arg0, &arg1, &arg2, arg3, arg4).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "server_ssl_remove_custom" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "domain")?;
            let arg2: String = take(&map, "config_path")?;
            let result = commands::ssl::server_ssl_remove_custom(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<DbPool>(), ctx.app.clone(), &arg0, &arg1, &arg2).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "tfa_get_status" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::tfa::tfa_get_status(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "tfa_install" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::tfa::tfa_install(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<DbPool>(), arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "tfa_configure" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::tfa::tfa_configure(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<DbPool>(), arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "tfa_enroll" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::tfa::tfa_enroll(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<DbPool>(), arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "tfa_read_secret" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::tfa::tfa_read_secret(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "tfa_disable" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::tfa::tfa_disable(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<DbPool>(), arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "tunnel_create" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "tunnel_type")?;
            let arg2: String = take(&map, "local_host")?;
            let arg3: u16 = take(&map, "local_port")?;
            let arg4: String = take(&map, "remote_host")?;
            let arg5: u16 = take(&map, "remote_port")?;
            let arg6: String = take(&map, "note")?;
            let result = commands::tunnel::tunnel_create(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<Arc<AsyncMutex<TunnelManager>>>(), ctx.app.state::<DbPool>(), ctx.app.clone(), arg0, arg1, arg2, arg3, arg4, arg5, arg6).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "tunnel_close" => {
            let arg0: String = take(&map, "tunnel_id")?;
            let result = commands::tunnel::tunnel_close(ctx.app.state::<Arc<AsyncMutex<TunnelManager>>>(), ctx.app.state::<DbPool>(), arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "tunnel_close_batch" => {
            let arg0: Vec<String> = take(&map, "ids")?;
            let result = commands::tunnel::tunnel_close_batch(ctx.app.state::<Arc<AsyncMutex<TunnelManager>>>(), ctx.app.state::<DbPool>(), arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "tunnel_delete" => {
            let arg0: String = take(&map, "tunnel_id")?;
            let result = commands::tunnel::tunnel_delete(ctx.app.state::<Arc<AsyncMutex<TunnelManager>>>(), ctx.app.state::<DbPool>(), arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "tunnel_delete_batch" => {
            let arg0: Vec<String> = take(&map, "ids")?;
            let result = commands::tunnel::tunnel_delete_batch(ctx.app.state::<Arc<AsyncMutex<TunnelManager>>>(), ctx.app.state::<DbPool>(), arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "tunnel_restore" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: String = take(&map, "tunnel_id")?;
            let result = commands::tunnel::tunnel_restore(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<Arc<AsyncMutex<TunnelManager>>>(), ctx.app.state::<DbPool>(), ctx.app.clone(), arg0, arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "tunnel_restore_batch" => {
            let arg0: String = take(&map, "session_id")?;
            let arg1: Vec<String> = take(&map, "ids")?;
            let result = commands::tunnel::tunnel_restore_batch(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<Arc<AsyncMutex<TunnelManager>>>(), ctx.app.state::<DbPool>(), ctx.app.clone(), arg0, arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "tunnel_list" => {
            let arg0: String = take(&map, "session_id")?;
            let result = commands::tunnel::tunnel_list(ctx.app.state::<Arc<AsyncMutex<SshManager>>>(), ctx.app.state::<Arc<AsyncMutex<TunnelManager>>>(), ctx.app.state::<DbPool>(), arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "tunnel_get" => {
            let arg0: String = take(&map, "tunnel_id")?;
            let result = commands::tunnel::tunnel_get(ctx.app.state::<Arc<AsyncMutex<TunnelManager>>>(), arg0).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "tunnel_update_note" => {
            let arg0: String = take(&map, "tunnel_id")?;
            let arg1: String = take(&map, "note")?;
            let result = commands::tunnel::tunnel_update_note(ctx.app.state::<Arc<AsyncMutex<TunnelManager>>>(), ctx.app.state::<DbPool>(), arg0, arg1).await;
            let result = result?;
            serde_json::to_value(result).map_err(|e| format!("serialize result: {}", e))
        }
        "ai_terminal_status" => mcp::status(ctx),
        "ai_terminal_create_token" => {
            let name: String = take(&map, "name")?;
            mcp::create_token(ctx, &name)
        }
        "ai_terminal_revoke_token" => {
            let id: String = take(&map, "id")?;
            mcp::revoke_token(ctx, &id)
        }
        "ai_terminal_approve" => {
            let id: String = take(&map, "id")?;
            mcp::decide_approval(ctx, &id, true)
        }
        "ai_terminal_deny" => {
            let id: String = take(&map, "id")?;
            mcp::decide_approval(ctx, &id, false)
        }
        "ai_terminal_authorizations_get" => mcp::list_authorizations(ctx),
        "ai_terminal_authorizations_set" => {
            let authorizations: Value = take(&map, "authorizations")?;
            mcp::set_authorizations(ctx, authorizations)
        }
        "ai_terminal_execution_get" => {
            let id: String = take(&map, "id")?;
            mcp::get_execution_detail(ctx, &id)
        }
        "open_data_dir" => Err("该功能在 Web 版由浏览器下载实现，请通过前端桥接调用".to_string()),
        "server_save_db_backup_to_local" => Err("该功能在 Web 版由浏览器下载实现，请通过前端桥接调用".to_string()),
        "ssh_save_as_local" => Err("该功能在 Web 版由浏览器下载实现，请通过前端桥接调用".to_string()),
        "save_key_to_local" => Err("该功能在 Web 版由浏览器下载实现，请通过前端桥接调用".to_string()),
        other => Err(format!("unknown command: {}", other)),
    }
}
