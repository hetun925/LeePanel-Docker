# LeePanel → LeePanel-Docker 源码审计与 Web 迁移方案

> 本文档是 **LeePanel-Docker**（非官方 Docker/Web 适配项目）的第一阶段交付物。
> 审计对象是上游桌面应用 LeePanel，不代表任何功能已在 Web 版本中完成。
> Web 实现进度请以 `docs/TEST-REPORT.zh-CN.md` 和仓库实际代码为准。

## 0. 审计信息

| 项目 | 内容 |
|------|------|
| 上游仓库 | https://github.com/gna1280072/LeePanel |
| 审计基线 | `main` @ `5b6d39a`（`feat(ssl): custom certificate upload, self-signed generation and removal`） |
| 上游版本 | `1.0.23`（`package.json` / `tauri.conf.json`） |
| 许可证 | MIT，`Copyright (c) 2026 LeePanel` |
| 审计日期 | 2026-11-27 |
| 审计方式 | 静态源码阅读、命令/事件清单提取、依赖与数据结构梳理；未运行原桌面应用 |
| 审计环境 | Windows 11 + Git Bash；可用 Rust 1.100.0；当前 shell 无 Node.js，未安装 Docker |
| 结论 | 原项目业务实现完整度高，与 Tauri 的耦合集中在少量入口，可做“保留核心业务 + 替换运行外壳”的移植 |

### 0.1 结论摘要

1. **规模**：前端约 1.5 万行 TS/TSX，Rust 约 2.3 万行；注册 204 个 Tauri 命令；20 个面板组件；10 种界面语言。
2. **可移植性**：SSH/SFTP/LNMP/数据库/Redis/Docker/系统管理逻辑都在 `ssh.rs`、`server.rs`、`server_ops` 等与 Tauri 无关的模块里；Tauri 主要承担 `invoke` 分发、`emit` 事件、系统钥匙串、原生文件对话框和更新器。
3. **主要工作量不在“写功能”**，而在：
   - 把 204 个命令安全、完整地暴露为 HTTP API；
   - 把事件改为 WebSocket 推送；
   - 增加管理员登录、会话、CSRF/Origin 校验与限速（原版是桌面单用户模型，完全没有应用级认证）；
   - 用容器内可用的加密存储替换系统钥匙串；
   - 用浏览器文件上传/下载替换原生保存对话框与本地私钥路径；
   - Docker 镜像、多架构构建、持久化和真实测试。
4. **原版已存在的缺口**（不应在 Web 版宣传为已完成）：
   - `PhpPanel`、`NginxPanel` 未接线，导航项被注释；
   - Redis 只有备份创建/列表，**没有恢复**；
   - 终端没有 xterm 搜索插件，README 的“搜索”描述不准确；
   - “进程管理”只有监控面板 Top 10 和按端口结束进程，没有完整进程列表/任意 PID 管理；
   - `UpdatePanel` 与自动更新只适用于桌面安装包；
   - 仅 Ubuntu/Debian 体系经过作者验证。
5. **敏感数据**：SSH 密码/口令在原版通过系统钥匙串保存（启动时会把历史明文迁移出 SQLite），但 **MySQL/MariaDB 数据库凭据 `db_credentials.password` 仍是 SQLite 明文**；Web 版必须一并加密，不能只处理 SSH 凭据。

---

## 1. 原版功能清单

状态图例：

- ✅ 原版已实现且 UI 可达
- ⚠️ 原版部分实现 / 代码存在但 UI 未接线 / 依赖桌面能力
- ❌ 原版未实现

| 模块 | 功能 | 实现位置 | 原版状态 | Web 迁移动作 |
|------|------|----------|----------|--------------|
| SSH | 密码认证 | `commands/ssh.rs::ssh_connect` → `ssh.rs::do_connect` | ✅ | HTTP/WS 连接命令复用 |
| SSH | 私钥认证 | `ssh.rs` 读取本地 `key_path` | ✅（桌面路径） | 浏览器上传私钥内容，服务端加密保存或仅会话使用 |
| SSH | 私钥口令 | 钥匙串 `passphrase` | ✅（桌面） | 加密凭据库 |
| SSH | 首连主机指纹 TOFU | `HostKeyVerifier`、`known_hosts` 表、`host-key-confirm` 事件 | ✅ | 事件改 WS；确认仍走命令 |
| SSH | 动态 2FA / TOTP | `tfa-code-request` 事件、`TfaCodePending` | ✅ | 事件改 WS |
| SSH | sudo 权限模式 | `permissions.rs`、会话级 sudo 密码 | ✅ | 加密保存 + 事件/命令复用 |
| SSH | 多服务器、多会话 | `SshManager` 内存会话表 | ✅ | 会话仍在服务端；需增加会话列表/重连协议 |
| SSH | 断线自动重连 | `ssh-disconnected` 事件 + `ssh_reconnect` | ✅ | WS 事件 + 前端重连 |
| 终端 | xterm.js 输入输出 | `Terminal.tsx` + `ssh-output` 事件 | ✅ | 改为 WS 双向通道 |
| 终端 | 复制/粘贴/超链接 | Clipboard/Fit/WebLinks addon | ✅ | 浏览器剪贴板权限适配 |
| 终端 | 终端搜索 | 无 `@xterm/addon-search` 依赖 | ❌ | 需补插件或删掉该宣传 |
| 文件 | SFTP 浏览/读/写/删除/批量 | `ssh.rs::session_*` | ✅ | HTTP 命令复用 |
| 文件 | 上传、分块上传、并发批量 | `ssh_upload_chunk`、`ssh_upload_files_batch` | ✅ | 浏览器分块上传 + HTTP 接口 |
| 文件 | 下载/另存为/暂停恢复 | 原生保存对话框、本地临时目录 | ⚠️ 桌面 | 改为浏览器下载流；暂停恢复需重新设计 |
| 文件 | 压缩/解压 | 远程 `tar`/`zip` 命令 | ✅ | 复用 |
| 文件 | chmod、复制、移动、重命名 | `ssh.rs` | ✅ | 复用 |
| 文件 | 收藏目录、目录缓存 | `fb_favorites`、`fb_dir_cache` | ✅ | SQLite 持久化复用 |
| 文件 | 拖拽上传 | `FileBrowser.tsx` WebView 逻辑 | ✅（桌面 WebView） | 浏览器 `DataTransfer` 基本兼容，需移除 WebView 专用拦截 |
| LNMP | 软件列表/安装/卸载/启动/停止 | `server_ops.rs`、`SoftwareRepo.tsx` | ✅ | 复用（远程 apt/systemctl） |
| LNMP | Nginx 站点/服务管理 | `server.rs`、`sites` 面板 | ✅ | 复用 |
| LNMP | PHP 多版本 | `server.rs::list_php_versions`、站点 PHP 切换 | ⚠️ 独立 `PhpPanel` 未接线 | 复用现有命令；不要把未接线面板算作已完成 |
| LNMP | 独立 Nginx 管理面板 | `NginxPanel.tsx` | ⚠️ 未接入导航 | 可后续接入或删除宣传 |
| 站点 | 虚拟主机 CRUD/启停 | `server.rs::create_site` 等 | ✅ | 复用 |
| 站点 | 反向代理/防盗链/Rewrite | `update_site_full`、`set_reverse_proxy` | ✅ | 复用 |
| 站点 | Let's Encrypt / 自定义证书 / 自签 | `setup_ssl`、`ssl_cert.rs` | ✅ | 自定义证书改用浏览器文件读取 |
| 站点 | 站点日志 | `get_site_logs`、`SiteLogsPanel` | ✅ | 复用 |
| 数据库 | 库/用户/权限/密码管理 | `server.rs`、`DatabasePanel` | ✅ | 复用 |
| 数据库 | 备份/恢复/SQL 导入/下载 | 服务端备份 + 本地保存 | ✅（下载为桌面） | 下载改 HTTP 流 |
| 数据库 | 备注、凭据记录 | `db_remarks`、`db_credentials` | ✅ | **`db_credentials.password` 必须加密** |
| Redis | Key 扫描/增删改/TTL/多 DB/清空 | `server.rs`、`RedisPanel` | ✅ | 复用 |
| Redis | 备份创建/列表 | `server_redis_save_backup` / `list_backups` | ✅ | 复用 |
| Redis | 备份恢复 | 未找到恢复命令/UI | ❌ | 不要宣传“恢复”；需新增 |
| Docker | 容器/镜像/日志/启停删/拉取/安装 | `server_ops.rs`、`DockerPanel` | ✅ | 复用；操作的是**目标服务器**的 Docker，不是 NAS 本地 Socket |
| Docker | 镜像导入 | `server_docker_image_load` 接收远端路径 | ✅ | 复用（Web 端填写服务器路径） |
| 系统 | CPU/内存/磁盘/负载/网络/Top 进程 | `get_monitor_data`、`MonitorPanel` | ✅ | 复用 |
| 系统 | 服务状态/操作 | `get_service_statuses`、`server_service_action` | ✅ | 复用 |
| 系统 | 防火墙 ufw/firewalld/iptables | `get_firewall_rules` 等 | ✅ | 复用 |
| 系统 | BBR、GatewayPorts、SSH 认证模式、reboot | `server_ops.rs` | ✅ | 复用 |
| 系统 | 端口列表/查询/结束进程 | `port_list/query/kill`、`PortPanel` | ✅ | 复用 |
| 系统 | 完整进程管理（任意 PID） | 仅 Top 10 + 端口关联 | ⚠️ 部分 | 不要宣传为完整进程管理器 |
| 软件 | apt 源管理、自定义软件 | `server.rs`、`SoftwareRepo` | ✅ | 复用 |
| 其他 | 审计日志 | `audit.rs`、`AuditLogDialog` | ✅ | 复用 SQLite |
| 其他 | 10 语言界面 | `src/i18n/*.json` | ✅ | 复用；README 只写了中英，需更新 |
| 其他 | 主题切换 | `settings.theme` | ✅ | 复用 |
| 其他 | 应用自动更新 | `tauri-plugin-updater`、`UpdatePanel` | ⚠️ 仅桌面 | Web 版禁用，改为“镜像版本”说明 |
| 其他 | 多用户/权限 | 无 | ❌ | Web 版新增管理员登录（单管理员即可满足本期） |

---

## 2. 技术架构

### 2.1 总体架构（原版）

```
┌────────────────────────────────────────────────────────────┐
│ Tauri 2 桌面壳 (Windows / macOS / Linux)                    │
│  ┌──────────────────────────────────────────────────────┐  │
│  │ React 19 + TypeScript + Vite 8                       │  │
│  │  App.tsx / Sidebar / ServerPanel / 20 个面板          │  │
│  │  xterm.js 6 + i18next(10 语言)                       │  │
│  └───────────────┬──────────────────────────────────────┘  │
│                  │ invoke(cmd,args) / listen(event)         │
│  ┌───────────────▼──────────────────────────────────────┐  │
│  │ Tauri IPC + 插件                                      │  │
│  │  dialog / fs / shell / updater / process / log        │  │
│  │  keyring(系统钥匙串) + SQLite(rusqlite)               │  │
│  └───────────────┬──────────────────────────────────────┘  │
└──────────────────┼─────────────────────────────────────────┘
                   │ russh / russh-sftp（出站 SSH）
         ┌─────────▼──────────┐
         │ 目标 Linux 服务器   │  Nginx/MySQL/PHP/Redis/Docker…
         │ Ubuntu / Debian    │  不安装任何面板服务端代码
         └────────────────────┘
```

关键点：LeePanel 是“SSH 客户端 + 远程运维 UI”，所有服务器操作都通过出站 SSH 执行，目标机上没有面板服务端、没有额外监听端口。这一点非常适合搬到 NAS 上的 Web 容器：容器只需要能出站访问目标 SSH。

### 2.2 前端

| 项目 | 内容 |
|------|------|
| 框架 | React 19.2、TypeScript 6.0、Vite 8 |
| 终端 | `@xterm/xterm` 6 + fit / clipboard / web-links addon（无 search） |
| 国际化 | `i18next` / `react-i18next`，10 个 JSON 语言包 |
| 状态 | React hooks 为主，无 Redux；界面状态写入 SQLite `ui_state` |
| 入口 | `src/main.tsx` → `src/App.tsx` |
| 主要组件 | `Sidebar`、`ServerPanel`、`FileBrowser`（2478 行）、`Terminal`、各管理面板 |
| Tauri 依赖 | `@tauri-apps/api`（core/event/app）、dialog、fs、shell、updater、process |
| 测试 | `tests/i18n.test.ts`（语言键一致性 + locale 映射），无组件/E2E 测试 |

### 2.3 Rust 模块

| 文件 | 行数（约） | 职责 |
|------|-----------:|------|
| `src-tauri/src/lib.rs` | 193 | Tauri Builder、状态注册、204 个命令注册 |
| `src-tauri/src/ssh.rs` | 2338 | russh 连接、PTY、SFTP、传输、压缩、隧道辅助、重连 |
| `src-tauri/src/server.rs` | 9851 | 远程系统/LNMP/站点/数据库/Redis/Docker/软件/SSL 业务 |
| `src-tauri/src/ssl_cert.rs` | 1529 | 证书解析、自签、Let's Encrypt 辅助 |
| `src-tauri/src/db.rs` | 1299 | SQLite 初始化、迁移、各数据表 Manager |
| `src-tauri/src/tunnel.rs` | 723 | SSH 本地/远程端口转发 |
| `src-tauri/src/config.rs` | 456 | 连接配置、设置、收藏 |
| `src-tauri/src/permissions.rs` | 489 | sudo 密码模式、sudoers 生成 |
| `src-tauri/src/credentials.rs` | 207 | 系统钥匙串封装（测试用内存 mock） |
| `src-tauri/src/commands/*` | 约 2800 | 204 个命令的薄封装（参数解析 + 调业务层） |

### 2.4 命令分布（`lib.rs` 注册总数 = 204）

| 命令模块 | 数量 | 主要领域 |
|----------|-----:|----------|
| `commands::ssh` | 42 | 连接、终端、SFTP、上传下载、压缩、主机指纹、2FA、sudo |
| `commands::server` | 44 | 系统信息、服务、Nginx、MySQL、Redis、数据库备份 |
| `commands::server_ops` | 59 | 站点、SSL、防火墙、软件、Docker、BBR、端口、重启 |
| `commands::tunnel` | 10 | 端口转发 |
| `commands::config` | 16 | 连接/设置/收藏/known_hosts/数据目录 |
| `commands::credentials` | 6 | 系统钥匙串 |
| `commands::fb` | 10 | 文件浏览器收藏/缓存/UI 状态 |
| `commands::port` | 3 | 端口/进程 |
| `commands::ssl` | 5 | 自定义证书/自签 |
| `commands::tfa` | 6 | 服务器侧 TOTP |
| `commands::audit` | 3 | 审计日志 |
| **合计** | **204** | |

前端 `invoke()` 调用点约 99 处。完整命令名可直接从 `src-tauri/src/lib.rs` 的 `generate_handler!` 清单提取。

---

## 3. Tauri 耦合点清单（Web 化改造重点）

| 耦合点 | 规模/位置 | 原版行为 | Web 迁移策略 |
|--------|-----------|----------|--------------|
| `invoke` 命令 | 204 个 / 前端 99 处 | Tauri IPC | `POST /api/invoke`（JSON `{command,args}`），统一错误封套；前端 shim 保持 `invoke()` 签名。**实现现状：web 层独立实现，不复用 204 个 `#[tauri::command]` 封装** |
| 共享状态 | `DbPool`、`SshManager`、`TunnelManager`、`HostKeyPending`、`TfaCodePending` | Tauri `State` | 进程级 `AppState` + `State` 兼容包装；已有 `runtime.rs` / `runtime_web.rs` 雏形 |
| `AppHandle.emit` | 约 60 处 | 事件到 WebView | 进程内广播 → WebSocket 事件；终端输出可保留 replay buffer |
| `AppHandle.state` | `ssh.rs` 重连/known_hosts 等 | 取全局状态 | 类型注册表 `state::<T>()`（见 `runtime_web.rs`） |
| 事件监听 | 前端 11 种（另有无发射的 `ssh-closed`） | Tauri event | 单一 WS 多路复用；断线重连后重新订阅 |
| 原生保存对话框 | 4 处：`ssh_save_as_local`、`save_key_to_local`、`server_save_db_backup_to_local`、`ssh_download_to_local` 临时目录 + `open` | 弹出系统保存框 | 浏览器下载（HTTP 流/Blob）；暂停恢复需重新设计 |
| 原生打开文件 | 侧栏私钥选择、`SslPanel` 证书/私钥读取 | 返回本地路径/读文本 | `<input type="file">` + File API；私钥内容上传后加密保存或仅会话使用 |
| 系统钥匙串 | `credentials.rs`，3 类凭据 | keyring v3 | 容器内改用「主密钥 + AEAD」加密 SQLite；保留桌面 keyring 后端（feature 切换） |
| 更新器 | `App.tsx` / `UpdatePanel.tsx` | 下载桌面安装包并重启 | Web 版禁用；改为文档说明 `docker compose pull` |
| Shell open | `Dashboard`、`ServerPanel`、`SslPanel`、`UpdatePanel`、`Sidebar` | 打开外部链接/目录 | `window.open`；数据目录改为导出下载 |
| `plugin-fs` | `SslPanel` 读取证书文件 | 读任意本地文件 | File API |
| 应用版本 | `@tauri-apps/api/app` | 读 Tauri 版本 | 构建时注入版本 / `/api/version` |
| 进程重启 | `plugin-process.relaunch` | 重启桌面应用 | 页面刷新 `/ 登录` |
| 数据目录 | `dirs::config_dir()/leepanel` | 每用户目录 | `LEEPANEL_DATA_DIR=/data`；`db.rs` 改为可配置 |
| CSP/安全策略 | `tauri.conf.json` `csp: null` | WebView 桌面 | Web 必须加 CSP/安全响应头、Origin/CSRF 防护 |
| 桌面壳配置 | `tauri.conf.json`、`capabilities/default.json`、`build.rs` | 桌面打包 | 保留为 `desktop` feature；Web 构建不链接 GTK/WebKit |

### 3.1 事件清单

| 事件 | 发出位置 | 前端使用 | 负载（要点） |
|------|----------|----------|--------------|
| `ssh-output` | `ssh.rs` 读 PTY 循环 | `Terminal.tsx` | `{sessionId,data}` |
| `ssh-disconnected` | `ssh.rs` 连接任务 | `App.tsx` | `{sessionId,reason}` |
| `ssh-closed` | **未找到后端发射** | `App.tsx`、`Terminal.tsx` | 字符串 sessionId（疑似遗留） |
| `host-key-confirm` | `ssh.rs` 首连 | `App.tsx` | `{sessionId,host,port,keyType,fingerprint}` |
| `host-key-changed` | `ssh.rs` 指纹变化 | `App.tsx` | 同上；硬拒绝并提示 MITM |
| `tfa-code-request` | `ssh.rs` 认证流程 | `App.tsx` | `{sessionId,retry?}` |
| `upload-file-done` / `upload-file-error` | `commands/ssh.rs` | 未见监听 | 上传结果 |
| `download-progress` | `ssh.rs` | `FileBrowser.tsx` | `{progress,status,error?}` |
| `archive-progress` / `copy-progress` | `ssh.rs` | `FileBrowser.tsx` | `{sessionId,line,status}` |
| `save-local-progress` | `ssh.rs` | `FileBrowser.tsx` | `{uploaded,total}`（原名如此） |
| `site-create-progress` | `server.rs` | `SitesPanel.tsx` | `{sessionId,domain,line,status}` |
| `ssl-install-progress` | `server.rs` | `SslPanel.tsx` | `{sessionId,domain,line,status}` |
| `software-action-progress` / `sources-action-progress` / `software-action-raw-output` | `server.rs` | `SoftwareRepo.tsx` | `{sessionId,line,status}` / `{rawOutput}` |
| `docker-action-progress` | `server.rs` | `DockerPanel.tsx` | `{sessionId,line,status}` |
| `tunnel-created` / `tunnel-status` / `tunnel-error` | `tunnel.rs` | `TunnelPanel.tsx` | 隧道状态 |
| `normal-reboot` | `ServerSettingsPanel.tsx` **DOM 事件** | `App.tsx` | 浏览器内事件，不需要 WS |

---

## 4. 数据存储

### 4.1 SQLite（`<config_dir>/leepanel/data.db`，WAL 模式）

| 表 | 主键 | 内容 | 含敏感数据 |
|----|------|------|------------|
| `connections` | `id` | 名称、host、port、用户名、认证方式、`key_path`、`auth_mode`、`sudo_password_mode`、`has_*` 标记、历史 `password/passphrase` 列 | 历史明文列（启动时迁移并清空） |
| `favorites` | `path` | 全局文件收藏 | 否 |
| `settings` | `key` | 应用设置（`auto_reconnect`、`theme`、缓存参数等） | 可能含敏感设置，需逐项检查 |
| `fb_favorites` | `(server_host,path)` | 文件浏览器收藏 | 否 |
| `fb_dir_cache` | `(server_host,path)` | 目录列表缓存 | 可能含服务器路径信息 |
| `db_remarks` | `(server_host,db_name)` | 数据库备注 | 否 |
| `db_credentials` | `(server_host,db_name)` | 数据库用户、**明文密码**、访问范围 | **是（必须加密）** |
| `site_metadata` | `(server_host,domain)` | 站点创建时间 | 否 |
| `custom_software` | `(server_host,package_name)` | 自定义软件条目 | 否 |
| `tunnels` | `id` | 端口转发配置/备注 | 否 |
| `known_hosts` | `(host,key_type)` | SSH 主机指纹 | 否 |
| `op_log` | 自增 | 操作审计日志 | 可能含命令与路径 |
| `app_secrets` | `id` | Web 版凭据密文（`vault.rs`；`id` 为 `config_id:kind`） | 密文；主密钥在 `/data/master.key` |

### 4.2 系统钥匙串

- service：`leepanel`
- user：`{config_id}:password`、`{config_id}:passphrase`、`{config_id}:sudo_password`
- 桌面版启动时 `migrate_credentials` 会把 `connections.password/passphrase` 明文搬入钥匙串并清空列。
- 容器里通常没有 D-Bus Secret Service，**不能依赖 keyring**；必须实现 Web 凭据后端（见 §6.5）。
- 测试环境使用内存 mock，不会触碰真实钥匙串。

### 4.3 其他

- `localStorage`：`leepanel_cred_migration_notified`（一次性提示标记）。
- 本地私钥：`connections.key_path` 指向用户机器上的文件；容器无法访问，必须改为上传内容或服务器路径（若希望支持“服务器上的私钥”，需通过 SFTP 读取，不能直接读容器文件系统）。
- 数据导出：桌面版可打开数据目录；Web 版应提供 ZIP 下载/备份接口。

---

## 5. 安全审计与风险

> 原版是“本机可信用户 + 系统钥匙串”的桌面威胁模型。改成浏览器可访问后，**所有原有信任假设都需要重新建立**。

| 编号 | 等级 | 发现 | 影响 | Web 迁移要求 |
|------|------|------|------|--------------|
| S-01 | 高 | 原版没有应用级登录/会话/权限 | 任何能访问端口的人都能管理全部服务器 | 新增加管理员认证、会话 Cookie、登录限速；默认仅内网 |
| S-02 | 高 | `db_credentials.password` 明文存 SQLite | 拿到 `/data/data.db` 即拿到数据库密码 | 用主密钥 AEAD 加密；迁移旧数据 |
| S-03 | 高 | 容器内无系统钥匙串 | 直接复用 keyring 会失败或退化为不持久 | 实现加密凭据后端；主密钥不入库、不入镜像、不进 Git |
| S-04 | 高 | 私钥认证依赖本地文件路径 | Web 容器读不到用户私钥；把私钥复制进容器又难以管理 | 浏览器上传私钥内容；加密保存或仅会话使用；禁止明文落盘 |
| S-05 | 中 | 4 处原生保存对话框、2 处原生打开文件 | Web 无对应能力 | 改为 HTTP 下载/上传；移除本地路径语义 |
| S-06 | 中 | 远程命令由字符串拼接执行，只有部分位置做了单引号转义 | 恶意文件名/站点名可能造成远程命令注入；Web 暴露后攻击面更大 | 统一 shell 转义工具，逐项审计站点/数据库/文件名参数；`ssh_exec` 仅管理员可用 |
| S-07 | 中 | `tauri.conf.json` `csp: null` | WebView 无 CSP | Web 加 CSP、`X-Frame-Options`、`nosniff`、Referrer-Policy |
| S-08 | 中 | 自动更新器指向原作者 gh-pages | Web 版误用会下载桌面安装包 | Web 构建禁用/隐藏更新面板与启动检查 |
| S-09 | 中 | 无 CSRF/Origin 校验、无登录限速 | 浏览器侧请求伪造/暴力破解 | SameSite=Strict Cookie、Origin/Host 校验、CSRF token（或双提交）、Argon2id、限速 |
| S-10 | 中 | WebSocket 无鉴权概念 | 终端/事件泄露 | WS 握手校验会话 + Origin；拒绝未认证连接 |
| S-11 | 低 | `connections` 历史明文列、迁移失败仅告警 | 旧数据可能残留 | Web 启动时强制迁移；失败则拒绝启动并提示 |
| S-12 | 低 | 运行用户/文件权限 | 桌面版以当前用户运行 | 容器非 root UID 10001；`/data` 0700；主密钥 0600 |
| S-13 | 低 | 依赖与许可证 | 供应链/合规 | 锁定依赖；保留 MIT 与第三方声明；CI 构建可复现 |

### 5.1 敏感文件检查结果

- 当前仓库**未跟踪** `.env`、SQLite 数据库、私钥、日志、Token、加密密钥；`.gitignore` 已覆盖 `.env`、`node_modules`、`dist`、`src-tauri/target` 等。
- `leepanel_page.png` 为空白占位图，未发现个人信息。
- `tauri.conf.json` 中的 updater `pubkey` 是公钥，不属于秘密。
- 未发现硬编码的测试账号密码或 Token（测试中的 `"pass"`/`"pp"` 仅用于单元测试内存数据库）。
- **注意**：`.gitignore` 当前包含 `docs/`，所以本目录下的所有文档默认不会被 Git 跟踪；新仓库提交前必须由主会话执行 `git add -f docs/` 或调整 `.gitignore`（建议改为不忽略 `docs/`）。
- **注意**：上游 `.github/workflows/build.yml` 会在 `v*` 标签时构建桌面安装包。新仓库若不删除/禁用，会和 Docker 发布流程同时触发，且大概率因 Web 改造而失败。建议新仓库删除该工作流，保留在 upstream 历史中即可。

---

## 6. Web 版迁移方案

### 6.1 目标架构

```
浏览器 (React 19 + xterm.js)
   │  HTTPS（建议反向代理）
   ├── GET  /                    静态前端（/app/dist）
   ├── POST /api/auth/login      管理员登录（Argon2id）
   ├── POST /api/auth/logout     退出
   ├── GET  /api/auth/me         会话状态 + CSRF token
   ├── GET  /healthz             健康检查（无需认证）
   ├── POST /api/invoke          {command,args} → web API 层
   ├── GET  /api/ws              服务端事件（WS 只下行；终端输入走 invoke）
   ├── POST /api/transfer/upload       SFTP 分块上传（原始字节 + offset）
   ├── GET  /api/transfer/download     SFTP 文件下载（流式）
   ├── GET  /api/transfer/db-backup    数据库备份下载
   ├── POST /api/transfer/db-import    SQL/压缩包导入（原始字节）
   ├── POST /api/keys                 上传私钥/证书 → vault-key 引用
   └── GET  /api/keys/{id}            读取已保存的私钥/证书文本
          │
          ▼
Rust 服务端（axum/tokio）
   ├── AppState: DbPool / SshManager / TunnelManager / pending maps
   ├── runtime compat: AppHandle.emit → 广播通道
   ├── auth/session/crypto 模块
   ├── 静态文件 + 安全头
   └── russh / russh-sftp ──出站 SSH──► 目标服务器
          │
          ▼
   /data/data.db（SQLite WAL）
   /data/master.key（32B，0600）
   app_secrets（凭据密文表）
```

### 6.2 前端适配层

新增一个 Web shim，尽量**不改业务组件**：

已实现为 `src/lib/web/*`，由 `vite.config.ts` 在 `--mode web` 时通过 alias 替换 `@tauri-apps/*`；业务组件不改：

- `core.ts`：`invoke(cmd,args)` → 普通命令 `fetch('/api/invoke', {method:'POST', credentials:'same-origin', headers:{'Content-Type':'application/json','X-CSRF-Token':token}, body: JSON.stringify({command:cmd,args})})`；二进制/文件类命令转到 `transfer.ts`。错误按 Tauri invoke 的语义抛出字符串。
- `event.ts`：`listen(event, cb)` 订阅单例 WebSocket；按事件名分发；WS 断线指数退避（500 ms → 30 s）重连；`unlisten` 返回取消函数。
- `dialog.ts`：`open` 用 `<input type=file>` 并上传到 `/api/keys`，返回 `vault-key:<id>`；`save` 用 Blob + `<a download>`；`ask/confirm/message` 用浏览器对话框。替换 `@tauri-apps/plugin-dialog`。
- `shell.ts`：`open(url)` → http(s) 用 `window.open`，`ssh://` 复制到剪贴板；替换 `plugin-shell`。
- `fs.ts`：只读取 `vault-key:` 引用（经 `/api/keys/{id}`）；替换 `plugin-fs`。
- `app.ts` / `updater.ts` / `process.ts`：版本号由构建注入（`__LEEPANEL_VERSION__`）；更新检查返回 null；`relaunch/exit` 重载页面。
- `bootstrap.tsx`：WebGate 登录/加载/应用三态，登录成功后才挂载原 `App`；`window.__leepanelLogout` 供侧栏退出使用。
- 终端输入仍走 `invoke('ssh_input')`，输出由 `ssh-output` 事件驱动；`runtime_web.rs` 保留每会话 256 KB 缓冲，但当前 WS 尚未回放（见 6.4）。
- 文件上传：浏览器 `File.slice()`/tar 分块 → `POST /api/transfer/upload`（offset），保持 `ssh_upload_chunk` 语义。
- 文件下载：`GET /api/transfer/download` 流式 SFTP → HTTP；`save-as` 由浏览器下载完成。
- 数据库备份/导入：`GET /api/transfer/db-backup`、`POST /api/transfer/db-import`（密码走请求头，不进 URL）。
- 私钥：侧栏选择文件后上传到 `/api/keys`，服务端加密保存并返回 `vault-key:<id>`，`ssh_connect` 前物化为临时文件；不再传本地路径。

### 6.3 HTTP 命令分发

- 用统一的 `/api/invoke`，请求体 `{"command":"ssh_connect","args":{...}}`；成功响应 `{"ok":true,"data":...}`，失败 `400` + `{"ok":false,"error":"..."}`；未认证返回 `401/403`（前端跳登录）。
- **实现决策（2026-11-27）**：web 版由独立的 web API 层实现，不复用 204 个 `#[tauri::command]` 封装；功能覆盖以 `docs/FEATURE-STATUS.zh-CN.md` 的实际清单为准，未列出的命令即未支持。
- 状态：web 服务自行持有 `DbPool / SshManager / TunnelManager / pending maps`；`runtime_web.rs` 提供事件广播与状态注册表供共享核心模块使用。
- 长耗时操作：保持 `async`，不要占用 HTTP 工作线程；进度仍通过事件推送。
- 认证：除 `POST /api/auth/login`、`GET /healthz`、静态资源外，所有 `/api/*` 与 WS 必须校验会话；状态修改请求需 `X-CSRF-Token`。

### 6.4 WebSocket 协议建议

```jsonc
// server -> client
{ "event": "ssh-output", "payload": { "sessionId": "...", "data": "..." } }
{ "event": "web-connected", "payload": { "username": "...", "version": "..." } }

// client -> server（当前只用于保活/兼容）
{ "type": "ping" }
```

- WS 握手：校验 `HttpOnly` 会话 Cookie + `Origin`；连接期间每 60 s 复查会话，失效则关闭并通知前端。
- 事件广播给已认证客户端；单管理员场景可广播全部，多用户时需按会话归属过滤。
- 终端输入/窗口尺寸仍走 `POST /api/invoke`（`ssh_input`、`ssh_resize`），与桌面版命令层一致。
- 终端 replay：`runtime_web.rs` 已保留每会话 256 KB 输出缓冲，但 WS 尚未提供回放入口；断线期间的输出会丢失，属于已知限制。
- 断线：前端指数退避；SSH 会话在服务端继续存活；当前未实现 `/api/sessions` 会话重列。

### 6.5 凭据加密

- 算法：XChaCha20-Poly1305（AEAD），32 字节主密钥（当前 `vault.rs` 实现）。
- 主密钥来源优先级：`LEEPANEL_MASTER_KEY` 环境变量 → `LEEPANEL_MASTER_KEY_FILE` → 默认 `/data/master.key`（不存在则安全随机生成，`0600`）。
- 密文格式：`v1:<base64(nonce || ciphertext+tag)>`；AAD 绑定 `config_id:kind`，防止密文互换。
- 存储表：`app_secrets(id, value, updated_at)`（`value` 为 `v1:<base64(nonce||ciphertext+tag)>`）；不要把主密钥写入数据库。
- 启动迁移：把 `connections.password/passphrase` 与 `db_credentials.password` 的明文搬入加密存储并清空原列。设计要求迁移失败时阻止启动（与上游“仅告警”不同）；**当前实现仍为告警后继续启动并下次重试，待修正**。
- 桌面构建继续使用 keyring；用 Cargo feature `web` / `desktop` 切换后端，避免破坏原桌面代码。
- 备份：`/data/master.key` 必须与 `data.db` 一起备份；丢失主密钥 = 凭据不可恢复。文档必须醒目说明。

### 6.6 管理员认证与会话

- 首次启动必须提供 `LEEPANEL_ADMIN_PASSWORD`；服务端用 Argon2id 哈希后写入 SQLite（不保存明文、不回显）。缺失时进程以 exit 1 退出并提示设置该变量。已存在管理员时忽略该 env；需要重置时设置 `LEEPANEL_ADMIN_PASSWORD_FORCE_RESET=1` 并提供新口令。
- 登录：`POST /api/auth/login`，请求体只有 `{"password":"..."}`；管理员用户由 `LEEPANEL_ADMIN_USER`（默认 `admin`）在首次启动时创建。失败限速（IP 与 IP+用户两个 15 分钟窗口）；成功生成 256-bit 随机会话 token。
- 会话：Cookie `HttpOnly; SameSite=Strict; Path=/; Secure`（`LEEPANEL_COOKIE_SECURE=auto` 根据 `LEEPANEL_PUBLIC_ORIGIN` 是否为 https 判断；反代场景也可显式设 `true`）；服务端仅保存 token 哈希与过期时间；默认 7 天；支持 `POST /api/auth/logout`、`GET /api/auth/me`（返回会话状态与 CSRF token）。
- CSRF：SameSite=Strict 为主，叠加 `Origin`/`Host` 校验；状态修改接口要求 `X-CSRF-Token`（值来自 `/api/auth/me`，前端自动携带）或双提交 Cookie。
- 反向代理：`LEEPANEL_TRUST_PROXY=true` 时才信任 `X-Forwarded-*`；否则忽略，避免伪造 IP。
- 默认仅内网；公网必须 HTTPS + 额外访问控制（VPN/ZeroTier/Cloudflare Access 等），文档明确警告。
- 多用户/RBAC 不在本期范围；如需多用户必须重新设计会话归属与审计，不能只加一个登录框。

### 6.7 数据目录与持久化

- 所有状态写入 `LEEPANEL_DATA_DIR`（默认 `/data`）：`data.db`、`data.db-wal`、`data.db-shm`、`master.key`、备份/导出临时文件。
- SQLite WAL 模式下备份必须包含 `-wal/-shm` 或先停容器；文档提供 `sqlite3 .backup` 或停容器打包两种方式。
- 容器重启/升级不丢数据；`docker compose down` 不会删命名卷；`down -v` 会删，文档必须警告。
- 数据导入：桌面版 `data.db` 可复制到 `/data`，但钥匙串中的 SSH 凭据无法随之迁移；需要重新录入或后续提供导出/导入工具（本期不承诺）。

### 6.8 文件传输

- 上传：浏览器分块（前端现有块大小）→ `POST /api/transfer/upload?sessionId&remotePath&offset`，原始字节，服务端按 offset 追加写 SFTP；保留 `ssh_upload_chunk` 语义与 `ssh_sftp_reset`。单块上限 8 MiB。
- 下载：`GET /api/transfer/download?sessionId&remotePath&fileName` 从 SFTP 流式读 → HTTP 响应；大文件不落容器磁盘。
- 数据库备份：`GET /api/transfer/db-backup?sessionId&backupFilename`；当前整文件缓冲后发送，NAS 内存有限时属于已知限制。
- 数据库导入：`POST /api/transfer/db-import?sessionId&dbName&dbUser&fileName`，原始文件字节，密码置于 `X-Db-Password-B64` 请求头（不写 URL/日志）；上限 256 MiB。
- 浏览器端“另存为”由 `Content-Disposition` 触发；不再需要原生保存对话框。
- 暂停/恢复：桌面版的本地保存支持暂停；Web 下载的暂停/恢复取决于浏览器，若必须支持，需要 Range + 临时文件/断点续传设计，属于新增功能而非简单移植。

### 6.9 桌面能力替换表

| 桌面能力 | Web 替代 | 说明 |
|----------|----------|------|
| 系统钥匙串 | 主密钥 + AEAD 加密 SQLite | 容器无 Secret Service |
| 原生保存对话框 | HTTP 下载 | 私钥、数据库备份、证书等 |
| 原生打开文件 | `<input type=file>` + File API | 私钥、SSL 证书 |
| 自动更新器 | `docker compose pull` | 页面显示镜像版本，不自动升级 |
| `open` 目录 | 导出 ZIP 下载 | 数据目录不可直接打开 |
| 本地私钥路径 | 上传内容 / 服务器路径 | 推荐上传后加密保存 |
| WebView 拖拽拦截 | 标准浏览器拖拽 | 移除 `preventDefault` 全局拦截或按需保留 |
| 应用重启 | 刷新页面/重新登录 | 不调用 `relaunch` |

### 6.10 构建与桌面代码保留

- **不删除 Tauri 代码**：保留 `src-tauri/`、`tauri.conf.json`、`capabilities/` 和 `desktop` feature；Web 构建使用 `--no-default-features --features web`，不链接 GTK/WebKit。
- 命令宏建议：`#[cfg_attr(feature="desktop", tauri::command)]`，Web 端由统一分发器调用同一批函数。
- `lib.rs` 的 Tauri Builder 代码可保持在 `#[cfg(feature="desktop")]` 分支；Web 入口新增 `leepanel-server` bin。
- 保留 MIT LICENSE、原作者版权声明；新增 `NOTICE` 说明这是非官方修改版。第三方依赖许可证汇总见 `docs/THIRD_PARTY_LICENSES.md`。
- 新仓库 remote：`origin` = 用户的新仓库，`upstream` = 原作者仓库；不得向 upstream push，不得 force push。

---

## 7. 分阶段实施与验收

| 阶段 | 内容 | 可运行结果 | 验收 |
|------|------|------------|------|
| 1 | 源码审计、架构/迁移方案 | 本文档 | 清单完整、风险与缺口如实标注 |
| 2 | Web 服务端骨架、登录、静态页、SQLite `/data` | 本地/容器可打开登录页 | 登录/登出、未认证 401、刷新后配置仍在 |
| 3 | SSH + WS 终端 + 多会话 + 自动重连 | 浏览器终端可交互 | 密码/私钥登录、断线重连、多服务器独立会话 |
| 4 | SFTP 浏览/上传/下载/大文件分块 | 文件管理可用 | 真实服务器上传下载、进度、断点/分块 |
| 5 | 逐项迁移其余模块 | LNMP/站点/DB/Redis/Docker/系统面板可用 | 每个模块至少一条真实操作验证；未实现项标注 |
| 6 | Docker、持久化、安全加固 | 生产镜像 + Compose | 非 root、健康检查、重启不丢数据、凭据加密、CSRF/Origin/限速 |
| 7 | Actions、GHCR、多架构、测试报告 | 可拉取镜像 | amd64/arm64 启动、GHCR 可拉取、真实测试报告 |

> 每个阶段都必须产出可运行结果和测试记录；**不得用工作流“绿色”代替功能验证**。

---

## 8. 测试策略与当前限制

### 8.1 可自动化

- Rust 单元测试：现有 99 个测试（`db` 27、`permissions` 19、`ssl_cert` 11、`server` 11、`config` 9、`ssh` 8、`credentials` 6、`audit` 3、`commands/config` 5），Web 改造后必须保留并跑通。
- 前端：现有 vitest 只有 i18n 一致性；Web 化后可增加 invoke shim、WS 重连、下载 URL 构造等纯函数测试。
- 容器：GitHub Actions 构建 amd64/arm64，QEMU 启动 arm64，检查 `/healthz`、登录页 HTML、数据卷重启持久化。
- SSH 集成：CI 里启动一个临时 OpenSSH 容器，使用密码与私钥两种方式验证连接、终端、SFTP；不依赖真实用户服务器。
- 安全：未认证访问 401、错误 Origin 拒绝、登录限速、Cookie 属性、CSRF 失败、凭据密文不含明文。

### 8.2 当前审计环境限制（必须如实说明）

- 当前执行审计的 shell **没有 Node.js**，无法本地执行 `npm run build` / vitest。
- **没有 Docker**，无法在本机构建/启动镜像；镜像与多架构验证依赖 GitHub Actions 或 NAS 实机。
- 未运行原桌面应用，功能状态基于源码与 UI 接线判断。
- 因此本阶段**不能**声称任何 Docker 镜像、Web 登录、SSH 终端或 SFTP 已通过真实测试。

### 8.3 需要真实环境验证的项目

- NAS（飞牛 fnOS）上的 Docker Compose 部署、端口映射、卷权限；
- 真实 SSH 服务器（密码/私钥/2FA/sudo）；
- 大文件上传下载、断线重连、页面刷新后会话恢复；
- LNMP/站点/数据库/Redis/Docker/防火墙等远程操作；
- amd64 与 arm64 实机启动；
- 反向代理 HTTPS、Cookie Secure、Origin 校验。

---

## 9. 风险与应对

| 风险 | 影响 | 应对 |
|------|------|------|
| 204 个命令手工接 HTTP 漏项/参数名不一致 | 功能静默失败 | 自动生成分发表 + 启动时自检（命令数、重名、缺参数）；前端 shim 统一参数命名 |
| Tauri 宏与 compat 类型不兼容 | 编译失败/桌面版破坏 | feature 隔离；`cfg_attr`；CI 同时检查 desktop 与 web 编译（至少 cargo check） |
| 事件通道丢事件/WS 重连 | 终端/进度中断 | 有界广播 + replay buffer + 前端重连；关键进度提供 HTTP 查询兜底 |
| 容器内无 keyring | 凭据丢失/启动失败 | AEAD 加密存储 + 主密钥持久化；启动迁移强校验 |
| 大文件下载占内存 | OOM | 流式传输；限制并发；临时文件配额 |
| SQLite 并发/WAL | 锁错误 | 单连接 Mutex（原版已如此）；避免长事务；备份用 SQLite backup |
| 远程命令注入 | 目标服务器被控 | 统一转义工具；逐项审计；命令白名单；管理员权限最小化 |
| 公网暴露 | 被爆破/接管 | 默认内网；文档强制 HTTPS/VPN；登录限速；安全头 |
| 多架构构建失败 | 镜像不可用 | 每平台原生 buildx 容器；CI 缓存；arm64 QEMU 冒烟 |
| 上游后续变更 | 合并冲突 | 保持 upstream remote；本仓库改动集中、文档化；不 force push |

---

## 10. 交付物对照

| 用户要求 | 对应文件/位置 |
|----------|---------------|
| 源码审计 + 架构清单 | 本文档 |
| 迁移方案 | 本文档 §6–§7 |
| Dockerfile / Compose / .dockerignore / .env.example | 仓库根目录 |
| 凭据安全与 secrets 说明 | `docs/SECURITY.zh-CN.md`、`.env.example` |
| GitHub Actions 多架构 GHCR | `.github/workflows/docker-publish.yml` |
| 中文部署说明 | `docs/DEPLOY.zh-CN.md` |
| NAS 部署教程 | `docs/NAS-FNOS.zh-CN.md` |
| 镜像更新/数据备份恢复 | `docs/UPDATE-BACKUP.zh-CN.md` |
| README Docker 部分草稿 | `docs/README-DOCKER-SECTION.md` |
| 第三方许可证 | `docs/THIRD_PARTY_LICENSES.md` |
| 已完成/未完成功能与测试报告 | `docs/TEST-REPORT.zh-CN.md`（持续更新，未验证项必须标注） |

---

## 11. 附录：审计方法

1. 读取 `README.md`、`README.zh-CN.md`、`package.json`、`tsconfig.json`、`vite.config.ts`、`Cargo.toml`、`tauri.conf.json`、`capabilities/default.json`。
2. 统计 `#[tauri::command]` 与 `generate_handler!`（各 204）；统计前端 `invoke()` 调用点（约 99）。
3. 提取 Rust `emit` 与前端 `listen` 事件，人工核对负载与监听方。
4. 阅读 `ssh.rs`、`server.rs`、`db.rs`、`credentials.rs`、`tunnel.rs`、`ssl_cert.rs` 的关键实现与数据表。
5. 检查 UI 导航接线（`ServerPanel.tsx` 的 `NAV_ITEMS` 与被注释的 `PhpPanel`/`NginxPanel`）。
6. 检查测试分布、`.gitignore`、`git ls-files`、敏感文件与硬编码凭据。
7. 梳理所有原生对话框、钥匙串、更新器、本地文件系统调用，形成迁移替换表。

---

*本文档为审计与设计基线；任何与实现不一致之处，以代码和真实测试结果为准。*
