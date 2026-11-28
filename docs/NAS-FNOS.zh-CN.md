# 飞牛 NAS（fnOS）部署 LeePanel-Docker

> 本文以飞牛 fnOS 的 Docker Compose 使用方式为例。不同版本的界面文字可能略有差异，核心是
> “新建 Compose 项目 → 填镜像/端口/卷 → 启动”。
>
> **前提**：Docker 多架构构建、Compose 启动、登录与数据持久化已在 GitHub Actions
> 实测通过；SSH/SFTP/终端在本机真实协议测试服务器上通过。用户也已在真实飞牛 NAS
> 完成 v1.0.25 基础部署、Web 页面访问与实际运行确认（用户口述，见
> `docs/TEST-REPORT.zh-CN.md` §5.7）。LNMP、站点、数据库、Redis、Docker 管理等
> 业务模块仍未在真实 Linux 主机联调。请以测试报告的“已验证/未验证”记录为准，
> 不要因为镜像能启动就认为所有业务功能都可用。

## 1. 准备

1. 飞牛 NAS 已安装并启用 Docker（应用中心里的 Docker/容器管理）。
2. 在 NAS 的文件管理中创建一个目录，例如：

```text
/vol1/1000/docker/leepanel/
```

> `/vol1/1000/...` 只是示例，请按你的存储空间实际路径调整。

3. 确认 NAS 能 SSH 到被管理服务器。容器使用的是出站 SSH；如果目标服务器在同一局域网，
   通常填目标服务器内网 IP（如 `192.168.1.10`）即可。

## 2. 创建 Compose 项目

在飞牛的 Docker 管理界面选择 **Compose / 项目 → 新建**，项目名填 `leepanel`，
把仓库根目录的 `docker-compose.yml` 内容粘贴进去。

把下面内容保存为项目目录下的 `.env`（或使用界面里的“环境变量”功能）：

```dotenv
LEEPANEL_ADMIN_PASSWORD=请替换为长随机口令
LEEPANEL_HOST_PORT=18090
LEEPANEL_COOKIE_SECURE=false
RUST_LOG=info
```

说明：

- `LEEPANEL_HOST_PORT` 是 NAS 上暴露的端口；容器内部始终是 8080。
- 首次在内网用 HTTP 访问时，`LEEPANEL_COOKIE_SECURE=false` 可避免登录 Cookie 不生效；
  配好 HTTPS 反向代理后改为 `auto` 或 `true`。
- **不要**把 `.env` 放进 Git、截图或聊天记录。
- 首次成功启动后可从 `.env` 删除 `LEEPANEL_ADMIN_PASSWORD`（服务端已保存哈希，会忽略该变量）；
  轮换口令时再写入新口令并临时设置 `LEEPANEL_ADMIN_PASSWORD_FORCE_RESET=1`，
  执行 `docker compose up -d` 重建容器（`restart` 不会读取新的 `.env`）。

如果飞牛界面不允许单独放 `.env`，可以直接把变量写进 Compose 的 `environment:`，
但不要把真实口令提交到任何仓库。

## 3. 启动并访问

1. 点击“启动/部署”。
2. 等待镜像拉取（首次约几百 MB，取决于网络）。
3. 查看容器状态为 running/healthy。
4. 浏览器访问：

```text
http://飞牛NAS的IP:18090
```

如果页面打不开：

- 检查端口是否被其他服务占用（改 `LEEPANEL_HOST_PORT`）；
- 检查飞牛防火墙是否放行该端口（仅内网）；
- `docker logs leepanel` 查看启动错误；
- 首次部署时确认 `.env` 中 `LEEPANEL_ADMIN_PASSWORD` 非空；容器日志若提示缺少管理员口令，填入后重启。

## 4. 数据持久化

Compose 使用命名卷：

```yaml
volumes:
  leepanel-data:
    name: leepanel-data
```

它位于 Docker 的数据目录中，**容器更新不会删除**。重要文件：

```text
/data/data.db           # SQLite 数据库
/data/data.db-wal       # WAL
/data/data.db-shm       # 共享内存文件
/data/master.key        # 凭据加密主密钥（0600）
```

在飞牛上备份：

```bash
# 停止容器以保证 SQLite 一致（更稳妥）
docker stop leepanel

docker run --rm \
  -v leepanel-data:/data:ro \
  -v /vol1/1000/docker/leepanel:/backup \
  alpine:3.20 \
  tar czf /backup/leepanel-data-$(date +%Y%m%d-%H%M).tar.gz -C /data .

docker start leepanel
```

恢复见 `docs/UPDATE-BACKUP.zh-CN.md`。**必须把 `master.key` 和 `data.db` 一起备份**，
否则恢复后已保存的凭据无法解密。换 NAS、源码丢失或镜像丢失时的完整步骤见
`docs/RECOVERY.zh-CN.md`。

也可以使用飞牛的存储快照/备份功能对整个 Docker 数据目录做快照，但恢复后同样要保证
`master.key` 与数据库来自同一时间点。

## 5. 更新镜像

飞牛界面通常有“更新/重新拉取”按钮；命令行等价于：

```bash
cd /vol1/1000/docker/leepanel
docker compose pull
docker compose up -d
```

固定版本（推荐，便于回滚）：

```dotenv
# v1.0.26 为示例；若 GHCR 尚无该标签，改用 latest 或实际发布的版本
LEEPANEL_IMAGE=ghcr.io/hetun925/leepanel-docker:v1.0.26
```

更新前建议先备份数据卷。更新后确认：

1. 登录页可打开；
2. 已保存的服务器还在；
3. 终端能连接；
4. 文件管理能列目录。

## 6. 外网访问（务必先读）

**默认只在内网使用。** 如果要在公网访问：

1. 使用 HTTPS 反向代理（飞牛的域名/反代功能，或 Nginx Proxy Manager / Caddy）。
2. 再叠加 VPN / Tailscale / ZeroTier / Cloudflare Access 等访问控制。
3. 设置 `LEEPANEL_TRUST_PROXY=true`（仅当代理会覆盖转发头），
   `LEEPANEL_PUBLIC_ORIGIN=https://你的域名`（或 `LEEPANEL_COOKIE_SECURE=true`）。
4. 不要直接把 18090 端口映射到公网；不要使用 `--privileged`、host 网络或挂载 Docker Socket。

反向代理示例见 `docs/DEPLOY.zh-CN.md` 第 7 节。

## 7. 飞牛上常见问题

| 问题 | 原因 | 处理 |
|------|------|------|
| 拉取镜像 401/denied | GHCR 包未公开，或未登录 | 把 GitHub Package 设为 public；或 `docker login ghcr.io` 后拉取 |
| `permission denied` 写 `/data` | 使用了宿主机目录且 UID 不是 10001 | `chown -R 10001:10001 宿主目录`；或改用命名卷 |
| 容器 healthy 但页面 502 | 端口映射/代理错误 | 检查 `18090:8080`；容器内 `LEEPANEL_PORT=8080` |
| 登录后立刻掉线 | Cookie Secure 与 HTTP 不匹配 | 纯 HTTP 设 `LEEPANEL_COOKIE_SECURE=false` |
| 连不上目标服务器 | 容器网络不通/目标端口未开放 | 从 NAS 测试到目标的 SSH；检查防火墙 |
| 更新后数据不见 | 误用了 `down -v` 或换卷名 | 检查卷名 `leepanel-data`；从备份恢复 |

## 8. 交付检查清单

- [ ] 镜像可以从 GHCR 拉取（或本地构建镜像）
- [ ] Compose 启动成功，健康检查通过
- [ ] 浏览器能打开登录页
- [ ] 管理员登录/退出正常
- [ ] 重启容器后服务器配置仍在
- [ ] 目标服务器 SSH 密码/私钥连接真实可用（见测试报告）
- [ ] 终端输入输出正常
- [ ] SFTP 上传/下载真实可用
- [ ] 已备份 `data.db` 与 `master.key`
- [ ] 端口未直接暴露到公网（或已加 HTTPS/VPN）

未完成的条目不要勾选；把实际结果记录到 `docs/TEST-REPORT.zh-CN.md`。
