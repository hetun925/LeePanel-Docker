# 阶段 A：AI / MCP、权限及持久化审计

审计日期：2026-12-05–06。基础：`main` / `7d08a8e28413ec8639e3e2b5a83df76d4e241aa7`，版本 `1.0.29`。本报告描述实际代码；本次未连接生产服务器。真实 Ubuntu/Debian、fnOS，以及 Codex / Claude Code / Antigravity 官方客户端均**未验证**。Rust 内置的 loopback russh 测试服务可验证 SSH 协议链路，但不能替代真实 Linux 系统测试。

## 功能验收矩阵

所有下列项目的真实 Linux、fnOS 列均为“未验证”。“有测试”表示代码存在，实际通过结果以本阶段汇总测试报告为准。

| 功能 | React 页面/交互 | Rust 实现 | Web 分发 | 后端权限 | 自动化覆盖 | 真实 Linux | fnOS | 判定 |
|---|---|---|---|---|---|---|---|---|
| MCP 初始化、ping、工具发现 | AI 终端提供连接配置 | `web/mcp.rs::handler/tools_list` | `/api/mcp` POST | Bearer、Origin、限流 | MCP HTTP / russh 集成测试；缺官方客户端验收 | 未验证 | 未验证 | 已实现但外部客户端未验证 |
| Token 创建、撤销、失效 | `AiTerminalPanel` 创建/撤销 | 哈希存储、30 天默认 TTL、随机 32 字节 | `ai_terminal_create_token/revoke_token` | 管理员会话、CSRF、Origin | Token 拒绝/过期/撤销回归 | 未验证 | 未验证 | 已实现但真实部署未验证 |
| 同一 Token 授权多台服务器 | 授权编辑列表 | `McpAuthorization` 一 Token 多记录 | `ai_terminal_authorizations_get/set` | Token + serverId + tool + expiresAt | 新增多服务器独立工具授权回归 | 未验证 | 未验证 | 已实现但真实部署未验证；保留此能力 |
| 工具级授权 | 按工具选择 | 7 个已登记工具；每次执行查授权 | tools/list 按授权过滤，tools/call 独立检查 | 无工具授权不能执行 | 列表和工具实际调用拒绝 | 未验证 | 未验证 | 已实现但真实部署未验证 |
| `ssh_exec` 只读限制 | 命令策略说明 | 固定完整命令白名单 | 已接线 | 即使审批通过也不能执行任意 Shell | 精确白名单、恶意参数、任意 Shell 拒绝 | 未验证 | 未验证 | 已实现但真实 Linux 未验证 |
| Docker 重启审批 | 待审批记录、批准、拒绝 | `claim_approval/decide_approval` | Web 管理员批准；MCP 同参数重试消费 | 不能从 MCP 自批；一次性消费 | 哈希碰撞、目标、并发消费、重复批准 | 未验证 | 未验证 | 部分实现：现有审批模型，不是新操作计划执行系统 |
| 审批过期与撤销 | 状态展示 | 10 分钟审批 TTL；Token/授权撤销清除未消费审批 | 已接线 | 消费时和 SSH 握手后再次检查 | 本阶段补充过期授权、撤销、目标变更 | 未验证 | 未验证 | 已实现但真实部署未验证 |
| 执行历史和明细 | 摘要行、延迟展开详情 | settings JSON 中最多 200 记录 | `ai_terminal_status/execution_get` | Web 管理员会话 | 明细、截断、摘要、脱敏测试 | 未验证 | 未验证 | 已实现但真实部署未验证 |
| 超时与输出限制 | 错误/截断提示 | 连接 20 秒，命令最高 60 秒；SSH 流限制，MCP stdout/stderr 各 32 KiB、错误 4 KiB | 已接线 | 每 Token 最多 2 个活动调用、每分钟 60 请求 | 超大 UTF-8、超时、红线脱敏 | 未验证 | 未验证 | 已实现但长任务真实状态未验证 |
| SSH 会话隔离与清理 | 复用终端 UI 的信任提示 | 每调用临时 `mcp-UUID` 会话；显式清理 | 已接线 | 独立 serverId 连接，主机信任由已有 SSH 机制执行 | 不持有全局锁的握手测试、集成测试 | 未验证 | 未验证 | 已实现但网络中断实机未验证 |
| sudo 管理能力 | 现有连接可有 sudo 配置 | MCP 显式拒绝 `auth_mode=sudo`；本阶段移除无用 sudo 密码读取 | 不提供受控 sudo 运维接口 | 不自动切换 root 或改用户组 | 代码审查 | 未验证 | 未验证 | 部分实现：未实现本任务要求的 sudo -n 管理计划预检 |
| 新 `ops_capabilities/plan/status/cancel` | 无 | 无 | 无 | 无新的操作/风险/审批有效期权限层 | 无 | 未验证 | 未验证 | 尚未实现 |
| 管理员批准并后台执行、紧急停用 | 无 | 无 | 无 | 无新计划状态机 | 无 | 未验证 | 未验证 | 尚未实现 |
| fnOS 检测和写操作兼容性 | 无专用能力页 | 没有新运维适配器 | 无 | 当前不能宣称 fnOS 管理写入安全 | 无实机测试 | 未验证 | 未验证 | 尚未实现 / 未验证 |

前端接线证据：`src/components/panels/AiTerminalPanel.tsx`、`src/lib/aiTerminal.ts`、`tests/ai-terminal.test.tsx`。Web 命令证据：`src-tauri/src/web/dispatch.rs` 的 `ai_terminal_*` 分支，`web/api.rs::invoke` 在分发前强制 session、CSRF 和 Origin。MCP 仅在 `web` feature 中编译；桌面原生命令未注册 AI 终端后端，前端会显示后端不可用，不能宣称桌面已实现同等 MCP 功能。

## 本阶段修复

1. **重复 JSON 字段**：`Json<Value>` 会在校验前覆盖同名字段。新增递归 `UniqueJson` 解码器；顶层、嵌套对象、数组内对象、Unicode 转义后重名字段均拒绝，不把攻击者字段名写入错误日志。已有额外参数拒绝保持。
2. **审批消费时使用旧授权快照**：审批消费现在按统一 `TOKEN_LOCK → AUTH_LOCK → APPROVAL_LOCK` 顺序重新校验 Token、授权及连接身份。预握手原子状态为 `claimed`，保留审批 ID；SSH 异步握手后、远程执行前再次校验审批有效期、参数哈希、Token、授权及目标，并原子变为 `used`。Token/授权撤销同时使 `claimed` 失效，因此握手中撤销后又重新授予权限不能复活旧审批。`used` 是本地提交执行的界限，之后的撤销不会中断已经提交的命令；不能把此修复描述成远端事务或无限期任务取消。进程在握手中退出留下的 `claimed` 也不能重复消费，须创建新审批。
3. **未知退出码误报成功**：SSH 未收到 ExitStatus 的 `-1` 以前变成 `None` 后仍报 success；现在返回“远程结果未知”的失败诊断。不是推断命令未产生效果。
4. **无用的 sudo 密码读取**：MCP 已拒绝 sudo 模式连接，普通模式无需读取或携带保存的 sudo 密码；现在传入 `None`，不改变既有凭据存储机制。
5. **测试审计表不匹配生产**：单元测试夹具的 op_log 字段名与生产不同，导致审计插入错误被忽略；修正夹具并验证非法 Shell 拒绝确实写入审计表。

新增回归包含：重复字段、MCP 自批/执行入口拒绝、任意 Shell 拒绝并审计、授权过期、撤销后旧快照拒绝、服务器目标变化、同一 Token 多服务器独立授权、缺失退出码错误，以及握手中的审批过期、撤销再授予、最终消费防重放。原有一次性审批和并发唯一赢家测试保留。

最终独立复核补充修复：原本不需要审批的 `ssh_exec` 在 SSH 握手后再次检查当前 `requireApproval` / `commandPolicy`，管理员期间收紧策略或出现未知策略时拒绝派发。新增 loopback SSH 测试暂停真实密码认证，通过 Web 管理员 API 改为需要审批，再放行握手，断言远端命令执行计数没有增加，客户端重试只得到待审批记录。两种策略收紧路径均覆盖。已获人工批准的原命令仍受同一固定只读白名单约束；未来新增操作/风险/命令范围需另行绑定授权版本。

## 尚需处理的安全与功能边界

- 旧审批与执行记录以 settings JSON 保存。消费原子性由单进程互斥锁提供，不是多实例数据库 CAS。当前应保持单个后端实例访问数据卷；新操作计划需要数据库事务及状态迁移。
- 现有授权保存 host/username，未保存 port 或主机密钥指纹。单次审批哈希绑定 port，但端口修改后新的只读调用仍可沿用授权；新权限模型须绑定完整服务器身份并使变更失效。
- 现有审批哈希包含版本、工具、字段名及规范化参数、serverId/host/port/username；Token 在审批记录匹配层绑定。它不包含未来操作要求的风险、预检查结果和操作版本资料，不能直接充当新 ops 计划哈希。
- 当前 `commandPolicy` 主要约束 `ssh_exec`，不是新任务要求的全局只读/审批执行权限等级。已独立授权的 `docker_restart` 始终要求人工审批。未来新增写计划仍须显式单独操作授权。
- 现有超时只证明本地等待已结束，不能确认远端进程退出；不具备长任务后台状态、进度恢复或包管理不可取消语义。审批重试模式也不等同 Web “批准并执行”模式。
- 脱敏是关键词、PEM、MCP Token 格式规则，不是对任意无标签远端秘密的识别保证。所有输出仍为不可信数据。
- 状态记录和全局审计不是同一 SQLite 事务；部分审计写失败被忽略。新管理系统需要可追溯的事务化状态和执行审计。

## SQLite 迁移审计与阶段暂停依据

原始 `db.rs` 在 schema v10 重建 connections 时没有事务；创建新表后复制失败会留下空 connections，恢复重命名又可能因同名表已存在而失败。多处旧增列错误也被忽略后仍更新 schema 版本。这是本次发现的数据库完整性风险，已报告主任务并由主任务负责修复及升级/故障回滚测试。依用户“重大安全问题/数据库不兼容时暂停相关部分”的规则，新的管理计划数据库和写操作暂不进入阶段 B–E，先完成阶段 A 修复与验收。

本 MCP 补丁**没有新增表、迁移或修改 master.key / 凭据加密格式**。MCP 数据仍位于既有 settings 的 `mcp.*.v1` 键。旧数据库、重启、备份恢复的执行结果见汇总测试报告，不能仅以本文件审查视为通过。

## CI 工作流实际状态

| 工作流 | 触发和作用 | 本任务影响 |
|---|---|---|
| `docker-publish.yml` | main push 跑测试；仅手动 main dispatch 才构建推 GHCR | 功能分支 push 不发布镜像 |
| `ai-terminal-preview.yml` | 旧 `feature/ai-terminal-mcp` push 或手动 dispatch 会测试并推预览镜像 | 新分支名称不同，不自动触发 |
| `build.yml` | 手动桌面打包，包含 Release 权限 | 不调用 |
| `image-smoke.yml` / `compose-smoke.yml` | 手动镜像/Compose 检查 | 后续正式发布阶段，未运行 |
| `backup-restore-drill.yml` | 手动备份恢复演练 | 未启动任何生产演练 |

现有 CI 的 Rust 命令为完整 `cargo test --locked --no-default-features --features web`；审查时没有功能分支通用 PR CI，也未发现 Gitleaks 步骤。不要把仓库历史工作流或旧报告当成本次通过证据。

## 本文件对应的本地测试记录

2026-12-05 尝试 `cargo test --locked --no-default-features --features web web::mcp::tests`，在 `windows-sys` 编译阶段因 `dlltool.exe` 缺失退出，尚未运行测试。本命令仅是开发中的定向检查，不能替代用户要求的完整 Cargo 测试。后续主任务统一测试结果覆盖此中间状态；参见汇总验收报告。`git diff --check` 在此补丁完成时通过。
