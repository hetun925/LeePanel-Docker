# Changelog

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
