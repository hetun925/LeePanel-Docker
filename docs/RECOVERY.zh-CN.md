# 项目恢复与重新部署指南

> 本文面向“原电脑、原 NAS、原 GitHub 仓库或原镜像其中之一已经不可用”的情况，
> 说明如何从 **GHCR 镜像、源码 ZIP、Git bundle、NAS 数据备份** 重新把
> LeePanel-Docker 跑起来。
>
> 本文只写已经验证过的命令与边界；没有实际演练过的项目会明确标注“未验证”。
> 数据备份/恢复的细节以 [UPDATE-BACKUP.zh-CN.md](UPDATE-BACKUP.zh-CN.md) 为准，
> 测试证据以 [TEST-REPORT.zh-CN.md](TEST-REPORT.zh-CN.md) 为准。

## 1. 先判断属于哪种情况

| 情况 | 数据还在吗 | 首选恢复方式 | 章节 |
|------|------------|--------------|------|
| NAS 容器损坏/镜像拉取失败，`/data` 仍在 | 在 | 用 GHCR 镜像重新 `docker compose up -d`，保留 `leepanel-data` 卷 | §3 |
| NAS 数据卷丢失，但有 `leepanel-data-*.tar.gz` 备份 | 备份在 | 新建卷 → 恢复备份 → 启动 | §3 + §5 |
| 换了新 NAS/新主机 | 备份在 | 新机装 Docker Compose → 还原卷 → 启动 | §3 + §5 + §6 |
| 本机源码目录丢失，但 GitHub 仓库还在 | 在 | `git clone` 重新拉取 | §4 |
| GitHub 仓库也没了，但有备份 ZIP/bundle | 在 | 从 bundle 或 ZIP 恢复仓库，必要时重建镜像 | §4 + §7 |
| GHCR 镜像被删/无法拉取 | 在 | 从源码重新构建并推送 | §7 |
| 管理员口令丢失 | 在 | 用 `LEEPANEL_ADMIN_PASSWORD_FORCE_RESET=1` 重置 | §8.2 |
| `/data/master.key` 丢失 | 数据库可能在 | **已保存的 SSH 凭据无法解密**；只能重新录入 | §8.1 |
| 升级后异常 | 在 | 回滚镜像标签；如数据库结构已变，恢复同一时间点的数据备份 | §6.4 |

> **不可逆操作**：`docker compose down -v`、删除 `leepanel-data` 卷、删除
> `master.key`、清空 `/data`，都会造成数据或凭据丢失。执行前先备份，并确认备份
> 可以解压、SHA-256 一致。

## 2. 恢复前需要准备的材料

### 2.1 必备

1. 一台能运行 Docker 的主机（NAS、Linux 服务器或 Windows + Docker Desktop）。
2. 项目仓库地址：<https://github.com/hetun925/LeePanel-Docker>。
3. 镜像地址：`ghcr.io/hetun925/leepanel-docker`，生产建议固定版本标签，例如
   `v1.0.28`；`latest` 只用于测试。
4. 管理员口令：只放在密码管理器或 NAS 的 `.env` 中，**不要**写进本文、Git、
   截图或聊天记录。默认管理员用户名是 `admin`；服务端也读取
   `LEEPANEL_ADMIN_USER`，但仓库默认的 Compose 文件没有把它传进容器，
   一般保持默认即可。
5. NAS 数据备份：`leepanel-data-YYYYmmdd-HHMMSS.tar.gz`，必须同时包含
   `data.db` 与 `master.key`。
6. 源码备份：`LeePanel-Docker-source-*.zip`（只含 Git 跟踪文件）和/或
   `LeePanel-Docker-repo-*.bundle`（完整 Git 历史），以及同目录的
   `SHA256SUMS-*.txt`、`BACKUP-MANIFEST-*.md`。

### 2.2 建议但非必需

- GitHub 账号仍可登录，能访问仓库的 Actions、Packages 和 Releases；
- 一台能匿名或登录 GHCR 的机器；
- 反向代理/HTTPS 配置（如果原来通过域名访问）；
- 飞牛 NAS 的存储快照或另一块磁盘，用于存放恢复备份的副本。

### 2.3 恢复顺序

```text
先恢复“能启动的镜像” → 再恢复“数据卷” → 最后验证登录与凭据
```

不要先把旧数据倒进一个尚未确认能启动的新容器；也不要只用 `data.db`
而不恢复 `master.key`。

## 3. 最快恢复：只靠 GHCR 重新部署

适用：源码目录丢了、GitHub 还在或镜像还能拉取，NAS 数据卷仍在。

### 3.1 准备目录

```bash
mkdir -p /vol1/1000/docker/leepanel
cd /vol1/1000/docker/leepanel
```

把仓库中的 `docker-compose.yml` 和 `.env.example` 复制到该目录。
如果无法访问仓库，可从备份 ZIP 中取出这两个文件。

### 3.2 写 `.env`

```dotenv
# 只在首次启动、数据库中还没有管理员时需要；已经有管理员后忽略。
LEEPANEL_ADMIN_PASSWORD=请替换为长随机口令

LEEPANEL_HOST_PORT=18090
LEEPANEL_COOKIE_SECURE=false
RUST_LOG=info

# 生产固定版本，便于回滚。
LEEPANEL_IMAGE=ghcr.io/hetun925/leepanel-docker:v1.0.28
```

说明：

- `LEEPANEL_HOST_PORT` 是 NAS 暴露端口，容器内部始终是 `8080`；
- 内网 HTTP 用 `LEEPANEL_COOKIE_SECURE=false`；配好 HTTPS 反向代理后改为
  `auto` 或 `true`；
- `.env` 含管理员口令，权限建议 `chmod 600 .env`，不要提交到 Git；
- 如果数据卷里已经有管理员，`LEEPANEL_ADMIN_PASSWORD` 会被忽略；不要为了“让它生效”
  而删除数据卷。

### 3.3 拉取并启动

```bash
docker compose pull
docker compose up -d
docker compose ps
```

预期：`leepanel` 状态为 `running`，健康检查最终为 `healthy`。

如果镜像包是私有的，先登录 GHCR（PAT 至少带 `read:packages`）：

```bash
echo "$GHCR_TOKEN" | docker login ghcr.io -u <你的GitHub用户名> --password-stdin
```

不要把 PAT 写进 `.env`、脚本或 Git。

### 3.4 检查健康与登录页

```bash
curl -fsS http://127.0.0.1:18090/healthz
```

预期返回 200。浏览器打开 `http://NAS_IP:18090`，用默认用户名 `admin` 和
`.env` 中的管理员口令登录。

如果容器反复重启：

1. `docker compose logs --tail=100 leepanel`；
2. 确认 `.env` 中首次启动的 `LEEPANEL_ADMIN_PASSWORD` 非空；
3. 确认 `leepanel-data` 卷属于 UID 10001，且 `/data` 权限为 0700；
4. 确认端口未被占用。

### 3.5 数据卷还在时不要做的事

- 不要 `docker compose down -v`；
- 不要删除 `leepanel-data`；
- 不要用空卷覆盖现有卷；
- 不要在容器运行时直接 `cp data.db`（WAL 模式可能拿到不一致快照）。

## 4. 从源码备份恢复仓库

### 4.1 用 Git bundle 恢复完整历史（推荐）

bundle 是一个单文件 Git 仓库，包含分支和标签。先校验，再克隆：

```bash
git bundle verify LeePanel-Docker-repo-<版本>-<短提交>.bundle

git clone LeePanel-Docker-repo-<版本>-<短提交>.bundle LeePanel-Docker-repo
cd LeePanel-Docker-repo
git checkout main
git log -1 --oneline
```

把 `git log -1` 的输出与 `BACKUP-MANIFEST-*.md` 中的 `main` 提交对比，二者必须一致。

如果 GitHub 仓库仍存在，推荐直接从 GitHub 克隆，bundle 只作为离线备份：

```bash
git clone https://github.com/hetun925/LeePanel-Docker.git
```

如果 GitHub 仓库已丢失，需要在新账号/新仓库中重建：

1. 在 GitHub 新建空仓库（不要勾选自动生成 README）；
2. `git remote set-url origin <新仓库地址>`；
3. `git push -u origin main`；
4. 如果账号名变了，GHCR 镜像路径也会变（`ghcr.io/<新账号>/leepanel-docker`），
   必须同步修改 `.github/workflows/docker-publish.yml` 的
   `IMAGE_NAME`、`docker-compose.yml` 的默认镜像和所有文档中的镜像地址；
5. 重新构建镜像并按 §7 发布。

> 不要把旧仓库的 `.env`、`master.key`、`data.db` 推进新仓库。源码 ZIP 和 bundle
> 都不包含这些文件。

### 4.2 用源码 ZIP 恢复（无 Git 历史）

```bash
unzip -t LeePanel-Docker-source-<版本>-<短提交>.zip
unzip LeePanel-Docker-source-<版本>-<短提交>.zip
cd LeePanel-Docker
```

ZIP 只包含 Git 跟踪的文件，包括 `Dockerfile`、`docker-compose.yml`、
`.github/workflows/`、`docs/` 和源码；不包含 `.git`、`node_modules`、
`src-tauri/target`、`dist`。需要历史时用 bundle；需要构建时 ZIP 足够。

### 4.3 校验归档

Linux/macOS：

```bash
sha256sum -c SHA256SUMS-<日期>.txt
unzip -t LeePanel-Docker-source-<版本>-<短提交>.zip
```

Windows PowerShell：

```powershell
Get-FileHash .\LeePanel-Docker-source-<版本>-<短提交>.zip -Algorithm SHA256
Get-FileHash .\LeePanel-Docker-repo-<版本>-<短提交>.bundle -Algorithm SHA256
```

与 `SHA256SUMS-*.txt` 中的值逐项对比。校验失败就不要使用该归档。

## 5. 数据卷备份与恢复（生产数据）

### 5.1 冷备份（推荐）

```bash
# 1) 停止容器，保证 SQLite WAL 一致
docker compose stop leepanel

# 2) 打包命名卷
mkdir -p backups
docker run --rm \
  -v leepanel-data:/data:ro \
  -v "$PWD/backups:/backup" \
  alpine:3.20 \
  tar czf "/backup/leepanel-data-$(date +%Y%m%d-%H%M%S).tar.gz" -C /data .

# 3) 记录大小与 SHA-256，并把备份复制到 NAS 以外的位置
sha256sum backups/leepanel-data-*.tar.gz

# 4) 启动容器
docker compose start leepanel
```

备份必须包含：

```text
data.db
data.db-wal   （如果存在）
data.db-shm   （如果存在）
master.key
```

检查备份内容：

```bash
tar tzf backups/leepanel-data-YYYYmmdd-HHMMSS.tar.gz | grep -E '(^|/)(data\.db|master\.key)$'
```

> 如果你通过 `LEEPANEL_MASTER_KEY` 环境变量提供主密钥，或把
> `LEEPANEL_MASTER_KEY_FILE` 指向 `/data` 之外，上面只打包 `/data` 的备份
> **不会包含**主密钥。此时必须单独备份该变量值或文件，并确保它与
> `data.db` 来自同一时间点；否则恢复后已保存凭据同样无法解密。

### 5.2 恢复

> 恢复会覆盖当前 `/data`。确认备份完整、`master.key` 与 `data.db` 来自同一时间点、
> 当前容器已停止，并且已经把现有数据另存一份。

```bash
docker compose stop leepanel

# 清空卷内容（不是删除卷）
docker run --rm -v leepanel-data:/data alpine:3.20 \
  sh -c 'rm -rf /data/*'

# 解压备份
docker run --rm \
  -v leepanel-data:/data \
  -v "$PWD/backups:/backup:ro" \
  alpine:3.20 \
  sh -c 'tar xzf /backup/leepanel-data-YYYYmmdd-HHMMSS.tar.gz -C /data'

# 修复运行用户权限
docker run --rm -v leepanel-data:/data alpine:3.20 \
  chown -R 10001:10001 /data

docker compose up -d
docker compose ps
```

验证：

1. `docker compose ps` 为 `healthy`；
2. 浏览器能打开登录页；
3. `admin` 能登录；
4. 之前保存的服务器配置还在；
5. 之前保存的 SSH 凭据仍能解密/连接（说明 `master.key` 恢复正确）；
6. `master.key` 权限为 0600，`/data` 为 0700。

### 5.3 只恢复数据库、不恢复主密钥？

**不要这样做。** 数据库中的 SSH 密码/口令是密文，`master.key` 不同就无法解密。
只恢复 `data.db` 的结果是：配置能看到，但凭据全部报
`Failed to decrypt credential`，只能重新录入。

### 5.4 恢复演练工作流

仓库提供手动工作流 `.github/workflows/backup-restore-drill.yml`。它在 GitHub
Actions 的临时 Docker 环境中：

1. 启动一个全新的 `leepanel` 容器并创建管理员；
2. 保存一条配置、上传一把加密 SSH 私钥；
3. 停止容器，冷备份 `/data`；
4. 清空卷、解压备份、`chown`，重新启动；
5. 验证管理员仍能登录、配置仍在、私钥仍能读回、权限正确；
6. 只恢复数据库、不恢复 `master.key`，确认凭据解密失败（负向验证）。

它**不会**接触你正在使用的 NAS 容器或生产数据卷。2026-11-28 的实际执行记录：
run <https://github.com/hetun925/LeePanel-Docker/actions/runs/46102758627>（success，
镜像 `v1.0.25`），详细结果见 [TEST-REPORT.zh-CN.md](TEST-REPORT.zh-CN.md) §5.6。
这次演练只覆盖 `/data`，不能替代你在自己 NAS 上的恢复演练。

## 6. 飞牛 NAS（fnOS）重新部署、升级与回滚

### 6.1 目录与项目

示例目录：`/vol1/1000/docker/leepanel/`。使用飞牛 Docker 的
**Compose / 项目 → 新建**，项目名 `leepanel`，粘贴仓库中的 `docker-compose.yml`，
在项目目录放 `.env`。

命名卷固定为：

```yaml
volumes:
  leepanel-data:
    name: leepanel-data
```

容器更新不会删除该卷；`docker compose down -v` 会删除。

### 6.2 首次部署

1. 确认 Docker 已启用；
2. 创建目录与 `.env`（至少设置管理员口令和端口）；
3. `docker compose pull && docker compose up -d`；
4. 确认 `healthy`，浏览器登录，保存一台测试服务器；
5. 重启容器，确认配置仍在。

### 6.3 升级

```bash
cd /vol1/1000/docker/leepanel

# 先冷备份（见 §5.1）
docker compose stop leepanel
# ...打包 /data...

# 修改 .env 中的 LEEPANEL_IMAGE，例如 v1.0.28
docker compose pull
docker compose up -d
docker compose ps
```

升级后验证：登录页、已保存服务器、终端连接、文件管理列目录。
1.0.25 的 Compose 还启用了只读根、`/tmp` tmpfs、`cap_drop: ALL` 和
`no-new-privileges`；如果使用旧版 Compose，这些加固不会自动生效。
**用户已于 2026-11-28 在真实飞牛 NAS 上完成 v1.0.25 部署，并确认服务正常运行
（用户口述确认，未提供截图/日志）。此前“NAS 运行 1.0.24”的记录已不代表当前状态；
只读根加固是否实际生效，仍建议按 §9 的清单在 NAS 上复核。**

### 6.4 回滚

1. 把 `.env` 中的 `LEEPANEL_IMAGE` 改回旧版本对应的固定标签或 digest，
   例如 `ghcr.io/hetun925/leepanel-docker@sha256:<旧 index digest>`；
   注意 `latest` 已经指向新版本，不能当作旧版本使用。标签格式也不同：
   1.0.25 起为带 `v` 前缀的 `v1.0.25`，1.0.24 及更早为 `1.0.24`，
   仓库不会为旧版本补建 `v1.0.24`；
2. `docker compose pull && docker compose up -d`；
3. 如果新版本已经修改了数据库结构，必须同时恢复升级前的 `/data` 备份，
   不能只回滚镜像。

### 6.5 迁移到新 NAS

1. 旧 NAS 冷备份 `/data`；
2. 新 NAS 创建同名 Compose 项目和同名卷；
3. 按 §5.2 恢复；
4. 启动并验证；
5. 确认无误后再停用旧 NAS 的容器。

架构（amd64/arm64）不影响数据卷内容；端口和反向代理需要在新 NAS 上重新配置。

## 7. 重新构建并发布镜像

### 7.1 用 GitHub Actions（推荐）

仓库的 `.github/workflows/docker-publish.yml` 在 `main` 分支推送或手动
`workflow_dispatch` 时：

1. 运行前端测试与构建、Rust web 测试；
2. 用 Buildx 构建 `linux/amd64` + `linux/arm64`；
3. 推送 `latest` 和 `v<package.json version>` 两个标签到 GHCR；
4. 内置 smoke 再跑一遍健康检查、登录、持久化等。

步骤：

1. Fork 或恢复仓库到自己的 GitHub 账号；
2. 确认 Actions 已启用、`GITHUB_TOKEN` 有 `packages: write`（工作流已声明）；
3. 修改 `package.json` 的 `version`（例如 `1.0.26`）；
4. 提交并推送 `main`；
5. 在 Actions 中确认 `Docker Publish (GHCR)` 的 test/build/amd64/arm64 全部成功；
6. 运行 `Image Smoke` 与 `Compose Smoke`（均为手动/按配置触发）复验；
7. 在 GitHub Releases 创建与 `v<version>` 同名的 Release。

> 工作流只在 `main` 推送时发布，Git 标签推送本身不会重复构建；标签来自
> `package.json`。仓库改名/换账号后，镜像路径会随 `github.repository_owner` 改变，
> 必须同步更新 Compose 和文档。

### 7.2 本地 Buildx（可选，未在本项目环境验证）

如果你有 Docker Buildx 和 QEMU：

```bash
docker buildx build \
  --platform linux/amd64,linux/arm64 \
  -t ghcr.io/<owner>/leepanel-docker:v<version> \
  --push .
```

本项目没有在本机 Docker 上验证过该命令；以 GitHub Actions 的结果为准。

## 8. 密钥、口令与凭据

### 8.1 主密钥（`master.key`）

- 默认位置 `/data/master.key`，首次启动自动生成，权限 0600；
- 也可以用 `LEEPANEL_MASTER_KEY`（base64 32 字节）或
  `LEEPANEL_MASTER_KEY_FILE` 提供；空值视为未设置；
- **必须与 `data.db` 一起备份**；丢失后已保存的 SSH 密码/口令无法解密；
- 不要放进 Git、镜像、CI 变量、公开共享目录或截图；
- 当前没有自动轮换主密钥的功能；不要用删除 `master.key` 的方式“重置”，
  那会让全部已保存凭据不可用。

### 8.2 管理员口令

- 首次启动必须提供 `LEEPANEL_ADMIN_PASSWORD`（或 `LEEPANEL_ADMIN_PASSWORD_FILE`），
  否则容器以 exit 1 退出（fail-closed）；
- 服务端只保存哈希，不保存明文；
- 已有管理员时该变量被忽略，可以从 `.env` 删除；
- 轮换口令：

```dotenv
LEEPANEL_ADMIN_PASSWORD=新的长随机口令
LEEPANEL_ADMIN_PASSWORD_FORCE_RESET=1
```

```bash
docker compose up -d   # 必须重建容器，restart 不会读取新 .env
```

启动成功后删除 `LEEPANEL_ADMIN_PASSWORD_FORCE_RESET`，再执行一次
`docker compose up -d`。重置会使现有会话失效。

### 8.3 `.env` 与备份

- `.env` 权限建议 `chmod 600`；
- 不提交 `.env`、`master.key`、`data.db`、备份 tar.gz；
- 备份 tar.gz 含主密钥，按敏感数据加密保管；
- 恢复用的电脑/NAS 也应限制其他用户读取这些文件。

## 9. 恢复后的验收清单

逐项执行并记录结果：

```bash
docker compose ps
curl -fsS http://127.0.0.1:18090/healthz
docker inspect leepanel --format '{{.State.Health.Status}}'
docker exec leepanel stat -c '%a %u %g %n' /data /data/master.key /data/data.db
docker inspect leepanel --format '{{.HostConfig.ReadonlyRootfs}} {{.HostConfig.NetworkMode}}'
docker inspect leepanel --format '{{json .HostConfig.CapDrop}}'
```

预期：

- [ ] 容器 `running`/`healthy`；
- [ ] `/healthz` 返回 200；
- [ ] 浏览器登录页可打开，`admin` 能登录；
- [ ] 已保存的服务器配置还在；
- [ ] 已保存的 SSH 凭据可解密并连接测试服务器；
- [ ] 重启容器后管理员和配置仍在；
- [ ] `/data` 为 0700，`master.key` 为 0600，属主 UID/GID 10001；
- [ ] 使用 1.0.25 的 Compose 时 `ReadonlyRootfs=true`、`NetworkMode` 不是 `host`、
      `CapDrop` 含 `ALL`、`no-new-privileges` 生效；
- [ ] 容器内没有 `/var/run/docker.sock`；
- [ ] 已做一次新的 `/data` 冷备份，并校验 SHA-256；
- [ ] 记录本次恢复的日期、镜像 digest、备份文件名与验证结果。

## 10. 明确未覆盖 / 未验证

- 真实 Ubuntu/Debian 主机上的 LNMP、站点、数据库、Redis、Docker 管理、防火墙、
  监控等业务模块仍未联调；恢复后能登录不等于这些模块可用；
- 浏览器文件选择器上传/下载、100 MB 大文件、断点续传未在 UI 中完整验证；
- NAS 的 SMB/NFS 挂载、反向代理 TLS、升级/回滚演练未执行；
- `backup-restore-drill.yml` 只覆盖 `/data` 备份/恢复，不覆盖整机灾难恢复；
- 用户已在真实飞牛 NAS 完成 v1.0.25 基础部署与 Web 访问确认（用户口述，2026-11-28）；
  只读根加固是否实际生效、SSH 凭据解密、备份恢复和压力测试仍未在 NAS 上复核；
- 本机没有 Docker，镜像构建/双架构/Compose 验证均在 GitHub Actions 完成；
- 项目的完整恢复能力最终取决于你是否把源码备份、数据备份和主密钥分开保管，
  并且是否实际做过一次恢复演练。本文不能替代那次演练。

## 11. 恢复记录模板

```text
日期：
原因：容器损坏 / 数据卷丢失 / 换 NAS / 源码丢失 / 镜像丢失 / 其他
镜像：ghcr.io/hetun925/leepanel-docker:<标签>（digest：）
数据备份：leepanel-data-YYYYmmdd-HHMMSS.tar.gz（SHA-256：）
源码备份：LeePanel-Docker-source-*.zip / *.bundle（SHA-256：）
恢复环境：NAS 型号 / Docker 版本 / 架构
结果：healthy / 登录 / 配置 / 凭据 / 重启持久化 / 权限
未通过项与原因：
后续动作：
```

相关文档：

- [部署说明](DEPLOY.zh-CN.md)
- [飞牛 NAS 部署](NAS-FNOS.zh-CN.md)
- [镜像更新、数据备份与恢复](UPDATE-BACKUP.zh-CN.md)
- [安全说明](SECURITY.zh-CN.md)
- [测试报告与验证状态](TEST-REPORT.zh-CN.md)
