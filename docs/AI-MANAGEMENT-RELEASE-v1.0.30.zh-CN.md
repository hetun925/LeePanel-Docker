# v1.0.30 发布与飞牛 NAS 更新说明

更新日期：2026-12-06（Asia/Shanghai）。v1.0.30 已发布到 GHCR，双架构 Image Smoke 与 Compose Smoke 均通过。本次开发未连接生产 NAS/VPS 进行写操作，飞牛 NAS 的实际升级由部署者按本文验收。

## 版本与发布证据

| 项目 | 当前值 |
|---|---|
| 发布版本 | `v1.0.30` |
| 固定镜像标签 | `ghcr.io/hetun925/leepanel-docker:v1.0.30` |
| 原始 main 基础 | `7d08a8e28413ec8639e3e2b5a83df76d4e241aa7` |
| 最终功能提交 / main 提交 | `db16ecb579b3ab7e01f5cf983ef125ef00169dbf` / `c7411395e209051bbc91f7f38dcb23b2b260db10` |
| 源码检查 Actions run | [47613934090](https://github.com/hetun925/LeePanel-Docker/actions/runs/47613934090)；PR 复跑 [47614177431](https://github.com/hetun925/LeePanel-Docker/actions/runs/47614177431) |
| Linux 验收 Actions run | [47613934071](https://github.com/hetun925/LeePanel-Docker/actions/runs/47613934071)；PR 独立复跑 [47614177488](https://github.com/hetun925/LeePanel-Docker/actions/runs/47614177488) |
| GHCR 发布 Actions run | [47614694375](https://github.com/hetun925/LeePanel-Docker/actions/runs/47614694375) |
| amd64 / arm64 Image Smoke | 均通过（同一 run 的 `Smoke test amd64` / `Smoke test arm64`）；arm64 使用 CI QEMU |
| Compose Smoke | 通过（同一 run 的 `Compose smoke (amd64)`） |
| GHCR index digest | `sha256:720b34111f6f21ce74fdfee27e6b91d464b8ea2433159e16ababb7526254d3ff` |
| linux/amd64 manifest | `sha256:078dfcdaa653dcd63438f35f6979133bf0ca402abb5dea471e8c526dce9f71c8` |
| linux/arm64 manifest | `sha256:274851da5523061534004a96c7de4dbae456fa4f9e1031ade3faaa902e1915a3` |
| OCI version / revision | `1.0.30` / `c7411395e209051bbc91f7f38dcb23b2b260db10` |
| provenance / SBOM | 两个平台均含 SLSA provenance v1 与 SPDX SBOM attestation |
| GitHub Release | [v1.0.30](https://github.com/hetun925/LeePanel-Docker/releases/tag/v1.0.30) |

最终源码检查为前端 74/74、Rust Web 180/180 通过，Gitleaks 扫描 396 个提交且无泄漏。隔离 Linux 验收连续两轮通过 Ubuntu 24.04/UFW 正常、Debian 12/firewalld 正常、回滚成功及回滚失败四类场景。既有版本标签保留，本次未覆盖旧提交或强推。

## 本版本变化与使用边界

AI 终端增加“审批式运维”，管理模式默认关闭。按 Token、服务器、工具、操作、风险和有效期配置独立管理授权；一个 Token 可继续授权多台服务器。AI 只能检测、提计划、查状态和取消未执行计划，人工批准来自 LeePanel Web 管理员。

首批为 Ubuntu 24.04 amd64、Debian 12 amd64 的 APT 固定版本安装/索引刷新、官方签名源 Docker 安装、UFW/firewalld 允许规则与启用、闭集 systemd 服务 restart/reload。支持矩阵以最终验收报告为准。远程 arm64、其他系统、关键服务及已有 Docker 环境防火墙未开放。

飞牛 NAS 作为 LeePanel 容器宿主的部署与“通过 AI 修改 fnOS 系统”是两类能力。fnOS 的所有新 ops 写操作均拒绝，尤其不会安装/替换 fnOS 自带 Docker。真实 fnOS 管理检测与三种官方 AI 客户端的原生流程本次仍未验证；模拟识别、HTTP 成功或面板页面渲染不能替代它们。

## 升级前必须保留的数据

旧全局数据库 schema 保持 10，新增独立 ops schema1 表。服务器配置、凭据机制和原 `master.key` 保留。升级前停止旧容器并冷备份整个 `/data`，同时安全保存现有 Compose、环境配置及任何外部提供的主密钥。主密钥、Token 和私钥不要粘贴进终端日志或公开报告。

以下命令在现有 Compose 项目目录执行，假定沿用仓库服务名 `leepanel` 和容器名 `leepanel`。使用飞牛 Docker 项目界面部署的用户，可在该项目停用后通过相同持久卷做完整备份，再编辑镜像标签；不要新建空数据卷代替原卷。

```bash
# 停止写入，制作完整冷备份。不要运行 docker compose down -v。
docker compose stop leepanel
backup_dir="./leepanel-backup-before-v1.0.30-$(date +%Y%m%d-%H%M%S)"
mkdir -p "$backup_dir"
chmod 700 "$backup_dir"
docker cp leepanel:/data "$backup_dir/data"
cp -p docker-compose.yml "$backup_dir/"
if [ -f .env ]; then cp -p .env "$backup_dir/"; fi
```

确认备份中有数据库、原主密钥和现有密钥文件；若主密钥通过外部文件或环境提供，还须安全备份相应配置。无法确认原密钥与备份完整性时，先用原镜像恢复服务，不创建新密钥继续升级。

## 固定版本更新

发布确认成功后，在原 Compose 项目的 `.env` 中将 `LEEPANEL_IMAGE` 设置为固定标签；保留其他现有环境变量、端口、卷、只读根、非 root、cap_drop 和无 Docker Socket 配置。

```dotenv
LEEPANEL_IMAGE=ghcr.io/hetun925/leepanel-docker:v1.0.30
```

随后执行：

```bash
docker compose pull leepanel
docker compose up -d leepanel
docker compose ps
docker exec leepanel /app/leepanel-server healthcheck
docker compose logs --tail 100 leepanel
```

使用飞牛 Docker 项目界面时，把镜像版本改为 `v1.0.30` 后重新拉取并重新构建该项目；继续挂载原 `/data`。界面上的“构建/重建”应仅替换镜像容器，不清除卷。需要进一步固定一次发布快照时，可把镜像写成 `ghcr.io/hetun925/leepanel-docker@sha256:720b34111f6f21ce74fdfee27e6b91d464b8ea2433159e16ababb7526254d3ff`。

## 更新后验收

1. 登录、刷新、退出及旧服务器配置可用，已有凭据可正常解密，`/data/master.key` 与备份一致；不在日志输出密钥内容。
2. 容器健康，使用非 root、只读根文件系统、最小 capability，没有 `/var/run/docker.sock` 挂载。
3. SSH 主机信任改为精确主机与端口。旧 host-only 记录保留，首次连接可能要求重新核对指纹；核对目标来源后再确认，不盲目接受变化。
4. AI 终端中的原 Token/多服务器授权保留；审批式运维默认关闭，需要管理员显式配置新授权。先用只读查询确认目标和权限。
5. 检查历史与迁移状态。若显示远程结果不确定，先人工核对远程进程、dpkg、服务/防火墙及回滚文件；不要通过重启或重复批准尝试消除阻断。
6. 不在生产 NAS/VPS 上执行 Docker 安装、系统更新、防火墙变更或服务重启作为升级测试。fnOS 写入拒绝属于本版本预期保护。

## 回滚

出现迁移、解密或启动异常时，先停止新容器，保留失败数据副本、日志和版本信息。恢复升级前匹配版本的完整 `/data` 冷备份与原密钥，并恢复原固定镜像标签后启动。不能把单个 db 文件覆盖到运行中的 WAL 数据库，也不能仅更换旧镜像后假设新增状态兼容。不要删除原数据卷或生成新 `master.key` 代替丢失密钥。

完整功能、未验证项和测试记录见[进度与验收](AI-MANAGEMENT-PROGRESS.zh-CN.md)、[功能矩阵](FEATURE-STATUS.zh-CN.md)、[测试报告](TEST-REPORT.zh-CN.md)。
