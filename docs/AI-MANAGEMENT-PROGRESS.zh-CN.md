# AI 运维管理模式：进度与验收

更新日期：2026-12-06（Asia/Shanghai）。**v1.0.30** 已合并到 `main`、发布 GHCR 并创建 GitHub Release；功能分支为 `feature/ai-management-mode`。本次未连接生产 NAS/VPS 进行写操作。

## 当前结论

阶段 A 的审计与安全整改已完成，历史结论封存于[阶段 A 快照](AI-MANAGEMENT-STAGE-A-SNAPSHOT.zh-CN.md)。阶段 B 权限/持久计划/审批、阶段 C 软件与 Docker 安装、阶段 D 防火墙与服务维护、阶段 E 源码/Linux/GHCR 发布验证均已完成。v1.0.30 已在 Ubuntu 24.04 amd64 和 Debian 12 amd64 的隔离 systemd VM 上验证；真实 fnOS 写操作与三个官方 AI 客户端原生流程仍未验证。

原始 main 基础 SHA 为 `7d08a8e28413ec8639e3e2b5a83df76d4e241aa7`（v1.0.29）。最终功能提交为 `db16ecb579b3ab7e01f5cf983ef125ef00169dbf`，main 合并提交为 `c7411395e209051bbc91f7f38dcb23b2b260db10`。GHCR OCI revision 与 main 合并提交一致。

## 已实现的范围

| 阶段 | 源码状态 | 验证状态 |
|---|---|---|
| A：原功能审计与安全修复 | 已完成，保留七维矩阵及历史证据 | 阶段 A Linux 151、Windows 147、前端 64 项通过；仅适用于当时提交 |
| B：管理授权与审批执行 | 默认关闭、独立 Token/服务器授权、持久计划、Web 批准、后台执行、审计及防重放已实现 | 最终 Rust 180 项及安全回归通过 |
| C：APT 与 Docker | 固定版本、来源与签名预检查、sudo -n、锁/磁盘检查、结果诊断已实现 | Ubuntu/Debian 隔离 VM 实际安装通过 |
| D：防火墙与服务 | UFW/firewalld、持久回滚、独立新 SSH、闭集 systemd 服务已实现 | 正常、回滚成功、回滚失败三类隔离 VM 路径连续两轮通过 |
| E：多系统与发布 | 测试、Linux 验收、GHCR 双架构及 Compose 发布验证完成；版本为 1.0.30 | GHCR/Release 通过；真实 fnOS 与三官方客户端仍未验证 |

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

防火墙验证失败而定时器仍待执行时，状态持久化为 `rollback_pending`，后台继续观察独立回滚任务；观察恢复后收尾为 `rolled_back` 并释放租约，回滚失败或无法观察则保留失败/不确定结果和写阻断。两条路径均已在隔离故障 VM 中验证。

## 测试与发布证据

| 检查 | 当前记录 |
|---|---|
| `npx tsc --noEmit` | `db16ecb` 最终源码 CI 通过 |
| `npm test` | `db16ecb` 最终源码 CI：74/74 通过 |
| `npm run build` / `npm run build:web` | 最终源码 CI 均通过；只有既有 bundle 体积及混合动态导入警告 |
| `cargo check --locked --no-default-features --features web` | 最终源码 CI 通过 |
| 完整 `cargo test --locked --no-default-features --features web` | 最终源码 CI：180 passed / 0 failed |
| ops 引擎专项 | 15 passed / 0 failed，含准备期授权重检、只读请求审计、能力授权交集；日志 `D:\chatgpt\leepanel-ops-engine-tests.log` |
| 浏览器布局/交互 | 前端组件测试、构建和容器 Smoke 已通过；未单独执行真实浏览器布局回归，且这些检查不等同真实远程运维 |
| Ubuntu 24.04 / Debian 12 systemd VM | run 47613934071 与 PR 复跑 47614177488 的 4 项场景均通过 |
| Gitleaks | 最终历史扫描 396 个提交、约 5.97 MB，无泄漏；目录检查通过 |
| `git diff --check` | 最终源码 CI 通过 |
| GHCR amd64/arm64 Image Smoke、Compose Smoke | run 47614694375 全部通过；index `sha256:720b3411…d3ff` |
| 真实 fnOS | 未验证，写入拒绝；模拟识别/权限测试不能替代真机 |
| Antigravity / Claude Code / Codex | 三种官方原生客户端均未验证；HTTP/JSON-RPC 成功不能替代客户端验收 |

本机 GNU 链接采用便携 MinGW、工作区 TMP/TEMP 及仅进程内 `RUSTFLAGS=-C link-arg=-Wl,--exclude-all-symbols`，不修改全局环境。专项筛选测试只用于定位问题，不能替代完整 Cargo 测试。

## 用户要求的 20 项交付记录

| 项 | 当前结果 |
|---|---|
| 1. main 基础 | 原始基础 `7d08a8e28413ec8639e3e2b5a83df76d4e241aa7`；最终合并 `c7411395e209051bbc91f7f38dcb23b2b260db10` |
| 2. 实际 Web 矩阵 | [最新功能状态](FEATURE-STATUS.zh-CN.md)及三份阶段 A 七维审计；按证据区分实现、模拟、实机、未验证 |
| 3. 原有 Bug | 阶段 A 修参数注入、分块重试、无限输出、退出码/错误语义、授权竞态、事务迁移；本轮补端口信任、准备期重检和授权编辑隔离 |
| 4. 新权限 | 独立 Token/服务器/工具/操作/风险/有效期授权，默认关闭和只读；不删除既有多服务器授权 |
| 5. 新工具与 Schema | 4 个 ops MCP 工具及严格参数见[实现契约](AI-MANAGEMENT-DESIGN.zh-CN.md)；不提供 MCP 批准/执行 |
| 6. 审批与防重放 | 完整身份/参数/预检查哈希、Web 人工批准、限时、事务单次消费、并发租约、撤销/停用/变更重检 |
| 7. 软件支持 | Ubuntu 24.04 amd64、Debian 12 amd64 的 APT 固定版本安装与索引刷新均通过隔离 VM |
| 8. Docker 支持 | 两系统官方签名与冻结版本安装通过；未改用户组、未自动运行容器；fnOS/已有运行时拒绝路径通过 |
| 9. 防火墙支持 | UFW/firewalld allow/enable、实际 SSH 端口保留、独立回连、回滚成功与失败均通过隔离 VM |
| 10. fnOS 结果 | 识别与拒写已实现，真实 fnOS 兼容性未验证；不宣称可安装/替换其 Docker |
| 11. sudo 与失败 | 原 SSH 用户；非 root 仅 sudo -n，无权限拒绝，不读取/保存 sudo 密码，不修改组；部分包变更如实记录 |
| 12. 自动回滚 | 备份、持久 systemd 定时器、决策锁、实际 SSH 端口及第二连接已实现；成功/失败故障 VM 均通过 |
| 13. 文件清单 | 见下节；最终以提交 diff 为准 |
| 14. 数据库 | 旧 schema10 保持，独立 ops schema1 增量事务；旧配置及原密钥保留 |
| 15. 完整测试 | 最终源码、两轮隔离 Linux、GHCR 双架构与 Compose 全部通过，详见上表 |
| 16. Gitleaks | 最终历史、源码目录与差异检查通过，396 个提交无泄漏 |
| 17. 未完成/未验证 | 真实 fnOS、三个官方客户端、生产升级/恢复、远程 arm64/其他系统、已有 Docker 环境防火墙等未验证或拒绝开放 |
| 18. 分支与提交 | [PR #1](https://github.com/hetun925/LeePanel-Docker/pull/1) 已合并；main `c7411395e209051bbc91f7f38dcb23b2b260db10` |
| 19. 合并/发布条件 | 源码、安全扫描、隔离 Linux、GHCR 双架构与 Compose Smoke 均已完成 |
| 20. NAS 更新 | 固定版本 `v1.0.30` 已发布；完整 `/data` 冷备份后按[发布与 NAS 指南](AI-MANAGEMENT-RELEASE-v1.0.30.zh-CN.md)更新和验收 |

## 变更文件

- 后端：新增 `src-tauri/src/web/ops.rs`、`ops_adapter.rs`；修改 `web/mod.rs`、`api.rs`、`mcp.rs`、`sessions.rs`、`integration_tests.rs`、`ssh.rs`、`db.rs`、`commands/config.rs`。
- 前端：新增 `OpsManagementPanel.tsx/.css`、`src/lib/ops.ts`、`tests/ops-management.test.tsx`；修改 `AiTerminalPanel.tsx`、AI 终端说明及必要版本展示。
- 验证：新增 `tools/ops-vm-smoke.sh`、`tools/ops_vm_smoke.py`、`.github/workflows/ops-linux-acceptance.yml`；完整差异以最终提交为准。
- 文档：本报告、实现契约、功能与测试入口、阶段 A 快照、v1.0.30 发布说明、CHANGELOG；版本元数据同步为 1.0.30。

现有逐项审计矩阵：[SSH/SFTP](ai-management-audit-ssh-sftp.md)、[Docker/软件/系统](ai-management-audit-system.md)、[AI/MCP/迁移](ai-management-audit-mcp.md)。它们是阶段 A 时点证据，新执行器的状态由本报告和最新功能表覆盖。
