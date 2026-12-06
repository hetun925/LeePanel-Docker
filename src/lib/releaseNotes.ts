export interface ReleaseNote {
  version: string
  zh: string[]
  zhTW: string[]
  en: string[]
}

export const CHANGELOG_URL = 'https://github.com/hetun925/LeePanel-Docker/blob/main/CHANGELOG.md'

export const RELEASE_NOTES: ReleaseNote[] = [
  {
    version: 'v1.0.30',
    zh: [
      'AI 终端新增审批式运维：默认停用，按 Token、服务器、工具、操作、风险和有效期单独授权；同一 Token 可保留多台服务器的独立权限',
      '新增 ops_capabilities、ops_plan、ops_plan_status 和 ops_cancel_plan；AI 提交固定参数计划，登录 Web 的管理员核对后批准，计划一次性使用并持久记录进度与结果，支持撤销授权和紧急停用',
      '新增 Ubuntu/Debian 受控适配器：指定版本 APT 软件安装、软件源索引刷新、校验官方签名源的 Docker 安装，以及限定 systemd 服务的重启和重新加载',
      '新增 UFW/firewalld 允许规则与启用计划：保留实际 SSH 端口，确认规则备份和持久回滚定时器后修改，再用新 SSH 连接验证；不满足预检查条件时拒绝执行',
      'fnOS 仅开放只读能力检测，禁止写入或替换飞牛 Docker；Codex、Claude Code 和 Antigravity 官方客户端仍需实测验收，具体系统验证范围请查看项目验收报告',
      '以增量 SQLite 表保存新权限和计划，升级保留现有 /data 与 master.key；SSH 指纹改为绑定主机和端口，旧指纹记录保留，升级后需重新核对并信任对应端点',
    ],
    zhTW: [
      'AI 終端新增審批式維運：預設停用，依 Token、伺服器、工具、操作、風險與有效期限分別授權；同一 Token 可保留多台伺服器的獨立權限',
      '新增 ops_capabilities、ops_plan、ops_plan_status 與 ops_cancel_plan；AI 提交固定參數計畫，由登入 Web 的管理員核對後批准，計畫限用一次並持續記錄進度及結果，支援撤回授權與緊急停用',
      '新增 Ubuntu/Debian 受控適配器：指定版本 APT 軟體安裝、軟體來源索引重新整理、驗證官方簽章來源的 Docker 安裝，以及限定 systemd 服務的重新啟動與重新載入',
      '新增 UFW/firewalld 允許規則及啟用計畫：保留實際 SSH 連接埠，確認規則備份與持久回復計時器後修改，再以新的 SSH 連線驗證；未通過預先檢查時拒絕執行',
      'fnOS 僅開放唯讀能力偵測，禁止寫入或替換飛牛 Docker；Codex、Claude Code 與 Antigravity 官方客戶端仍需實測驗收，各系統驗證範圍請參閱專案驗收報告',
      '以增量 SQLite 資料表儲存新權限與計畫，升級保留既有 /data 與 master.key；SSH 指紋改為綁定主機及連接埠，舊記錄保留，升級後需重新核對並信任對應端點',
    ],
    en: [
      'Added Approved operations in AI Terminal, disabled by default, with separate grants per token, server, tool, operation, risk and expiry; one token can retain independent access to multiple servers',
      'Added ops_capabilities, ops_plan, ops_plan_status and ops_cancel_plan; AI submits fixed-parameter plans for an authenticated Web administrator to review and approve, with single-use execution, durable progress and results, grant revocation and emergency stop',
      'Added controlled Ubuntu/Debian adapters for version-pinned APT package installation, package index refresh, Docker installation from a verified official signed repository, and restart or reload of selected systemd services',
      'Added UFW/firewalld allow-rule and enable plans: preserve the actual SSH port, verify rule backups and a persistent rollback timer before changes, then test a new SSH connection; failed prechecks block execution',
      'fnOS supports read-only capability inspection; writes and replacement of vendor-managed Docker are blocked. Official Codex, Claude Code and Antigravity clients still need acceptance testing; see the project report for system validation coverage',
      'New grants and plans use additive SQLite tables while retaining the existing /data and master.key; SSH host keys are now bound to both host and port, with legacy records preserved and each endpoint requiring renewed verification and trust after upgrade',
    ],
  },
  {
    version: 'v1.0.29',
    zh: [
      '修复 Web 端 SSH 刷新页面后断开的问题：按登录会话隔离并自动恢复原存活交互 Shell，不保存凭据、不重放命令，主动断开或登出后不恢复',
      '优化 AI 终端执行结果展示：默认显示错误优先的精简摘要，支持按需展开/收起详情；后端对 stdout/stderr/error 施加独立 UTF-8 安全上限并统一脱敏',
      '全面加固 MCP 7 个工具与权限审批：严格参数校验、字段名与目标绑定的防重放审批哈希、令牌撤销轮换与联动失效，并解除 MCP 握手对全局 SSH 锁的阻塞',
      '无数据库结构变更，升级继续保留现有 /data 与 master.key',
    ],
    zhTW: [
      '修正 Web 端 SSH 重新整理頁面後斷線的問題：依登入工作階段隔離並自動恢復原存活互動 Shell，不儲存憑證、不重播指令，主動斷開或登出後不恢復',
      '最佳化 AI 終端執行結果顯示：預設顯示錯誤優先的精簡摘要，支援按需展開/收合詳情；後端對 stdout/stderr/error 施加獨立 UTF-8 安全上限並統一脫敏',
      '全面加固 MCP 7 個工具與權限審批：嚴格參數校驗、欄位名與目標綁定的防重放審批雜湊、權杖撤銷輪換與連動失效，並解除 MCP 握手對全域 SSH 鎖的阻塞',
      '無資料庫結構變更，升級繼續保留現有 /data 與 master.key',
    ],
    en: [
      'Fixed Web SSH sessions disconnecting on page reload: sessions are isolated per web login and reattach the live interactive shell without saving credentials or re-running commands, and never restore after manual disconnect or logout',
      'Improved AI Terminal output: concise error-first summaries by default with on-demand expand/collapse details, separate UTF-8-safe backend caps for stdout/stderr/error, and unified redaction',
      'Hardened all seven MCP tools and approvals: strict argument validation, field-named target-bound single-use approval hashes, token rotation with cascading invalidation, and non-blocking SSH handshakes outside the global lock',
      'No database schema change; upgrades keep the existing /data and master.key',
    ],
  },
]
