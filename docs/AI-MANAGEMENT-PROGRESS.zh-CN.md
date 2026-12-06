# AI 运维管理模式：进度与验收

更新日期：2026-12-06（Asia/Shanghai）。候选版本 **v1.0.30**，分支 `feature/ai-management-mode`。用户已追加授权完成剩余开发、推送 GitHub 及发布 GHCR；生产 NAS/VPS 写操作不在本次执行范围。

## 当前结论

阶段 A 的审计与安全整改已完成，历史结论封存于[阶段 A 快照](AI-MANAGEMENT-STAGE-A-SNAPSHOT.zh-CN.md)。阶段 B 权限/持久计划/审批、阶段 C 软件与 Docker 安装、阶段 D 防火墙与服务维护已接入源码；阶段 E 的最终源码、浏览器、隔离 Linux 及发布验证正在进行。**候选版本尚不能据此视为已发布或全部实机验收通过。**

原始 main 基础 SHA 为 `7d08a8e28413ec8639e3e2b5a83df76d4e241aa7`（v1.0.29）。阶段 A 已推送提交 `869d83eda1a5f32ab257e5c8450146f5f505eb7a`、`3ebd6bcb4fd2c2d66405eb9c80a2f5546a45a9a4`、`ccef5ec5fddc35659e77032668788318663dd15b`。本次发布所用 main/功能提交、Actions run、GHCR digest 须在实际验证后补录。

## 已实现的范围

| 阶段 | 源码状态 | 验证状态 |
|---|---|---|
| A：原功能审计与安全修复 | 已完成，保留七维矩阵及历史证据 | 阶段 A Linux 151、Windows 147、前端 64 项通过；仅适用于当时提交 |
| B：管理授权与审批执行 | 默认关闭、独立 Token/服务器授权、持久计划、Web 批准、后台执行、审计及防重放已实现 | 当前 Windows 专项通过；最终完整测试待补录 |
| C：APT 与 Docker | 固定版本、来源与签名预检查、sudo -n、锁/磁盘检查、结果诊断已实现 | 隔离 Ubuntu/Debian 实际安装待工作流结果 |
| D：防火墙与服务 | UFW/firewalld、持久回滚、独立新 SSH、闭集 systemd 服务已实现 | 正常/回滚/回滚失败的隔离 VM 验证待结果 |
| E：多系统与发布 | 测试、前端浏览器及临时 VM 流程已准备；版本设为 1.0.30 | GHCR、Compose、真实 fnOS、三官方客户端均不能提前记通过 |

新执行器的远程写目标仅登记 Ubuntu 24.04 amd64、Debian 12 amd64。其他版本及远程 arm64 拒绝写入。面板容器的 amd64/arm64 构建另行 Smoke 验证，不代表远程 arm64 运维受支持。

同一 Token 可管理多台服务器，每台分别配置 4 个管理工具、7 项操作、风险上限、有效期和 `allowPlan`。MCP 只能检测、提计划、查状态、取消未执行计划；批准只能来自通过 session/CSRF/Origin 校验的 Web 管理员。参数及预检查哈希、事务单次消费、服务器唯一租约、权限代次和握手后的重新检查共同防止重放及旧授权继续执行。

7 项操作为 `package.install`、`package.refresh`、`docker.install`、`firewall.rule.add`、`firewall.enable`、`service.restart`、`service.reload`。服务限 nginx、apache2、cron、rsyslog。未开放任意 Shell、软件卸载、关键服务、修改 SSH、用户/认证、路由或数据删除。旧危险 Web Docker 安装/卸载和旧防火墙写入口保持拒绝。

fnOS 检测优先，全部新 ops 写入拒绝；Docker 状态只读检测已实现但**未做真实 fnOS 验证**。已有 Docker/容器运行时目标的防火墙写入也拒绝，等待独立验证其规则集交互。

## 数据、主机信任与恢复

旧全局 schema 仍为 10；新增 ops 独立 schema 版本 1，以事务创建 `ops_config`、`ops_grants`、`ops_plans`、`ops_audit`。默认禁用，不修改已有 SSH 凭据机制、服务器授权或 `master.key`。测试包含幂等、异常版本、迁移失败回滚、跨数据库连接并发批准、重启和备份恢复。

SSH 主机信任现在按主机与端口绑定。旧 host-only 记录保留，但不自动作为 `[host]:port` 的信任。升级后首次使用该目标须在 Web 终端核对、确认准确端点的指纹；自动运维不会接受未知指纹。主机身份变化后旧授权失效，编辑其他服务器授权不会隐式重新信任该目标。

最终安全复核补充配置/凭据共享快照锁，避免目标编辑期间新密码与旧连接信息混用。存储中途失败时保留持久一致性标记并拒绝自动连接；管理员必须显式重新输入/清除密码及密钥口令，或禁用记住凭据后保存，不能仅重存旧元数据解除。新增并发窗口及数据库失败后重开回归；最终完整测试结果另行补录。

停止服务后备份整个 `/data`，同时保留数据库、原 `master.key`、SSH 密钥文件和其他数据。回滚恢复匹配版本的完整冷备份；不要只复制运行中的 db，也不要用新生成密钥替换原密钥。数据库测试夹具及临时容器恢复证据不等于生产 NAS 恢复演练。

重启不重跑任务：approved 取消；executing 或回滚待确认状态转为失败/不确定并保留写租约。远程超时、SSH 中断或无法确认回滚结果时也保留阻断。必须人工检查远程任务、dpkg、服务/防火墙及回滚文件后恢复；没有绕过不确定状态的自动重试按钮。

防火墙验证失败而定时器仍待执行时，状态持久化为 `rollback_pending`，后台继续观察独立回滚任务；观察到恢复后收尾为 `rolled_back`，回滚失败或无法观察则保留失败/不确定结果和写阻断。这一路径仍须以隔离故障 VM 的最终结果验证。

## 测试与发布证据

| 检查 | 当前记录 |
|---|---|
| `npx tsc --noEmit` | 当前前端已通过；最终提交 CI 待补录 |
| `npm test` | 当前 74 项通过；最终提交 CI 待补录 |
| `npm run build` / `npm run build:web` | 当前构建已通过；已有 bundle 体积及混合动态导入警告；最终提交复验待补录 |
| `cargo check --locked --no-default-features --features web` | 当前 Web 源码通过；最终提交 CI 待补录 |
| 完整 `cargo test --locked --no-default-features --features web` | 本轮中间源码 Windows 168 项通过；随后新回归及最终工作树完整复验待补录，不沿用旧计数代表最终提交 |
| ops 引擎专项 | 15 passed / 0 failed，含准备期授权重检、只读请求审计、能力授权交集；日志 `D:\chatgpt\leepanel-ops-engine-tests.log` |
| 浏览器布局/交互 | 真实浏览器临时夹具检验进行中，不等同真实远程运维 |
| Ubuntu 24.04 / Debian 12 systemd VM | `.github/workflows/ops-linux-acceptance.yml` 已准备；Ubuntu UFW、Debian firewalld、自动回滚及回滚失败 4 项 VM 作业结果待补录 |
| Gitleaks | 阶段 A 已通过；v1.0.30 最终历史及目录扫描待补录 |
| `git diff --check` | 最终完整差异待复验 |
| GHCR amd64/arm64 Image Smoke、Compose Smoke | v1.0.30 尚未运行，不沿用历史镜像结果 |
| 真实 fnOS | 未验证，写入拒绝；模拟识别/权限测试不能替代真机 |
| Antigravity / Claude Code / Codex | 三种官方原生客户端均未验证；HTTP/JSON-RPC 成功不能替代客户端验收 |

本机 GNU 链接采用便携 MinGW、工作区 TMP/TEMP 及仅进程内 `RUSTFLAGS=-C link-arg=-Wl,--exclude-all-symbols`，不修改全局环境。专项筛选测试只用于定位问题，不能替代完整 Cargo 测试。

## 用户要求的 20 项交付记录

| 项 | 当前结果 |
|---|---|
| 1. main 基础 | 原始基础 `7d08a8e28413ec8639e3e2b5a83df76d4e241aa7`；发布前再次核对 main 并记录最终 SHA |
| 2. 实际 Web 矩阵 | [最新功能状态](FEATURE-STATUS.zh-CN.md)及三份阶段 A 七维审计；按证据区分实现、模拟、实机、未验证 |
| 3. 原有 Bug | 阶段 A 修参数注入、分块重试、无限输出、退出码/错误语义、授权竞态、事务迁移；本轮补端口信任、准备期重检和授权编辑隔离 |
| 4. 新权限 | 独立 Token/服务器/工具/操作/风险/有效期授权，默认关闭和只读；不删除既有多服务器授权 |
| 5. 新工具与 Schema | 4 个 ops MCP 工具及严格参数见[实现契约](AI-MANAGEMENT-DESIGN.zh-CN.md)；不提供 MCP 批准/执行 |
| 6. 审批与防重放 | 完整身份/参数/预检查哈希、Web 人工批准、限时、事务单次消费、并发租约、撤销/停用/变更重检 |
| 7. 软件支持 | Ubuntu 24.04 amd64、Debian 12 amd64 的 APT 固定版本安装与索引刷新；实际 VM 结果待补录 |
| 8. Docker 支持 | 同上；官方签名、冻结版本、拒绝已有运行时及 fnOS，不改组不运行容器；实际 VM 结果待补录 |
| 9. 防火墙支持 | UFW/firewalld 添加 TCP/UDP 来源 CIDR 允许规则、启用；已有 Docker 或歧义管理器拒绝；真实 VM 结果待补录 |
| 10. fnOS 结果 | 识别与拒写已实现，真实 fnOS 兼容性未验证；不宣称可安装/替换其 Docker |
| 11. sudo 与失败 | 原 SSH 用户；非 root 仅 sudo -n，无权限拒绝，不读取/保存 sudo 密码，不修改组；部分包变更如实记录 |
| 12. 自动回滚 | 备份、持久 systemd 定时器、决策锁、实际 SSH 端口及第二连接已实现；成功/失败故障 VM 证据待补录 |
| 13. 文件清单 | 见下节；最终以提交 diff 为准 |
| 14. 数据库 | 旧 schema10 保持，独立 ops schema1 增量事务；旧配置及原密钥保留 |
| 15. 完整测试 | 上表；最终提交结果必须补齐，不能用中间版本或专项替代 |
| 16. Gitleaks | 阶段 A 历史/目录通过；最终候选复验待补录 |
| 17. 未完成/未验证 | 真实 fnOS、三个官方客户端、生产升级/恢复、远程 arm64/其他系统、已有 Docker 环境防火墙等未验证或拒绝开放 |
| 18. 分支与提交 | [功能分支](https://github.com/hetun925/LeePanel-Docker/tree/feature/ai-management-mode)；本轮最终 commit 待推送后补录 |
| 19. 合并/发布条件 | 最终源码、安全扫描、隔离 Linux 和发布 Smoke 尚需结果；当前不记为已达到全部验收条件 |
| 20. NAS 更新 | 固定候选代码 `v1.0.30`，尚待发布成功确认；完整 `/data` 冷备份后按[发布与 NAS 指南](AI-MANAGEMENT-RELEASE-v1.0.30.zh-CN.md)更新和验收 |

## 变更文件

- 后端：新增 `src-tauri/src/web/ops.rs`、`ops_adapter.rs`；修改 `web/mod.rs`、`api.rs`、`mcp.rs`、`sessions.rs`、`integration_tests.rs`、`ssh.rs`、`db.rs`、`commands/config.rs`。
- 前端：新增 `OpsManagementPanel.tsx/.css`、`src/lib/ops.ts`、`tests/ops-management.test.tsx`；修改 `AiTerminalPanel.tsx`、AI 终端说明及必要版本展示。
- 验证：新增 `tools/ops-vm-smoke.sh`、`tools/ops_vm_smoke.py`、`.github/workflows/ops-linux-acceptance.yml`；完整差异以最终提交为准。
- 文档：本报告、实现契约、功能与测试入口、阶段 A 快照、v1.0.30 发布说明、CHANGELOG；版本元数据同步为 1.0.30。

现有逐项审计矩阵：[SSH/SFTP](ai-management-audit-ssh-sftp.md)、[Docker/软件/系统](ai-management-audit-system.md)、[AI/MCP/迁移](ai-management-audit-mcp.md)。它们是阶段 A 时点证据，新执行器的状态由本报告和最新功能表覆盖。
