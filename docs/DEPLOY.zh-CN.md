# LeePanel-Docker 部署说明（中文）

> LeePanel-Docker 是 LeePanel 的**非官方** Docker/Web 适配版。
> 原项目：https://github.com/gna1280072/LeePanel（MIT License，Copyright (c) 2026 LeePanel）。
> 本仓库不冒充官方版本，也不修改原作者仓库。
>
> 本仓库：https://github.com/hetun925/LeePanel-Docker
> 镜像：`ghcr.io/hetun925/leepanel-docker:latest`
> 版本标签：`v1.0.30`（与 `package.json` 一致）与 `latest`；生产环境建议固定版本标签或 index digest 而非 `latest`。
>
> **状态说明**：本文件描述的是目标部署方式。Web 服务端、登录、SSH/SFTP 等功能是否已经可用，
> 必须查看 `docs/TEST-REPORT.zh-CN.md` 的“已验证/未验证”记录。不要把“镜像构建成功”当作功能可用。

## 1. 它会部署什么

```
浏览器 ──HTTP/HTTPS──► LeePanel-Docker 容器（NAS 上）
                           │  出站 SSH（默认 22 端口）
                           ▼
                    被管理的 Linux 服务器（可多台）
```

- 容器内运行 Rust Web 服务 + 静态 React 前端，端口 **8080**。
- 默认映射到 NAS 的 **18090**（可修改）。
- 数据统一位于容器内 **/data**，使用命名卷持久化。
- **不需要**挂载 NAS 的 Docker Socket，**不使用** host 网络。
- 面板通过 SSH 管理目标服务器；目标服务器上不需要安装任何面板代码。

## 2. 前置条件

| 项目 | 要求 |
|------|------|
| NAS / 主机 | 能运行 Docker 与 Docker Compose；amd64 或 arm64 |
| 网络 | 容器能出站访问目标服务器的 SSH 端口；浏览器能访问 NAS 的映射端口 |
| 凭据 | 目标服务器 SSH 账号（密码或私钥），以及 sudo 权限（按需） |
| 镜像 | `ghcr.io/hetun925/leepanel-docker:latest` |
| 安全 | **默认仅在内网使用**；公网必须 HTTPS + VPN/访问控制 |

## 3. 快速开始（Docker Compose）

### 3.1 准备目录

在 NAS 的存储空间创建一个目录，例如：

```text
/vol1/1000/docker/leepanel/
├── docker-compose.yml
└── .env
```

把仓库中的 `docker-compose.yml` 放进去，然后：

```bash
cp .env.example .env
# 编辑 .env，至少设置 LEEPANEL_ADMIN_PASSWORD
chmod 600 .env
```

`.env` 至少需要：

```dotenv
LEEPANEL_ADMIN_PASSWORD=请替换为长随机口令
LEEPANEL_HOST_PORT=18090
```

> 口令建议用 `openssl rand -base64 24` 生成。
> **不要把 `.env` 提交到 Git，也不要发到聊天/截图里。**

### 3.2 启动

```bash
docker compose up -d
docker compose ps
docker compose logs -f --tail=100
```

首次启动时服务端会：

1. 创建 `/data/data.db`（SQLite WAL）；
2. 用 Argon2id 保存管理员口令的哈希（不保存明文）；
3. 若未提供 `LEEPANEL_MASTER_KEY`，生成 `/data/master.key`（0600），用于加密 SSH 凭据（数据库凭据加密状态见 `docs/FEATURE-STATUS.zh-CN.md`）。

健康检查通过后，浏览器访问：

```text
http://NAS_IP:18090
```

### 3.3 首次登录

使用管理员账号登录（默认用户名 `admin`，口令为 `.env` 中的 `LEEPANEL_ADMIN_PASSWORD`）。

> 未设置 `LEEPANEL_ADMIN_PASSWORD` 且数据库中还没有管理员时，容器会以 exit 1 退出，
> 日志会提示设置该变量后执行 `docker compose up -d` 重建容器。首次成功启动后可以把该口令从 `.env` 删除（服务端会忽略）。
> 轮换口令请把新口令写入 `.env`，同时临时设置 `LEEPANEL_ADMIN_PASSWORD_FORCE_RESET=1`，
> 然后执行 `docker compose up -d`（必须重建容器，`docker compose restart` 不会读取新的 `.env`），
> 启动成功一次后移除该标志和明文口令，再次执行 `docker compose up -d`。

登录后请立即：

1. 在面板中添加一台测试服务器，验证 SSH 密码或私钥连接；
2. 打开终端确认可以输入/输出；
3. 打开文件管理确认可以列目录、上传、下载；
4. 在 NAS 上重启容器，确认服务器配置仍然存在。

> 如果登录页打不开，先看第 9 节排查；不要直接暴露到公网。

## 4. 完整 Compose 文件

仓库根目录的 `docker-compose.yml` 是推荐版本，核心内容如下（完整版以仓库文件为准）：

```yaml
name: leepanel
services:
  leepanel:
    image: ${LEEPANEL_IMAGE:-ghcr.io/hetun925/leepanel-docker:v1.0.30}
    container_name: leepanel
    restart: unless-stopped
    pull_policy: missing
    stop_signal: SIGTERM
    stop_grace_period: 30s
    ports:
      - "${LEEPANEL_BIND_ADDRESS:-0.0.0.0}:${LEEPANEL_HOST_PORT:-18090}:8080"
    environment:
      LEEPANEL_PORT: "8080"
      LEEPANEL_DATA_DIR: /data
      LEEPANEL_STATIC_DIR: /app/dist
      # 首次启动必填；已有管理员后可留空/删除
      LEEPANEL_ADMIN_PASSWORD: ${LEEPANEL_ADMIN_PASSWORD:-}
      # 一次性口令轮换；改完 .env 后必须 docker compose up -d 重建容器
      LEEPANEL_ADMIN_PASSWORD_FORCE_RESET: ${LEEPANEL_ADMIN_PASSWORD_FORCE_RESET:-}
      # 可选：不设置则自动生成 /data/master.key；空值按未设置处理
      LEEPANEL_MASTER_KEY: ${LEEPANEL_MASTER_KEY:-}
      LEEPANEL_MASTER_KEY_FILE: ${LEEPANEL_MASTER_KEY_FILE:-/data/master.key}
      LEEPANEL_TRUST_PROXY: ${LEEPANEL_TRUST_PROXY:-false}
      LEEPANEL_PUBLIC_ORIGIN: ${LEEPANEL_PUBLIC_ORIGIN:-}
      LEEPANEL_ALLOWED_ORIGINS: ${LEEPANEL_ALLOWED_ORIGINS:-}
      LEEPANEL_COOKIE_SECURE: ${LEEPANEL_COOKIE_SECURE:-auto}
      RUST_LOG: ${RUST_LOG:-info}
    volumes:
      - leepanel-data:/data
    user: "10001:10001"
    read_only: true
    tmpfs:
      - /tmp:size=1g,mode=1777,noexec,nosuid,nodev
    security_opt:
      - no-new-privileges:true
    cap_drop:
      - ALL
    init: true
    pids_limit: 512
    ulimits:
      core: 0
    healthcheck:
      test: ["CMD", "/app/leepanel-server", "healthcheck"]
      interval: 30s
      timeout: 5s
      retries: 3
      start_period: 30s
    logging:
      driver: json-file
      options:
        max-size: "10m"
        max-file: "3"
        compress: "true"
        mode: non-blocking
        max-buffer-size: "4m"
volumes:
  leepanel-data:
    name: leepanel-data
```

## 5. 环境变量

| 变量 | 默认 | 说明 |
|------|------|------|
| `LEEPANEL_HOST_PORT` | `18090` | Compose 映射到宿主机的端口（容器内固定 8080） |
| `LEEPANEL_ADMIN_PASSWORD` | 空 | 首次启动管理员口令；已存在管理员时忽略，可在首次启动后从 `.env` 删除。首次缺失时进程 exit 1 |
| `LEEPANEL_ADMIN_PASSWORD_FORCE_RESET` | 未设置 | 设为 `1` 且同时提供新口令，可在下次启动时重置管理员口令；成功后移除 |
| `LEEPANEL_MASTER_KEY` | 空 | 32 字节主密钥（base64/hex/原始文本）；空值按未设置处理，自动生成 |
| `LEEPANEL_MASTER_KEY_FILE` | `/data/master.key` | 主密钥文件路径；自动生成时写入这里 |
| `LEEPANEL_TRUST_PROXY` | `false` | 是否信任反向代理的 `X-Forwarded-For` / `X-Forwarded-Host`（仅限登录限速与 Origin/Host 比对） |
| `LEEPANEL_PUBLIC_ORIGIN` | 空 | 浏览器实际访问地址（如 `https://panel.example.com`）；设为 https 时 `auto` Cookie 自动加 Secure，并加入 Origin 白名单 |
| `LEEPANEL_ALLOWED_ORIGINS` | 空 | 额外允许的 Origin，逗号分隔；一般不需要 |
| `LEEPANEL_COOKIE_SECURE` | `auto` | `auto` / `true` / `false`，控制会话 Cookie 的 Secure 标志；`auto` 仅根据 `LEEPANEL_PUBLIC_ORIGIN` 是否为 https 判断 |
| `LEEPANEL_IMAGE` | 最新镜像 | 可固定版本标签，便于回滚 |
| `RUST_LOG` | `info` | 日志级别 |

容器内固定变量（一般不要改）：`LEEPANEL_PORT=8080`、`LEEPANEL_DATA_DIR=/data`、`LEEPANEL_STATIC_DIR=/app/dist`。

## 6. 数据、备份与升级

- 数据卷：`leepanel-data` → 容器 `/data`。
- 关键文件：`data.db`、`data.db-wal`、`data.db-shm`、`master.key`。
- 重启容器不会丢数据；`docker compose down` 不会删命名卷；**`docker compose down -v` 会删除数据卷**。
- 升级镜像：

```bash
docker compose pull
docker compose up -d
```

- 固定版本：

```dotenv
# v1.0.30 为当前固定版本；可用 @sha256:<index digest> 进一步固定发布快照
LEEPANEL_IMAGE=ghcr.io/hetun925/leepanel-docker:v1.0.30
```

详细的备份/恢复/迁移步骤见 `docs/UPDATE-BACKUP.zh-CN.md`。

## 7. 安全部署（重要）

1. **默认只在内网使用**，不要把 18090 直接映射到公网。
2. 公网访问必须：
   - 通过 HTTPS 反向代理（Nginx/Caddy/Traefik 等）；
   - 叠加 VPN / ZeroTier / Tailscale / Cloudflare Access 等访问控制；
   - 设置强管理员口令，并限制来源 IP（如可行）。
3. 反向代理时：
   - 设置 `LEEPANEL_TRUST_PROXY=true`（仅当代理会覆盖 `X-Forwarded-For`/`X-Forwarded-Host`）；
   - 设置 `LEEPANEL_PUBLIC_ORIGIN=https://你的域名`，或直接 `LEEPANEL_COOKIE_SECURE=true`；
   - 服务端当前不解析 `X-Forwarded-Proto`，Secure 由 `LEEPANEL_PUBLIC_ORIGIN`/`LEEPANEL_COOKIE_SECURE` 决定。
4. 挂载 Docker Socket、使用 host 网络、给容器 `--privileged` 都**不是**本项目的部署方式；不要这样做。Compose 已启用只读根文件系统（仅 `/data` 持久化，`/tmp` 为 tmpfs），不要移除。`/tmp` 是内存支持的 tmpfs（上限 1 GiB，按实际写入占用内存）；迁移旧库时会临时占用与 `data.db` 相近的内存。
5. 备份 `/data/master.key` 与 `data.db`；丢失主密钥将无法解密已保存的凭据。
6. 详细威胁模型与凭据加密设计见 `docs/SECURITY.zh-CN.md`。

### 7.1 Nginx 反向代理示例

```nginx
server {
    listen 443 ssl http2;
    server_name panel.example.com;

    ssl_certificate     /etc/nginx/certs/fullchain.pem;
    ssl_certificate_key /etc/nginx/certs/privkey.pem;

    client_max_body_size 0;          # 大文件上传，或按需设置上限

    location / {
        proxy_pass http://127.0.0.1:18090;
        proxy_http_version 1.1;
        proxy_set_header Host $host;
        proxy_set_header X-Real-IP $remote_addr;
        # 覆盖而不是追加，避免客户端伪造 X-Forwarded-For 绕过登录限速
        proxy_set_header X-Forwarded-For $remote_addr;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection "upgrade";
        proxy_read_timeout 3600s;    # WebSocket / 长任务
    }
}
```

### 7.2 Caddy 示例

```caddyfile
panel.example.com {
    reverse_proxy 127.0.0.1:18090
}
```

Caddy 会自动处理 WebSocket 与证书。

## 8. 容器更新与回滚

```bash
# 查看当前镜像
docker compose images

# 拉取最新并重建
docker compose pull
docker compose up -d

# 回滚到固定版本：修改 .env 中的 LEEPANEL_IMAGE 后
docker compose pull
docker compose up -d
```

数据卷不会因镜像更新而改变。跨大版本升级前先备份 `/data`。

### 8.1 让 GHCR 镜像可公开拉取

GitHub Actions 首次推送后，GHCR 包默认可能是私有。检查：

```bash
# 未登录 GHCR 的机器上测试匿名拉取
docker logout ghcr.io
docker pull ghcr.io/hetun925/leepanel-docker:latest
```

如果提示 denied/unauthorized：

1. 打开 GitHub → 你的头像 → **Packages** → `leepanel-docker`；
2. 右侧 **Package settings** → 页面底部 **Danger Zone** → **Change visibility** → **Public**；
3. 确认包已关联到 `hetun925/LeePanel-Docker` 仓库；
4. 再次执行匿名 `docker pull` 验证。

私有包也可以使用，但 NAS 上需要：

```bash
echo "<GitHub PAT，仅需 read:packages>" | docker login ghcr.io -u <你的用户名> --password-stdin
```

不要把 PAT 写进 Compose、`.env` 或截图。公开包更适合其他用户直接使用。

## 9. 健康检查与故障排查

```bash
docker compose ps
docker compose logs --tail=200
docker inspect --format '{{.State.Health.Status}}' leepanel
curl -v http://127.0.0.1:18090/healthz
```

| 现象 | 可能原因 | 处理 |
|------|----------|------|
| 容器反复重启 | 缺少 `LEEPANEL_ADMIN_PASSWORD`；`/data` 权限错误 | 看日志；确保 `.env` 已设置；`/data` 属于 UID 10001 |
| 登录页 502 | 容器未启动/健康检查失败 | 看 `docker compose logs` |
| 登录失败 | 口令错误；Cookie Secure 与 HTTP 不匹配 | 检查 `.env`；纯 HTTP 时用 `LEEPANEL_COOKIE_SECURE=false` |
| 无法连接目标服务器 | 容器出站被防火墙拦截；目标 SSH 端口不可达 | 在 NAS 上 `docker exec leepanel ...` 测试网络（或从 NAS 测试 SSH） |
| 上传大文件失败 | 反向代理 `client_max_body_size` 太小 | 调大代理限制 |
| 忘记管理员口令 | 无自助重置（设计如此） | 用备份/维护流程重置数据库中的管理员哈希（见 SECURITY 文档） |
| `permission denied` 写 `/data` | 绑定了宿主机目录但 UID 不匹配 | `chown -R 10001:10001 /宿主机/数据目录` |

## 10. 卸载

```bash
docker compose down          # 保留数据卷
# docker compose down -v     # 警告：同时删除数据卷
```

卸载前请先备份 `/data`（包含 `master.key`）。

## 11. 许可与声明

- 本项目基于 LeePanel（MIT）修改，保留原始版权声明；见根目录 `LICENSE` 与 `NOTICE`。
- 这是非官方项目，与原作者无隶属/背书关系。
- 第三方依赖许可见 `docs/THIRD_PARTY_LICENSES.md`。
- 使用本软件管理服务器意味着你拥有相应授权；请自行承担运维与安全责任。
