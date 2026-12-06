# AI 运维管理阶段进度与验收

> **历史快照，封存于阶段 A 完成时。** 下文的“当前”“尚未实现”“不得发布”及测试计数均针对阶段 A 提交，不代表 v1.0.30 候选源码的最新状态。继续开发及最新发布授权以[当前进度报告](AI-MANAGEMENT-PROGRESS.zh-CN.md)为准；本快照保留原始证据，不回填后续结果。

日期：2026-12-05–06（Asia/Shanghai）。本次为源码开发。

## 阶段结论

当前交付范围为 **阶段 A：现有功能审计与优先安全整改**。发现的重大问题触发任务说明“如果遇到重大安全问题、数据库不兼容或需要改变 SSH 凭据机制，暂停相关部分并报告”的要求。阶段 B–E 的新权限、计划、审批执行和运维适配器暂未接入；不得把此分支称为已完成 AI 运维管理产品。

仓库从 GitHub 最新 main 克隆，基础 SHA `7d08a8e28413ec8639e3e2b5a83df76d4e241aa7`。初始工作树干净，建立 `feature/ai-management-mode`，没有覆盖旧分支或改历史。package.json / Cargo.toml 均为 `1.0.29`；只读访问公开 `/healthz` 返回 `{"service":"leepanel-web","status":"ok","version":"1.0.29"}`。线上服务未变更。

## 功能矩阵与缺陷

七个检查维度及逐项状态见：

- [SSH / 终端 / SFTP](ai-management-audit-ssh-sftp.md)
- [Docker / 软件 / 防火墙 / 系统管理](ai-management-audit-system.md)
- [AI / MCP / 授权 / 数据库 / CI](ai-management-audit-mcp.md)

修复重点为：chmod、嵌套 Shell、Docker pull/commit/export/run/mirror、站点日志日期/域名的参数注入；输入前导 option；上传分块重试重复追加；文件预览全量读入；多个输出捕获无限增长；无退出状态和非零退出码误报成功；firewalld 状态误判；MCP 重复 JSON 字段、旧授权快照、握手期间审批策略收紧竞态及无用 sudo 密码读取；SQLite 非事务迁移与每次启动重复重建连接表。

本分支 Web 后端在 SSH 访问前拒绝旧 Docker 安装/卸载（含内建/自定义已知 Docker 包替代入口）及防火墙写操作，返回具体暂停原因。因为旧安装器包含远程脚本执行/用户组变更，旧防火墙没有可靠回滚和新 SSH 验证。读操作仍可用；桌面旧实现保留但不宣称已安全验证。没有删除现有 Token 或多服务器授权。

## 数据库整改与回滚说明

仍为 schema 10，无新增 ops 表，不改凭据格式或密钥。所有初始化 DDL、旧列迁移和版本记录位于同一个 `BEGIN IMMEDIATE` 事务，任何错误回滚；禁止静默忽略 ALTER 错误或降级未知版本。v10 使用 bundled SQLite 的 DROP COLUMN 移除旧 2FA 标记，保留其他列/索引/触发器；不再每次启动重新创建旧列再重建 connections。旧 sites 表作为历史数据保留。

发现历史残留 `connections_tfa_v10` 时拒绝启动并保留两表，要求人工审查/恢复可信备份，不猜测应该覆盖哪张表。生产升级前仍须冷备份整个 `/data`（包含数据库与原 master.key），先在隔离副本运行并检查连接数、密钥引用、凭据解密和权限，再进行经授权的部署。回滚先停止服务并保留失败副本，恢复匹配版本的完整冷备份；不要把数据库文件覆盖到运行中的 WAL 数据库，不替换生成新 master.key。

新增测试覆盖旧 v0/v9 数据、v10 重启幂等、额外列/索引/触发器保留、中途 DDL 失败事务回滚、残留旧表安全停止、异常/未来版本拒绝、冷备份副本重新升级、key 文件字节不变。夹具里的 vault 内容为不透明测试值；不等同生产凭据真实解密或 NAS 升级演练。

## 测试记录

| 检查 | 本次结果 |
|---|---|
| `npx tsc --noEmit` | 通过 |
| `npm test` | 7 个文件，64 项通过 |
| `npm run build` | 通过；已有 bundle 大小与混合动态导入警告 |
| `npm run build:web` | 通过；同类已有警告 |
| `cargo check --locked --no-default-features --features web` | Windows GNU、Linux CI 均通过；本机使用便携 MinGW 与工作区 TMPDIR，5 个既有 warning |
| `cargo test --locked --no-default-features --features web` | 最终源码 Linux 151 passed / 0 failed，Windows 147 passed / 0 failed；两端 main/server/doc targets 均通过。Linux 多出的 4 项为 Unix Shell 回归。Windows GNU 默认链接遇到 `export ordinal too large`，仅本进程增加 `RUSTFLAGS=-C link-arg=-Wl,--exclude-all-symbols` 后解决；没有修改项目或全局配置，也没有用 `--lib` 替代 |
| Gitleaks 8.30.1 历史 | 源码提交 `3ebd6bc` 的 389 个提交 / 约 5.66 MB，通过；忽略已有逐指纹审查项 |
| Gitleaks Rust 工作区目录 | 最终约 1.31 MB，通过；3 个原有 PEM 类型判断/非密钥夹具使用精确路径+行号排除并记录在 `.gitleaksignore` |
| `git diff --check` | 最终源码与 main 基础的完整差异通过 |
| Linux 源码 CI | 最终源码 `3ebd6bc` 的[完整运行 47594867629](https://github.com/hetun925/LeePanel-Docker/actions/runs/47594867629)全部通过：类型检查、前端 64 项、两种构建、Cargo check、完整 Cargo test 151 项、历史 Gitleaks、diff 检查。首轮 869d83e 的[运行 47593947225](https://github.com/hetun925/LeePanel-Docker/actions/runs/47593947225)亦通过 |
| Docker 镜像 / Compose Smoke | 未执行，按要求留到后续发布阶段 |
| 真实 Ubuntu/Debian / fnOS / 外部 AI 客户端 | 全部未验证 |

新增 CI 仅测试源码，不构建镜像、不使用 GHCR 写权限、不升级容器。现有发布工作流已核对：新功能分支不会触发旧 AI 预览镜像发布；Docker 生产发布须 main 手动 dispatch；桌面 Release 工作流须手动触发。本次不触发这些发布任务。

MCP 审批收紧的真实 loopback HTTP/SSH 在途回归、SFTP 二进制分块重试与会话隔离、Docker 非零/缺失退出状态、6 项磁盘数据库迁移/重启/失败回滚/备份恢复夹具，以及 4 项 Unix Shell 回归均包含在 Linux 151 项中。这里的真实协议及文件夹具不代表 Ubuntu/Debian 运维操作、fnOS 或生产凭据恢复已验证。本地完整日志保存在工作区外的 `D:\chatgpt\leepanel-cargo-test-local-verified.log`，Linux 日志可从上述 Actions 链接查看。

## 对最终交付 20 项要求的逐项答复

| 项 | 当前结果 |
|---|---|
| 1. main 基础 SHA | `7d08a8e28413ec8639e3e2b5a83df76d4e241aa7` |
| 2. Web 验收矩阵 | 三份分项报告，明确实现、部分实现、未接线与未验证 |
| 3. 原有 Bug | 已修复的安全/稳定性问题及剩余缺陷见上文与分项报告 |
| 4. 新管理权限 | 尚未实现；保留并加固现有 Token/服务器/工具授权 |
| 5. 新 MCP 工具与 Schema | 未开放；[后续契约](AI-MANAGEMENT-DESIGN.zh-CN.md)明确标注为设计 |
| 6. 审批与防重放 | 加固原 MCP 一次性审批；新后台审批执行器未实现 |
| 7. 软件安装系统 | 新受控 APT 适配器未实现；旧人工软件模块有未整改阻断项 |
| 8. Docker 安装系统 | 新适配器未实现；旧 Web 安装/卸载安全暂停 |
| 9. 防火墙支持 | 现有 UFW/firewalld/iptables 查询部分实现；Web 写入暂停；nftables 未实现 |
| 10. fnOS | 本次未验证；没有适配器，不宣称可安全写入 |
| 11. sudo | 现有 MCP 拒绝 sudo 模式，移除无用密码读取；新 sudo -n 预检未实现 |
| 12. 自动回滚/防断连 | 未实现，故防火墙写入保持暂停 |
| 13. 文件清单 | 下文列出 |
| 14. 数据库 | 修复旧 schema10 原子性与幂等，不新增表或改加密机制 |
| 15. 完整测试 | 上表；未运行的项目不计通过 |
| 16. Gitleaks | 上表；最终源码提交历史和源码目录均通过 |
| 17. 未完成/未验证 | 阶段 B–E 全部；Linux/fnOS/三种客户端/生产升级均未验证 |
| 18. 分支与提交 | [feature/ai-management-mode](https://github.com/hetun925/LeePanel-Docker/tree/feature/ai-management-mode)；最终源码提交 [`3ebd6bcb4fd2c2d66405eb9c80a2f5546a45a9a4`](https://github.com/hetun925/LeePanel-Docker/commit/3ebd6bcb4fd2c2d66405eb9c80a2f5546a45a9a4)，之后仅补充验收文档；不代表可发布 |
| 19. 合并条件 | **未达到**整项任务合并验收条件，须用户审查且完成剩余安全与实机验证 |
| 20. NAS 后续 | 当前不更新。待独立发布授权后，先冷备份与隔离恢复验收，再按固定版本/digest 更新，并验证密钥解密、只读根、非 root、登录、MCP 多服务器权限和恢复；不能在生产机测试防火墙或安装 Docker |

## 文件清单

- `src-tauri/src/ssh.rs`、`commands/ssh.rs`、`web/transfer.rs`：文件操作与传输安全整改。
- `src-tauri/src/server.rs`、`permissions.rs`、`commands/server.rs`、`commands/server_ops.rs`：管理命令参数、退出状态、输出限额及 Web 安全暂停。
- `src-tauri/src/web/mcp.rs`：严格解码、授权重检、claimed → used 一次性执行边界、结果语义及回归。
- `src-tauri/src/web/integration_tests.rs`：真实 loopback HTTP/SSH2/SFTP 分块重试与越权、Docker 缺失/失败/成功退出状态回归；远程操作由测试实现模拟，不是实际 Linux Docker 验收。
- `src-tauri/src/db.rs`、新增 `db_migration_tests.rs`：事务迁移、幂等与故障恢复测试。
- `.github/workflows/ai-management-checks.yml`：源码测试，不发布镜像。
- `.gitleaksignore`：原有非密钥 PEM 检测文本的精确目录扫描指纹。
- `docs/ai-management-audit-{ssh-sftp,system,mcp}.md`：完整功能矩阵与问题清单。
- `docs/AI-MANAGEMENT-DESIGN.zh-CN.md`、本文件：后续契约及阶段报告。
- `docs/FEATURE-STATUS.zh-CN.md`、`docs/TEST-REPORT.zh-CN.md`：本次审计入口与历史报告边界。

## 下一阶段阻断项

主机信任缺端口维度，需要兼容迁移设计与审查；旧软件执行器存在共享固定临时脚本/日志、并发覆盖与失败掩盖；Web 下载全量 Blob、暂停控制未接线、刷新后续传缺失；现有超时不能证明远端进程结束；MCP 状态/审计依赖单进程 JSON 存储，不是新事务化任务系统。上述问题及隔离测试机缺失必须明确解决后，才能按后续契约开放新的 AI 写操作。
