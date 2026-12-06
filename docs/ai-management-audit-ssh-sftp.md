# 阶段 A：SSH、终端和 SFTP 实际能力审计

审计日期：2026-12-05。基础：`main` / `7d08a8e28413ec8639e3e2b5a83df76d4e241aa7`，版本 `1.0.29`。

本报告的“实现”指代码路径存在；自动化验证不能替代真实 SSH 验收。本次没有连接生产 NAS 或 VPS，没有使用生产凭据。下表所有真实 Linux、fnOS 项均为**未验证**。尚未达到以真实运行结果宣称 SSH/SFTP 全功能验收通过的条件。

## 权限与接线依据

- `src/components/Terminal.tsx` 和 `src/components/FileBrowser.tsx` 调用 Tauri `invoke`；Web 构建通过 `src/lib/web/core.ts` 转接到 HTTP。大文件分块调度实际位于 `src/App.tsx`。
- `src-tauri/src/web/api.rs` 的 `/api/invoke` 执行登录、CSRF、Origin 和登录会话所属 SSH session 校验，随后进入 `web/dispatch.rs`，再调用共享 `commands/ssh.rs` / `ssh.rs`。这里是人工 Web 管理员路径，**不是 MCP 只读工具权限入口**。
- `/api/transfer/upload` 同样检查登录、CSRF、Origin 和 SSH 会话归属；下载检查登录和会话归属。MCP Bearer Token 不能替代这些 Web 登录校验。
- `web/ws.rs`、`web/sessions.rs` 按 Web 登录 token hash 隔离事件，连同一个管理员账号的不同登录也隔离。后端清理会话对应的输出、待确认对话和隧道。

## 功能验收矩阵

自动化列列出实际测试入口，运行结果以总测试报告为准；“无完整覆盖”不表示不存在任何相关单测。

| 功能 | 前端 | Rust | Web API | 后端权限 | 自动化覆盖 | 真实 Linux | fnOS | 状态 |
|---|---|---|---|---|---|---|---|---|
| SSH 密码登录 | 服务器配置与连接流程 | `SshManager::do_connect` password / keyboard-interactive | `connect_owned` 实际分发 | 登录、CSRF/Origin、会话归属登记 | 所属会话测试；密码真实握手无完整覆盖 | 未验证 | 未验证 | 已实现但未验证 |
| SSH 私钥登录 | 私钥选择、口令 | `russh_keys` + publickey | Web key vault 后端引用解析 | 登录与 key vault 检查 | key API 与会话测试；真实握手未测 | 未验证 | 未验证 | 已实现但未验证 |
| 主机指纹校验 | 初次确认、变更告警 | `HostKeyVerifier::check`；变更硬拒绝 | 确认命令已分发 | 首次确认绑定发起者会话 | `another_login_cannot_resolve_host_key_or_tfa_callbacks` | 未验证 | 未验证 | 部分实现：known_hosts 未绑定端口 |
| SSH 会话隔离 | 独立服务器 tab | 独立 session/channel | invoke/WS/transfer 都检查所属 | Web 登录级隔离 | `web_invoke_rejects_unowned_sessions_before_command_execution`、transfer 拒绝、WS 隔离 | 未验证 | 未验证 | 已实现但未验证 |
| 浏览器刷新恢复原 Shell | `sessionRecovery.ts`、恢复 hook | 后端 live session registry | `ssh_sessions_list` 不重连、不发命令 | 只列当前登录 live 会话 | `ssh-recovery*.test.*`、`web-core.test.ts`、`web-events.test.ts`、Rust discovery | 未验证 | 未验证 | 已实现但未验证；服务端重启不恢复原进程 |
| 多服务器并发连接 | 多 tab、分别连接 | 连接操作释放全局锁，每登录最多 32 会话 | 独立 session ID | 独立所属检查 | registry/隔离单测，真实并发未测 | 未验证 | 未验证 | 部分实现：部分旧长操作仍持全局锁 |
| 网络断开和恢复 | WS 重连和恢复；失效 SSH 可重新连接 | SSH keepalive 10s、最多 3 次、inactivity 60s；重新 SSH 连接会创建新 Shell | reconnect/discovery 已接线 | 原所有者校验 | 恢复流程 mock、生命周期测试 | 未验证 | 未验证 | 部分实现：断开的 SSH 连接无法保留原 Shell |
| 长时间终端命令 | xterm 显示 | 独立后台 PTY task；刷新保留 live Shell | WS 实际转发 | 所属隔离 | 输出重放/序号测试；真实长任务未测 | 未验证 | 未验证 | 已实现但未验证；不是持久任务执行器 |
| Exec 超时 | 错误反馈 | `session_exec_with_output` 全程 deadline；超时可能已发生远端变更 | 共享命令执行路径 | Web 所属；MCP 另行限制 | 输出限制测试；真实挂起命令未测 | 未验证 | 未验证 | 部分实现：没有持久远端任务状态/撤销保证 |
| 输出截断 | 终端重放与普通结果 | exec 每流 2MiB，终端 replay 256KiB；本次补齐 copy/archive/download 捕获上限 | 已接线 | 所属事件 | `exec_output_capture_is_bounded`、事件回放测试 | 未验证 | 未验证 | 已实现但未验证 |
| 连接资源清理 | 关闭 tab/断开/登出 | registry retire、reaper；detach 30min、idle 2h 默认；shutdown 清理 | 已接线 | 当前 owner | expired/idle/detached、logout delayed handshake 测试 | 未验证 | 未验证 | 已实现但未验证；旧 desktop lock-timeout 分支仍有局限 |
| SFTP 列目录 | FileBrowser | SFTP read_dir | `ssh_list_dir` | 登录、CSRF/Origin、所属 | API 拒绝越权；真实 SFTP 列表未测 | 未验证 | 未验证 | 已实现但未验证 |
| 文件预览/编辑 | 编辑器 | SFTP，失败后受限 exec fallback | read/write 分发 | 登录与所属；管理员编辑权限 | 本次无限输入限额、fallback shell 测试 | 未验证 | 未验证 | 已实现但未验证；预览最多读取 1MiB |
| 上传与分块上传 | `App.tsx` 切片/暂停/重试 | SFTP 定位写；本次修复 APPEND 丢失 offset | 原始 bytes HTTP；有限请求体 | 登录、CSRF/Origin、所属 | 本次相同 offset 重放测试；真实 SFTP 并发未测 | 未验证 | 未验证 | 已实现但未验证 |
| 大文件上传 | 分块、有限并发 worker | 分块写入，无需全文件缓冲 | binary upload 已接线；本次释放全局 manager 锁 | 同上 | 重试算法单测；GB 文件未测 | 未验证 | 未验证 | 已实现但未验证 |
| 文件下载 | 浏览器保存 | HTTP 后端 64KiB chunk，8 个队列槽 | transfer/download 已接线 | 登录、所属 | API 拒绝越权；真实下载未测 | 未验证 | 未验证 | 已实现但未验证 |
| 大文件下载 | **浏览器仍累计所有 chunk 到 Blob** | SFTP 后端有界流式输出 | HTTP streaming | 登录、所属 | 无 GB 浏览器内存验收 | 未验证 | 未验证 | 部分实现：浏览器内存随文件增长 |
| 持久断点续传 | 当前页面内有暂停/继续和重试；刷新丢失 File/队列 | offset 写有基础；无持久 transfer ID/校验点 | 无 Range 下载、无持久 resume 协议 | 不适用 | 同 offset 重放单测不等于断点续传验收 | 未验证 | 未验证 | 尚未实现刷新后的断点续传 |
| 下载暂停/停止 | 共享界面显示按钮 | desktop TransferControl；Web fetch 没有接控制器 | Web 控制命令仍通向 desktop 控制器 | 下载所属已检查，控制器全局 | 无 Web cancel 测试 | 未验证 | 未验证 | Web 版尚未接线 |
| 重命名、移动、复制、删除 | FileBrowser 实际交互 | SFTP/exec；本次增加 `--`、失败退出码检查、copy 输出/等待上限 | 全部分发 | 登录、CSRF/Origin、所属 | shell quoting 测试；真实文件操作未测 | 未验证 | 未验证 | 已实现但未验证 |
| 压缩 | zip/tar.gz/tar.bz2 对话框 | tar/zip；本次修复嵌套 shell 引用、选项注入、丢失退出状态 | `ssh_compress` 已分发 | 登录、CSRF/Origin、所属 | 真 bash 参数保真测试（Unix），非法格式/路径范围测试 | 未验证 | 未验证 | 已实现但未验证；远端命令依赖未探测 |
| 解压 | FileBrowser | tar/unzip；本次修复引号、未收到退出码误报成功 | `ssh_extract` 已分发 | 同上 | 真 bash 参数保真测试（Unix） | 未验证 | 未验证 | 已实现但未验证；不提供不可信压缩包沙箱 |
| chmod 权限修改 | 数字预设和输入框 | 本次所有入口统一 3–4 位八进制校验 | 单文件/批量分发 | 同上 | Shell/选项/换行/NUL 注入拒绝测试 | 未验证 | 未验证 | 已实现但未验证 |
| 传输中断恢复 | 同页 SFTP 重置和最多 3 次文件重试 | 缓存重建、定位覆写 | upload retry 可调用 | 所属隔离 | 本次定位重放回归；真实网络断开未测 | 未验证 | 未验证 | 部分实现：重启/刷新后不可恢复队列 |

## 本次修复与回归

1. **命令注入**：`chmod` 原先直接拼接任意 mode。统一仅接受 3–4 位八进制值，所有路径经 POSIX 引用并在 mode 后放置 `--`；危险 mode 在 SSH I/O 之前被拒绝。
2. **嵌套 Shell 引用**：zip 压缩和文件写入 fallback 原先把单引号转义参数再放进双引号 `bash -c`，`$()`/反引号可被外层展开。本次对完整脚本再次单引号引用，并补充真实 bash 参数保真测试。解压旧的错误单引号转义同时修复。
3. **临时写文件/失败报告**：fallback 改用 `mktemp`、`umask 077`、退出 trap 清理；不再使用可预测路径，不再因 `rm` 清理成功掩盖写入/移动失败。现有敏感文件拒绝 Shell fallback 的行为继续有效。
4. **选项注入**：常见 rm/cp/mv/mkdir/head 路径前加 `--`；压缩输入 basename 前加 `./`，输出/解压 archive 以 `-` 开头时加 `./`。同次压缩要求所有输入位于同一个目录，避免静默压缩错文件。
5. **上传重试损坏**：原实现 `offset > 0` 时 APPEND，忽略 offset。丢失成功 HTTP 响应后的重试会重复追加。Web/desktop 共享定位覆写 helper；用 `Cursor` 实际写入两次相同 offset 验证内容与长度不变。该修复不等于跨浏览器/跨进程的持久断点续传。
6. **全局锁**：binary upload 原先跨 SFTP 网络请求持有整个 `SshManager` 锁。本次仅在取出 session 时持锁，分块写在锁外执行。
7. **内存界限**：文件预览原先先读取完整文件才截取 1MiB。本次通过 `AsyncRead::take` 从读取阶段截断，回归使用无限字节源。copy/archive/curl 捕获缓冲也应用 2MiB 上限。
8. **真实失败状态**：删除和批量复制不再丢弃非零退出码；压缩/解压/URL 下载必须实际收到成功退出状态，不再因为 EOF 或超时默认显示成功。copy 有限等待；超时报告远端结果未知，不宣称回滚。

## 仍需处理的边界与安全前置条件

- `HostKeyVerifier` 的 known_hosts 现按 host + key type 查询，没有包含连接端口。不同端口上的独立 SSH 服务可能共享错误信任范围；建立 AI 计划“真实服务器身份”绑定前必须设计兼容迁移。此轮没有修改信任记录 schema 或凭据机制。
- 原有人工管理功能支持已保存的 sudo 密码和自动 sudo 包装。这不符合新增 AI 运维仅 `sudo -n` 的要求；新操作执行器不能直接继承此路径，更不能把现有人工任意 SSH 命令入口暴露给 MCP。
- 压缩/解压/URL 下载等部分 legacy command 仍跨网络持全局 manager 锁；本次仅修复 binary upload 的锁占用。长任务后台化、按服务器排队、真正可取消任务需独立设计。
- 关闭 SSH channel/本地超时不保证远端进程已经终止；没有远端任务 ID 时只能标记结果未知，不能自动再次提交写操作。
- Web 下载全文件 Blob、下载控制器未接线、刷新后上传队列丢失均属于真实限制，不应宣传为完整大文件/断点续传支持。
- `session_read_file_bytes` 仍为全文件读取，用于旧数据库备份相关路径；不应在新增 MCP/运维接口复用。SFTP 目录列表也没有分页上限。
- 旧 desktop `ssh_disconnect` 抢锁超时分支只打印日志、未真正移除会话；Web 使用独立 registry disconnect 路径。本次未改变 desktop 生命周期。
- 没有为新 AI 管理操作开放任何远程写权限，也没有新增任意 Shell MCP 工具。

## 本分项验证记录

- 新增 Rust 回归：无限文件预览、同 offset 上传重放、chmod 注入拒绝、archive 参数范围；Unix 上额外运行真实 bash 的多层引用和文件 fallback 成功/失败测试。
- `git diff --check`：本分项文件通过。
- 本机初次 `cargo test --locked --no-default-features --features web ssh::tests --no-fail-fast` 未完成：Windows GNU 编译器缺少 `dlltool.exe`；没有将其记录为通过。完整 Cargo/前端/密钥扫描结果由总报告记录。
- 未执行真实 Linux SSH、真实 fnOS、GB 传输、断网/重连/刷新长任务、外部 AI 客户端验收。
