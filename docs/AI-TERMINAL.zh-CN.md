# AI 终端（MCP + SSH）实现说明

日期：2026-11-29
状态：**第二阶段代码已通过 Web 目标编译、Rust 单元测试和本地 MCP + SSH fixture 集成测试；已在 NAS 部署独立预览容器（非生产 v1.0.26），生产容器未升级；尚未用 Codex/Claude Code 官方客户端验收。**

## 1. 已实现范围

- 前端一级导航「AI 终端」及独立页面：状态、令牌、客户端连接说明、SSH 授权、工具清单、待审批队列、执行记录。
- 后端 MCP 端点：`POST /api/mcp`，JSON-RPC 2.0 over HTTP，协议版本声明 `2024-11-05`。
- 独立 Bearer Token：创建时只返回一次明文，服务端只保存 SHA-256 哈希；默认 30 天过期，支持撤销。
- 服务器/工具授权：按 **MCP Token** 隔离，只保存服务器 ID、工具、命令策略、审批开关和过期时间，不保存 SSH 凭据。
- 工具执行：`ssh_list_servers`、`ssh_get_status`、`ssh_exec`、`docker_list`、`docker_logs`、`docker_restart`、`system_logs`。
- 人工审批：`ssh_exec` 在 `approval-required` 策略下、以及 `docker_restart` 始终进入待审批队列；`docker_restart` 在 UI 中需要二次点击确认；批准后重试同一调用才执行。
- 审计与执行记录：写入现有 `op_log`，并在面板中保留最近 200 条执行记录；命令/结果经过基础脱敏。
- 限流与边界：每 Token 每分钟 60 次、最多 2 个并发、SSH 连接 20 秒、命令最长 60 秒、命令 8 KiB、输出 64 KiB。
- 安全边界：不返回 SSH 密码、私钥、passphrase 或 MCP Token；Token 不写日志；SSH 凭据继续走现有 vault/加密机制。

## 2. 后端文件与路由

| 路径 | 作用 |
| --- | --- |
| `src-tauri/src/web/mcp.rs` | Token、授权、审批、MCP JSON-RPC、工具执行、限流、审计 |
| `src-tauri/src/web/mod.rs` | 注册 `/api/mcp` 路由并初始化 MCP 启动时间 |
| `src-tauri/src/web/dispatch.rs` | 面板使用的 `ai_terminal_*` 命令 |

面板命令：

```text
ai_terminal_status                 读取 MCP 状态、令牌、待审批、执行记录
ai_terminal_create_token           创建一次性 Token
ai_terminal_revoke_token           撤销 Token
ai_terminal_approve                批准待审批操作
ai_terminal_deny                   拒绝待审批操作
ai_terminal_authorizations_get     读取授权
ai_terminal_authorizations_set     保存授权
```

## 3. 存储

没有新增数据库表，复用现有 `settings` 表：

| 键 | 内容 |
| --- | --- |
| `mcp.tokens.v1` | Token 记录（含 SHA-256 哈希、前缀、时间、撤销状态） |
| `mcp.authorizations.v1` | 服务器/工具授权 |
| `mcp.approvals.v1` | 待审批/已审批操作（10 分钟过期） |
| `mcp.executions.v1` | 最近 200 条执行记录 |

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

### 已验证

| 检查 | 结果 |
|---|---|
| 前端类型检查/构建 | `npx tsc --noEmit`、`npm run build`、`npm run build:web` 通过 |
| Rust Web 编译 | `cargo check --no-default-features --features web` 通过 |
| Rust Web 测试 | `cargo test --no-default-features --features web` 100/100 通过 |
| known_hosts RSA 别名 | `known_hosts_rsa_algorithm_aliases_share_the_trusted_key` 通过：`ssh-rsa` 与 `rsa-sha2-256`/`rsa-sha2-512` 共享同一可信指纹，精确条目优先 |
| SSH 输出硬上限 | `exec_output_capture_is_bounded` 通过：stdout/stderr 各限制 2 MiB，超限截断并标记 |
| MCP Rust 测试 | `web::mcp::tests` 5/5 通过 |
| AI 前端测试 | `tests/ai-terminal.test.tsx` 5/5 通过 |
| 全量前端测试 | 123/130；7 项为既有 Task 4 失败（Terminal 4、HostKeysDialog 1、App 上传锁 1、Web 上传并发 1），未计为本次通过 |
| 本地 MCP + SSH 集成 | 真实 Web 服务 + Paramiko SSH fixture：7 个工具、审批流、Token 隔离和负向检查通过 |
| RSA 别名复验（修复后） | 仅写入单一 `ssh-rsa` known_hosts 条目，russh 按 `rsa-sha2-*` 协商仍通过全部 7 个工具与审批流 |
| NAS 独立预览部署 | 镜像 digest 与 CI 一致；容器 `leepanel-ai-terminal` 以 UID 10001 运行并通过 healthcheck；生产 `leepanel:v1.0.26` 未改动 |
| Gitleaks 8.30.1 | staged diff 与新功能 commit 0 泄漏 |

### 未验证 / 限制

1. **未用 Codex/Claude Code 官方客户端验收**：已用本地 HTTP JSON-RPC MCP 客户端完成 initialize、tools/list、tools/call；尚未验证官方客户端的实际 MCP 配置格式。
2. **未跑生产 SSH/Docker 工具**：已在 NAS 部署独立预览容器并验证 healthcheck；预览中未连接真实生产 SSH 服务器，也未对生产容器执行工具调用。
3. **TLS/反向代理未验收**：本地集成使用 HTTP。
4. **known_hosts RSA 别名已修复并复验**：`KnownHostsManager::find` 在精确匹配失败后按 RSA 算法族回退（`ssh-rsa` ↔ `rsa-sha2-256`/`rsa-sha2-512`），精确条目的指纹变更仍会被拒绝而不是回退。单元测试与单一 `ssh-rsa` 条目的真实 SSH 协议集成均通过；真实 NAS 主机密钥场景仍待生产验收。
5. **传输仅为 JSON 响应**：未实现 SSE/streaming 事件；若客户端只接受 SSE，需要在下一阶段补齐或确认其 HTTP JSON 支持。
6. **客户端配置未预置**：页面只显示真实 endpoint 和一次性 Token，不伪造 Codex/Claude Code 的配置字段；下一阶段按各客户端实际文档生成并验证。
7. **SSH 输出内存上限已修复**：`ssh.rs::session_exec_with_output` 在读取过程中对 stdout/stderr 各施加 2 MiB 硬上限，超限立即截断并追加 `[output truncated]`，不再依赖 EOF 后截断。已由单元测试覆盖；2 MiB 以上的真实远端大输出未做压力测试。
8. **全局 SSH 锁**：MCP 连接期间仍可能阻塞面板其他 SSH 操作，下一阶段需要拆分连接与会话锁。

## 8. 独立预览部署（2026-11-29）

| 项 | 值 |
|---|---|
| 功能分支 | `feature/ai-terminal-mcp` |
| 预览镜像 | `ghcr.io/hetun925/leepanel-docker:ai-terminal-022b78b` |
| 镜像 digest | `sha256:ffbec2e2e530ba7e5bf9b036afb27072d48556fc2bc5bcac37df7170d2c7d654` |
| CI 运行 | GitHub Actions run `46237400202`（测试、amd64 构建、smoke 全部通过） |
| NAS 容器 | `leepanel-ai-terminal`（ID `1d6a4ba0...`） |
| 访问端口 | `18095`（生产 `leepanel` 使用 `18090`） |
| 数据目录 | `/vol1/1000/docker/leepanel-ai-terminal/data`（全新数据库，UID 10001） |
| 运行状态 | `running`，healthcheck `healthy`，重启策略 `always` |
| 生产状态 | `leepanel:v1.0.26` 仍在 18090 运行，Compose、数据卷、数据库均未修改 |

预览容器由 `fnos-cli docker container create` 创建，因此没有启用生产 Compose 的只读根文件系统（`ReadonlyRootfs=false`）和 `cap_drop: ALL`；它仍以 UID 10001 非 root 运行，`Privileged=false`，使用 bridge 网络，未挂载 Docker socket，也未使用 host 网络。预览管理员口令由部署者单独保存在开发机，不写入仓库。预览未接入 fnOS 反向代理，默认仅局域网访问，不应将 18095 直接暴露到公网。

回滚：停止并删除 `leepanel-ai-terminal` 容器即可；生产容器和 `v1.0.26` 镜像不受影响。预览镜像和数据目录保留供排查，确认不需要后再由用户决定清理。

## 9. 下一阶段

1. 在 CI 复用同一 Web 编译和测试命令，形成可重复的 Linux 构建证据。
2. 用 Codex/Claude Code 官方客户端完成 `initialize` → `tools/list` → `tools/call` 全链路，并按实际客户端文档验证配置格式。
3. 在本地 SSH fixture 基础上补充超时、并发和已知主机指纹变更的负向测试。
4. 补充大输出（>2 MiB）和并发/审计压力测试，确认截断标记在真实链路上可见。
5. 对预览容器做安全复审；需要生产发布时，另行确定版本号、切换窗口和回滚方案。不得默认开放公网。
