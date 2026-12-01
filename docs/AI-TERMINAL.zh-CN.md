# AI 终端（MCP + SSH）实现说明

日期：2026-12-01
状态：**已完成 SSH 会话刷新恢复、AI 终端结果摘要/折叠与按需详情、以及 MCP 7 工具/Token/审批/审计全面加固；本地通过全部前端单测（64/64）、Rust Web 单测与真实 SSH2 集成测试（120/120）及无头 Chrome 浏览器刷新恢复 E2E 验收；本次修复尚未构建 GHCR 镜像或部署到生产 NAS，数据库结构未变；尚未用 Codex/Claude Code 官方客户端验收。**

## 1. 已实现范围

- 前端一级导航「AI 终端」及独立页面：状态、令牌、客户端连接说明、SSH 授权、工具清单、待审批队列、执行记录。
- 后端 MCP 端点：`POST /api/mcp`，JSON-RPC 2.0 over HTTP，协议版本声明 `2024-11-05`。
- 独立 Bearer Token：创建时只返回一次明文，服务端只保存 SHA-256 哈希；默认 30 天过期，支持撤销。
- 服务器/工具授权：按 **MCP Token** 隔离，只保存服务器 ID、工具、命令策略、审批开关和过期时间，不保存 SSH 凭据。
- 工具执行：`ssh_list_servers`、`ssh_get_status`、`ssh_exec`、`docker_list`、`docker_logs`、`docker_restart`、`system_logs`。
- 人工审批：`ssh_exec` 在 `approval-required` 策略下、以及 `docker_restart` 始终进入待审批队列；`docker_restart` 在 UI 中需要二次点击确认；批准后重试同一调用才执行。
- 审计与执行记录：写入现有 `op_log`，面板默认展示精简结果摘要（错误优先，stdout/stderr/退出码/截断标记分离），完整详情按需通过 `ai_terminal_execution_get` 展开与收起；后端对单次执行施加独立 UTF-8 安全字节上限（stdout 32 KiB、stderr 32 KiB、error 4 KiB），所有工具响应、异常出口、摘要、详情与审计均经统一脱敏。
- 限流与边界：每 Token 每分钟 60 次、最多 2 个并发、SSH 连接 20 秒（握手不持有全局 `ssh_mgr` 锁）、命令最长 60 秒（含 sudo 探测/通道打开/读取总截止时间）、命令 8 KiB、工具输出分流限额（stdout 32 KiB + stderr 32 KiB + error 4 KiB）。
- 安全边界：不返回 SSH 密码、私钥、passphrase 或 MCP Token；Token 不写日志；SSH 凭据继续走现有 vault/加密机制。

## 2. 后端文件与路由

| 路径 | 作用 |
| --- | --- |
| `src-tauri/src/web/mcp.rs` | Token、授权、审批、MCP JSON-RPC、工具执行、限流、审计 |
| `src-tauri/src/web/mod.rs` | 注册 `/api/mcp` 路由并初始化 MCP 启动时间 |
| `src-tauri/src/web/dispatch.rs` | 面板使用的 `ai_terminal_*` 命令 |

面板命令：

```text
ai_terminal_status                 读取 MCP 状态、令牌、待审批、执行记录摘要
ai_terminal_execution_get          按执行 ID 按需读取单条受限且脱敏后的完整详情
ai_terminal_create_token           创建一次性 Token
ai_terminal_revoke_token           撤销 Token（同时使关联待审批/已审批记录失效）
ai_terminal_approve                批准待审批操作（校验令牌、授权与目标服务器未漂移）
ai_terminal_deny                   拒绝待审批操作
ai_terminal_authorizations_get     读取授权
ai_terminal_authorizations_set     保存授权（校验 RFC3339 有效期并覆盖权威服务器主机/用户名）
```

## 3. 存储

没有新增数据库表，复用现有 `settings` 表：

| 键 | 内容 |
| --- | --- |
| `mcp.tokens.v1` | Token 记录（含 SHA-256 哈希、前缀、时间、撤销状态；撤销后支持轮换） |
| `mcp.authorizations.v1` | 服务器/工具授权 |
| `mcp.approvals.v1` | 待审批/已审批操作（10 分钟过期，单次消费防重放） |
| `mcp.executions.v1` | 最近 200 条执行记录摘要（不含大体积 stdout/stderr） |
| `mcp.execution_details.v1` | 对应执行记录的按需详情（stdout/stderr/error 各自脱敏与限额） |

授权记录包含 `tokenId`，`tools/list`、`ssh_list_servers` 和每个工具调用都只匹配当前 Bearer Token 的授权；不同客户端可以配置不同的服务器/工具集合。

## 4. MCP 协议

客户端请求：

```http
POST /api/mcp
Authorization: Bearer <token>
Content-Type: application/json
```

支持的方法：

- `initialize`
- `notifications/initialized`
- `ping`
- `tools/list`
- `tools/call`

`tools/list` 只返回当前 Token 的授权集合中存在的工具。`tools/call` 返回 MCP `content` 数组；待审批时返回：

```json
{
  "status": "pending_approval",
  "approvalId": "...",
  "message": "Human approval is required. Approve it in LeePanel AI Terminal, then retry the same tool call."
}
```

批准后在面板中点击「批准」，客户端用完全相同的参数重试；服务端比对工具、服务器和参数哈希后才执行，并把审批标记为 used。

## 5. 工具与策略

| 工具 | 参数 | 风险 | 审批 |
| --- | --- | --- | --- |
| `ssh_list_servers` | 无 | 只读 | 否 |
| `ssh_get_status` | `serverId` | 只读 | 否 |
| `ssh_exec` | `serverId`, `command`, `timeoutSec?` | 只读命令 | 默认是；只允许内置只读命令，自由命令拒绝 |
| `docker_list` | `serverId` | 只读 | 否 |
| `docker_logs` | `serverId`, `container`, `tail?` | 只读 | 否 |
| `docker_restart` | `serverId`, `container` | 高风险 | 始终是 |
| `system_logs` | `serverId`, `lines?` | 只读 | 否 |

`read-only` / `allowlist` 当前只允许 `uptime`、`df -h`、`free -m`、`uname -a`、`whoami`、`id`、`cat /etc/os-release`、`docker ps`、`docker ps -a`。更高阶的命令白名单需要后端配置和测试，不能用前端拼接。

## 6. 安全边界

- `/api/mcp` 需要 Bearer Token；没有 Token 的请求返回 401。
- Token 只保存 SHA-256 哈希；明文只在创建响应中出现一次。
- 每个 Token 每分钟 60 次、最多 2 个并发；超时和输出有上限。
- SSH 连接复用现有 `SshManager`、vault 加密、known_hosts/TOFU 校验和 sudo 模型。
- 首次连接的未知主机密钥不会在 MCP 后台静默信任；连接会超时失败，需先在 LeePanel UI 中完成首次信任。
- `ssh_exec` 不是自由 shell：只允许 `uptime`、`df -h`、`free -m`、`uname -a`、`whoami`、`id`、`cat /etc/os-release`、`docker ps`、`docker ps -a` 等固定只读命令；自由命令直接拒绝。`auth_mode=sudo` 的连接在 MCP 中禁用，避免 sudo 密码经 stdin 泄露。
- `docker_restart` 始终需要审批；容器名经过 `permissions::validate_container_name`。
- 执行记录和审计中的命令/结果做基础脱敏，但日志内容本身仍可能包含敏感信息，必须继续按最小权限和审批策略使用。

## 7. 验证结果与未验证项

### 已验证（2026-12-01 修复复验）

| 检查 | 结果 |
|---|---|
| 前端类型检查/构建 | `npx tsc --noEmit`、`npm run build`、`npm run build:web` 全部通过 |
| AI 前端测试 | `tests/ai-terminal.test.tsx` 19/19 通过（摘要/展开收起/详情加载/脱敏/授权隔离） |
| 全量前端测试 | `npm test` 7 个测试文件、64/64 通过（含 `ssh-recovery`、`web-events`、`web-core`、`ssh-recovery-hook`、`ai-terminal`、`i18n`、`releaseNotes`） |
| Rust Web 编译 | `cargo check --locked --no-default-features --features web` 及 `--bins` 通过 |
| Rust Web 测试（含真实 SSH2 集成） | `cargo test --lib --locked --no-default-features --features web` 120/120 通过（含 `web::mcp::tests` 17 项、`web::sessions::tests` 7 项、`web::integration_tests` 2 项真实回环 SSH2 E2E） |
| 无头 Chrome 浏览器刷新恢复 + AI 终端 E2E | `LEEPANEL_CHROME_E2E=1` 运行通过：真实登录 → 连接回环 SSH2 → 执行命令 → 浏览器 `Page.reload()` 自动恢复同一交互 Shell → 再次执行命令成功（服务端计数器证实 `run_once_count=1` 且未新建额外 SSH/PTY/Shell） → 主动断开后刷新不恢复 → AI 终端摘要与按需展开/收起验证通过 |
| Gitleaks 8.30.1 | 全量 Git 历史（385 commits）与新增/修改源码、测试、文档目录均 0 泄漏（未修改 `.gitleaksignore`） |
| 历史 NAS 生产部署（v1.0.28） | 生产环境仍停留在 v1.0.28；本次修复未构建 GHCR 镜像、未部署 NAS、未触碰生产数据 |

### 未验证 / 限制

1. **未用 Codex/Claude Code 官方客户端验收**：已用本地 HTTP JSON-RPC MCP 客户端完成 `initialize`、`tools/list`、`tools/call` 全链路；尚未验证官方客户端的实际 MCP 配置格式。
2. **本次修复尚未部署生产**：GHCR 镜像构建工作流已调整为 `main` push 仅执行测试、镜像构建/推送仅由 `workflow_dispatch` 手动触发；尚未构建新镜像或升级生产 NAS。
3. **TLS/反向代理未验收**：本地集成与无头 Chrome E2E 使用回环 HTTP。
4. **传输仅为 JSON 响应**：未实现 SSE/streaming 事件；若客户端只接受 SSE，需要在下一阶段补齐或确认其 HTTP JSON 支持。
5. **客户端配置未预置**：页面只显示真实 endpoint 和一次性 Token，不伪造 Codex/Claude Code 的配置字段；下一阶段按各客户端实际文档生成并验证。
6. **全局 SSH 锁阻塞已解除**：MCP `connect_server` / `disconnect_server` 已改为锁外执行握手与断连，并由并发回归测试 `connect_server_does_not_hold_global_ssh_lock_during_handshake` 验证；高并发多服务器压测仍可在后续补充。

## 8. 生产部署（v1.0.28，2026-11-29）

| 项 | 值 |
|---|---|
| 发布提交 | `a957768`（main；tag `v1.0.28`） |
| 生产镜像 | `ghcr.io/hetun925/leepanel-docker:v1.0.28`（同时 `latest`） |
| 镜像 index digest | `sha256:0a2f17dc59b2bcac2fb3fc0490112c18216f005f684b84b13f4df98280ba3f6c` |
| 平台 digest | amd64 `sha256:4d5248add38569751109443278ef6a614c43c0f30d23ecea0cdabc48c8df61e1`；arm64 `sha256:350e5999c0d2b4c25cdb5e333e3d6dac149805b4ea4f471489e0a2795a99b341` |
| CI 运行 | GitHub Actions run `46244885085`：前端 32/32、Rust 100/100、桌面/Web 构建、多架构推送、amd64/arm64 smoke、Compose smoke 全部通过 |
| NAS 容器 | `leepanel`，端口 `18090` |
| 数据卷 | `leepanel-data`（现有 `data.db` 与 `master.key` 保留，数据库结构未变） |
| 运行状态 | `running (healthy)`，UID 10001，只读根文件系统，`cap_drop: ALL`，`no-new-privileges`，`/tmp` tmpfs，`Privileged=false` |
| 升级备份 | `/vol1/1000/docker/leepanel/leepanel-data-20261129-pre-v1.0.28.tgz`（98,065 字节）及 `.sha256`；Compose 与 `.env` 副本同目录；v1.0.27 备份仍保留 |
| 回滚 | 停止并删除新容器，`docker rename leepanel-v1.0.27-rollback leepanel` 后启动；v1.0.26 回滚容器也仍保留；或按恢复指南恢复 |
| 预览容器 | `leepanel-ai-terminal`（18095）已在生产验收后停止并删除；预览数据目录保留 |

v1.0.28 修复了「复制连接配置」按钮：顶部按钮和三个客户端卡片现在会复制真实 endpoint、JSON-RPC 2.0 over HTTP 协议和 Bearer 占位符，不再因为后端未返回客户端配置而永久禁用；复制内容不包含真实令牌。

生产升级使用一次性的辅助容器（挂载 Docker socket）执行：停止旧容器做冷备份 → 用 v1.0.28 创建新容器（保留原环境变量、网络、数据卷和 hardening）→ 重命名旧容器为 `leepanel-v1.0.27-rollback` → 启动新容器并等待 healthcheck。`docker-compose.override.yml` 已固定 `v1.0.28` 并保留只读根/`cap_drop`/`no-new-privileges`，供后续 Compose 重建使用。

升级后生产容器仍以 UID 10001 非 root 运行，未挂载 Docker socket，未使用 host 网络。AI Terminal 的具体协议、工具和限制见前文。

## 9. 下一阶段

1. 把 AI Terminal 专项测试和真实 SSH fixture 集成纳入 CI 阻断项（当前 CI 已运行前端/Rust 测试和镜像 smoke）。
2. 用 Codex/Claude Code 官方客户端完成 `initialize` → `tools/list` → `tools/call` 全链路，并按实际客户端文档验证配置格式。
3. 在本地 SSH fixture 基础上补充超时、并发和已知主机指纹变更的负向测试。
4. 补充大输出（>2 MiB）和并发/审计压力测试，确认截断标记在真实链路上可见。
5. 对生产部署做一次独立安全复审；后续版本沿用 v1.0.28 的冷备份、回滚容器和切换流程。不得默认开放公网。
