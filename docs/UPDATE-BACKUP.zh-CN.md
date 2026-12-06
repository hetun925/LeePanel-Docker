# 镜像更新、数据备份与恢复

> 适用于 LeePanel-Docker 的 Docker Compose 部署。
> 所有命令都假设项目目录中有 `docker-compose.yml` 和 `.env`，数据卷名为 `leepanel-data`。
> 如果原电脑、原 GitHub 仓库或原镜像也已丢失，先看
> [RECOVERY.zh-CN.md](RECOVERY.zh-CN.md) 的源码/镜像恢复步骤，再回到本文恢复数据。

## 1. 更新镜像

### 1.1 更新到最新

```bash
docker compose pull
docker compose up -d
```

`docker compose up -d` 只会重建镜像变化的容器；命名卷 `/data` 不受影响。

### 1.2 固定版本/回滚

在 `.env` 中设置：

```dotenv
# v1.0.30 为当前固定版本；可根据发布页替换为明确批准的版本或 digest
LEEPANEL_IMAGE=ghcr.io/hetun925/leepanel-docker:v1.0.30
```

然后：

```bash
docker compose pull
docker compose up -d
```

可用标签：

- `latest`：`main` 分支最新构建；
- `v1.2.3`：与 `package.json` 版本一致的固定版本标签（发布页对应同名 Git 标签/Release）；生产环境应固定该标签，便于回滚。

回滚步骤：把 `LEEPANEL_IMAGE` 改回旧标签 → `docker compose pull` → `docker compose up -d`。
数据库结构若发生不兼容变更，需同时恢复对应时间点的数据备份（见下）。

## 2. 备份

### 2.1 备份前先停容器（推荐）

SQLite 使用 WAL 模式。为了拿到一致的数据库文件，最稳妥的是短暂停止容器：

```bash
docker compose stop leepanel
```

### 2.2 打包数据卷

```bash
mkdir -p backups

docker run --rm \
  -v leepanel-data:/data:ro \
  -v "$PWD/backups:/backup" \
  alpine:3.20 \
  tar czf "/backup/leepanel-data-$(date +%Y%m%d-%H%M%S).tar.gz" -C /data .
```

备份内容应包含：

- `data.db`
- `data.db-wal` / `data.db-shm`（如果存在）
- `master.key`
- 其他运行时文件

### 2.3 恢复容器

```bash
docker compose start leepanel
```

### 2.4 只备份数据库（在线，使用 SQLite backup）

如果容器内有 `sqlite3`（当前运行镜像默认未安装），可以在线备份：

```bash
docker compose exec leepanel sqlite3 /data/data.db ".backup '/data/backup.db'"
docker cp leepanel:/data/backup.db ./backups/data-$(date +%Y%m%d-%H%M%S).db
```

若镜像没有 `sqlite3`，请使用 2.1 的停容器方式。
**不要**在容器运行时直接 `cp data.db` 而忽略 `-wal/-shm`，否则可能拿到不一致的快照。

### 2.5 备份频率建议

- 配置变更前（新增/删除服务器、站点、数据库凭据）备份一次；
- 至少每周一次定期备份；
- 升级镜像前必须备份；
- 备份文件放在不同磁盘/NAS 快照/异地存储，并定期做恢复演练。

## 3. 恢复

> 恢复会覆盖当前 `/data` 内容。先确认：
> 1. 备份文件完整；
> 2. 备份中的 `master.key` 与 `data.db` 来自同一时间点；
> 3. 当前容器已停止。

### 3.1 停止容器

```bash
docker compose stop leepanel
```

### 3.2 清空并恢复数据卷

```bash
# 清空现有卷（会删除当前数据，确保已有备份）
docker run --rm -v leepanel-data:/data alpine:3.20 \
  sh -c 'rm -rf /data/*'

# 解压备份
docker run --rm \
  -v leepanel-data:/data \
  -v "$PWD/backups:/backup:ro" \
  alpine:3.20 \
  sh -c 'tar xzf /backup/leepanel-data-YYYYmmdd-HHMMSS.tar.gz -C /data'

# 确保运行用户可读写
docker run --rm -v leepanel-data:/data alpine:3.20 \
  chown -R 10001:10001 /data
```

### 3.3 启动并验证

```bash
docker compose up -d
docker compose logs -f --tail=100
```

验证：

1. 健康检查为 healthy；
2. 浏览器可打开登录页；
3. 管理员能登录；
4. 之前保存的服务器配置仍在；
5. 能连接一台测试服务器并打开终端。

### 3.4 只恢复数据库、不恢复主密钥？

**不要这样做。** 数据库中的凭据是密文；用新的 `master.key` 无法解密。
如果只恢复了数据库，需要重新录入所有 SSH/数据库凭据。

## 4. 迁移到新 NAS

1. 在旧 NAS 上按第 2 节备份（停容器 → 打包 `/data`）。
2. 在新 NAS 上创建同样的 Compose 项目（镜像、端口、卷名）。
3. 按第 3 节把备份恢复到新卷。
4. 启动并验证。
5. 确认无误后再停用旧 NAS 上的容器。

注意：

- 新 NAS 的容器架构（amd64/arm64）不影响数据卷内容；
- 端口和反向代理配置需要在新 NAS 上重新配置；
- 如果新 NAS 的 Docker 用户 UID 不同，恢复后执行 `chown -R 10001:10001 /data`。

## 5. 导出/导入业务配置（不包含 Docker 卷）

目前没有独立的“配置导出”功能。可复制整个 `data.db`，但：

- SSH 密码/口令保存在加密存储中，必须同时带上 `master.key`；
- 桌面版 LeePanel 的 `data.db` 可以复制到 Web 版 `/data`，但桌面版钥匙串中的凭据
  **不会**自动迁移过去，需要重新录入；
- 后续如增加 JSON 导入/导出，会在 `docs/TEST-REPORT.zh-CN.md` 中标注为“已验证”后再写入本文档。

## 6. 危险操作清单

| 操作 | 后果 |
|------|------|
| `docker compose down -v` | **删除数据卷**，服务器配置和凭据全部丢失 |
| 删除 `master.key` | 已保存的凭据无法解密 |
| 只恢复 `data.db` 不恢复 `master.key` | 凭据无法解密 |
| 运行时直接复制 `data.db` | 可能得到不一致的数据库快照 |
| 把 `.env` 提交到 Git | 管理员口令/主密钥泄露 |
| 把 `/data` 放到公开共享目录 | 数据库与主密钥被读取 |

## 7. 恢复演练记录

### 2026-11-28 — GitHub Actions 临时环境（v1.0.25）

- 工作流：`.github/workflows/backup-restore-drill.yml`（手动触发）
- run：<https://github.com/hetun925/LeePanel-Docker/actions/runs/46102758627>
- 镜像：`ghcr.io/hetun925/leepanel-docker:v1.0.25`，index digest
  `sha256:62d30b05…a49102`
- 备份：临时卷的 `leepanel-data.tar.gz`，9,797 字节，包含 `data.db` 与
  `master.key`
- 结果：健康检查、保存配置、加密私钥读回、清空+恢复+chown、恢复后权限、
  仅恢复数据库的负向 400 全部通过
- 未覆盖：NAS 生产卷、真实 SSH 连接、浏览器 UI、反向代理 TLS、升级/回滚

后续每次演练按同样格式追加，并保留 run 链接与镜像 digest。每次备份后建议至少
做一次恢复演练。

把结果补充到 `docs/TEST-REPORT.zh-CN.md`，不要只写“应该没问题”。
