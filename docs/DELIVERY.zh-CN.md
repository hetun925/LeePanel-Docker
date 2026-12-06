# LeePanel-Docker 交付说明

> 本文汇总 LeePanel-Docker 的交付信息、部署步骤、功能状态与验收结论。
> 文档之间的描述如有差异，以 [测试报告](TEST-REPORT.zh-CN.md) 和实际运行结果为准。

## 1. 交付信息

| 项目 | 内容 |
|------|------|
| 项目 | LeePanel-Docker（LeePanel 的非官方 Docker/Web 适配版） |
| 仓库 | https://github.com/hetun925/LeePanel-Docker |
| 镜像 | `ghcr.io/hetun925/leepanel-docker:latest` |
| 版本标签 | 每次明确发布 `latest` 与 `v<package.json 版本>`（当前为 `v1.0.30`）；生产环境建议固定 `v` 版本标签或 index digest |
| 上游项目 | [LeePanel](https://github.com/gna1280072/LeePanel)，MIT License，Copyright (c) 2026 LeePanel |
| 许可证 | MIT；保留上游 `LICENSE`、`NOTICE` 与第三方许可证（[THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md)） |
| 项目性质 | 社区非官方项目，不是原作者发布的官方版本，未获原作者背书；不修改原作者仓库 |

### 发布验证

构建、双架构 Smoke 与 Compose Smoke 均已在 GitHub Actions 完成（2026-11-28 11:00，北京时间）：

- 构建与验证：<https://github.com/hetun925/LeePanel-Docker/actions/runs/46098243181>（test / build / amd64 / arm64 / compose 全部成功）
- 发布镜像：`ghcr.io/hetun925/leepanel-docker:v1.0.25`，同时更新 `latest`（同一 digest）
- GitHub Release：<https://github.com/hetun925/LeePanel-Docker/releases/tag/v1.0.25>（标签指向 `c06f467`）
- 发布镜像复验：Image Smoke <https://github.com/hetun925/LeePanel-Docker/actions/runs/46098985636>（两架构，断言 `TMPDIR=/tmp`）、Compose Smoke <https://github.com/hetun925/LeePanel-Docker/actions/runs/46098996281>（只读根、`/tmp` tmpfs、私钥 0600、重启持久化）
- 1.0.25 包含：只读根 + `/tmp` tmpfs 加固、运行时 `TMPDIR=/tmp`、管理员口令使用 Argon2id 的文档修正（此前误写为 bcrypt）、镜像标签只保留版本号
- 备份/恢复演练：2026-11-28 在 GitHub Actions 临时环境执行 run <https://github.com/hetun925/LeePanel-Docker/actions/runs/46102758627>，`/data` 冷备份、清空、恢复、权限与 `master.key` 负向验证全部通过；未触碰 NAS 生产数据。恢复与重建步骤见 [RECOVERY.zh-CN.md](RECOVERY.zh-CN.md)。
- 镜像标签：`latest`、`v1.0.25`（同一 digest）；OCI 标签已验证：`org.opencontainers.image.version=1.0.25`、`revision=c06f467…`、`source=https://github.com/hetun925/LeePanel-Docker`
- v1.0.26 发布复验（2026-11-28）：run <https://github.com/hetun925/LeePanel-Docker/actions/runs/46115421010> 的 5 个 job 全部成功；GHCR `v1.0.26`/`latest` 指向同一 index `sha256:5484e49edc5d420bc40d57f74c8a29ab475467fe6eee68a3eacd29d9873c52f7`；OCI `version=1.0.26`、`revision=e6230c2…`；GitHub Release `v1.0.26` 已创建。arm64 在 QEMU 下验证，不是原生 arm64 硬件。
- v1.0.27 发布复验（2026-11-29）：run <https://github.com/hetun925/LeePanel-Docker/actions/runs/46239884002> 的 5 个 job 全部成功；GHCR `v1.0.27`/`latest` 指向同一 index `sha256:948af5d37d185fa377bd239a45a40e6dfa24ad8d442e6aac5c92e69332868324`；amd64 `sha256:fa524527…`、arm64 `sha256:31209f2c…`；OCI `version=1.0.27`、`revision=bfc851c…`；GitHub Release `v1.0.27` 已创建。同日已在真实 fnOS NAS 完成生产升级：`leepanel` 容器健康，现有 `leepanel-data`/`master.key` 保留，升级前冷备份与 `v1.0.26` 回滚容器已保留。详见 [AI 终端实现说明](AI-TERMINAL.zh-CN.md) 第 8 节。
- v1.0.28 发布复验（2026-11-29）：run <https://github.com/hetun925/LeePanel-Docker/actions/runs/46244885085> 的 5 个 job 全部成功；GHCR `v1.0.28`/`latest` 指向同一 index `sha256:0a2f17dc59b2bcac2fb3fc0490112c18216f005f684b84b13f4df98280ba3f6c`；amd64 `sha256:4d5248ad…`、arm64 `sha256:350e5999…`；OCI `version=1.0.28`、`revision=a957768…`；GitHub Release `v1.0.28` 已创建。同日生产 NAS 升级到 v1.0.28：AI 终端「复制连接配置」按钮修复，现有数据与 `master.key` 保留，`v1.0.27` 回滚容器与冷备份已保留。
- v1.0.30 发布复验（2026-12-06）：源码检查 run 47613934090 与 PR 复跑均通过；隔离 Linux run 47613934071 与 PR 复跑均通过四类场景；GHCR run 47614694375 的 5 个 job 全部成功。`v1.0.30`/`latest` 指向 index `sha256:720b34111f6f21ce74fdfee27e6b91d464b8ea2433159e16ababb7526254d3ff`，OCI `version=1.0.30`、`revision=c741139…`，两个平台均带 provenance 与 SBOM。GitHub Release 已创建。本次未升级生产 NAS；真实 fnOS 写操作和官方 AI 客户端原生流程未验证。

#### 真实飞牛 NAS 验收（用户确认，2026-11-28）

用户本人在真实飞牛 fnOS NAS 上完成 v1.0.25 部署并亲自测试，确认服务正常运行。
按用户明确确认的范围，仅以下四项记为通过：

| 验收项 | 结果 | 说明 |
|--------|------|------|
| v1.0.25 GHCR 镜像拉取 | ✅ 用户确认 | 真实 NAS 环境拉取成功 |
| Docker 容器部署 | ✅ 用户确认 | 容器部署并启动 |
| Web 页面访问 | ✅ 用户确认 | 页面可正常打开 |
| 实际运行测试 | ✅ 用户确认 | 用户确认服务正常运行 |

**证据边界**：以上为用户口述确认，未附截图/终端日志，也未由本开发机独立复现。
SSH 凭据解密、备份恢复、压力测试未验证，不在通过范围内。

镜像 index digest：

`sha256:62d30b058bdd892b096b74a0e4e68125fd36da53e2db995a063e5d4b71a49102`

- linux/amd64：`sha256:c01fba4616f59a7ac37c396770ee4cef4308ba6dff169e066a475fae33f5d3e1`
- linux/arm64：`sha256:98e357a9d7118476c50875e962b1dce102a6b36bb166b53eb775ca9881c70f09`

GHCR 包已可匿名读取 OCI index、两个架构的 manifest 与 config blob。1.0.24（run 46032653680，index digest `sha256:a879…fb17`）及更早的 `sha-15e5bf3`、`sha-0fda7d4` 镜像仍以原标签保留在 GHCR，可继续用于回滚。账号由 `ht845259223-ship-it` 改名为 `hetun925` 后，首次带版本标签的构建（run 46028713032）在推送时因旧命名空间失效报 `owner not found`；已把仓库、镜像、Compose、文档和界面链接统一更新为 `hetun925`。详见测试报告第 4、5.5 节。

## 2. 5 分钟部署（Docker Compose）

1. 在 NAS/主机上创建目录，放入仓库中的 `docker-compose.yml`，并把 `.env.example` 复制为 `.env`：

```bash
mkdir -p leepanel && cd leepanel
# 将仓库中的 docker-compose.yml 复制到当前目录
cp .env.example .env
```

2. 编辑 `.env`，至少设置管理员口令。该变量首次启动必填，缺失时容器以 exit 1 退出：

```dotenv
LEEPANEL_ADMIN_PASSWORD=请替换为长随机口令
LEEPANEL_HOST_PORT=18090
```

3. 启动并检查状态：

```bash
docker compose up -d
docker compose ps
docker compose logs -f --tail=100
```

4. 浏览器访问 `http://NAS_IP:18090`，默认用户名 `admin`，口令为 `.env` 中设置的值。

- 默认端口：宿主机 `18090` → 容器 `8080`；可通过 `LEEPANEL_HOST_PORT` 修改宿主机端口。
- 数据卷：命名卷 `leepanel-data` 挂载到容器 `/data`，容器升级不会删除该卷。
- 首次启动会创建 `/data/data.db`；未显式提供主密钥时自动生成 `/data/master.key`。

## 3. NAS 部署

飞牛 fnOS 的界面操作、备份示例与交付检查清单见 [NAS-FNOS.zh-CN.md](NAS-FNOS.zh-CN.md)；通用部署、反向代理示例与故障排查见 [DEPLOY.zh-CN.md](DEPLOY.zh-CN.md)。

关键约束：

- 架构：目标平台为 `linux/amd64`、`linux/arm64`；多架构镜像构建与两个架构的容器启动已在 Actions 验证（见第 7 节）。
- 网络：容器只需出站访问被管理服务器的 SSH 端口；面板默认映射为 `18090:8080`。
- 使用范围：默认仅内网使用，不要把 `18090` 直接映射到公网。
- 公网访问：必须通过 HTTPS 反向代理，并叠加 VPN/ZeroTier/Tailscale/Cloudflare Access 等访问控制；同时设置 `LEEPANEL_PUBLIC_ORIGIN=https://你的域名`（或 `LEEPANEL_COOKIE_SECURE=true`）。
- 数据目录：默认使用命名卷 `leepanel-data`；若改用宿主机目录，需保证 UID 10001 可读写。
- 飞牛上以纯 HTTP 内网访问时，按 NAS 文档将 `LEEPANEL_COOKIE_SECURE` 设为 `false`，否则登录 Cookie 可能不生效；配好 HTTPS 后改回 `auto` 或 `true`。

## 4. 更新、备份与恢复

完整命令与恢复演练要求见 [UPDATE-BACKUP.zh-CN.md](UPDATE-BACKUP.zh-CN.md)；
源码、GitHub 仓库、GHCR 镜像或整台 NAS 丢失后的重建步骤见
[RECOVERY.zh-CN.md](RECOVERY.zh-CN.md)。

- 更新：执行 `docker compose pull` 与 `docker compose up -d`；命名卷 `/data` 不受影响。回滚时在 `.env` 中固定旧版本标签后重复上述命令。
- 备份：建议先执行 `docker compose stop leepanel`，再打包 `leepanel-data` 卷；备份包应包含 `data.db`、`data.db-wal`、`data.db-shm`（如存在）和 `master.key`。
- **必须把 `/data/data.db` 与 `/data/master.key` 放在一起备份，并确保两者来自同一时间点。** 只恢复数据库而不恢复原主密钥，已保存的 SSH/数据库凭据将无法解密，只能重新录入。
- 恢复：停止容器 → 清空数据卷 → 解压备份 → 执行 `chown -R 10001:10001 /data` → 启动并验证登录、已有服务器配置与终端连接。
- 禁止执行 `docker compose down -v`，除非确认要删除整个数据卷。

## 5. 功能状态

完整清单见 [FEATURE-STATUS.zh-CN.md](FEATURE-STATUS.zh-CN.md)，测试证据见 [TEST-REPORT.zh-CN.md](TEST-REPORT.zh-CN.md)。

**本机已实测（真实 SSH/SFTP 协议与浏览器验证）：**

- Web 认证：登录、退出、刷新保持会话、登录限速、CSRF 与 Origin 校验。
- SSH：密码登录、明文/加密私钥登录；错误私钥口令被拒绝；主机指纹 TOFU 确认。
- 浏览器终端：在原版 UI 的 xterm 中输入命令并看到回显。
- SFTP 基础操作：列目录、读/写、新建目录、重命名、删除；HTTP 分块上传/下载。
- 多会话：两个并发 SSH 会话输出隔离，互不串线。
- WebSocket 重连：断线重连后保持登录并保留 SSH 会话；服务端重启后自动重连。

**已实现、但未在真实 Linux 主机验证：**

- LNMP、站点、数据库、Redis、Docker 管理、防火墙、系统监控等业务模块（命令已接入分发器，未联调）。
- 文件压缩/解压、复制/移动，以及 chmod 的实际权限位（chmod 仅验证命令调用成功）。

> **构建成功不代表功能已验证。** 未在测试报告中标记为“已验证”的功能，交付时按未完成或未验证处理。

## 6. 安全要点

依据 [SECURITY.zh-CN.md](SECURITY.zh-CN.md)。该文描述安全设计目标，具体实现与验证状态以测试报告为准。

- **凭据加密**：SSH 口令、私钥口令、数据库凭据等使用 32 字节主密钥加密；主密钥默认自动生成到 `/data/master.key`（0600），不写入 SQLite、镜像、Git 或日志。
- **管理员口令**：使用 Argon2id 哈希后存入 SQLite，不保存明文；首次启动缺少 `LEEPANEL_ADMIN_PASSWORD` 时进程 exit 1。
- **会话 Cookie**：具备 `HttpOnly`、`SameSite`、`Path=/`；HTTPS 下由 `LEEPANEL_PUBLIC_ORIGIN` 或 `LEEPANEL_COOKIE_SECURE=true` 启用 `Secure`。
- **CSRF/Origin**：所有修改状态的请求校验 `Origin`/`Host`，并校验 CSRF token（请求头 `X-CSRF-Token`）。
- **WebSocket 认证**：握手校验会话 Cookie 与 `Origin`，未认证直接拒绝。
- **登录限速**：按 IP + 全局滑动窗口限速，连续失败触发 429 与退避。
- **容器权限**：以非 root UID 10001 运行；`cap_drop: ALL`、`no-new-privileges:true`、只读根文件系统（仅 `/data` 持久化，`/tmp` 为 tmpfs）；不挂载 Docker Socket，不使用 host 网络，不使用 `--privileged`。
- **网络边界**：默认仅内网；公网访问必须 HTTPS + VPN/访问控制，不要直接暴露 `18090`。

## 7. 验收状态

以下 15 项摘自 [TEST-REPORT.zh-CN.md](TEST-REPORT.zh-CN.md) 第 2 节，状态保持原文，未做升级。

| # | 验收项 | 状态 | 证据/说明（摘要） |
|---|--------|------|-------------------|
| 1 | Docker 镜像可以成功构建 | ✅ 已验证 | Actions run 46098243181 的 test/build 成功；当前 `latest`/`v1.0.25` index digest `sha256:62d3…9102` |
| 2 | Docker Compose 可以启动 | ✅ 已验证 | 同一 run 的 Compose smoke 真实 `docker compose up -d`、healthy；发布后由 Compose Smoke run [46098996281](https://github.com/hetun925/LeePanel-Docker/actions/runs/46098996281) 在 v1.0.25 镜像复验只读根加固（2026-11-28） |
| 3 | 浏览器可以正常打开登录页面 | ✅ 已验证 | headless Chrome 158 打开本机服务，登录表单渲染；`/healthz` 200；容器内同样通过 |
| 4 | 管理员登录与退出正常 | ✅ 已验证 | 浏览器与 curl 登录 200；退出后恢复登录表单；匿名 `/api/auth/me` 401 |
| 5 | SQLite 数据重启后不丢失 | ✅ 已验证 | 进程级 + 容器级（两架构/Compose）均验证重启后登录与 `config_list` 仍可用 |
| 6 | SSH 密码登录正常 | ✅ 已验证 | 本机 `ssh2` 测试服务器；HTTP API 与浏览器 UI 均登录成功 |
| 7 | SSH 私钥登录正常 | ✅ 已验证 | 明文私钥、带口令私钥均成功；错误口令被拒绝 |
| 8 | 浏览器终端能正常输入和输出 | ✅ 已验证 | headless Chrome：原版 UI 中 xterm 输入 `echo` 并显示回显 |
| 9 | 多台服务器能独立管理 | ✅ 已验证 | 两个并发 SSH 会话输出互不串线，操作均带 sessionId |
| 10 | SFTP 上传下载真实可用 | ✅ 已验证 | 列目录/读/写、HTTP 分块上传/下载、新建/重命名/删除通过；压缩/解压/复制/移动未验证 |
| 11 | WebSocket 断线重连正常 | ✅ 已验证 | 活动 SSH 会话下重连后继续输入/执行；服务端重启后自动重连并保持登录 |
| 12 | 容器重启后服务器配置仍然存在 | ✅ 已验证 | 保存连接 → 重启 → 重新登录并 `config_list` 仍返回该连接（Image/Compose Smoke） |
| 13 | amd64 镜像测试通过 | ✅ 已验证 | run 46098243181 的 `Smoke test amd64` 任务通过 |
| 14 | arm64 镜像测试通过 | ✅ 已验证 | 同一 run 的 `Smoke test arm64` 任务在 QEMU 下通过 |
| 15 | GHCR 镜像可以拉取 | ✅ 已验证 | 包可匿名读取 index/manifest/config blob（两架构）；smoke 按 digest 实际拉取并启动 |

第 1、2、13、14、15 行的证据与运行链接见测试报告第 4、5.5 节。注意：首次 Docker Publish 的内置 smoke 失败是测试脚本对宿主目录执行 `ls` 的权限问题；账号改名后的首次版本标签构建则因旧 GHCR 命名空间失效报 `owner not found`。两者都不是产品缺陷，修复后 run 46098243181 全部任务通过。

## 8. 已知限制

- 本机 SSH/SFTP 测试使用 Node.js `ssh2` 测试服务器（真实 SSH/SFTP 协议、模拟远端 shell），不是真实 Linux 主机；LNMP、站点、数据库、Redis、Docker 管理、防火墙、监控等业务命令仍未验证。
- 浏览器文件选择器上传/下载的真实交互未用 UI 完整走通；HTTP 分块传输接口已单独验证，但 100 MB 大文件与断点续传未验证。
- Docker 镜像构建、Compose 启动、amd64/arm64 冒烟与 GHCR 匿名读取已在 GitHub Actions 完成；本机无 Docker，未在本机重复。真实 NAS 的 SMB/NFS 挂载、TLS 反向代理、升级回滚演练仍未执行。
- 公网暴露前必须部署 HTTPS 反向代理并叠加 VPN/访问控制；默认仅建议内网使用。
- WebSocket 断线期间的终端输出不会回放；桌面版私钥路径/原生保存对话框不能直接用于 Web。
- 旧库凭据迁移样本尚未实测；`PhpPanel`/`NginxPanel` 未接线，Redis 无恢复功能。

## 9. 许可证与来源

- 本项目基于上游 [LeePanel](https://github.com/gna1280072/LeePanel) 修改，原项目采用 MIT License，Copyright (c) 2026 LeePanel。
- 仓库保留上游 `LICENSE`、`NOTICE` 及原始版权声明；修改部分版权归 LeePanel-Docker contributors，同样采用 MIT License。
- 第三方依赖仍归各自许可证所有，详见 [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md) 与依赖 lockfile。
- LeePanel-Docker 是非官方社区项目，与原作者无隶属、背书或赞助关系。

本文件由交付方整理，验证状态以测试报告为准
