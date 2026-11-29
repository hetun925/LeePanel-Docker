export interface ReleaseNote {
  version: string
  zh: string[]
  zhTW: string[]
  en: string[]
}

export const CHANGELOG_URL = 'https://github.com/hetun925/LeePanel-Docker/blob/main/CHANGELOG.md'

export const RELEASE_NOTES: ReleaseNote[] = [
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
  {
    version: 'v1.0.26',
    zh: [
      '站点卡片的域名和目录地址不再显示下划线，改为悬停高亮，界面更简洁',
      '更新页版本说明只展示最近 2 个版本，完整历史通过“查看完整更新记录”打开',
      '修复“查看完整更新记录”链接在 Web 版中指向当前页地址的问题',
    ],
    zhTW: [
      '站點卡片的網域與目錄位址不再顯示底線，改為懸停高亮，介面更簡潔',
      '更新頁版本說明只顯示最近 2 個版本，完整歷史透過「檢視完整更新記錄」開啟',
      '修正「檢視完整更新記錄」連結在 Web 版中指向目前頁面位址的問題',
    ],
    en: [
      'Removed underlines from site domain and root path; they now highlight on hover for a cleaner card',
      'The Update page now shows only the two latest releases; older notes are available in the full changelog',
      'Fixed the full-changelog link pointing at the current page URL in the web edition',
    ],
  },
]
