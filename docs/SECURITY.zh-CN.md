# LeePanel-Docker 安全说明

> 本文描述 LeePanel-Docker 的安全设计目标与部署要求。
> 其中标为“设计”的条目必须由代码实现并通过测试后，才能视为已完成；
> 实现与验证状态以 `docs/TEST-REPORT.zh-CN.md` 为准。
>
> LeePanel-Docker 是 LeePanel 的非官方 Web/Docker 适配版，不是原作者发布的官方版本。

## 1. 威胁模型

原版 LeePanel 是桌面应用，默认“本机用户可信 + 系统钥匙串保护凭据”。改成 Web 后，
攻击面从“本机进程”变成“任何能访问 HTTP 端口的客户端”，因此必须重新建立：

- 身份认证（谁可以访问面板）；
- 会话与 CSRF/Origin 防护（浏览器侧请求是否可信）；
- 凭据加密（容器里没有系统钥匙串）；
- 网络边界（默认仅内网，公网必须 HTTPS + 额外访问控制）；
- 审计与限速（暴力破解、误操作、异常命令）。

不在本期范围：

- 多管理员/RBAC/多租户；
- 面板自身的高可用/集群；
- 对目标服务器上的恶意 root 的防护（拥有 root 的攻击者可以伪造一切输出）；
- 对浏览器/宿主机已被攻破的场景提供保护。

## 2. 凭据加密（设计）

### 2.1 保护对象

- SSH 登录口令；
- SSH 私钥口令（passphrase）；
- sudo 口令（会话级缓存与可选的持久保存）；
- MySQL/MariaDB 数据库凭据（原版 `db_credentials.password` 是明文，Web 版必须加密）；
- 其他未来新增的服务器侧秘密。

### 2.2 方案

- 算法：XChaCha20-Poly1305（AEAD），32 字节主密钥（当前 `vault.rs` 实现）；
- 主密钥：
  - 优先读取 `LEEPANEL_MASTER_KEY`（base64，32 字节）；
  - 否则读取 `LEEPANEL_MASTER_KEY_FILE`（默认 `/data/master.key`）；
  - 文件不存在时安全随机生成，权限 `0600`，仅 UID 10001 可读；
- 密文格式：`v1:<base64(nonce || ciphertext+tag)>`；
- AAD 绑定 `config_id + kind`（例如 `configId:password`），防止密文在记录间互换；
- 主密钥**不写入** SQLite、不写入镜像、不写入 Git、不写入日志；
- 数据库中的旧明文列在启动时迁移到加密存储并清空；迁移失败应拒绝启动，而不是静默继续；
- 迁移前的数据库备份（如 `data.db.bak`）可能仍含明文，Web 版必须加密保存或在迁移成功后删除，不能留在 `/data`。

### 2.3 主密钥备份

- `/data/master.key` 必须与 `data.db` 一起备份；
- 丢失主密钥 = 已保存的凭据不可恢复，需要重新录入；
- 不要把 `master.key` 放在公开共享目录、截图、聊天记录或 CI 变量中（CI 不需要生产主密钥）。

### 2.4 桌面版

- `desktop` feature 继续使用系统钥匙串（Windows/macOS/Linux Secret Service）；
- `web` feature 使用上述 AEAD 存储；
- 两者共用同一套业务接口，避免把 keyring 依赖带进容器镜像。

## 3. 管理员认证与会话（设计/验收）

### 3.1 首次初始化

- 首次启动必须提供 `LEEPANEL_ADMIN_PASSWORD`；
- 服务端用 Argon2id（合理的内存/时间参数）哈希后写入 SQLite；
- 明文口令不写数据库、不写日志、不回显；
- 若未提供口令：服务端以 exit 1 退出并输出明确错误，而不是使用默认口令；
- 已存在管理员时忽略该环境变量；轮换口令需设置 `LEEPANEL_ADMIN_PASSWORD_FORCE_RESET=1` 并同时提供新口令，成功后移除该标志。

### 3.2 登录

- 固定管理员用户名 `admin`；
- 登录接口：`POST /api/auth/login`；会话查询：`GET /api/auth/me`；登出：`POST /api/auth/logout`；
- 登录失败：IP + 全局滑动窗口限速，必要时指数退避；
- 登录成功：生成至少 256-bit 随机会话 token；
- 会话 token 在服务端只保存哈希，设置过期时间；
- 支持登出、全部登出、过期清理。

### 3.3 Cookie 与 CSRF

- Cookie：`HttpOnly`、`SameSite=Strict`、`Path=/`；
  - `LEEPANEL_COOKIE_SECURE=auto`：`LEEPANEL_PUBLIC_ORIGIN` 为 https 时加 `Secure`；
  - 反向代理下应设置 `LEEPANEL_PUBLIC_ORIGIN=https://...` 或 `LEEPANEL_COOKIE_SECURE=true`；
  - 纯内网 HTTP 调试可显式设 `false`，但文档必须警告；
- 所有状态修改请求（POST/PUT/DELETE）校验 `Origin`/`Host`；
- 叠加 CSRF token：值由 `GET /api/auth/me` 下发，前端以 `X-CSRF-Token` 请求头自动携带（或使用双提交 Cookie）；
- WebSocket 握手校验会话 Cookie + `Origin`，未认证直接拒绝（`GET /api/ws`）。

### 3.4 反向代理

- 只有设置 `LEEPANEL_TRUST_PROXY=true` 时才信任 `X-Forwarded-For` / `X-Forwarded-Host`；
- 否则忽略这些头，防止伪造来源 IP / Host 绕过限速与 Origin 校验；
- 服务端取 `X-Forwarded-For` 的第一个值；反向代理必须**覆盖**该头（Nginx 示例使用 `$remote_addr`），不能使用 `$proxy_add_x_forwarded_for` 追加客户端可控值，否则登录限速可按伪造 IP 绕过；
- 服务端不解析 `X-Forwarded-Proto`；HTTPS 下的 Cookie Secure 由 `LEEPANEL_PUBLIC_ORIGIN` 或 `LEEPANEL_COOKIE_SECURE=true` 控制；
- 反向代理必须覆盖而不是追加不可信的头；
- 建议在代理层再加 IP 白名单/VPN。

## 4. 网络部署

### 4.1 默认：仅内网

- 不要将 18090 直接映射到公网；
- NAS 防火墙只放行内网来源；
- 需要远程访问时优先 VPN（WireGuard/Tailscale/ZeroTier）或 Zero Trust 网关。

### 4.2 公网：HTTPS + 额外访问控制

如果确实要公网访问：

1. 反向代理终止 TLS（Nginx/Caddy/Traefik），开启 HSTS；
2. 设置 `LEEPANEL_TRUST_PROXY=true`、`LEEPANEL_PUBLIC_ORIGIN=https://你的域名`（或 `LEEPANEL_COOKIE_SECURE=true`）；
3. 叠加 VPN/Cloudflare Access/IP 白名单中的至少一种；
4. 监控登录失败与异常请求；
5. 定期更新镜像与依赖。

### 4.3 容器网络

- 不使用 host 网络；
- 不挂载 `/var/run/docker.sock`；
- 不使用 `--privileged`；
- 只需要出站访问目标服务器的 SSH 端口；
- 已配置 `cap_drop: ALL`、`no-new-privileges:true`、非 root UID 10001 和只读根文件系统；
  `/data` 是唯一持久化可写路径，`/tmp` 使用带 `noexec,nosuid,nodev` 的 tmpfs（Compose 已配置）。

## 5. 文件与密钥

| 文件 | 要求 |
|------|------|
| `.env` | `chmod 600`，只放在 NAS 本地；不提交 Git |
| `/data/master.key` | `0600`，与数据库一起备份；不导出到日志 |
| `/data/data.db` | 仅容器 UID 10001 可读写；备份加密存放 |
| 备份 tar.gz | 包含数据库与主密钥，按敏感数据管理 |
| 日志 | 默认不打印口令/私钥/数据库密码；如发现泄露立即轮换 |
| GHCR Token | 只存在于 GitHub Actions secrets；不写入镜像/代码/日志 |

## 6. 远程命令与注入面

- 原版大量操作通过 SSH 执行 shell 命令；部分路径/名称做了单引号转义，但并非所有位置统一；
- Web 化后任何登录用户都能触发这些命令，必须：
  - 统一使用 `shell_quote`/参数转义工具；
  - 对站点名、数据库名、文件名、路径等做白名单/长度/字符校验；
  - 避免把未经转义的输入拼进 `sh -c`；
  - 保留 `ssh_exec` 这类“执行任意命令”的能力时，明确它是管理员权限功能并记录审计；
- 目标服务器的 sudo 模式应使用最小权限 sudoers（原版 `permissions.rs` 提供生成器）；
- 不要把 sudo 口令写入命令行参数（会出现在进程列表/日志），应通过 stdin/SFTP 临时文件并立即清理。

## 7. SSH 主机指纹与 2FA

- 首次连接使用 TOFU：展示指纹，用户确认后写入 `known_hosts`；
- 指纹变化时硬拒绝并提示可能的 MITM，不自动接受；
- 动态 2FA 验证码通过受认证的 WebSocket/HTTP 传回，不写入日志；
- 私钥优先使用浏览器上传后加密保存；不建议把私钥复制到 NAS 的普通目录长期存放；
- 会话级 sudo 口令仅存内存；持久保存时使用与 SSH 凭据相同的加密。

## 8. 审计与日志

- 原版 `op_log` 记录操作；Web 版应保留并补充：
  - 登录成功/失败、来源 IP、User-Agent；
  - 会话创建/销毁；
  - 高风险命令（重启、防火墙、删除站点/数据库、Docker 操作）；
  - 配置变更（新增/删除服务器、修改凭据）；
- 日志中**禁止**记录：口令、私钥、passphrase、Cookie、CSRF token、完整数据库密码；
- 日志轮转：Compose 已限制 `json-file` 大小（10 MiB × 3）；生产可接 NAS 日志系统；
- 审计日志同样属于敏感数据，备份时一并保护。

## 9. 供应链与镜像

- 镜像由 GitHub Actions 使用 `GITHUB_TOKEN` 推送到 GHCR，最小权限 `packages: write`；
- 不在代码/配置/日志中写入 GitHub Token；
- 构建产物附带 SBOM（buildx `sbom: true`）与 provenance（`provenance: true`）；
- 依赖锁定：`Cargo.lock`、`package-lock.json` 必须提交；
- 定期更新基础镜像（`node`、`rust`、`debian`）与依赖；
- 生产部署建议固定版本标签，不使用不可追溯的本地构建；
- 第三方许可证见 `docs/THIRD_PARTY_LICENSES.md`。

## 10. 事件响应

如果怀疑面板被入侵：

1. 立即停止容器/断开网络；
2. 保留 `/data` 与日志副本（不要覆盖）；
3. 轮换所有目标服务器的 SSH 凭据、数据库密码、sudo 口令；
4. 轮换管理员口令与 `master.key`（注意重新加密/重新录入凭据）；
5. 检查 `known_hosts`、`op_log`、反向代理日志；
6. 在干净环境重建镜像/容器，确认镜像 digest 未被篡改；
7. 如涉及 GHCR，撤销并重新生成相关 token。

## 11. 安全验收清单

- [x] 未认证访问 `/api/*` 返回 401/403（本机 + Image Smoke）
- [x] 未认证 WebSocket 被拒绝（本机 401 + Image Smoke 401）
- [x] 登录失败有限速（本机连续失败后 429；代理必须覆盖 `X-Forwarded-For`，见 §3.4）
- [x] Cookie 具备 HttpOnly/SameSite，HTTPS 下 Secure（本机实测）
- [x] 错误 Origin 的状态修改请求被拒绝（本机 403）
- [x] 非 root UID 10001 运行；`cap_drop: ALL`；无 Docker Socket（Image/Compose Smoke 实测 UID 与 Socket；`cap_drop` 见 compose）
- [x] 根文件系统只读，`/tmp` 为带 `noexec,nosuid,nodev` 的可写 tmpfs，且上传私钥可落盘为 0600（分支验证 run [46096506757](https://github.com/hetun925/LeePanel-Docker/actions/runs/46096506757)；发布镜像复验 Compose Smoke run [46098996281](https://github.com/hetun925/LeePanel-Docker/actions/runs/46098996281)，2026-11-28）
- [x] 镜像内 `TMPDIR=/tmp`（Image Smoke run [46098985636](https://github.com/hetun925/LeePanel-Docker/actions/runs/46098985636)，两个架构的镜像 config 均含 `TMPDIR=/tmp`）
- [x] `/data` 权限 0700；`master.key` 0600（Image/Compose Smoke 实测）
- [x] 数据库与日志中搜索不到 SSH 口令/私钥/数据库密码明文（本机保存凭据后数据文件无明文；日志未发现）
- [ ] 凭据加密迁移成功，旧明文列已清空（旧库样本未实测）
- [ ] 主机指纹变化会硬拒绝（首次 TOFU 已实测；“指纹变化”未实测）
- [ ] 公网部署已加 HTTPS + VPN/访问控制（部署要求，未在此环境验证）
- [x] 备份包含 `master.key`，并完成过一次恢复演练（2026-11-28 run
  [46102758627](https://github.com/hetun925/LeePanel-Docker/actions/runs/46102758627)，
  GitHub Actions 临时环境；NAS 生产卷未参与）

**未完成/未验证的条目必须保持未勾选，并在测试报告中如实标注。**

## 12. Gitleaks 扫描记录（2026-11-28）

全历史扫描命令：

```bash
gitleaks git . --redact --no-banner --log-opts="--all" -v
```

发布仓库完整历史（379 个提交，含上游 LeePanel 历史；Gitleaks 实际扫描 372 个
提交）首次扫描命中 5 条。逐条复核后确认是公开的测试常量/类型分隔符，不是凭据或
私钥材料：

| 首次命中位置 | 规则 | 复核结论 |
|--------------|------|----------|
| `.github/workflows/image-smoke.yml:87`（af49b2c） | `generic-api-key` | WebSocket 握手用的随机 nonce，写在 curl 请求头里，不是账号凭据 |
| `.github/workflows/docker-publish.yml:334`（af49b2c） | `generic-api-key` | 同上，smoke 测试的握手 nonce |
| `src-tauri/src/ssl_cert.rs:699`（上游证书提交） | `private-key` | 检查 PEM 类型分隔符的常量，不是密钥内容 |
| `src-tauri/src/ssl_cert.rs:1419`（上游证书提交） | `private-key` | 故意构造的短 PEM 解析夹具，不是可用密钥 |
| `src-tauri/src/server.rs:9785`（c784901） | `private-key` | 对测试中即时生成密钥的 PEM 头做 `starts_with` 断言，不是嵌入密钥 |

同一内容也出现在被 squash 的初始导入提交 `91aa39a`（workflow 行号为 87/347，
`server.rs` 为 9748）。仓库根目录的 `.gitleaksignore` 同时登记两组已复核指纹，
并在注释中说明原因；加入后重跑同一命令得到 `no leaks found`（exit 0）。
`--staged` 扫描本次文档改动同样为 `no leaks found`。

旧工作区（未发布，365 个提交）的全历史扫描为 `no leaks found`；工作树定向扫描只
命中同样的 PEM 测试常量与 WebSocket 握手 nonce，没有发现真实密钥。

公开树内未发现 `.env`、`master.key`、`data.db`、`*.pem`、`*.key`、证书或备份文件；
仅存在不含真实值的 `.env.example`。测试中的口令/密钥常量只用于测试，不要复用为
生产口令或生产密钥。
