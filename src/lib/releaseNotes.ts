export interface ReleaseNote {
  version: string
  zh: string[]
  zhTW: string[]
  en: string[]
}

export const CHANGELOG_URL = 'https://github.com/hetun925/LeePanel-Docker/blob/main/CHANGELOG.md'

export const RELEASE_NOTES: ReleaseNote[] = [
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
]
