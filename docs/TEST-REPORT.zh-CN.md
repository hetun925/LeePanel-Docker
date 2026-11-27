# LeePanel-Docker 测试报告与验证状态

> **重要**：本文件只记录**实际执行过**的测试。没有执行过的项目必须写“未验证”，
> 不能用“工作流成功”“代码看起来没问题”“页面能打开”代替真实功能测试。
>
> 最后更新：2026-11-27 22:50（阶段 3：本机 SSH/SFTP/私钥/多会话/浏览器终端实测通过；Docker/GHCR 待验）
> 对应代码版本：待首次推送后填写 commit / 镜像 digest。

## 1. 当前结论

- 已完成：上游源码静态审计、迁移方案、Dockerfile/Compose/.env 示例、GHCR 多架构工作流、部署/安全/备份文档、Web 前端 Tauri shim（含登录门禁与 HTTP 传输桥接）；README 中英文均已加入非官方 Web 版说明（保留上游介绍与 MIT 版权）。
- **已执行并通过**：前端单元测试（22/22，2026-11-27 20:31、20:41、20:45、20:54、21:35）、桌面前端构建（`tsc && vite build`，20:32、20:42、21:36）、Web 前端构建（`tsc && vite build --mode web`，20:41、20:45、20:54、21:37）。Web 构建已确认不包含 `__TAURI_INTERNALS__`，且包含 `/api/transfer/db-import` 桥接；但这不证明浏览器端运行行为。
- **Rust Web 测试**：`cargo test --locked --no-default-features --features web` 于 2026-11-27 21:06 由本会话独立复跑，93 passed / 0 failed；本机 MinGW 需 `RUSTFLAGS=-C link-arg=-Wl,--exclude-all-symbols` 才能链接，Linux/CI 无此问题。
- **静态覆盖检查（本会话执行）**：`generate_handler!` 204 个命令与 `web/dispatch.rs` 204 个分支一一对应；前端 177 个 `invoke()` 命令全部有分发分支，参数名比对 0 个缺失。静态检查不证明运行行为。
- **本机运行验证（本会话执行，2026-11-27 20:56–20:59、21:58）**：使用协作会话构建的 Windows debug 服务端 + `dist` 静态文件，在 18092 端口验证了健康检查、静态页、匿名拒绝、恶意 Origin 拒绝、登录/登出、Cookie 属性、CSRF、`config_list`、错误口令、WebSocket 握手、凭据加密落盘、进程重启后配置保留；并用 headless Chrome 158 实际打开登录页、登录进入原版 UI、刷新保持会话、退出回到登录页，0 个 JS 异常。21:58 又在 18094 端口用 Chrome 实测：杀掉服务端再重启后，页面保持登录并自动重建 WebSocket（收到新的 `web-connected`），0 个 JS 异常。详见第 5 节。
- **SSH/SFTP/终端（本会话执行，2026-11-27 22:15–22:45）**：使用本机 Node.js `ssh2` 测试服务器（127.0.0.1:2223，独立于仓库）完成真实 SSH/SFTP 协议联调：密码登录、明文/加密私钥登录、错误私钥口令拒绝、TOFU 主机指纹确认、终端输入输出、`ssh_exec`、SFTP 列目录/读/写、HTTP 分块上传/下载、新建目录/重命名/删除、双会话输出隔离、WS 重连后 SSH 会话保持、杀掉并重启 SSH 目标后 `ssh_reconnect` 成功；并用 headless Chrome 走原版 UI 登录、点击连接、在 xterm 输入 `echo ui-terminal-ok` 并看到回显。详见第 5.4 节。
- **仍未验证**：真实 Ubuntu/Debian 主机上的业务命令（LNMP、站点、数据库、Docker、防火墙、监控等）、压缩/解压/复制/移动、chmod 的实际权限位、浏览器文件选择器上传/下载交互、Docker 镜像构建/Compose/多架构/GHCR（本机无 Docker，Actions 未运行）。
- 因此：**认证、SSH 连接与终端、SFTP 基础读写、多会话隔离已有本机真实协议证据；Docker 交付链路与大部分服务器管理模块仍不能声称通过。**

### 1.1 审计环境（本机）

| 项目 | 状态 |
|------|------|
| OS | Windows 11（Git Bash） |
| Rust | 1.100.0（`stable-x86_64-pc-windows-gnu`，PATH：`/c/Users/wqs/.cargo/bin`） |
| Node.js | v24.22.3（`/d/lee-tools/node-extract/node-v24.22.3-win-x64`） |
| Docker | 未安装 |
| 原桌面应用 | 未运行（仅静态阅读） |
| SSH/SFTP 测试目标 | 本机 Node.js `ssh2` 服务器，127.0.0.1:2223（仓库外测试脚本；真实 SSH/SFTP 协议，远端 shell 为最小模拟解释器） |
| 浏览器 | Chrome 158.0.8127.37 headless，通过 CDP 驱动 |

### 1.2 已执行的检查（静态）

| 检查 | 方法 | 结果 |
|------|------|------|
| 命令注册数量 | `grep`/`generate_handler!` 统计 | 204 个，与 `#[tauri::command]` 数量一致 |
| 前端调用点 | `grep invoke(` | 约 99 处 |
| 事件清单 | 提取 Rust `emit` + 前端 `listen` | 见 `docs/AUDIT.zh-CN.md` §3.1 |
| SQLite 表 | 阅读 `db.rs` | 12 张表；`db_credentials.password` 为明文（风险） |
| 敏感文件 | `git ls-files` + 模式匹配 | 未跟踪 `.env`/数据库/私钥/Token |
| 许可证 | 阅读 `LICENSE` + crates.io/npm 元数据 | 上游 MIT；主要依赖为 MIT/Apache-2.0 |
| UI 接线 | 阅读 `ServerPanel.tsx` NAV_ITEMS | `PhpPanel`/`NginxPanel` 未接线；Redis 无恢复 |
| 前端单元测试 | `npm test`（vitest 4.1.10） | 2026-11-27 20:31、20:41、20:45、20:54、21:35 五次，1 个文件 22/22 通过 |
| 桌面前端构建 | `npm run build`（tsc + vite 8.0.16） | 2026-11-27 20:32、20:42、21:09、21:36，通过；有 chunk >500 kB 警告 |
| Web 前端构建 | `npm run build:web`（`--mode web`） | 2026-11-27 20:41、20:45、20:54、21:09、21:37，通过；bundle 无 `__TAURI_INTERNALS__`，含 `api/transfer/db-import` |
| Rust Web 测试 | `cargo test --locked --no-default-features --features web` | 本会话 21:06 独立复跑：93 passed / 0 failed（MinGW 需额外 RUSTFLAGS） |
| 分发器覆盖 | 脚本比对 `generate_handler!`、`dispatch.rs`、前端 `invoke()` | 204/204 命令、177 个前端调用，0 个缺失参数（静态） |
| SSH/SFTP/终端端到端 | 本机 SSH 测试服务器 + HTTP/WS + headless Chrome | 2026-11-27 22:15–22:45，4 组 API/WS 测试与 1 组浏览器 UI 测试全部通过（第 5.4 节） |

> 静态检查只能证明“代码里有什么”，不能证明运行行为。

## 2. 验收项（用户要求 15 项）

| # | 验收项 | 状态 | 证据/说明 |
|---|--------|------|-----------|
| 1 | Docker 镜像可以成功构建 | ⏳ 未验证 | Dockerfile 已编写；本机无 Docker；尚未运行 Actions |
| 2 | Docker Compose 可以启动 | ⏳ 未验证 | compose 文件已编写；尚未启动 |
| 3 | 浏览器可以正常打开登录页面 | ✅ 已验证 | headless Chrome 158 打开 18092，渲染登录表单；服务端 `/healthz` 200、`/` 含 `id="root"`（第 5 节） |
| 4 | 管理员登录与退出正常 | ✅ 已验证 | 浏览器与 curl 登录 200；退出后登录表单恢复；匿名 `/api/auth/me` 401 |
| 5 | SQLite 数据重启后不丢失 | ⚠️ 部分 | 进程级验证：保存连接 → 停止进程 → 无管理员环境变量重启 → 登录成功且 `config_list`/UI 仍有该连接；Docker 卷未验证 |
| 6 | SSH 密码登录正常 | ✅ 已验证 | 本机 `ssh2` 测试服务器：HTTP API 与浏览器 UI 均用密码登录成功；`ssh_exec` 回显正确（5.4） |
| 7 | SSH 私钥登录正常 | ✅ 已验证 | 明文私钥、带口令私钥均登录成功；错误口令被拒绝（5.4） |
| 8 | 浏览器终端能正常输入和输出 | ✅ 已验证 | headless Chrome：登录原版 UI → 点击连接 → xterm 显示欢迎语/提示符 → 输入 `echo ui-terminal-ok` → 显示回显（5.4） |
| 9 | 多台服务器能独立管理 | ✅ 已验证 | 两个并发 SSH 会话（密码 + 私钥），输出互不串线；会话级操作均带 sessionId（5.4） |
| 10 | SFTP 上传下载真实可用 | ✅ 已验证 | 列目录/读/写、HTTP 分块上传、HTTP 下载、新建目录/重命名/删除均通过（5.4）；压缩/解压/复制/移动未验证 |
| 11 | WebSocket 断线重连正常 | ✅ 已验证 | 活动 SSH 会话下断开并重连 WS，随后继续 `ssh_input`/`ssh_exec` 成功；服务端重启后浏览器自动重连并保持登录。断线期间输出仍不回放（已知限制） |
| 12 | 容器重启后服务器配置仍然存在 | ⚠️ 部分 | 同上，仅进程级；未在 Docker 容器/卷中验证 |
| 13 | amd64 镜像测试通过 | ⏳ 未验证 | Actions 冒烟任务已编写，未运行 |
| 14 | arm64 镜像测试通过 | ⏳ 未验证 | Actions 使用 QEMU；未运行 |
| 15 | GHCR 镜像可以拉取 | ⏳ 未验证 | 工作流未推送；包可见性未设置 |

图例：✅ 已验证（附证据）｜⏳ 未验证｜❌ 未实现｜⚠️ 部分通过。

## 3. 自动化测试状态

### 3.1 原有单元测试（必须保留）

前端（已实际执行）：

| 测试位置 | 数量 | 执行命令 | 结果 |
|----------|-----:|----------|------|
| `tests/i18n.test.ts` | 22 | `npm test`（2026-11-27 20:31、20:41、20:45、20:54、21:35） | ✅ 22/22 通过 |
| 桌面前端构建 | — | `npm run build`（20:32、20:42、21:09、21:36） | ✅ 通过（仅 chunk 体积警告） |
| Web 前端构建 | — | `npm run build:web`（20:41、20:45、20:54、21:09、21:37） | ✅ 通过（仅 chunk 体积警告；无 Tauri IPC） |

Rust（Web feature，协作会话已执行）：

| 测试范围 | 本次是否运行 | 结果 |
|----------|--------------|------|
| `cargo test --locked --no-default-features --features web` | 是（本会话 21:06） | ✅ 93 passed / 0 failed（MinGW 链接需 `RUSTFLAGS=-C link-arg=-Wl,--exclude-all-symbols`） |
| desktop feature 测试 | 否 | 未运行（本阶段只验证 Web feature） |

命令：

```bash
cd src-tauri
cargo test --no-default-features --features web
```

前端：

```bash
npm ci
npm test
```

### 3.2 计划新增的 Web 测试

| 测试 | 目的 | 状态 |
|------|------|------|
| Web 前端 shim：invoke/事件/对话框/传输/DB 导入 | 浏览器桥接 | 已实现，`build:web` 通过；浏览器登录/App 挂载已实测，文件传输未实测 |
| 未认证 `/api/invoke` 返回 401/403 | 认证边界 | ✅ 本机实测 401 |
| 管理员登录、`/api/auth/me`、CSRF、已认证 invoke | 认证正路径 | ✅ 本机实测（200 / 200 / 403 无 CSRF / 200 带 CSRF） |
| 错误口令被拒绝 | 认证负路径 | ✅ 本机实测 401 |
| 登录错误限速 | 暴力破解防护 | ✅ 本机实测：连续 5 次错误后 429，正确口令也被限速 |
| Cookie 属性 | HttpOnly/SameSite/Secure | ✅ HttpOnly+SameSite=Strict 实测；18093 用 https public origin 实测 Secure + HSTS |
| 错误 Origin 拒绝 | CSRF | ✅ 本机实测 403 |
| 凭据加密往返 + 旧明文迁移 | 加密正确性 | 保存密码后 SQLite 无明文、出现 `v1:` 密文；旧库迁移未用样本验证 |
| 迁移残留检查（data.db.bak / 旧明文列） | 明文不落盘 | 代码已实现；旧库样本未验证 |
| 私钥上传/密钥登录 | 真实 SSH | ✅ 明文/加密私钥均登录成功；错误口令 400 |
| 终端 WS 输入输出 | 真实 PTY | ✅ API/WS 与浏览器 xterm 均实测输入输出 |
| WS 自动重连 | 前端重连逻辑 | ✅ 服务端重启后自动重连并保持登录；活动 SSH 会话下重连 WS 后输入/执行继续成功 |
| 大文件分块上传/下载校验 | SFTP | ✅ 小文件分块上传/下载内容校验通过；100 MB 大文件与断点续传未验证 |
| 容器重启数据保留 | 持久化 | 进程重启已实测；容器卷未验证 |
| amd64/arm64 启动 | 多架构 | 工作流已编写（QEMU），未运行 |

## 4. GitHub Actions / GHCR 状态

- 工作流：`.github/workflows/docker-publish.yml`
- 触发：`main` push / `v*` tag / 手动
- 平台：`linux/amd64,linux/arm64`
- 推送：GHCR，`GITHUB_TOKEN`，`packages: write`
- 构建前测试任务：`npm test`、`npm run build`、`cargo test --locked --no-default-features --features web`（任一失败则不发布镜像）
- 冒烟：拉取构建 digest，启动容器，检查 `/healthz`、登录页 HTML、匿名 `/api/auth/me` 401/403、恶意 `Origin` 登录 403、管理员登录与 Cookie `HttpOnly; SameSite=Strict`、缺失 CSRF 403、带 CSRF 的已认证 `config_list`、错误口令被拒绝、未认证 API 401/403、非 root UID、`/data` 文件、重启后健康。
- 当前状态：**未推送、未运行**。
- 首次运行后必须记录：
  - Actions run URL；
  - 镜像 digest；
  - amd64/arm64 冒烟结果；
  - GHCR 包是否 public、匿名 `docker pull` 是否成功；
  - 失败日志与修复 commit。

## 5. 本机运行验证记录（2026-11-27 20:56–22:45）

### 5.1 环境

| 项 | 值 |
|----|----|
| 主机 | Windows 11（Git Bash） |
| 服务端 | `src-tauri/target/debug/leepanel-server.exe`，版本 1.0.23，协作会话编译（Web feature） |
| 前端 | `dist/`，`npm run build:web` 20:54 |
| 数据目录 | 系统临时目录下 `leepanel-webdata-2`（主测试）、`leepanel-webdata-secure`（Secure Cookie 测试）、`leepanel-reconnect-data-*`（WS 重连测试） |
| 端口 | 18092（HTTP，`COOKIE_SECURE=false`）、18093（`PUBLIC_ORIGIN=https://panel.example.com`，auto）、18094（HTTP，WS 重连测试） |
| 浏览器 | Chrome 158.0.8127.37 headless，通过 CDP 驱动 |
| 未具备 | Docker、真实 SSH 目标服务器 |

### 5.2 结果

| 检查 | 结果 | 证据 |
|------|------|------|
| `/healthz` | ✅ 200 | curl |
| 静态首页 | ✅ 含 `id="root"` | curl |
| 匿名 `/api/auth/me` | ✅ 401 | curl |
| 恶意 `Origin` 登录 | ✅ 403 | curl |
| 正确口令登录 | ✅ 200 | curl + 浏览器表单 |
| 会话 Cookie | ✅ `HttpOnly; SameSite=Strict`；https public origin 下 `Secure` + HSTS | `Set-Cookie` / `Strict-Transport-Security` |
| `/api/auth/me` + CSRF | ✅ 200，返回 `csrf`/`csrfToken` | JSON |
| 无 CSRF `config_list` | ✅ 403 | curl |
| 带 CSRF `config_list` | ✅ 200 `{"data":[],"ok":true}` | curl |
| 错误口令 | ✅ 401 | curl |
| 登录限速 | ✅ 连续 5 次错误后 429（正确口令也暂时被拒绝） | curl |
| 匿名 `/api/invoke` | ✅ 401 | curl |
| 匿名传输/私钥接口 | ✅ upload / db-import / keys 均为 401 | curl |
| WS 无 Cookie | ✅ 401 | Upgrade 请求 |
| WS 有 Cookie | ✅ 101 Switching Protocols | Upgrade 请求 |
| 浏览器登录页 | ✅ 渲染 “LeePanel Web / 请输入管理员口令” | headless Chrome |
| 登录进入原版 UI | ✅ Server List / Dashboard / Terminal / Files 等导航；0 个 JS 异常 | headless Chrome |
| WebSocket 事件 | ✅ 收到 `{"event":"web-connected",...}`，刷新后再次收到 | CDP Network 帧 |
| WS 断线重连 | ✅ 杀掉服务端并在 3 s 后重启：Chrome 自动建立新 WS，`web-connected` 计数 1→2，页面保持登录，0 个 JS 异常（21:58，18094） | CDP Network 帧 / 页面 DOM |
| 刷新保持会话 | ✅ 不回到登录页，已保存的 “Test Server” 仍显示 | headless Chrome |
| 退出登录 | ✅ 回到登录表单 | headless Chrome |
| 配置持久化 | ✅ 保存连接 → 停止进程 → 不带管理员口令重启 → 登录成功且配置仍在 | curl / Serve 日志 |
| 凭据加密 | ✅ 保存密码后数据文件 `grep` 不到明文，出现 `v1:` 密文；`has_password=true` | `grep -a` |
| healthcheck 子命令 | ✅ 退出码 0 | `leepanel-server healthcheck` |
| Rust Web 测试 | ✅ 93 passed / 0 failed | `cargo test --locked --no-default-features --features web`（21:06） |

### 5.3 仍需真实 Linux/Docker 环境的验收（未执行）

1. 部署 Compose，确认 healthy；
2. 对真实 Ubuntu/Debian 主机验证 SSH 密码/私钥登录与终端窗口尺寸；
3. 文件管理：100 MB 大文件分块上传/断点续传、下载 SHA-256、压缩/解压、复制/移动、chmod 实际权限位；
4. LNMP、站点、SSL、数据库、Redis、Docker、监控、防火墙、BBR、apt 等业务模块的真实命令执行；
5. 重启容器，确认 `/data` 卷中的配置仍在；
6. 检查 `/data` 内没有明文口令/私钥；
7. 记录 amd64/arm64 实机启动结果与 GHCR 拉取结果。

### 5.4 SSH / SFTP / 浏览器终端端到端验证（2026-11-27 22:15–22:45）

#### 5.4.1 环境与真实性边界

| 项 | 值 |
|----|----|
| Web 服务端 | `src-tauri/target/debug/leepanel-server.exe`（`--no-default-features --features web`），127.0.0.1:18091 |
| 前端 | `npm run build:web` 生成的 `dist/`，由同一服务端托管 |
| SSH/SFTP 目标 | 仓库外 Node.js `ssh2` 测试服务器，127.0.0.1:2223；测试用户 `test`，支持密码与公钥认证；SFTP v3 |
| 浏览器 | Chrome 158 headless + CDP；登录、点击连接、xterm 输入均由脚本驱动 |
| 数据目录 | 系统临时目录 `leepanel-smoke`（非仓库、非生产） |

真实性边界：SSH 加密握手、密码/公钥认证、PTY 通道、SFTP 协议、HTTP 分块传输与 WebSocket 均为真实实现；测试服务器的远端 shell 是最小模拟解释器，只实现 `echo`、`pwd`、`whoami`、`mkdir -p`、`mv`、`rm`、`chmod`、`head -c`、`cat`，因此不能替代真实 Linux 主机上的业务命令验证。Windows 测试文件系统不保留 POSIX 权限位，chmod 只验证了命令调用成功。

#### 5.4.2 结果

| 测试 | 结果 | 证据摘要 |
|------|------|----------|
| 登录 + WS + 首次主机指纹确认 + `ssh_connect` | ✅ | `web-e2e.js`：`PASS login :: 200`、`PASS ssh_connect`、`HOST_KEY_CONFIRM` |
| 欢迎语与终端输入输出 | ✅ | `ssh_welcome_output` 得到 `"Welcome to LeePanel test SSH\r\n$ "`；`ssh_input` 后回显 `echo hello-from-web` / `hello-from-web` |
| `ssh_exec` | ✅ | 返回 `["exec-ok\n","",0]` |
| SFTP 列目录/读/写 | ✅ | `hello.txt`、`sub`；读回 `hello from sftp\n`；写入并读回 `written via sftp` |
| HTTP 分块上传/下载 | ✅ | 上传 200、内容 `chunk-upload-body`；下载 200、内容 `hello from sftp\n` |
| 新建目录/重命名/删除 | ✅ | `newdir` 出现；`chunk.txt` 重命名后内容正确；删除后列表无该文件 |
| `ssh_disconnect` 事件 | ✅ | 收到 `ssh-disconnected` |
| 明文私钥登录 | ✅ | `/api/keys` 上传后以 `vault-key:<id>` 连接，`ssh_exec` 返回 `key-ok` |
| 加密私钥登录 | ✅ | 正确口令登录成功；错误口令返回 `Incorrect passphrase: failed to decrypt the key` |
| 双会话隔离 | ✅ | 两个并发会话分别执行 `echo token-A`/`token-B`，输出互不包含对方 token |
| WS 重连保持 SSH 会话 | ✅ | 断开并重连 WS 后，原 sessionId 继续 `ssh_input`/`ssh_exec` 成功 |
| SSH 目标重启后 `ssh_reconnect` | ✅ | 杀掉 2223 进程并重启后，`ssh_reconnect` 与原 sessionId 执行 `echo after-reconnect` 成功 |
| 浏览器 UI 终端 | ✅ | headless Chrome：登录 → 点击 “UI SSH” 的 Connect → Terminal 导航 → xterm 显示欢迎语/提示符 → 输入 `echo ui-terminal-ok` → 显示 `ui-terminal-ok` 与新提示符；`ssh_input` 均 HTTP 200 |
| 保存凭据后仅用 configId 连接 | ✅ | `test-vault-connect.js`：不传密码，`ssh_connect` 从加密 vault 读取并成功执行 `echo vault-password-ok` |

说明：以上 API/WS 测试在 2026-11-27 22:15–22:35 连续复跑一次，全部 `RESULT PASSED`；浏览器 UI 测试在 22:40 左右复跑通过。测试脚本位于仓库外的 `D:\lee-tools\sshtest`，不会随仓库发布，也不含生产凭据。

## 6. 已知限制（截至本报告）

- 原版 `PhpPanel`、`NginxPanel` 未接线；
- Redis 无恢复功能；
- 终端无搜索插件；
- 进程管理仅 Top 10 + 按端口结束；
- 自动更新仅桌面版；Web 版用镜像更新；
- 桌面版私钥路径/原生保存对话框不能直接用于 Web；
- 仅 Ubuntu/Debian 体系经上游验证；
- WebSocket 断线期间的终端输出不会回放（服务端有 256 KB 缓冲但未开放回放入口）；
- 数据库备份下载在服务端整文件缓冲；导入上限 256 MiB，未做流式处理；
- 旧库凭据迁移失败/残留明文时服务端已改为拒绝启动（fail-closed）；旧库迁移样本尚未实测；
- SSH/SFTP 端到端测试使用本机 `ssh2` 测试服务器，远端 shell 是模拟解释器；真实 Ubuntu/Debian 上的业务命令、压缩/解压/复制/移动、chmod 权限位仍未验证；
- 浏览器文件选择器上传/下载的真实交互未用 UI 完整走通（HTTP 分块接口已单独验证）；
- 本机无 Docker，无法本地构建镜像或做容器端到端验证；前端测试/构建、Rust Web 测试、本机服务端与 SSH/SFTP/终端运行验证已通过；
- 本机 Windows GNU 工具链无法完成 desktop feature 的 `cargo check`（`tauri-build` 资源步骤报 os error 3）；桌面前端 `npm run build` 已通过，桌面 Rust 端未在本机编译验证，桌面代码与配置均保留；
- 上游桌面打包工作流 `.github/workflows/build.yml` 已改为仅手动触发（`workflow_dispatch`），避免本仓库的 `v*` 标签误发布桌面安装包；桌面代码与工作流本身仍保留，可手动运行。

## 7. 诚实声明

本文件只记录实际执行过的测试，并明确区分“真实协议联调”与“真实 Linux 主机业务验证”。后续每次更新必须：

- 写明执行命令、环境、时间、结果；
- 附失败日志或截图路径；
- 未执行的项目保持“未验证”；
- 不删除原有测试，不用 mock 数据冒充真实服务器操作；
- 测试服务器的模拟 shell 不能当作真实 Linux 业务命令已验证。
