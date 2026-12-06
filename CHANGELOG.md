# Changelog

## 1.0.30 — 2026-12-06（候选，发布验证进行中）

### 中文

- 新增 AI 终端“审批式运维”：默认关闭的管理模式、独立 Token/服务器/工具/操作/风险/有效期授权、能力检测、持久计划、Web 人工批准、后台状态与审计；一个 Token 可继续独立授权多台服务器，MCP 无自批或直接执行入口
- 新增 `ops_capabilities`、`ops_plan`、`ops_plan_status`、`ops_cancel_plan`，严格 Schema 拒绝重复/额外字段；计划绑定规范参数、目标身份、预检查及授权版本，事务单次审批、防并发、到期/撤销/紧急停用失效，握手及准备期间实时重检
- 增加受控 APT 固定版本安装/索引刷新、官方签名源 Docker 安装、UFW/firewalld 允许规则与启用、nginx/apache2/cron/rsyslog 的 restart/reload；远程写目标限 Ubuntu 24.04 amd64、Debian 12 amd64，实际隔离 Linux 结果见验收报告
- 防火墙修改前建立备份和持久 systemd 回滚定时器，保留实际 SSH 管理端口，通过独立新 SSH 验证后才取消回滚；已有 Docker、管理器歧义及无法可靠恢复时拒绝写入，结果不确定时保留服务器写租约并要求人工核对
- SSH 主机信任按主机与端口绑定；旧 host-only 记录保留，首次使用准确端点需重新核对确认。保存其他服务器授权不会隐式重新信任身份已变化的目标
- SQLite 新增独立 ops schema1 事务迁移；旧全局 schema10、服务器配置、凭据机制及原 `/data/master.key` 保留，重启不重跑任务，提供迁移/并发/备份恢复回归
- 延续阶段 A 安全整改：修复远程参数注入、上传分块重试重复追加、无限输出/文件预览读取、退出状态误判、MCP 授权竞态及非事务迁移；旧危险 Web Docker 安装/卸载与防火墙写入口保持拒绝
- fnOS 全部新 ops 写操作拒绝，不安装或替换其自带 Docker，不读取/保存 sudo 密码，不自动修改用户组；真实 fnOS、Antigravity/Claude Code/Codex 原生客户端仍未验证。最终源码、隔离 Linux、GHCR 双架构与 Compose Smoke 证据见 [v1.0.30 发布说明](docs/AI-MANAGEMENT-RELEASE-v1.0.30.zh-CN.md)

### English

- Added approval-based operations inside AI Terminal with management disabled by default, independent token/server/tool/operation/risk/expiry grants, detected capabilities, durable plans, authenticated Web approval, background status and audit records; one token can retain separate grants for multiple servers, with no MCP self-approval or direct execution tool
- Added four strict-schema MCP tools: `ops_capabilities`, `ops_plan`, `ops_plan_status` and `ops_cancel_plan`; canonical plan integrity binds target identity, parameters, prechecks and grant revision, with transactional single-use approval, concurrency leases, expiry/revocation/emergency invalidation and dispatch-time authorization checks
- Added controlled fixed-version APT installs/index refresh, signed official Docker installation, UFW/firewalld allow rules and enable, and restart/reload for a closed noncritical service list; remote writes are limited to Ubuntu 24.04 amd64 and Debian 12 amd64, subject to the recorded isolated Linux acceptance results
- Added persistent systemd firewall rollback, actual SSH-port protection and a separate identity-verified SSH probe before committing; ambiguous managers and existing Docker firewall environments are blocked, while uncertain outcomes retain a write lease for manual investigation
- Bound SSH host trust to host and port; legacy host-only entries remain stored but require confirmation for the exact endpoint. Editing another server's grant does not implicitly retrust a changed identity
- Added a separate transactional ops schema1 while keeping global schema10, existing server configuration, encrypted credentials and the original `/data/master.key`; interrupted jobs are never automatically rerun, with migration, concurrency and backup/restore regressions
- Included the preceding security audit fixes for remote argument injection, repeated upload chunks, unbounded output/preview reads, exit-status handling, MCP authorization races and migration atomicity; unsafe legacy Web Docker/firewall write paths remain blocked
- All new fnOS operations writes are blocked, including Docker replacement; no sudo-password storage or automatic group changes. Real fnOS and the three official AI clients remain unverified; final source, Linux, multi-architecture image and Compose evidence is tracked in the release report

## 1.0.29 — 2026-12-01

### 中文

- 修复 Web 端 SSH 页面刷新后连接断开的问题：新增按 Web 登录会话（`token_hash`）隔离的 `WebSessionRegistry`、256 KiB UTF-8 安全有序输出回放缓冲、交互 Shell 存活检测与空闲/分离超时回收；刷新浏览器自动附着原存活 Shell，不新建重复连接、不保存 SSH 凭据、不重放命令，主动断开或登出后不恢复
- 优化 AI 终端执行结果展示：拆分摘要（`mcp.executions.v1`）与按需详情（`mcp.execution_details.v1` / `ai_terminal_execution_get`），默认展示错误优先的简短摘要并支持展开/收起；后端施加独立 UTF-8 安全上限（stdout 32 KiB、stderr 32 KiB、error 4 KiB），区分 stdout/stderr/退出码/截断状态且不伪造退出码 0，同时修复多 Token 同服务器授权互相覆盖问题
- 全面加固 AI 终端 / MCP 7 个工具与安全边界：严格校验参数对象并拒绝额外字段和 `-` 开头容器名选项注入；审批哈希改为绑定工具名、字段名、规范化值与目标服务器并支持单次消费防重放；支持令牌撤销后轮换及审批联动失效；严格校验 RFC3339 有效期、`ssh_list_servers` 显式授权与异常出口统一脱敏；MCP SSH 握手与断连移出全局 `ssh_mgr` 锁外执行，命令超时覆盖完整探测/开通道/读取过程
- CI 工作流调整：`main` 分支 push 仅运行单元测试与构建检查，GHCR 多架构镜像构建与推送改为仅在 `main` 上通过 `workflow_dispatch` 手动触发；无数据库结构变更，升级继续保留现有 `/data` 与 `master.key`

### English

- Fixed Web SSH sessions disconnecting on page reload: added login-session-isolated (`token_hash`) `WebSessionRegistry`, a bounded 256 KiB UTF-8-safe sequenced output replay buffer, interactive shell liveness tracking, and idle/detached session reaping; browser refresh reattaches the existing live shell without duplicating connections, storing SSH credentials, or re-running commands, and never restores after manual disconnect or logout
- Improved AI Terminal execution output display: split concise error-first summaries (`mcp.executions.v1`) from on-demand details (`mcp.execution_details.v1` / `ai_terminal_execution_get`) with expand/collapse UI; enforced separate UTF-8-safe backend caps (32 KiB stdout, 32 KiB stderr, 4 KiB error), separated stdout/stderr/exit code/truncation without fabricating exit code 0, and fixed multi-token per-server authorization overwrites
- Hardened the AI Terminal / MCP server and all seven tools: strict argument validation rejecting extra fields and leading-`-` container option injection; approval hashes bound to tool, field names, normalized values, and server target with single-use replay protection; token rotation after revocation with cascading approval invalidation; strict RFC3339 expiry checks, explicit `ssh_list_servers` grant enforcement, and unified redaction on all error paths; moved MCP SSH handshake/disconnect outside the global `ssh_mgr` lock and applied end-to-end exec deadlines
- Updated CI workflow: pushes to `main` run tests and builds only, while GHCR multi-arch image publication requires manual `workflow_dispatch` on `refs/heads/main`; no database schema change, upgrades keep existing `/data` and `master.key`

## 1.0.28 — 2026-11-29

### 中文

- 修复 AI 终端页面的「复制连接配置」按钮：顶部按钮和 Codex / Claude Code / Other 三个客户端卡片现在会复制真实 endpoint、JSON-RPC 2.0 over HTTP 协议和 Bearer 占位符，不再永久禁用
- 复制内容不包含真实令牌；令牌仍只在创建时显示一次，关闭后只能撤销并重新创建
- 修正提示文案：端点未就绪时明确提示，客户端专属配置仍需按各客户端官方文档填写
- 无数据库或后端协议变更；升级继续保留现有 `/data` 与 `master.key`

### English

- Fixed the AI Terminal connection copy buttons: the top button and the Codex / Claude Code / Other client cards now copy the real endpoint, the JSON-RPC 2.0 over HTTP protocol and a bearer placeholder instead of staying permanently disabled
- The copied text never contains a real token; tokens are still shown only once at creation and must be revoked and recreated if lost
- Corrected the hints: an unready endpoint is reported explicitly, and client-specific configuration still follows each client's official documentation
- No database or backend protocol change; upgrades keep the existing `/data` and `master.key`

## 1.0.27 — 2026-11-29

### 中文

- 新增一级导航「AI 终端」和独立页面：MCP 状态、令牌、客户端连接说明、SSH 服务器授权、工具清单、待审批队列和执行记录
- 新增认证的 `POST /api/mcp` JSON-RPC 2.0 端点；令牌只保存 SHA-256 哈希，按客户端、服务器和工具授权，默认 30 天过期并可撤销
- 新增 7 个受控工具：`ssh_list_servers`、`ssh_get_status`、`ssh_exec`、`docker_list`、`docker_logs`、`docker_restart`、`system_logs`
- `ssh_exec` 只允许固定只读命令，自由命令直接拒绝；`docker_restart` 始终需要人工审批，并在 UI 中二次确认
- 修复 RSA known_hosts 在 `ssh-rsa` 与 `rsa-sha2-256`/`rsa-sha2-512` 之间的匹配；SSH 执行输出在读取中施加 2 MiB/流硬上限
- 数据库结构未变；升级继续使用现有 `/data` 卷和 `master.key`，已保存的 SSH 凭据无需重新录入
- 详见 [AI 终端实现说明](docs/AI-TERMINAL.zh-CN.md)

### English

- Added the first-level AI Terminal navigation and page: MCP status, tokens, client connection guidance, SSH server authorization, tool list, approval queue and execution history
- Added the authenticated `POST /api/mcp` JSON-RPC 2.0 endpoint; tokens are stored only as SHA-256 hashes, scoped per client/server/tool, expire after 30 days by default and can be revoked
- Added seven controlled tools: `ssh_list_servers`, `ssh_get_status`, `ssh_exec`, `docker_list`, `docker_logs`, `docker_restart`, `system_logs`
- `ssh_exec` only accepts a fixed read-only command set and rejects free-form commands; `docker_restart` always requires human approval and a second UI confirmation
- Fixed RSA known_hosts matching across `ssh-rsa` and `rsa-sha2-256`/`rsa-sha2-512`; SSH exec output now has a 2 MiB per-stream hard cap while reading
- The database schema is unchanged; upgrades keep the existing `/data` volume and `master.key`, so saved SSH credentials do not need to be re-entered
- See the [AI Terminal implementation notes](docs/AI-TERMINAL.zh-CN.md)

## 1.0.26 — 2026-11-28

### 中文

- 站点卡片的域名和目录地址去掉下划线，改为悬停高亮，界面更简洁
- 更新页版本说明只展示最近 2 个版本，完整历史通过“查看完整更新记录”打开
- 修复“查看完整更新记录”链接在 Web 版中指向当前页地址的问题
- 新增[项目恢复与重新部署指南](docs/RECOVERY.zh-CN.md)：GHCR 重新部署、源码 ZIP/bundle 恢复、NAS 数据卷恢复、升级回滚与验收清单
- 新增手动 GitHub Actions 工作流 `.github/workflows/backup-restore-drill.yml`；2026-11-28 首次演练 run 46102758627 通过（`/data` 冷备份 → 清空 → 恢复 → 权限与 `master.key` 负向验证）
- 安全记录：补充 Gitleaks 全历史扫描的 5 条已复核误报与 `.gitleaksignore` 说明

### English

- Removed underlines from the site domain and root path; both now highlight on hover for a cleaner card
- The Update page now shows only the two latest releases; older notes are available through the full changelog link
- Fixed the full-changelog link pointing at the current page URL in the web edition
- Added the [disaster recovery and redeployment guide](docs/RECOVERY.zh-CN.md): GHCR redeploy, source ZIP/bundle restore, NAS volume restore, upgrade/rollback and verification checklist
- Added the manual `.github/workflows/backup-restore-drill.yml`; its first drill (run 46102758627) passed on 2026-11-28 (cold `/data` backup → clear → restore → permissions and missing-`master.key` negative check)
- Security notes: documented the five reviewed Gitleaks false positives and the `.gitleaksignore` entries

## 1.0.25 — 2026-11-28

### 中文

- 部署加固：Compose 启用只读根文件系统，仅 `/data` 持久化，`/tmp` 使用带 `noexec,nosuid,nodev` 的 tmpfs；Compose Smoke 新增只读根、`/tmp` 可写，以及上传私钥后在 `/tmp` 落盘并保持 0600 的行为断言
- 运行时镜像默认 `TMPDIR=/tmp`（显式环境变量仍可覆盖），使临时目录位于 tmpfs
- 文档修正：管理员口令使用 Argon2id（此前交付文档误写为 bcrypt）
- 镜像只发布版本标签：`v1.0.25` 与 `latest`；不再发布 `sha-*`、`1.0`、`1` 等浮动标签
- 仓库创建 `v1.0.25` Git 标签与 GitHub Release，便于固定版本部署与回滚

### English

- Deployment hardening: Compose now uses a read-only root filesystem, with only `/data` persistent and `/tmp` on a `noexec,nosuid,nodev` tmpfs; Compose Smoke now asserts the read-only root, a writable `/tmp`, and that an uploaded key is materialized there with mode 0600
- The runtime image defaults `TMPDIR` to `/tmp` (an explicit override still wins), keeping the temporary directory on the tmpfs
- Documentation fix: admin passwords use Argon2id (the delivery doc previously said bcrypt)
- Images now publish version tags only: `v1.0.25` and `latest`; `sha-*`, `1.0`, and `1` floating tags are no longer produced
- The repository now carries a `v1.0.25` Git tag and GitHub Release for pinned deployments and rollbacks

## 1.0.24 — 2026-11-28

### 中文

- 修复重新打开页面或重新登录后，语言选择恢复为英文的问题；选择会同时保存在浏览器和 SQLite
- 语言按钮现在直接显示当前语言（例如“简体中文”）
- “更新”页面新增版本说明与完整更新记录链接
- 镜像同时发布 `1.0.24`、`1.0`、`1`、`latest` 版本标签

### English

- Fixed the selected language reverting to English after reopening or signing in again; the choice is stored in both the browser and SQLite
- The language button now shows the current language (e.g. “简体中文”)
- The Update page now shows release notes and a link to the full changelog
- Images are published with `1.0.24`, `1.0`, `1`, and `latest` tags

## 1.0.23 — 2026-11-28

### 中文

- 讨论、更新和“关于”页面的链接改为本项目仓库：<https://github.com/hetun925/LeePanel-Docker>
- 镜像同时发布 `1.0.23`、`1.0`、`1`、`latest` 版本标签
- 仓库、镜像、Compose 与文档地址从 `ht845259223-ship-it` 更新为 `hetun925`

### English

- Discussions, Update and About links now point to this repository: <https://github.com/hetun925/LeePanel-Docker>
- Images are published with `1.0.23`, `1.0`, `1`, and `latest` tags
- Repository, image, Compose, and documentation URLs moved from `ht845259223-ship-it` to `hetun925`
