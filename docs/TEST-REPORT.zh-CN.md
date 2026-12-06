# LeePanel-Docker 测试报告与验证状态

> **2026-12-06 / v1.0.30：** [当前 AI 运维验收记录](AI-MANAGEMENT-PROGRESS.zh-CN.md)维护阶段 B–E 及发布证据；[阶段 A 快照](AI-MANAGEMENT-STAGE-A-SNAPSHOT.zh-CN.md)保留早期独立验证结果。下面的新记录与历史报告按源码时点分开，不能用旧版本的通过状态替代本次验收。

## v1.0.30 验证记录

| 层级/检查 | 结果与证据 |
|---|---|---|
| 前端类型、测试与构建 | 最终源码 CI：TypeScript、74/74 tests、桌面构建、Web 构建全部通过 |
| Rust Web 检查 | 最终源码 CI：`cargo check` 与完整 `cargo test` 均为 180 passed / 0 failed |
| ops 引擎专项 | `cargo test --locked --no-default-features --features web web::ops::tests`：15 passed / 0 failed |
| 安全回归 | 不可变哈希、跨服务器、单次消费/跨连接并发、只读/越权、未知字段、MCP 自批拒绝、到期、撤销、紧急停用、准备期重检、授权编辑 CAS、身份保留、脱敏、结果不确定租约均通过 |
| 数据库 | 独立 ops schema1 增量事务、幂等、失败回滚、旧 schema10/配置保留、重启不重跑、备份恢复夹具，以及容器/Compose 重启持久化均通过；生产 NAS 卷未验证 |
| Linux 安装与服务 | [run 47613934071](https://github.com/hetun925/LeePanel-Docker/actions/runs/47613934071) 与 PR 复跑均通过 Ubuntu 24.04 / Debian 12 amd64 的 APT 精确版本、Docker Engine/Compose 和 systemd restart/reload |
| 防火墙 | Ubuntu UFW 与 Debian firewalld 的 enable/rule.add、实际 SSH 端口、独立 SSH 回连、持久自动回滚成功/失败均通过 |
| Gitleaks/diff | 最终历史 396 个提交、约 5.97 MB，无泄漏；源码目录和 `git diff --check` 通过 |
| GHCR/Compose | [run 47614694375](https://github.com/hetun925/LeePanel-Docker/actions/runs/47614694375)：amd64/arm64 build、两架构 Image Smoke、Compose Smoke 全部通过 |
| OCI 供应链 | index `sha256:720b34111f6f21ce74fdfee27e6b91d464b8ea2433159e16ababb7526254d3ff`；两个平台均含 SLSA provenance 与 SPDX SBOM |
| fnOS | 模拟标记、无 sudo、写入拒绝通过；真实 fnOS 识别、Docker 查询和拒写仍未验证，不能以模拟代替 |
| 官方 AI 客户端 | 结构化 MCP HTTP 工具与协议回归通过；Antigravity、Claude Code、Codex 各自原生连接/发现/计划/Web 批准/结果/刷新仍未验证 |

Windows GNU 构建使用工作区便携 MinGW、TMP/TEMP 和仅进程内 `RUSTFLAGS=-C link-arg=-Wl,--exclude-all-symbols`；不改系统环境。ops 专项日志位于开发工作区外 `D:\chatgpt\leepanel-ops-engine-tests.log`。最终完整日志以 Actions run 47613934090 为准。

本轮源码实测、模拟协议、真实 Linux、容器、fnOS 与官方客户端是不同验证层级。生产 NAS/VPS 不作为写操作测试目标。版本 `1.0.30` 已发布为 `ghcr.io/hetun925/leepanel-docker:v1.0.30`；真实 fnOS 集成与官方 AI 客户端原生流程仍不在已通过范围。

## 历史验证记录（截至 2026-11-28）

以下保留历史原文，版本号、当前结论、镜像及测试数量均只适用于当时日期和提交。

> **重要**：本文件只记录**实际执行过**的测试。没有执行过的项目必须写“未验证”，
> 不能用“工作流成功”“代码看起来没问题”“页面能打开”代替真实功能测试。
>
> 最后更新：2026-11-28（阶段 7 后追加：用户确认在真实飞牛 NAS 完成 v1.0.25 基础部署与 Web 访问；补充 1.0.26 前端测试 26/26 与 v1.0.26 发布复验）
> 对应镜像代码：`e6230c2`
> 镜像 index digest：`sha256:5484e49edc5d420bc40d57f74c8a29ab475467fe6eee68a3eacd29d9873c52f7`

## 1. 当前结论

- 已完成：上游源码静态审计、迁移方案、Dockerfile/Compose/.env 示例、GHCR 多架构工作流、部署/安全/备份文档、Web 前端 Tauri shim（含登录门禁与 HTTP 传输桥接）；README 中英文均已加入非官方 Web 版说明（保留上游介绍与 MIT 版权）。
- **已执行并通过**：前端单元测试（22/22，2026-11-27 20:31、20:41、20:45、20:54、21:35；1.0.26 追加 4 项版本说明测试后 26/26，2026-11-28 14:10）、桌面前端构建（`tsc && vite build`，20:32、20:42、21:36；1.0.26 复跑通过，2026-11-28 14:07）、Web 前端构建（`tsc && vite build --mode web`，20:41、20:45、20:54、21:37；1.0.26 复跑通过，2026-11-28 14:07）。Web 构建已确认不包含 `__TAURI_INTERNALS__`，且包含 `/api/transfer/db-import` 桥接；但这不证明浏览器端运行行为。
- **Rust Web 测试**：`cargo test --locked --no-default-features --features web` 于 2026-11-27 21:06 由本会话独立复跑，93 passed / 0 failed；本机 MinGW 需 `RUSTFLAGS=-C link-arg=-Wl,--exclude-all-symbols` 才能链接，Linux/CI 无此问题。
- **静态覆盖检查（本会话执行）**：`generate_handler!` 204 个命令与 `web/dispatch.rs` 204 个分支一一对应；前端 177 个 `invoke()` 命令全部有分发分支，参数名比对 0 个缺失。静态检查不证明运行行为。
- **本机运行验证（本会话执行，2026-11-27 20:56–20:59、21:58）**：使用协作会话构建的 Windows debug 服务端 + `dist` 静态文件，在 18092 端口验证了健康检查、静态页、匿名拒绝、恶意 Origin 拒绝、登录/登出、Cookie 属性、CSRF、`config_list`、错误口令、WebSocket 握手、凭据加密落盘、进程重启后配置保留；并用 headless Chrome 158 实际打开登录页、登录进入原版 UI、刷新保持会话、退出回到登录页，0 个 JS 异常。21:58 又在 18094 端口用 Chrome 实测：杀掉服务端再重启后，页面保持登录并自动重建 WebSocket（收到新的 `web-connected`），0 个 JS 异常。详见第 5 节。
- **SSH/SFTP/终端（本会话执行，2026-11-27 22:15–22:45）**：使用本机 Node.js `ssh2` 测试服务器（127.0.0.1:2223，独立于仓库）完成真实 SSH/SFTP 协议联调：密码登录、明文/加密私钥登录、错误私钥口令拒绝、TOFU 主机指纹确认、终端输入输出、`ssh_exec`、SFTP 列目录/读/写、HTTP 分块上传/下载、新建目录/重命名/删除、双会话输出隔离、WS 重连后 SSH 会话保持、杀掉并重启 SSH 目标后 `ssh_reconnect` 成功；并用 headless Chrome 走原版 UI 登录、点击连接、在 xterm 输入 `echo ui-terminal-ok` 并看到回显。详见第 5.4 节。
- **Docker/GHCR（本会话执行，2026-11-28 11:00）**：Actions 构建并推送多架构镜像成功（`linux/amd64` + `linux/arm64`，index digest `sha256:62d30b05…a49102`），发布 `latest` 与 `v1.0.25` 两个标签（本版本起不再生成 `sha-*`/`1.0`/`1` 浮动标签）；内置 `Smoke test amd64`、`Smoke test arm64` 在两个架构上分别启动容器，验证 `/healthz`、登录页、匿名 API/WS 拒绝、管理员登录、镜像内 `TMPDIR=/tmp`、非 root UID 10001、`/data` 0700、`master.key` 0600、无 Docker Socket、保存配置 → 重启 → 管理员与配置仍在；`Compose smoke (amd64)` 用仓库 `docker-compose.yml` 真实 `up -d`，验证只读根、`/tmp` tmpfs、登录、CSRF、重启持久化。GHCR 包可匿名读取 `latest`/`v1.0.25` 的 manifest 与 config blob（amd64/arm64 均 200），OCI 版本/修订/源码标签已实测；GitHub Release `v1.0.25` 已创建。1.0.24 及更早镜像仍以原标签保留在 GHCR。
- **v1.0.26 发布复验（GitHub Actions，2026-11-28 06:11–06:50 UTC）**：run 46115421010 的 5 个 job 全部成功——前端 26/26、Rust 93/93、桌面/Web 构建、多架构 buildx 构建与推送、amd64/arm64 Image Smoke、Compose smoke；GHCR `v1.0.26` 与 `latest` 指向同一 index `sha256:5484e49e…c52f7`，OCI 标签 `version=1.0.26`、`revision=e6230c2…`；GitHub Release 与标签 `v1.0.26` 已创建。arm64 仍为 QEMU 验证。
- **语言持久化（本会话执行，2026-11-28 00:17–00:19，headless Chrome 158）**：选择简体中文后，语言写入浏览器 localStorage 与 SQLite；清除 Cookie 模拟会话失效并重新加载，登录页仍为中文；重新登录后界面保持中文，无需再次点击语言按钮（9/9 检查通过）。另用 `--lang=en-US` 的全新浏览器配置验证：SQLite 中已保存 `zh-CN` 时，英文浏览器登录后自动切换为中文（5/5 检查通过），且用户之后手动选择 English 能在刷新后保持。
- **真实飞牛 NAS 验收（用户确认，2026-11-28）**：用户本人在真实飞牛 fnOS NAS 上完成 v1.0.25 的 GHCR 镜像拉取、Docker 容器部署、Web 页面访问与实际运行测试，确认服务正常运行。该结论来自用户口述确认，未提供截图/终端日志，也未由本开发机独立复现；SSH 凭据解密、备份恢复、压力测试仍未验证。详见 §5.7。
- **仍未验证**：真实 Ubuntu/Debian 主机上的业务命令（LNMP、站点、数据库、Redis、Docker、防火墙、监控等）、压缩/解压/复制/移动、chmod 的实际权限位、浏览器文件选择器上传/下载交互、100 MB 大文件/断点续传、旧库明文迁移样本；真实 NAS 上的 SSH 凭据解密、备份恢复和压力测试也未验证。
- 因此：**认证、SSH 连接与终端、SFTP 基础读写、多会话隔离、Docker 多架构构建/启动/持久化已有真实证据；大部分服务器管理业务模块仍不能声称通过。**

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
| 前端单元测试 | `npm test`（vitest 4.1.10） | 2026-11-27 20:31、20:41、20:45、20:54、21:35 五次，1 个文件 22/22 通过；2026-11-28 1.0.26 追加版本说明测试后 2 个文件 26/26 通过 |
| 桌面前端构建 | `npm run build`（tsc + vite 8.0.16） | 2026-11-27 20:32、20:42、21:09、21:36，通过；有 chunk >500 kB 警告 |
| Web 前端构建 | `npm run build:web`（`--mode web`） | 2026-11-27 20:41、20:45、20:54、21:09、21:37，通过；bundle 无 `__TAURI_INTERNALS__`，含 `api/transfer/db-import` |
| Rust Web 测试 | `cargo test --locked --no-default-features --features web` | 本会话 21:06 独立复跑：93 passed / 0 failed（MinGW 需额外 RUSTFLAGS） |
| 分发器覆盖 | 脚本比对 `generate_handler!`、`dispatch.rs`、前端 `invoke()` | 204/204 命令、177 个前端调用，0 个缺失参数（静态） |
| SSH/SFTP/终端端到端 | 本机 SSH 测试服务器 + HTTP/WS + headless Chrome | 2026-11-27 22:15–22:45，4 组 API/WS 测试与 1 组浏览器 UI 测试全部通过（第 5.4 节） |

> 静态检查只能证明“代码里有什么”，不能证明运行行为。

## 2. 验收项（用户要求 15 项）

| # | 验收项 | 状态 | 证据/说明 |
|---|--------|------|-----------|
| 1 | Docker 镜像可以成功构建 | ✅ 已验证 | Actions run [46098243181](https://github.com/hetun925/LeePanel-Docker/actions/runs/46098243181) 的 test/build 任务成功；当前 `latest` 与 `v1.0.25` index digest `sha256:62d3…9102`（§4） |
| 2 | Docker Compose 可以启动 | ✅ 已验证 | 同一 run 的 compose 任务真实 `docker compose up -d` 通过，healthy；发布后另由 Compose Smoke run [46098996281](https://github.com/hetun925/LeePanel-Docker/actions/runs/46098996281) 在 v1.0.25 镜像上复验（§5.5） |
| 3 | 浏览器可以正常打开登录页面 | ✅ 已验证 | headless Chrome 158 打开 18092，渲染登录表单；服务端 `/healthz` 200、`/` 含 `id="root"`（第 5 节） |
| 4 | 管理员登录与退出正常 | ✅ 已验证 | 浏览器与 curl 登录 200；退出后登录表单恢复；匿名 `/api/auth/me` 401 |
| 5 | SQLite 数据重启后不丢失 | ✅ 已验证 | 进程级已通过；容器级：Image Smoke 两架构 + Compose Smoke 均验证保存连接 → 重启 → 登录成功且 `config_list` 仍有该连接（§5.5） |
| 6 | SSH 密码登录正常 | ✅ 已验证 | 本机 `ssh2` 测试服务器：HTTP API 与浏览器 UI 均用密码登录成功；`ssh_exec` 回显正确（5.4） |
| 7 | SSH 私钥登录正常 | ✅ 已验证 | 明文私钥、带口令私钥均登录成功；错误口令被拒绝（5.4） |
| 8 | 浏览器终端能正常输入和输出 | ✅ 已验证 | headless Chrome：登录原版 UI → 点击连接 → xterm 显示欢迎语/提示符 → 输入 `echo ui-terminal-ok` → 显示回显（5.4） |
| 9 | 多台服务器能独立管理 | ✅ 已验证 | 两个并发 SSH 会话（密码 + 私钥），输出互不串线；会话级操作均带 sessionId（5.4） |
| 10 | SFTP 上传下载真实可用 | ✅ 已验证 | 列目录/读/写、HTTP 分块上传、HTTP 下载、新建目录/重命名/删除均通过（5.4）；压缩/解压/复制/移动未验证 |
| 11 | WebSocket 断线重连正常 | ✅ 已验证 | 活动 SSH 会话下断开并重连 WS，随后继续 `ssh_input`/`ssh_exec` 成功；服务端重启后浏览器自动重连并保持登录。断线期间输出仍不回放（已知限制） |
| 12 | 容器重启后服务器配置仍然存在 | ✅ 已验证 | 保存 `smoke-persist` 连接 → `docker restart` / `docker compose restart` → 重新登录并 `config_list` 仍返回该连接（§5.5） |
| 13 | amd64 镜像测试通过 | ✅ 已验证 | Actions run [46098243181](https://github.com/hetun925/LeePanel-Docker/actions/runs/46098243181) 的 `Smoke test amd64` 任务通过 |
| 14 | arm64 镜像测试通过 | ✅ 已验证 | 同一 run 的 `Smoke test arm64` 任务在 QEMU 下通过（启动、登录、持久化均成功） |
| 15 | GHCR 镜像可以拉取 | ✅ 已验证 | 包可匿名读取 manifest + config blob（amd64/arm64 均 200）；两个 smoke 均按 digest 实际 `docker pull` 并启动。未在本机用无凭据 Docker 客户端复跑 |

图例：✅ 已验证（附证据）｜⏳ 未验证｜❌ 未实现｜⚠️ 部分通过。

## 3. 自动化测试状态

### 3.1 原有单元测试（必须保留）

前端（已实际执行）：

| 测试位置 | 数量 | 执行命令 | 结果 |
|----------|-----:|----------|------|
| `tests/i18n.test.ts` | 22 | `npm test`（2026-11-27 20:31、20:41、20:45、20:54、21:35） | ✅ 22/22 通过 |
| `tests/releaseNotes.test.ts` | 4 | `npm test`（2026-11-28 14:10，1.0.26） | ✅ 4/4 通过 |
| 前端测试合计 | 26 | `npm test`（2026-11-28 14:10，1.0.26） | ✅ 2 个文件 26/26 通过 |
| 桌面前端构建 | — | `npm run build`（20:32、20:42、21:09、21:36；1.0.26 于 14:07 复跑） | ✅ 通过（仅 chunk 体积警告） |
| Web 前端构建 | — | `npm run build:web`（20:41、20:45、20:54、21:09、21:37；1.0.26 于 14:07 复跑） | ✅ 通过（仅 chunk 体积警告；无 Tauri IPC） |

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
| 容器重启数据保留 | 持久化 | ✅ Image Smoke（两架构）与 Compose Smoke 均实测重启后配置仍在 |
| amd64/arm64 启动 | 多架构 | ✅ 两个架构均通过容器启动、登录与持久化检查（Image Smoke 46026075640） |

## 4. GitHub Actions / GHCR 状态

- 工作流：`.github/workflows/docker-publish.yml`
- 触发：`main` push / 手动；Git 标签不再触发重复构建
- 平台：`linux/amd64,linux/arm64`
- 推送：GHCR，`GITHUB_TOKEN`，`packages: write`
- 构建前测试任务：`npm test`、`npm run build`、`cargo test --locked --no-default-features --features web`（任一失败则不发布镜像）
- 冒烟：拉取构建 digest，启动容器，检查 `/healthz`、登录页 HTML、匿名 `/api/auth/me` 与匿名 WebSocket 401、恶意 `Origin` 登录 403、管理员登录与 Cookie `HttpOnly; SameSite=Strict`、缺失 CSRF 403、带 CSRF 的已认证 `config_list`、错误口令被拒绝、未认证 API 401/403、非 root UID 10001、`/data` 0700、`master.key` 0600、无 Docker Socket、保存配置 → 重启 → 管理员与配置仍在。
- 构建运行（1.0.25）：<https://github.com/hetun925/LeePanel-Docker/actions/runs/46098243181>（test / build / amd64 / arm64 / compose 全部成功，2026-11-28 11:00 北京时间，提交 `c06f467`）。
- 历史：首次 Docker Publish（run 46019750562）的内置 smoke 因测试脚本对宿主临时目录执行 `ls` 失败，产品检查均已通过；提交 `86bd381` 改为 `docker exec … test -s /data/data.db` 后，独立 Image/Compose Smoke 通过。GitHub 账号由 `ht845259223-ship-it` 改名为 `hetun925` 后，首次版本标签构建（run 46028713032）在推送阶段因旧 GHCR 命名空间失效报 `owner not found`；统一更新引用后 run 46029849737 通过。1.0.24 由 run 46032653680 发布，全部任务通过。
- 只读根加固（提交 `5956eb8`）已合并到 `main` 并随 1.0.25 发布。合并前的分支验证 run [46096506757](https://github.com/hetun925/LeePanel-Docker/actions/runs/46096506757)（2026-11-28 10:07）使用 1.0.24 镜像通过全部新增断言；合并后又对发布镜像补跑 Compose Smoke [46098996281](https://github.com/hetun925/LeePanel-Docker/actions/runs/46098996281)，在 v1.0.25 上重新验证只读根、`/tmp` tmpfs 的 `noexec/nosuid/nodev`、`/tmp` 可写、`/app` 写入被拒绝、上传私钥后 `/tmp/leepanel-keys/<id>.pem` 非空/0600、UID 10001、`/data` 0700 与 `master.key` 0600、重启后管理员与配置仍在。Image Smoke [46098985636](https://github.com/hetun925/LeePanel-Docker/actions/runs/46098985636) 另在两架构上断言镜像 config 含 `TMPDIR=/tmp`。
- 版本标签（1.0.25 起）：`latest`、`v1.0.25`（同一 digest）；不再生成 `sha-*`、`1.0`、`1` 浮动标签。OCI 标签实测 `org.opencontainers.image.version=1.0.25`、`revision=c06f467a1a5c1da1bd9444d85e19fdf95ececb66`、`source=https://github.com/hetun925/LeePanel-Docker`。旧版本的 `1.0.24`/`1.0`/`1`/`sha-36ef84f` 与 `1.0.23`/`sha-0fda7d4`、`sha-15e5bf3` 仍保留在 GHCR（本机 token 无 `delete:packages` 权限，未删除）。
- 镜像：`ghcr.io/hetun925/leepanel-docker:v1.0.25`（`latest` 同 digest）
  - index digest：`sha256:62d30b058bdd892b096b74a0e4e68125fd36da53e2db995a063e5d4b71a49102`
  - linux/amd64：`sha256:c01fba4616f59a7ac37c396770ee4cef4308ba6dff169e066a475fae33f5d3e1`
  - linux/arm64：`sha256:98e357a9d7118476c50875e962b1dce102a6b36bb166b53eb775ca9881c70f09`
- GHCR 包：匿名 registry token 可读取 `latest` 与 `v1.0.25` 的 OCI index、两个架构的 manifest 与 config blob（均 200），说明包为 public；本机没有 Docker 客户端，未用无凭据 `docker pull` 复跑（GITHUB_TOKEN 无权限修改包可见性，但包当前已是 public）。GitHub Release：<https://github.com/hetun925/LeePanel-Docker/releases/tag/v1.0.25>（标签指向 `c06f467`，非 draft/prerelease）。

## 5. 运行验证记录（2026-11-27 20:56–23:35）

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

### 5.3 仍需真实 Linux 环境的验收（未执行）

1. 对真实 Ubuntu/Debian 主机验证 SSH 密码/私钥登录与终端窗口尺寸；
2. 文件管理：100 MB 大文件分块上传/断点续传、下载 SHA-256、压缩/解压、复制/移动、chmod 实际权限位；
3. LNMP、站点、SSL、数据库、Redis、Docker、监控、防火墙、BBR、apt 等业务模块的真实命令执行；
4. 旧库明文凭据迁移样本（含迁移失败/中断路径）；
5. 浏览器文件选择器上传/下载与批量队列的完整 UI 联调。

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

### 5.5 Docker / Compose / GHCR 验证（2026-11-27 23:20–23:35）

环境：GitHub Actions `ubuntu-latest` runner（非本机；本机仍无 Docker）。镜像由 `build-push-action` 构建并推送，两个 smoke 工作流均按 digest 拉取同一镜像。

| 检查 | Image Smoke（amd64 + arm64） | Compose Smoke（amd64） |
|------|------------------------------|-------------------------|
| `/healthz` | ✅ 两架构均 200 | ✅ healthy |
| 静态首页 | ✅ 含 `id="root"` | ✅ 含 `id="root"` |
| 匿名 `/api/auth/me` | ✅ 401 | 未重复检查（镜像相同） |
| 匿名 WebSocket 升级 | ✅ 401 | 未重复检查 |
| 管理员登录 | ✅ 200，拿到 CSRF | ✅ 200，拿到 CSRF |
| 保存配置 | ✅ `config_save` 200 | ✅ `config_save` 200 |
| 非 root | ✅ UID 10001 | ✅ UID 10001 |
| `/data` / `master.key` | ✅ 0700 / 0600 | ✅ 0700 / 0600 |
| Docker Socket | ✅ 容器内不存在 | ✅ 容器内不存在 |
| 重启后管理员 | ✅ 重新登录 200 | ✅ 重新登录 200 |
| 重启后配置 | ✅ `config_list` 仍含 `smoke-persist` | ✅ `config_list` 仍含 `compose-persist` |
| GHCR 匿名读取 | — | ✅ index / manifest / config blob 均 200（两架构） |

运行链接：Image Smoke <https://github.com/hetun925/LeePanel-Docker/actions/runs/46026075640>；Compose Smoke <https://github.com/hetun925/LeePanel-Docker/actions/runs/46026070423>。2026-11-28 的 run <https://github.com/hetun925/LeePanel-Docker/actions/runs/46032653680> 再次通过内置 `Smoke test amd64`、`Smoke test arm64` 与 `Compose smoke (amd64)`，对应 `latest` digest `sha256:a879…fb17`（1.0.24）。更早的 1.0.23 由 run 46029849737 发布（digest `sha256:6a29…2637`）。

2026-11-28 的只读根加固先在分支 `deploy/readonly-root`（提交 `5956eb8`）上由 run <https://github.com/hetun925/LeePanel-Docker/actions/runs/46096506757> 以真实 Docker Compose 复验：`compose read-only root OK`、`compose /tmp hardening options OK`、`compose /tmp writable OK`、`compose read-only /app probe OK`、`compose /tmp key materialization OK`、`compose data permissions OK (700/600), no docker socket`、`compose restart OK`、`compose admin persisted across restart OK`、`compose config persisted across restart OK` 均通过。该加固已合并到 `main` 并随 1.0.25 发布，NAS 上的容器未改动。

1.0.25 发布后，又对发布镜像补跑了两组独立验证：Image Smoke <https://github.com/hetun925/LeePanel-Docker/actions/runs/46098985636>（amd64/arm64 均成功，日志含 `image TMPDIR=/tmp OK`）与 Compose Smoke <https://github.com/hetun925/LeePanel-Docker/actions/runs/46098996281>（成功，日志含 `compose read-only root OK`、`compose /tmp hardening options OK`、`compose /tmp writable OK`、`compose read-only /app probe OK`、`compose /tmp key materialization OK`、`compose data permissions OK (700/600), no docker socket`、`compose restart OK`、`compose admin persisted across restart OK`、`compose config persisted across restart OK`）。发布构建 run <https://github.com/hetun925/LeePanel-Docker/actions/runs/46098243181> 的 test/build/amd64/arm64/compose 全部成功，镜像 `v1.0.25`/`latest` 的 index digest 为 `sha256:62d30b05…a49102`。

说明：首次 Docker Publish 的内置 smoke 在“数据目录有文件”这一步用宿主 `ls` 检查 UID 10001 拥有的临时目录，因权限不足失败；同一日志中 health、登录、Cookie、CSRF、非 root 等产品检查均已通过。修正测试脚本后，独立 Image Smoke/Compose Smoke 全部通过。该失败是测试脚本缺陷，不是镜像启动缺陷；保留记录以说明修复过程。

### 5.6 /data 冷备份与恢复演练（2026-11-28 11:25，北京时间）

环境：GitHub Actions `ubuntu-latest`（`workflow_dispatch`），run
[46102758627](https://github.com/hetun925/LeePanel-Docker/actions/runs/46102758627)，
head `0c81605`，镜像 `ghcr.io/hetun925/leepanel-docker:v1.0.25`（index digest
`sha256:62d30b058bdd892b096b74a0e4e68125fd36da53e2db995a063e5d4b71a49102`），
临时 Alpine `3.20@sha256:d9e853…a4b6bc`。工作流只使用 run-id 命名的临时容器/卷，
未接触 NAS 或生产数据。

| 检查 | 结果 |
|------|------|
| 镜像 digest | ✅ 与 1.0.25 发布 digest 一致 |
| 基线容器健康 | ✅ 新建卷、`LEEPANEL_ADMIN_PASSWORD_FILE` 注入管理员，`/healthz` 通过 |
| 保存配置 | ✅ `config_save` 200 |
| 上传并读回加密私钥 | ✅ `POST /api/keys` 200，返回 `vault-key:` ref；读回内容与上传文件逐字节一致 |
| 冷备份 `/data` | ✅ tar 包包含 `data.db` 与 `master.key`（9,797 字节） |
| 清空卷并恢复 | ✅ `rm -rf /data/*` 后解压、`chown -R 10001:10001 /data` |
| 恢复后登录/配置/私钥 | ✅ 管理员登录 200、`config_list` 仍有 `drill-persist`、私钥读回一致 |
| 恢复后权限 | ✅ `master.key` 0600，`data.db` uid 10001（证明 `-o` 解压后的 chown 生效） |
| 只恢复数据库的负向验证 | ✅ 无 `master.key` 时返回 400，错误文本含 `Failed to decrypt credential` |
| 清理 | ✅ 容器与临时卷删除；日志中的 `No such container` 来自对已删除容器的 `docker logs`，不影响结论 |

结论：本次演练成功。它验证的是 `/data` 冷备份/恢复链路和加密凭据对 `master.key`
的依赖，不覆盖浏览器 UI、真实 SSH 连接、NAS SMB/NFS、反向代理 TLS 或
升级/回滚（见第 6 节）。这是本项目第一次实际执行恢复演练；此前只有文档与静态检查。

### 5.7 真实飞牛 NAS 验收（用户确认，2026-11-28）

用户本人在真实飞牛 fnOS NAS 环境完成 v1.0.25 部署并亲自测试，确认服务正常工作。
按用户明确确认的范围，仅以下四项记为通过：

| 验收项 | 结果 | 证据来源 |
|--------|------|----------|
| v1.0.25 GHCR 镜像拉取 | ✅ 用户确认 | 用户在真实 NAS 环境拉取 |
| Docker 容器部署 | ✅ 用户确认 | 用户在真实 NAS 部署并启动容器 |
| Web 页面访问 | ✅ 用户确认 | 用户确认页面可正常打开 |
| 实际运行测试 | ✅ 用户确认 | 用户确认服务正常运行 |

**证据边界**：以上四项来自用户口述确认，未附截图、终端日志或镜像 digest；
本开发机（公司电脑）无法直连该 NAS，未独立复现。该记录不能替代独立测试。
SSH 凭据解密、备份恢复、压力测试未验证，不得标记为通过。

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
- 本机无 Docker；镜像构建、双架构启动、Compose 与持久化验证均在 GitHub Actions runner 上完成，未在本机 Docker 上重复；
- Docker/Compose 测试覆盖健康检查、认证、CSRF、非 root、文件权限、数据持久化与 GHCR 匿名读取；用户已在真实飞牛 NAS 完成 v1.0.25 基础部署与 Web 访问确认（用户口述），但 SMB/NFS 挂载、反向代理 TLS、升级回滚演练、SSH 凭据解密、备份恢复和压力测试仍未验证；
- `LEEPANEL_TRUST_PROXY=true` 时服务端取 `X-Forwarded-For` 的第一个值；反向代理必须覆盖而不是追加该头（部署文档示例已改为 `$remote_addr`），否则登录限速可被伪造 IP 绕过；
- 旧库明文迁移失败/中断时，`/tmp` 下的迁移快照清理路径尚未实测；容器内仅 UID 10001 可读；
- 浏览器上传的私钥在连接时会解密到容器内 `/tmp/leepanel-keys/`（模式 0600）供 russh 读取，进程关闭/重启时清理，但 SSH 会话断开时不会立即删除；这是已知加固项，未在本期整改；
- 本机 Windows GNU 工具链无法完成 desktop feature 的 `cargo check`（`tauri-build` 资源步骤报 os error 3）；桌面前端 `npm run build` 已通过，桌面 Rust 端未在本机编译验证，桌面代码与配置均保留；
- 上游桌面打包工作流 `.github/workflows/build.yml` 已改为仅手动触发（`workflow_dispatch`），避免本仓库的 `v*` 标签误发布桌面安装包；桌面代码与工作流本身仍保留，可手动运行。

## 7. 诚实声明

本文件只记录实际执行过的测试，并明确区分“真实协议联调”与“真实 Linux 主机业务验证”。后续每次更新必须：

- 写明执行命令、环境、时间、结果；
- 附失败日志或截图路径；
- 未执行的项目保持“未验证”；
- 不删除原有测试，不用 mock 数据冒充真实服务器操作；
- 测试服务器的模拟 shell 不能当作真实 Linux 业务命令已验证。
