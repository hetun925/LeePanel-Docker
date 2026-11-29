export interface ReleaseNote {
  version: string
  zh: string[]
  zhTW: string[]
  en: string[]
}

export const CHANGELOG_URL = 'https://github.com/hetun925/LeePanel-Docker/blob/main/CHANGELOG.md'

export const RELEASE_NOTES: ReleaseNote[] = [
  {
    version: 'v1.0.28',
    zh: [
      '修复 AI 终端页面的“复制连接配置”按钮：现在会复制真实 endpoint、JSON-RPC 协议和 Bearer 占位符，不再永久禁用',
      '复制内容不包含真实令牌；令牌仍只在创建时显示一次',
      '提示文案区分“端点未就绪”和“客户端专属配置按官方文档填写”',
      '无数据库或后端协议变更，升级继续保留现有 /data 与 master.key',
    ],
    zhTW: [
      '修正 AI 終端頁面的「複製連線設定」按鈕：現在會複製真實 endpoint、JSON-RPC 協定與 Bearer 佔位符，不再永久停用',
      '複製內容不包含真實權杖；權杖仍只在建立時顯示一次',
      '提示文字區分「端點尚未就緒」與「客戶端專屬設定請依官方文件填寫」',
      '無資料庫或後端協定變更，升級繼續保留現有 /data 與 master.key',
    ],
    en: [
      'Fixed the AI Terminal connection copy buttons: they now copy the real endpoint, JSON-RPC protocol and a bearer placeholder instead of staying permanently disabled',
      'The copied text never contains a real token; tokens are still shown only once at creation',
      'The hints now distinguish "endpoint not ready" from "client-specific configuration follows the official docs"',
      'No database or backend protocol change; upgrades keep the existing /data and master.key',
    ],
  },
  {
    version: 'v1.0.27',
    zh: [
      '新增「AI 终端」页面与 MCP HTTP 端点：独立令牌、按服务器/工具授权、人工审批和执行记录',
      '新增 7 个受控 SSH/Docker/系统日志工具；ssh_exec 仅限固定只读命令，docker_restart 必须人工审批',
      '修复 RSA known_hosts 在 ssh-rsa 与 rsa-sha2-256/512 之间的匹配；SSH 执行输出增加 2 MiB 硬上限',
      '生产镜像继续提供 amd64/arm64 多架构；数据库结构未变，升级保留现有 /data',
    ],
    zhTW: [
      '新增「AI 終端」頁面與 MCP HTTP 端點：獨立權杖、依伺服器/工具授權、人工審批與執行記錄',
      '新增 7 個受控 SSH/Docker/系統日誌工具；ssh_exec 僅限固定唯讀命令，docker_restart 必須人工審批',
      '修正 RSA known_hosts 在 ssh-rsa 與 rsa-sha2-256/512 之間的匹配；SSH 執行輸出增加 2 MiB 硬上限',
      '生產映像繼續提供 amd64/arm64 多架構；資料庫結構未變，升級保留現有 /data',
    ],
    en: [
      'Added the AI Terminal page and MCP HTTP endpoint: per-client tokens, per-server/tool authorization, human approvals and execution history',
      'Added seven controlled SSH/Docker/system-log tools; ssh_exec is limited to fixed read-only commands and docker_restart always requires approval',
      'Fixed RSA known_hosts matching across ssh-rsa and rsa-sha2-256/512; SSH exec output now has a 2 MiB hard cap',
      'Production images keep the amd64/arm64 multi-arch build; the database schema is unchanged and upgrades keep the existing /data',
    ],
  },
]
