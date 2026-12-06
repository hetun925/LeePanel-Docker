# AI 运维管理：后续实现契约（未实现）

2026-12-05。本文是阶段 B–E 的实现约束，不代表接口已开放或通过验收。阶段 A 发现命令注入、审批授权竞态和旧数据库迁移完整性问题，须先完成整改验收。

## 权限与身份

保留同一 MCP Token 的多服务器授权；新增运维授权独立于现有 7 个工具。默认只读。授权键至少包含 Token ID、serverId、host、port、SSH username、已验证主机公钥指纹、tool、operationId/version、risk ceiling、expiresAt、allowPlan。服务器变更使相关计划失效，禁止从旧 host-only 信任直接推断新端口身份。

`ops_capabilities` 的可用性仅表示完成只读检测；`supportedOperations` 必须取“已实现适配器 ∩ 已通过对应系统测试 ∩ 当前授权 ∩ 当前环境预检”的交集。fnOS 检测优先于 Debian/Ubuntu 适配匹配，未知/冲突检测结果一律不开放写操作。发现 fnOS 时 Docker 安装、替换、软件源和服务修改均禁止；Docker 查询单独授权。

远程执行建立独立会话，使用用户原本配置的 SSH 账号，不走旧 sudo 密码包装器。允许本来已配置的 root 登录；不得自动切换账号。非 root 只检测 `sudo -n`，没有权限立即拒绝，绝不存储 sudo 密码或修改用户组。

## MCP 参数契约

所有对象递归拒绝额外字段和重复字段。参数名称区分大小写，JSON 数字必须是规定范围内的整数，禁止字符串数字自动转换。所有文本限长，拒绝 NUL/控制字符。以下仅为后续 Schema 契约，当前 tools/list 不公布这些工具。

| 工具 | 必填字段 | 可选字段 | 结果 |
|---|---|---|---|
| `ops_capabilities` | `serverId: string` | 无 | 检测时间、系统版本/架构、包管理器、Docker/Compose、防火墙、systemd、当前用户名、实际 SSH 端口、sudo 状态、验证级别和支持操作 |
| `ops_plan` | `serverId: string`, `operation: enum`, `parameters: object` | `requestId: UUID`（Token 内幂等键） | 不可变计划，或明确拒绝原因 |
| `ops_plan_status` | `planId: UUID` | 无 | 只返回属于当前有效 Token 且服务器仍授权的脱敏计划与执行状态 |
| `ops_cancel_plan` | `planId: UUID` | 无 | 只能取消当前 Token 的未执行计划，不中断已开始的 APT |

不注册 `approve` / `execute` MCP 工具。批准仅从已有 session、CSRF、Origin 校验的 Web 管理员端发起，记录管理员主体 ID。请求只携带 planId 与展示时的完整性哈希，不接受重传或覆盖操作参数。

| 操作 | 严格参数 | 风险 | 开放条件 |
|---|---|---|---|
| `package.install` | `packages: [{name, version}]`，非空最多 20 项，不重复；版本来自预检候选 | 中 | 已验证 Ubuntu/Debian APT；显示来源、候选及依赖变更 |
| `package.refresh` | `{}` | 中 | 仅刷新已批准源的索引，不自动修改源或全系统升级 |
| `docker.install` | `{}` | 中 | 已验证 Ubuntu/Debian 版本与架构、可信签名源、无现有 Docker；fnOS 一律拒绝 |
| `firewall.rule.add` | `manager: ufw/firewalld`, `port: 1..65535`, `protocol: tcp/udp`, `sourceCidr: canonical CIDR` | 高 | 唯一明确管理器、规则备份、持久定时回滚和独立新 SSH 验证可用 |
| `firewall.enable` | `manager: ufw/firewalld` | 高 | 同上，展示实际 SSH 端口、规则和默认策略；二次确认 |
| `service.restart` / `service.reload` | `unit: service unit` | 中/高 | systemd 且非关键服务允许列表；SSH/网络/防火墙/数据库等首期直接拒绝 |

包名和服务名先验证再作为独立引用参数拼装固定模板，不接受 URL、命令、脚本、管道或自由形式 options。风险不能由客户端提供或降低。软件卸载、防火墙关闭/删除、系统重启、用户/路由/认证修改暂不登记。

## 计划与审批状态

计划包含用户要求的目标、来源、参数、风险、预检、影响、实际步骤、特权步骤、预计时间、回滚能力、创建/到期时间和完整性哈希。计划文本和原始输出均脱敏；Token 只记录不可逆引用和展示名称，不记录秘密。

规范化 JSON 按字段名排序后哈希，输入包含 domain/version、planId、Token ID、全部目标身份、operationId/version、规范化参数、权限代次、风险和相关预检快照。哈希不是授权：执行时必须重新查实时权限并通过事务消费。

状态为 `pending_approval → approved → executing → succeeded/failed`；可从未执行态进入 `rejected/expired/canceled`。回滚经 `rollback_pending → rolled_back`，失败保留实际状态和明确人工介入原因，不把未知结果标成功。批准后环境变化则取消旧计划，必须新建并重新批准。

SQLite 事务使用条件更新原子消费，记录受影响行数必须恰好为 1；同时落实每服务器并发租约、Token/grant generation、审批有效期、紧急开关。后台任务持久化每一步的开始、结束、退出码、输出截断和不确定结果。刷新页面只查询；重复批准不得新启执行。重启后 executing 不自动重跑，恢复为需核对状态，特别避免重复包管理。

撤销 Token、回收授权和紧急停用必须在同一事务失效所有未执行计划。紧急停用阻止新的写任务；不可安全中断的已运行包管理明确显示继续运行，绝不宣称全部远程任务已停止。

## 适配与验证门槛

APT：锁、磁盘、来源可信度、固定版本模拟安装、安装前后 dpkg 状态、超时和中断恢复诊断。失败报告部分变更，不自动 dpkg 修复或删除数据。Docker：不使用下载后直接执行的脚本，不覆盖已有安装、不自动修改用户组或运行容器；验证 Engine 与 Compose。

防火墙：不能默认 22；同时检测 SSH_CONNECTION 与 sshd 实际监听。回滚作业必须独立于面板、SSH 会话和浏览器，在应用前可靠落地并可核验。第二条 SSH 连接必须按相同主机身份重新验证并能执行探针；成功后才取消回滚。测试必须包含面板崩溃、SSH 掉线、回滚触发/失败等真实隔离环境。没有恢复快照或上述能力时拒绝所有防火墙写操作。

前端沿用 AI 终端内的概览、能力、待审批、历史四个子区；批准按钮包含实际操作与服务器名称，高风险二次确认。能力未测显示“未验证”；长输出默认折叠，支持查看退出码、部分变更和回滚状态。桌面后端未接线时明确不可用。

## 继续执行所需证据

先完成阶段 A 完整测试和审查，再逐阶段增加代码及回归。Linux 测试需独立 Ubuntu/Debian 测试机与恢复快照；fnOS 需独立可恢复测试环境；三种 AI 客户端各自完成原生 MCP 工具发现、生成计划、人工批准、执行结果及刷新恢复验收。生产 NAS/VPS 不作为测试机。

新的表迁移必须另行 versioned transaction、重启/故障回滚/冷备份恢复测试。当前整改仅修旧 schema 10 路径，不新增 ops 表、不替换密钥、不改变加密机制。所有未完成条目保留在阶段报告中，源码 CI 通过不等于 Linux/容器/客户端验收通过。
