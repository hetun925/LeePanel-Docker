# AI 运维管理模式：实现契约与安全边界

更新日期：2026-12-06（Asia/Shanghai）。本文件描述 v1.0.30 候选源码的实现；真实系统、镜像及客户端的验证证据以[进度与验收报告](AI-MANAGEMENT-PROGRESS.zh-CN.md)为准。能力检测成功仅代表检测结果，不证明该目标服务器已完成运行验收。

## 权限与服务器身份

原有 7 个 MCP 工具及其服务器授权保留；新增管理授权独立保存。一个 Token 可以同时授权多台服务器，每个 `(tokenId, serverId)` 独立指定管理工具、操作、风险上限、有效期和 `allowPlan`。管理模式默认关闭，授权默认只读；不存在允许任意 Shell 的总开关。

管理授权和计划绑定服务器 ID、主机、SSH 端口、用户名、认证类型/模式、密钥引用与已信任主机公钥指纹。known_hosts 按 `[host]:port` 保存和匹配，旧 host-only 记录保留但不自动赋予任何新端口信任。升级后须通过 Web 终端确认准确主机与端口，再建立管理授权。自动运维连接不能弹出并自动接受 TOFU。

保存其他服务器的授权时，不会用新身份刷新未编辑授权。目标身份变化后，旧授权和计划无法使用；管理员须核对目标，并显式修改该授权（例如调整有效期）以重新授权。授权批量编辑使用 `grantsRevision` / `expectedRevision` 比较并更新，拒绝旧页面覆盖其他会话的新设置。

仅为 Ubuntu 24.04 amd64、Debian 12 amd64 登记首期写适配；最终开放须同时满足发布验收及目标预检查。其他版本、远程 arm64、未知或矛盾检测结果拒绝写入。LeePanel 容器本身的 amd64/arm64 架构支持与远程运维目标架构分开验收。

fnOS 标记优先于 Debian/Ubuntu 匹配。fnOS 的所有新 ops 写操作均拒绝，包括 Docker 安装/替换、软件源及服务修改。只读检测和已有 Docker 查询仍需各自工具授权；本次没有真实 fnOS 管理验收证据。

运维连接使用用户配置的原 SSH 账号，允许该账号本来就是 root；不会切换账号、读取 sudo 密码或经过旧 sudo 密码包装器。需要权限时仅使用 `sudo -n`；没有非交互权限即拒绝。不会添加 sudo、adm、systemd-journal、docker 等用户组。

连接配置及其保险库凭据通过同一同步快照锁读取/更新，锁在网络等待前释放，防止编辑目标期间把新目标密码发送到旧目标。配置更新前写入持久一致性标记，只有凭据和元数据均保存成功才清除；中途存储失败或崩溃会阻止后续自动连接。恢复时须明确重新输入或清除密码与密钥口令，或关闭记住凭据；仅重存旧配置、直接调用单条凭据 API、重启服务不能清除此标记。凭据加密格式和主密钥保持不变。

## MCP 与 Web 接口

JSON 解码递归拒绝重复字段；顶层及操作 Schema 拒绝未知或额外字段，不接受字符串数字转换。名称、版本、服务和 CIDR 均验证、规范化后传入固定模板。风险由后端确定，客户端不能覆盖风险、步骤、命令或预检查。

| MCP 工具 | 必填参数 | 可选参数 | 行为 |
|---|---|---|---|
| `ops_capabilities` | `serverId: string` | 无 | 只读检测系统、架构、包管理、Docker、防火墙、systemd、用户、实际 SSH 端口和 sudo 状态 |
| `ops_plan` | `serverId: string`, `operation: enum`, `parameters: object` | `requestId: UUID` | 生成不可变待审批计划；requestId 为 Token 内幂等键 |
| `ops_plan_status` | `planId: UUID` | 无 | 查询当前 Token 所有且服务器仍授权的计划及脱敏结果 |
| `ops_cancel_plan` | `planId: UUID` | 无 | 取消当前 Token 的未执行计划；不打断已启动包管理 |

MCP 能力响应的 `supportedOperations` 取适配器、目标环境、当前 Token/服务器操作授权、`ops_plan` 工具授权、`allowPlan` 和风险上限的交集。管理员能力页显示环境检测结果；检测未完成时显示未验证。

不注册 approve 或 execute MCP 工具。管理员端通过已有 Web session、Origin 和 CSRF 验证后调用：

| Web 命令 | 参数/用途 |
|---|---|
| `ops_overview` | `{}`；状态、授权代次、计划概要和计数 |
| `ops_grants_set` | `{grants, expectedRevision}`；保存显式授权 |
| `ops_set_enabled` | `{enabled}`；启用或紧急停用 |
| `ops_capabilities_get` | `{serverId}`；管理员能力检测 |
| `ops_plan_get` | `{planId}`；完整预检查、步骤及结果 |
| `ops_plan_decide` | `{planId, hash, approve, confirmTarget?}`；高风险必须确认目标 serverId |
| `ops_plan_cancel` | `{planId}`；取消未执行计划 |

批准请求只引用已保存的计划和哈希，不能重传或覆盖操作参数。AI 请求来源、审批管理员和执行结果分别记录。

## 已登记的 7 项操作

| 操作 | 严格参数 | 风险 | 限制 |
|---|---|---|---|
| `package.install` | `packages: [{name, version}]`，1–20 项、包名不重复 | 中 | APT 固定版本，展示来源、模拟安装及依赖；关键包、删除、降级等拒绝 |
| `package.refresh` | `{}` | 中 | 仅刷新现有可信源索引，不执行系统升级 |
| `docker.install` | `{}` | 中 | 无现有 Docker/冲突运行时；官方签名源及固定包版本 |
| `firewall.rule.add` | `manager: ufw/firewalld`, `port: 1..65535`, `protocol: tcp/udp`, `sourceCidr: CIDR` | 高 | 唯一明确管理器、可靠备份/回滚、新 SSH 验证 |
| `firewall.enable` | `manager: ufw/firewalld` | 高 | 同上；保留实际 SSH 端口，不修改默认策略 |
| `service.restart` | `unit` | 中 | 仅 nginx、apache2、cron、rsyslog 的 `.service` 单元 |
| `service.reload` | `unit` | 中 | 同上，且 systemd 声明支持 reload |

不接受 URL、脚本、管道、自由 options 或任意 Shell。未登记软件卸载、防火墙关闭/删除、修改 SSH、重启系统、用户/认证/路由修改、磁盘或数据删除操作。旧 Web Docker 安装/卸载及缺少安全回滚的旧防火墙写入口继续拒绝，不能用于绕过新计划。

APT 预检查包括锁、dpkg 中断状态、`/var` 空间、来源安全设置、固定版本模拟安装及依赖版本快照。批准后重新检查；安装失败保留实际 dpkg 状态并报告可能部分变更，不自动声称回滚。固定远程锁与 APT 自身锁并用，不删除锁文件或杀死锁拥有者。

Docker 从官方 Ubuntu/Debian 源读取密钥，核验发行主密钥指纹 `9DC858229FC7DD38854AE2D88D81803C0EBFCD88`，验证签名索引及包索引摘要，冻结 docker-ce、docker-ce-cli、containerd.io、docker-buildx-plugin、docker-compose-plugin 和依赖版本。批准前使用独立临时 APT 状态；批准后才加入专用 signed-by 源。安装后检查 Engine 与 Compose。没有 `curl | bash`，不覆盖现有安装、不清数据、不修改组、不自动运行容器。

## 计划、审批与执行状态

计划保存 ID、Token 引用/名称、目标身份、操作版本、规范参数、风险、预检查、步骤、影响、特权需求、预计时间、回滚说明、创建/到期时间、授权代次及哈希。默认计划有效期 10 分钟且不超过授权有效期。输出和展示文本有 UTF-8 安全上限并统一脱敏。

完整性哈希基于带 domain/version 的规范 JSON，包含字段名、planId、目标全部身份、Token ID、操作及版本、参数、风险、权限代次和预检查。哈希不能替代权限检查。每次批准在 SQLite `BEGIN IMMEDIATE` 中以状态、哈希、有效期条件原子更新，恰好一次成功；每 serverId 的唯一租约阻止并行写操作。

正常状态为 `pending_approval → approved → executing → succeeded/failed`，未执行计划可变为 `rejected/expired/canceled`。防火墙新连接验证失败而独立定时器仍待执行时，持久化 `rollback_pending`，后台继续观察回滚结果；确认恢复后进入 `rolled_back`，确认回滚失败则记录失败及不确定性。无法观察或面板重启时保留未知结果和写租约。回滚结果同时保存在 `rollbackStatus`，不能把仍待确认的任务显示为成功；该收尾路径的最终实测结果见验收记录。

批准后的只读预检查使用单独授权上下文；每次 SSH 派发重检 Token、授权、目标、批准状态与有效期。进入 executing 事务后，后续派发仍重新检查实时权限及租约。网络握手不能延续旧授权。已派发远程命令无法保证安全中断；撤销/停用阻止后续派发，不宣称远端包管理已停止。

Token 撤销与未使用计划失效在同一事务完成；授权变化及紧急停用也使未执行计划失效。后台状态持久化，页面刷新仅查询，不重新执行。进程重启时 approved 取消，executing/回滚待确认任务标记失败且结果不确定，保留服务器写租约，不自动重跑。

`uncertain=1` 表示无法确认远程结果，后续写入被阻止。须人工核对远程进程、dpkg/服务/防火墙及回滚文件，保存证据并按恢复流程处理；关闭页面、重复批准、重启面板都不能清除阻断。当前不提供忽略不确定结果的自动恢复按钮。

## 防火墙回滚

先检测 SSH_CONNECTION 的实际服务端端口和监听集合，不能假定 22。UFW/firewalld 必须唯一、状态明确；非管理器规则、firewalld 运行与永久配置不一致等歧义拒绝。已有 Docker/容器运行时环境的防火墙写入拒绝，等待单独集成验收。

修改前建立 root-only 配置/规则备份、回滚脚本及持久 systemd 日历定时器（`Persistent=true`），验证落地后才允许修改。回滚任务独立于浏览器、面板和原 SSH 会话；决策锁协调回滚和取消，避免二者同时执行。

保留当前管理来源到实际 SSH 端口的允许规则，执行批准变更，再新建一条固定相同服务器身份的 SSH 连接并运行探针。仅探针成功才提交并取消定时器；失败保留回滚任务，并将真实已知结果或不确定性持久化。不会执行清空规则、删除 SSH 允许规则或未经批准的默认拒绝策略变更。

## SQLite、数据与界面

新增 `ops_config`、`ops_grants`、`ops_plans`、`ops_audit`，以独立 `ops.schema.version=1` 在单个版本化事务增量创建。旧全局 schema 仍为 10；不重建 SSH 配置，不改变凭据加密机制，不替换 `master.key`。迁移失败整体回滚，未知版本拒绝；已覆盖幂等、旧数据保留、失败事务、重启和数据库备份恢复测试。

升级/回滚必须先停止服务，保留完整 `/data` 冷备份（数据库、WAL/SHM 状态、原 `master.key`、密钥文件及其他数据）。恢复匹配版本的完整备份；不要在运行中的数据库上覆盖单个 db，不生成新密钥代替旧密钥。

AI 终端新增审批式运维子页，包含概览、能力、授权、审批与历史。批准显示具体操作、服务器及哈希，高风险输入 serverId 二次确认；大段输出按需折叠。授权默认只读、编辑有并发版本保护、执行状态周期刷新。新执行器仅 Web/Docker 版接线，桌面明确不可用。

## 验证边界

源码自动化、真实 SSH 协议夹具、隔离 systemd Linux VM、镜像/Compose Smoke、真实 fnOS 和官方 AI 客户端是不同证据层级。Ubuntu/Debian 临时 VM 的测试工作流覆盖安装、服务、防火墙正常与故障回滚；结果在验收报告填入实际 run/commit 后才能计为通过。真实 fnOS、Antigravity、Claude Code、Codex 原生客户端验收仍须各自独立环境。禁止用生产 NAS/VPS 做写操作测试。
