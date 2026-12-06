# 阶段 A：Docker、软件、防火墙与系统管理审计

审计日期：2026-12-05。基础：`7d08a8e28413ec8639e3e2b5a83df76d4e241aa7`，版本 `1.0.29`。

本报告记录源码核查与本次回归修复，不能视为真实服务器验收。本次没有连接或修改生产 NAS、VPS，也没有使用任何生产凭据。真实 Ubuntu、Debian、fnOS 测试全部为 **未验证**。Rust 回归测试的实际运行结果以本阶段主测试报告为准。

## 共同入口与权限边界

- `src/components/ServerPanel.tsx` 实际挂载 DockerPanel、SoftwareRepo、FirewallPanel、MonitorPanel、Dashboard、PortPanel、SiteLogsPanel；PHP 独立面板导入和导航被注释，不能据组件文件存在声称 PHP 独立页面可用。
- Web 构建通过 `src/lib/web/core.ts` 与 Vite alias 将 invoke 转为 `/api/invoke`；`src-tauri/src/web/dispatch.rs` 逐项分发下表的现有指令。这些不是仅桌面实现。
- `/api/invoke` 在 `src-tauri/src/web/api.rs` 要求登录会话、CSRF 和 Origin，且检查 SSH session 属于当前登录。下表“Web 登录+会话归属”指这个边界；它不是 MCP Token 权限，也不代表逐操作风险审批。
- 现有管理面板面向已登录的人类管理员。MCP 仅暴露单独登记的工具；不能将这里任何现有管理函数直接登记为 AI 写工具。MCP Docker 查询/日志/重启的 Token、服务器、工具和审批审计见 MCP 报告。
- 共享 Rust `server.rs` 编入 Web feature，常规远程命令走 SSH，宿主容器不需要 Docker Socket。

## Web 功能验收矩阵

表中测试列描述覆盖范围，不将“有测试源码”等同于“测试已通过”。“未发现专项”仅指本次检索范围。各行 Linux/fnOS 均未做真实测试。

| 功能 | 前端交互 | Rust 实现 | Web API 分发 | 后端权限 | 自动化测试 | 真实 Linux | fnOS | 当前状态 |
|---|---|---|---|---|---|---|---|---|
| Docker 安装状态/版本/Compose 版本 | DockerPanel | `check_docker` | `server_check_docker` | Web 登录+会话归属，远端用户权限 | MCP mock 查询有覆盖，状态解析未见专项 | 未验证 | 未验证 | 已实现但未验证；依赖 systemctl、grep -P，不等同 Docker 可访问性验证 |
| 容器列表 | DockerPanel | `docker_container_list` | `server_docker_container_list` | 同上；MCP 另有工具授权 | 现有 MCP mock SSH；新增参数防注入回归 | 未验证 | 未验证 | 已实现但未验证 |
| 启动/停止/重启 | DockerPanel | `docker_container_action` | 同名 server 前缀指令 | Web 登录+会话归属；单项有审计日志 | 新增容器 ID/option 注入回归；MCP restart 另有审批测试 | 未验证 | 未验证 | 已实现但未验证 |
| 批量容器动作/删除 | DockerPanel | `docker_container_batch_action/remove` | 已分发 | Web 登录+会话归属；未有每项完整审计 | 新增共享参数构造回归 | 未验证 | 未验证 | 部分实现：暂停/恢复在批量后端可用，单项 validator 只允许 start/stop/restart |
| 镜像拉取/删除 | DockerPanel | `docker_image_pull/remove` | 已分发 | Web 登录+会话归属；删除有审计日志 | 新增引用/注入/大小写保持回归 | 未验证 | 未验证 | 已实现但未验证 |
| 容器日志 | DockerPanel | `docker_container_logs`，最多 5000 行 | 已分发 | Web 登录+会话归属；MCP 另有日志工具授权和脱敏 | 现有 MCP mock SSH、共享输出限额测试 | 未验证 | 未验证 | 已实现但未验证；管理员通用输出不等同 MCP 脱敏通道 |
| 镜像导入/运行/容器提交与导出 | DockerPanel | `docker_image_load/run`、`docker_container_commit` | 已分发 | Web 登录+会话归属；运行参数仍属人工管理员能力 | 本次增加 Shell/option/引号/重定向回归 | 未验证 | 未验证 | 已实现但未验证；不能作为受控 AI 安装适配器 |
| Docker 镜像源设置 | DockerPanel | `docker_get/set_mirror_config` | 已分发 | Web 登录+会话归属；修改后重启 docker | 新增注入拒绝、JSON 保留字段脚本回归 | 未验证 | 未验证 | 部分实现：修复配置覆盖与注入，缺回滚；fnOS 不允许据此声明写兼容 |
| Compose 项目管理 | 仅 Compose 版本文字 | 无项目生命周期实现 | 无对应分发 | 不适用 | 无 | 未验证 | 未验证 | 尚未实现 |
| 容器资源统计 | 无 stats 页面 | 无 docker stats 实现 | 无对应分发 | 不适用 | 无 | 未验证 | 未验证 | 尚未实现 |
| Docker 安装/卸载 | DockerPanel、SoftwareRepo 内建 Docker 项 | 旧安装/卸载脚本仍供桌面路径 | Web 入口在取 SSH session 前拒绝 | Web **安全暂停**，读操作保留 | 新增空 SSH manager 回归证明先拒绝 | 未验证 | 未验证，旧代码无识别 | 部分实现；Web 写入暂停，等待可靠适配器 |
| 系统发行版/架构识别 | Dashboard | `detect_os`、`get_system_info` | 通过系统信息分发 | Web 登录+会话归属 | 未见 fnOS 专项 | 未验证 | 未验证 | 部分实现：Ubuntu/Debian/RHEL 家族识别，未独立识别 fnOS |
| 软件列表/包信息 | SoftwareRepo | `get_software_list`、`detect_custom_software`、PHP/MySQL 版本查询 | 已分发 | Web 登录+会话归属 | 现有输入 validator；未见包查询真实集成 | 未验证 | 未验证 | 已实现但未验证 |
| APT 软件安装/卸载 | SoftwareRepo | `software_action`、`custom_software_action` | 已分发；Docker 内建项暂停 | Web 登录+会话归属，参数校验；远端 sudo 为旧模型 | 软件名/选项/标签/GPG 脚本现有单测，本次拒绝 option 名 | 未验证 | 未验证 | 部分实现：尚不满足审批计划、固定版本、磁盘预检、可靠失败与隔离要求 |
| 软件源新增/删除/清理更新 | SoftwareRepo | `add_source`、`remove_sources`、`clean_and_update_sources` | 已分发 | Web 登录+会话归属，源名/定位符/公钥 URL 校验 | 已有 signed-by、GPG、输入校验测试 | 未验证 | 未验证 | 部分实现：不是已验证安全系统更新适配器 |
| 包管理锁冲突 | 安装进度文本 | 自定义包尝试 fuser 并等待 20×5 秒 | 随安装分发 | 同上 | 未见真实锁集成 | 未验证 | 未验证 | 部分实现：过期后仍尝试安装，没有锁持有期原子性保证 |
| 软件失败/中断恢复 | SoftwareRepo 进度和安装检测 | `/tmp/leepanel-install.*` 共享标记和日志 | `server_check_installation` 等已分发 | Web 登录+会话归属 | 未见并发/中断/重启恢复专项 | 未验证 | 未验证 | 部分实现，见阻断项 |
| UFW 状态/规则 | FirewallPanel | `get_firewall_rules`/`parse_ufw_output` | `server_firewall_list` | Web 登录+会话归属，远端用户权限 | 未见真实 UFW 测试 | 未验证 | 未验证 | 部分实现：权限不足可能被旧解析器显示为 none；IPv6 列解析待完善 |
| firewalld 状态/规则 | FirewallPanel | `parse_firewalld_output` | 同上 | 同上 | 本次新增 stopped/rich-rule CIDR 回归 | 未验证 | 未验证 | 部分实现：仍未完整呈现 zone/policy；本次修复 not running 被当 running |
| iptables 概况 | FirewallPanel | `parse_iptables_output` | 同上 | 同上 | 本次新增空输出/链状态回归 | 未验证 | 未验证 | 部分实现：只查询 IPv4 列表，不能推出完整防火墙策略 |
| nftables 规则 | 无 | 无专用读取实现 | 无专用分发 | 不适用 | 无 | 未验证 | 未验证 | 尚未实现 |
| 添加/删除规则、启停防火墙 | FirewallPanel | 旧 UFW/firewalld/iptables 修改函数 | Web 入口在取 SSH session 前拒绝 | Web **安全暂停**；查询保留 | 新增 add/remove/enable/disable 全部先拒绝回归 | 未验证 | 未验证 | 部分实现；Web 写入暂停，缺可靠回滚与第二 SSH 验证 |
| systemd 状态/维护 | Dashboard/SoftwareRepo/NginxPanel | `get_service_statuses/info`、`server_service_action` | 已分发 | Web 登录+会话归属、服务名/action 白名单；审计日志 | 本次 service option/注入拒绝回归 | 未验证 | 未验证 | 部分实现：已有 start/stop/restart/reload/enable/disable，不具 AI 风险分级 |
| CPU/内存/磁盘容量 | Dashboard、MonitorPanel | `get_system_info`、`get_monitor_data` | 已分发 | Web 登录+会话归属 | 未见真实采样专项 | 未验证 | 未验证 | 已实现但未验证；locale/工具差异需覆盖 |
| 网络/磁盘 I/O | MonitorPanel | `/proc/net/dev`、`/proc/diskstats` 解析 | 已分发 | 同上 | 未见专项 | 未验证 | 未验证 | 部分实现：磁盘 grep 错按设备名匹配行首，而 diskstats 行首是 major/minor；未改为速率计算 |
| 系统日志 | SiteLogsPanel/NginxPanel，MCP read_logs | 文件日志 `get_log_lines`、站点日志；MCP journal 查询 | 现有分发齐全 | Web 登录+会话归属；MCP 另有工具与日志路径授权 | MCP 脱敏/只读限制回归另见报告 | 未验证 | 未验证 | 部分实现：没有通用 systemd journal 管理面板 |
| 进程/端口查询与结束进程 | MonitorPanel、PortPanel | `list_listening_ports`、`query_port`、`kill_pid` | `port_list/query/kill` | Web 登录+会话归属；PID≤1 后端拒绝，关键服务确认主要在 UI | 未见关键进程后端风险策略专项 | 未验证 | 未验证 | 部分实现；不作为 AI 受控维护操作开放 |

## 本次确认和修复的缺陷

1. **Docker 拉取 Shell 注入**：原镜像名只禁空白和 `;|&`，允许 `$()`、反引号等，直接拼进远程命令。本次统一字符校验与单参数 POSIX 引用，保留原标签大小写。
2. **提交/导出 Shell 注入**：原提交消息只转义双引号；导出 CMD/EXPOSE 直接嵌入单引号。本次使用完整单参数引用，EXPOSE 另验端口和协议；拒绝未知 mode。
3. **Docker run 重定向及参数重解释**：原 run_args 仍允许重定向符号。现将人类输入字段解析成参数数组，再逐项引用；`> /tmp/file` 只能成为 Docker 的字面参数，不能重定向宿主 SSH shell。此操作仍具 Docker 管理能力，不是 AI 可用 Shell 工具。
4. **Docker 镜像源注入及配置丢失**：原 mirrors 同时插入 heredoc 和双引号 echo，且覆盖整个 daemon.json。本次验证 URL，serde 序列化并作为单参数交给固定 Python 脚本；读取并保留其他字段，拒绝坏 JSON，同目录临时文件原子替换。服务重启失败仍需人工处理，不能声称已实现回滚。
5. **静默修改目标和 option 注入**：原容器 ID 过滤掉点等字符，可能对另一个容器执行；服务、包和容器 validator 允许前导 `-`。现在拒绝非法输入、保留合法原名、拒绝前导选项；补充 `get_service_info` 原先完全缺失的服务名校验。
6. **Docker 输出与结果可信度**：Docker/general stream helper 使用 2 MiB 有界缓冲（共用 SSH helper），EOF 后继续等退出状态；Docker 动作、批量动作、提交、日志及镜像/容器列表均要求退出码为零，已有部分 stdout 也不能覆盖失败或未知退出状态。超时在一秒内尝试关闭 channel，并明确远端状态未知/可能部分修改；不宣称超时已撤销远端变更。导出管道使用完整引用的 `bash -o pipefail -c`，导出失败不会被成功的 import 掩盖。
7. **防火墙状态误报**：`not running` 原匹配 `running` 子串而误判启用；rich-rule CIDR 被当端口额外插入；iptables 只有检测标签也被认为 active。本次增加精确解析和回归。
8. **退出码误报**：防火墙动作原只在匹配特定英语错误词时才拒绝非零状态，reload 错误被丢弃；服务维护原无 stderr 时非零也成功。本次非零失败并报告退出码，firewalld reload 失败报告“永久规则已改、运行配置未确认”，缓存失效。

最终复核追加修复（2026-12-06）：站点日志日期此前直接插入 awk 脚本，域名进入双引号 find 参数，均可通过构造输入触发远程 Shell 注入。现已在命令入口与共享后端校验日期/域名；日期按真实日历校验并兼容前端 `datetime-local`，固定 awk 程序通过独立 `-v` 参数接收规范日期；路径和整个通配参数安全引用，日志读取使用 pipefail 报告读取/解压失败。新增恶意日期与域名拒绝、闰年与时间边界、真实 Bash 特殊文件名、分钟范围筛选及读取失败回归。此修复不等同真实 Linux 日志管理验收。

## 仍阻断 AI 管理适配器与发布的事项

- 旧 Docker 安装使用远程脚本（包含 `curl | sh`）、自动用户组变更，没有 fnOS 特殊识别；卸载会停止并删除容器。**Web install/uninstall 及 SoftwareRepo Docker 内建项已安全暂停**。桌面入口保留现状，不能因此宣传安全已修复。需要受审的 Ubuntu/Debian signed-by 软件源适配器与 fnOS 禁写保护后才能解除。
- 旧防火墙写入没有备份、可靠定时回滚和第二条 SSH 连通性验证；启用 firewalld 在保护规则前先启动服务，UFW 即使 SSH allow 失败仍能 enable。因此 **所有 Web 防火墙写入口已安全暂停**。阻断测试不使用任何真实 SSH。
- 软件安装共享固定 `/tmp/software-action.sh`、`/tmp/leepanel-run.sh` 和日志，存在并发覆盖、远端同机用户可预测路径/符号链接风险；应采用权限受控且每次独立的目录及执行锁。不能复用为审批计划执行器。
- 软件包装脚本末尾 cleanup 的退出码会掩盖包管理失败；部分脚本无条件 `ACTION_SUCCESS`，`|| true` 和管道也掩盖失败。安装超时可能仍在远端继续；现有恢复标记会被清理，不能可靠证明完成。没有磁盘预检、包版本/来源冻结、部分变更核对和真实后台任务模型。本次未宣称修复这些执行器问题。
- `clean_and_update_sources` 删除 APT 列表、`apt-get update | tee` 未可靠传递失败；普通软件源支持用户输入 URL 和显式 unsigned 选项，不符合首批 AI 操作约束。
- fnOS 未独立检测；`ID_LIKE=debian` 不能作为允许 NAS 软件安装/源修改/服务重启的依据。本阶段**不提供 fnOS 写兼容承诺**。
- 管理员通用事件与错误输出并未统一进入 MCP 脱敏器，旧软件安装路径可能输出生成的数据库密码。新增 AI 执行器必须统一处理敏感输出，不能直接复用这些事件流。
- 手工 Web 管理仍为管理员能力；批量 Docker、镜像运行、服务启停等未覆盖逐项持久化审计/风险二次确认。这些不足不能由 UI 隐藏按钮弥补。

## 验证与文件清单

修改 `src-tauri/src/server.rs`、`src-tauri/src/permissions.rs`、`src-tauri/src/commands/server.rs`、`src-tauri/src/commands/server_ops.rs`；新增本报告。不改数据库、凭据格式、master.key、版本、Dockerfile 或生产部署配置。

新增 `management_command_tests` 七组回归（其中一组 Linux Shell 执行测试）；扩展 permissions 三组输入校验；新增 `legacy_safety_hold_tests`，使用无 SSH session 的内存环境检查 Web 写入安全暂停（包括内建软件和自定义 Docker/containerd 包的替代路径），并检验非法服务名先于远程访问被拒绝。

`web/integration_tests.rs` 增加隔离 SSH2 fixture 回归：对 10 个单项 Docker API 与 2 个批量 API 注入缺失退出状态、退出码 7、退出码 0；列表故意返回格式正确的部分数据，检验失败不会被部分数据掩盖。该 fixture 不连接 Docker daemon，也不访问生产服务器，运行结果以主报告为准。

独立提取当前 Rust 导出命令构造函数并通过本机 Git Bash 执行 stub `docker`，三种情况均通过：export=7/import=0 返回 7，export=0/import=9 返回 9，全部成功返回 0；CMD 内 `$()` 保持字面值而没有执行。这验证了 Shell 引用/pipefail，不属于真实 Docker 安装或导出验收。

本分工首次运行完整 `cargo test --locked --no-default-features --features web` 因本机 Windows GNU 工具链缺 `dlltool.exe` 在依赖编译阶段失败，不是测试通过。团队后续工具链修复和完整重跑结果写入主验收报告；这里不重复标记通过。未运行隔离 Linux、fnOS 或真实 Docker 修改测试。
