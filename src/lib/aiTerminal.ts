/**
 * AI terminal (MCP + SSH) frontend model.
 *
 * This phase only reserves the page and the request/response shapes. The MCP
 * server and SSH execution backend are intentionally NOT implemented here.
 * Nothing in this module reads SSH passwords, private keys or MCP tokens.
 */

export type AiServiceState = 'running' | 'stopped' | 'not_configured' | 'error'
export type AiClientId = 'codex' | 'claude-code' | 'other'
export type AiToolId =
  | 'ssh_list_servers'
  | 'ssh_get_status'
  | 'ssh_exec'
  | 'docker_list'
  | 'docker_logs'
  | 'docker_restart'
  | 'system_logs'
export type AiCommandPolicy = 'read-only' | 'allowlist' | 'approval-required'
export type AiRisk = 'read' | 'write' | 'dangerous'
export type AiExecutionStatus = 'success' | 'failed' | 'pending' | 'denied'
export type AiApprovalStatus = 'not-required' | 'pending' | 'approved' | 'denied'

export interface AiLocalizedText {
  zh: string
  en: string
}

export interface AiClientGuide {
  id: AiClientId
  name: string
  description: AiLocalizedText
  /** A future backend may return a complete MCP config. It is never rendered in full. */
  config: string | null
}

export interface AiExecutionRecord {
  id: string
  client: string
  server: string
  tool: string
  command: string
  executedAt: string
  result: string
  status: AiExecutionStatus
  approval: AiApprovalStatus
  exitCode: number | null
  truncated: boolean
  hasDetails: boolean
  /** Redacted, in-memory compatibility only; never sent to or persisted by the UI. */
  legacyDetail?: AiExecutionDetail
}

export interface AiExecutionDetail {
  id: string
  stdout: string
  stderr: string
  exitCode: number | null
  error: string | null
  truncated: boolean
  stdoutTruncated: boolean
  stderrTruncated: boolean
}

export interface AiTokenSummary {
  id: string
  name: string
  prefix: string
  createdAt: string
  lastUsedAt: string | null
  revokedAt: string | null
  expiresAt: string | null
}

export interface AiApproval {
  id: string
  tokenId: string
  tokenName: string
  tool: string
  serverId: string
  command: string
  createdAt: string
  expiresAt: string
}

export interface AiTerminalSnapshot {
  state: AiServiceState
  endpoint: string | null
  startedAt: string | null
  connectedClients: number | null
  lastConnectionAt: string | null
  clients: AiClientGuide[]
  tokens: AiTokenSummary[]
  approvals: AiApproval[]
  executions: AiExecutionRecord[]
}

export interface AiServerOption {
  id: string
  name: string
  host: string
  port: number
  username: string
}

export interface AiToolDefinition {
  id: AiToolId
  name: AiLocalizedText
  description: AiLocalizedText
  parameters: string[]
  risk: AiRisk
  requiresApproval: boolean
}

export interface AiAuthorization {
  tokenId: string
  serverId: string
  serverName: string
  host: string
  username: string
  tools: AiToolId[]
  commandPolicy: AiCommandPolicy
  requireApproval: boolean
  expiresAt: string | null
}

export type AiInvoke = <T>(command: string, args?: Record<string, unknown>) => Promise<T>

export const AI_AUTHORIZATION_STORAGE_KEY = ['mcp', 'authorizations', 'v1'].join('.')

export const AI_TOOL_DEFINITIONS: AiToolDefinition[] = [
  {
    id: 'ssh_list_servers',
    name: { zh: '查看已授权服务器', en: 'List authorized servers' },
    description: {
      zh: '只返回当前客户端被授权的服务器摘要，不返回任何 SSH 凭据。',
      en: 'Returns only the servers authorized for this client. Never returns SSH credentials.',
    },
    parameters: [],
    risk: 'read',
    requiresApproval: false,
  },
  {
    id: 'ssh_get_status',
    name: { zh: '获取服务器状态', en: 'Get server status' },
    description: {
      zh: '读取 CPU、内存、磁盘和负载等基础状态信息。',
      en: 'Reads basic CPU, memory, disk and load information.',
    },
    parameters: ['serverId'],
    risk: 'read',
    requiresApproval: false,
  },
  {
    id: 'ssh_exec',
    name: { zh: '执行 SSH 命令', en: 'Execute SSH command' },
    description: {
      zh: '在已授权服务器上执行受限命令；默认需要人工审批，禁止任意 root shell。',
      en: 'Runs a restricted command on an authorized server. Human approval is required by default; no arbitrary root shell.',
    },
    parameters: ['serverId', 'command', 'timeoutSec?'],
    risk: 'write',
    requiresApproval: true,
  },
  {
    id: 'docker_list',
    name: { zh: '查看 Docker 容器', en: 'List Docker containers' },
    description: {
      zh: '列出容器名称、镜像、状态和端口映射，不修改任何容器。',
      en: 'Lists container names, images, states and port mappings without changing anything.',
    },
    parameters: ['serverId'],
    risk: 'read',
    requiresApproval: false,
  },
  {
    id: 'docker_logs',
    name: { zh: '读取容器日志', en: 'Read container logs' },
    description: {
      zh: '读取指定容器最近的日志，输出有长度上限，敏感字段应脱敏。',
      en: 'Reads recent logs from one container with a bounded output size; secrets must be redacted.',
    },
    parameters: ['serverId', 'container', 'tail?'],
    risk: 'read',
    requiresApproval: false,
  },
  {
    id: 'docker_restart',
    name: { zh: '重启 Docker 容器', en: 'Restart Docker container' },
    description: {
      zh: '重启指定容器；必须经过权限检查、人工审批和二次确认。',
      en: 'Restarts one container. Requires permission checks, human approval and a second confirmation.',
    },
    parameters: ['serverId', 'container'],
    risk: 'dangerous',
    requiresApproval: true,
  },
  {
    id: 'system_logs',
    name: { zh: '读取系统日志', en: 'Read system logs' },
    description: {
      zh: '读取受限长度的系统日志；不会返回包含明文凭据的内容。',
      en: 'Reads system logs with a bounded size; content containing plaintext credentials is not returned.',
    },
    parameters: ['serverId', 'lines?'],
    risk: 'read',
    requiresApproval: false,
  },
]

/**
 * Build a truthful, generic connection block for the copy buttons. It never
 * contains a real token: the token is only shown once at creation time, so the
 * block uses a placeholder and points the user to the client's own docs for
 * client-specific fields.
 */
export function buildMcpConnectionText(
  endpoint: string | null,
  origin: string,
  language: string,
  clientName?: string,
): string | null {
  if (!endpoint || !endpoint.trim()) return null
  const trimmed = endpoint.trim()
  let absolute = trimmed
  if (!/^https?:\/\//i.test(trimmed)) {
    const base = origin.replace(/\/+$/, '')
    absolute = base ? `${base}/${trimmed.replace(/^\/+/, '')}` : trimmed
  }
  const chinese = language.toLowerCase().startsWith('zh')
  const name = clientName ? (chinese ? `（${clientName}）` : ` (${clientName})`) : ''
  if (chinese) {
    return [
      `LeePanel MCP 连接信息${name}`,
      `连接地址: ${absolute}`,
      '协议: JSON-RPC 2.0 over HTTP (POST)',
      '认证: Authorization: Bearer <你的 MCP 令牌>',
      '',
      '说明: 将 <你的 MCP 令牌> 替换为创建令牌时显示的明文；令牌只显示一次。具体客户端配置请按客户端官方文档填写。',
    ].join('\n')
  }
  return [
    `LeePanel MCP connection${name}`,
    `Endpoint: ${absolute}`,
    'Protocol: JSON-RPC 2.0 over HTTP (POST)',
    'Authorization: Bearer <YOUR_MCP_TOKEN>',
    '',
    "Replace <YOUR_MCP_TOKEN> with the token shown when it was created; the token is shown only once. Client-specific configuration follows the client's own documentation.",
  ].join('\n')
}

const BASE_CLIENTS: AiClientGuide[] = [
  {
    id: 'codex',
    name: 'Codex',
    description: {
      zh: '使用支持 MCP 的 Codex 客户端连接 LeePanel MCP 服务。',
      en: 'Connect a Codex client that supports MCP to the LeePanel MCP service.',
    },
    config: null,
  },
  {
    id: 'claude-code',
    name: 'Claude Code',
    description: {
      zh: '使用 Claude Code 的 MCP 配置连接 LeePanel MCP 服务。',
      en: 'Connect Claude Code through its MCP configuration.',
    },
    config: null,
  },
  {
    id: 'other',
    name: 'Other MCP clients',
    description: {
      zh: '任何支持 MCP 的客户端都必须使用后端签发的独立令牌和授权范围。',
      en: 'Any MCP-capable client must use a separately issued token and an explicit authorization scope.',
    },
    config: null,
  },
]

export const AI_PANEL_TEXT = {
  title: { zh: 'AI 终端', en: 'AI Terminal' },
  subtitle: {
    zh: '让受信任的 AI 客户端通过 MCP 使用已授权的服务器能力。',
    en: 'Let trusted AI clients use authorized server capabilities through MCP.',
  },
  phaseNotice: {
    zh: '第二阶段：MCP HTTP 端点、令牌、授权、审批和 SSH 工具执行已接入；Web 编译、Rust 100/100、known_hosts RSA 别名与 SSH 输出上限修复和本地 MCP+SSH 集成已通过。尚未用 Codex/Claude Code 官方客户端验收，未实现 SSE；生产升级需单独确认。',
    en: 'Phase 2: MCP HTTP endpoint, tokens, authorizations, approvals and SSH tools are wired; Web compile, Rust 100/100 tests, known_hosts RSA alias and SSH output-cap fixes, and local MCP+SSH integration passed. Official Codex/Claude Code clients are not verified; SSE is not implemented and production promotion needs a separate confirmation.',
  },
  serviceStatus: { zh: 'MCP 服务状态', en: 'MCP service status' },
  serviceState: { zh: '运行状态', en: 'Service state' },
  endpoint: { zh: '连接地址', en: 'Endpoint' },
  connectedClients: { zh: '近 5 分钟活跃令牌', en: 'Active tokens (5 min)' },
  lastConnection: { zh: '最近连接', en: 'Last connection' },
  running: { zh: '运行中', en: 'Running' },
  stopped: { zh: '已停止', en: 'Stopped' },
  notConfigured: { zh: '未配置', en: 'Not configured' },
  error: { zh: '异常', en: 'Error' },
  notAvailable: { zh: '—', en: '—' },
  refresh: { zh: '刷新状态', en: 'Refresh' },
  copyConfig: { zh: '复制连接配置', en: 'Copy connection config' },
  copyUnavailable: { zh: 'MCP 端点尚未就绪，无法复制。', en: 'The MCP endpoint is not ready; there is nothing to copy.' },
  copied: { zh: '已复制', en: 'Copied' },
  copyFailed: { zh: '复制失败，请手动复制。', en: 'Copy failed; copy manually.' },
  clientConnection: { zh: 'AI 客户端连接', en: 'AI client connection' },
  configPending: {
    zh: 'MCP 使用 JSON-RPC 2.0 over HTTP。可复制通用连接信息（endpoint、协议和 Bearer 占位符）；具体客户端配置请按客户端官方文档填写。',
    en: "MCP uses JSON-RPC 2.0 over HTTP. You can copy the generic connection info (endpoint, protocol and bearer placeholder); client-specific configuration follows the client's own documentation.",
  },
  configHidden: {
    zh: '配置已由后端生成，可能包含敏感令牌，不在页面明文展示。',
    en: 'The config was generated by the backend and may contain a sensitive token; it is not rendered in plain text.',
  },
  sshAuthorization: { zh: 'SSH 服务器授权', en: 'SSH server authorization' },
  authorizationHint: {
    zh: '授权只引用现有 SSH 服务器 ID；不会读取、展示或记录密码、私钥或 MCP 令牌。',
    en: 'Authorizations only reference existing SSH server IDs. Passwords, private keys and MCP tokens are never read, rendered or logged.',
  },
  authorizationToken: { zh: '客户端令牌', en: 'Client token' },
  selectServer: { zh: '选择服务器', en: 'Server' },
  selectTools: { zh: '允许的工具', en: 'Allowed tools' },
  commandPolicy: { zh: '命令权限', en: 'Command policy' },
  requireApproval: { zh: '需要人工审批', en: 'Require human approval' },
  expiry: { zh: '授权有效期', en: 'Authorization expiry' },
  policyReadOnly: { zh: '只读', en: 'Read only' },
  policyAllowlist: { zh: '命令白名单', en: 'Command allowlist' },
  policyApproval: { zh: '每次审批', en: 'Approval required' },
  expiry1h: { zh: '1 小时', en: '1 hour' },
  expiry24h: { zh: '24 小时', en: '24 hours' },
  expiry7d: { zh: '7 天', en: '7 days' },
  expiry30d: { zh: '30 天', en: '30 days' },
  expiryNever: { zh: '永不过期', en: 'Never' },
  addAuthorization: { zh: '添加授权草稿', en: 'Add authorization draft' },
  saveAuthorizations: { zh: '保存授权', en: 'Save authorizations' },
  saved: { zh: '授权已保存到本地面板配置。', en: 'Authorizations saved to local panel configuration.' },
  saveFailed: { zh: '保存失败', en: 'Save failed' },
  noServers: {
    zh: '还没有可用的 SSH 服务器。请先在左侧添加并保存服务器。',
    en: 'No SSH servers yet. Add and save a server in the sidebar first.',
  },
  noAuthorizations: { zh: '暂无授权。先选择服务器和工具，再添加一条草稿。', en: 'No authorizations yet. Select a server and tools, then add a draft.' },
  noToolsSelected: { zh: '至少选择一个工具。', en: 'Select at least one tool.' },
  serverColumn: { zh: '服务器', en: 'Server' },
  toolsColumn: { zh: '工具', en: 'Tools' },
  policyColumn: { zh: '权限', en: 'Policy' },
  approvalColumn: { zh: '审批', en: 'Approval' },
  expiryColumn: { zh: '有效期', en: 'Expiry' },
  actionsColumn: { zh: '操作', en: 'Actions' },
  remove: { zh: '移除', en: 'Remove' },
  approvalRequired: { zh: '需审批', en: 'Approval required' },
  approvalNotRequired: { zh: '免审批', en: 'No approval' },
  approvalApproved: { zh: '已批准', en: 'Approved' },
  approvalDenied: { zh: '已拒绝', en: 'Denied' },
  approvalPending: { zh: '待审批', en: 'Pending' },
  executionSuccess: { zh: '成功', en: 'Success' },
  executionFailed: { zh: '失败', en: 'Failed' },
  executionDenied: { zh: '已拒绝', en: 'Denied' },
  executionPending: { zh: '待处理', en: 'Pending' },
  neverExpires: { zh: '永不过期', en: 'Never' },
  tokens: { zh: 'MCP 访问令牌', en: 'MCP access tokens' },
  tokenHint: {
    zh: '每个 AI 客户端使用独立的 Bearer Token。令牌只在创建时显示一次，服务端只保存 SHA-256 哈希。',
    en: 'Each AI client should use a separate bearer token. The token is shown only once; the server stores only its SHA-256 hash.',
  },
  tokenName: { zh: '令牌名称', en: 'Token name' },
  createToken: { zh: '创建令牌', en: 'Create token' },
  tokenCreated: { zh: '令牌已创建，请立即复制。', en: 'Token created. Copy it now.' },
  tokenOnce: { zh: '此令牌只显示一次，关闭后无法再次查看。', en: 'This token is shown only once and cannot be recovered.' },
  tokenPrefix: { zh: '前缀', en: 'Prefix' },
  tokenCreatedAt: { zh: '创建时间', en: 'Created' },
  tokenLastUsed: { zh: '最近使用', en: 'Last used' },
  tokenExpires: { zh: '到期时间', en: 'Expires' },
  tokenRevoked: { zh: '已撤销', en: 'Revoked' },
  tokenExpired: { zh: '已过期', en: 'Expired' },
  tokenActive: { zh: '有效', en: 'Active' },
  revokeToken: { zh: '撤销', en: 'Revoke' },
  noTokens: { zh: '还没有 MCP 令牌。创建后把地址和令牌填入 AI 客户端。', en: 'No MCP tokens yet. Create one and put the endpoint and token into the AI client.' },
  webOnly: { zh: 'MCP 服务仅在 Web/Docker 版启用；桌面版只显示此页面，不创建令牌或执行 SSH。', en: 'The MCP service is enabled only in the Web/Docker build; the desktop build only displays this page and does not create tokens or execute SSH.' },
  approvalQueue: { zh: '待审批操作', en: 'Pending approvals' },
  approvalHint: { zh: '高风险工具在 AI 执行前必须在这里人工批准；拒绝后不会执行。', en: 'High-risk tools must be approved here before execution; denied requests are not executed.' },
  noApprovals: { zh: '当前没有待审批操作。', en: 'No pending approvals.' },
  approve: { zh: '批准', en: 'Approve' },
  confirmRestart: { zh: '再次点击确认重启', en: 'Click again to confirm restart' },
  deny: { zh: '拒绝', en: 'Deny' },
  approvalRequested: { zh: '请求时间', en: 'Requested' },
  approvalExpires: { zh: '过期时间', en: 'Expires' },
  toolsAvailable: { zh: '可供 AI 调用的工具', en: 'Tools available to AI' },
  toolParameters: { zh: '参数', en: 'Parameters' },
  noParameters: { zh: '无参数', en: 'No parameters' },
  riskRead: { zh: '只读', en: 'Read' },
  riskWrite: { zh: '写入', en: 'Write' },
  riskDangerous: { zh: '高风险', en: 'Dangerous' },
  executionRecords: { zh: '执行记录', en: 'Execution records' },
  noExecutions: {
    zh: '暂无执行记录。MCP 服务启用后，客户端、服务器、工具、命令、时间和审批状态会显示在这里。',
    en: 'No execution records yet. Once MCP is enabled, the client, server, tool, command, time and approval status will appear here.',
  },
  clientColumn: { zh: '来源客户端', en: 'Client' },
  toolColumn: { zh: '工具', en: 'Tool' },
  commandColumn: { zh: '执行命令', en: 'Command' },
  timeColumn: { zh: '执行时间', en: 'Time' },
  resultColumn: { zh: '结果', en: 'Result' },
  executionDetails: { zh: '执行详情', en: 'Execution details' },
  showDetails: { zh: '展开详情', en: 'Show details' },
  hideDetails: { zh: '收起详情', en: 'Hide details' },
  detailsLoading: { zh: '正在读取详情…', en: 'Loading details…' },
  detailsFailed: { zh: '无法读取详情', en: 'Could not load details' },
  retryDetails: { zh: '重试', en: 'Retry' },
  exitCode: { zh: '退出码', en: 'Exit code' },
  unknownExit: { zh: '未知', en: 'unknown' },
  stdout: { zh: '标准输出', en: 'Standard output' },
  stderr: { zh: '标准错误', en: 'Standard error' },
  executionError: { zh: '执行错误', en: 'Execution error' },
  noOutput: { zh: '无输出', en: 'No output' },
  outputTruncated: { zh: '输出已截断', en: 'Output truncated' },
  stdoutTruncated: { zh: '标准输出已截断', en: 'Standard output truncated' },
  stderrTruncated: { zh: '标准错误已截断', en: 'Standard error truncated' },
  discardedOutput: { zh: '仅显示保留的内容；已丢弃的输出无法恢复。', en: 'Only retained content is shown; discarded output cannot be recovered.' },
  statusColumn: { zh: '状态', en: 'Status' },
  approvalColumnShort: { zh: '审批', en: 'Approval' },
  loading: { zh: '正在读取 MCP 状态…', en: 'Loading MCP status…' },
  loadFailed: { zh: '无法读取 MCP 状态，按未配置处理。', en: 'Could not read MCP status; treating it as not configured.' },
} satisfies Record<string, AiLocalizedText>

export function aiText(value: AiLocalizedText, language: string): string {
  return language.toLowerCase().startsWith('zh') ? value.zh : value.en
}

export function emptyAiTerminalSnapshot(): AiTerminalSnapshot {
  return {
    state: 'not_configured',
    endpoint: null,
    startedAt: null,
    connectedClients: null,
    lastConnectionAt: null,
    clients: BASE_CLIENTS.map(client => ({ ...client })),
    tokens: [],
    approvals: [],
    executions: [],
  }
}

function asString(value: unknown): string | null {
  return typeof value === 'string' && value.trim() ? value : null
}

function normalizeClient(value: unknown, base: AiClientGuide): AiClientGuide {
  if (!value || typeof value !== 'object') return { ...base }
  const record = value as Record<string, unknown>
  return {
    ...base,
    config: asString(record.config),
  }
}

function normalizeExitCode(value: unknown): number | null {
  return typeof value === 'number' && Number.isSafeInteger(value) ? value : null
}

function executionSummary(value: string): string {
  const lines = value.replace(/\r\n?/g, '\n').split('\n')
  const characters = Array.from(lines.slice(0, 4).join('\n'))
  return characters.length > 512 || lines.length > 4
    ? characters.slice(0, 511).join('') + '…'
    : characters.join('')
}

function normalizeExecution(value: unknown, index: number): AiExecutionRecord | null {
  if (!value || typeof value !== 'object') return null
  const record = value as Record<string, unknown>
  const status = record.status
  const approval = record.approval
  const id = asString(record.id) || `exec-${index + 1}`
  const safeResult = redactSensitiveText(asString(record.result) || '')
  const result = executionSummary(safeResult)
  const exitCode = normalizeExitCode(record.exitCode)
  const truncated = record.truncated === true
  const legacyDetail: AiExecutionDetail | undefined = record.hasDetails === undefined && safeResult !== result
    ? { id, stdout: safeResult, stderr: '', exitCode, error: null, truncated, stdoutTruncated: false, stderrTruncated: false }
    : undefined
  return {
    id,
    client: redactSensitiveText(asString(record.client) || asString(record.tokenName) || 'unknown'),
    server: redactSensitiveText(asString(record.server) || asString(record.serverName) || 'unknown'),
    tool: redactSensitiveText(asString(record.tool) || 'unknown'),
    command: redactSensitiveText(asString(record.command) || ''),
    executedAt: redactSensitiveText(asString(record.executedAt) || ''),
    result,
    exitCode,
    truncated,
    hasDetails: record.hasDetails === true,
    ...(legacyDetail ? { legacyDetail } : {}),
    status: status === 'success' || status === 'failed' || status === 'pending' || status === 'denied' ? status : 'pending',
    approval: approval === 'not-required' || approval === 'pending' || approval === 'approved' || approval === 'denied' ? approval : 'pending',
  }
}

function normalizeToken(value: unknown): AiTokenSummary | null {
  if (!value || typeof value !== 'object') return null
  const record = value as Record<string, unknown>
  const id = asString(record.id)
  const name = asString(record.name)
  const createdAt = asString(record.createdAt)
  if (!id || !name || !createdAt) return null
  return {
    id,
    name,
    prefix: asString(record.prefix) || '',
    createdAt,
    lastUsedAt: asString(record.lastUsedAt),
    revokedAt: asString(record.revokedAt),
    expiresAt: asString(record.expiresAt),
  }
}

function normalizeApproval(value: unknown): AiApproval | null {
  if (!value || typeof value !== 'object') return null
  const record = value as Record<string, unknown>
  const id = asString(record.id)
  if (!id) return null
  return {
    id,
    tokenId: asString(record.tokenId) || '',
    tokenName: asString(record.tokenName) || '',
    tool: asString(record.tool) || 'unknown',
    serverId: asString(record.serverId) || '',
    command: redactSensitiveText(asString(record.command) || ''),
    createdAt: asString(record.createdAt) || '',
    expiresAt: asString(record.expiresAt) || '',
  }
}

export function normalizeAiTerminalSnapshot(raw: unknown): AiTerminalSnapshot {
  if (!raw || typeof raw !== 'object') return emptyAiTerminalSnapshot()
  const record = raw as Record<string, unknown>
  const state = record.state
  const rawClients = Array.isArray(record.clients) ? record.clients : []
  const rawTokens = Array.isArray(record.tokens) ? record.tokens : []
  const rawApprovals = Array.isArray(record.approvals) ? record.approvals : []
  const rawExecutions = Array.isArray(record.executions) ? record.executions : []
  return {
    state: state === 'running' || state === 'stopped' || state === 'not_configured' || state === 'error' ? state : 'not_configured',
    endpoint: asString(record.endpoint),
    startedAt: asString(record.startedAt),
    connectedClients: typeof record.connectedClients === 'number' && Number.isFinite(record.connectedClients) && record.connectedClients >= 0 ? record.connectedClients : null,
    lastConnectionAt: asString(record.lastConnectionAt),
    clients: BASE_CLIENTS.map(base => normalizeClient(rawClients.find((item) => {
      return Boolean(item && typeof item === 'object' && (item as Record<string, unknown>).id === base.id)
    }), base)),
    tokens: rawTokens.map(normalizeToken).filter((item): item is AiTokenSummary => item !== null),
    approvals: rawApprovals.map(normalizeApproval).filter((item): item is AiApproval => item !== null),
    executions: rawExecutions.map(normalizeExecution).filter((item): item is AiExecutionRecord => item !== null),
  }
}

export function normalizeAiServerOptions(raw: unknown): AiServerOption[] {
  if (!Array.isArray(raw)) return []
  return raw.flatMap((value) => {
    if (!value || typeof value !== 'object') return []
    const record = value as Record<string, unknown>
    if (typeof record.id !== 'string' || !record.id.trim() || typeof record.host !== 'string' || !record.host.trim()) return []
    return [{
      id: record.id,
      name: typeof record.name === 'string' && record.name.trim() ? record.name : record.host,
      host: record.host,
      port: typeof record.port === 'number' && Number.isFinite(record.port) ? record.port : 22,
      username: typeof record.username === 'string' ? record.username : '',
    }]
  })
}

export function normalizeAiAuthorizations(raw: unknown): AiAuthorization[] {
  if (!Array.isArray(raw)) return []
  return raw.flatMap((value) => {
    if (!value || typeof value !== 'object') return []
    const record = value as Record<string, unknown>
    if (typeof record.serverId !== 'string' || !record.serverId.trim()) return []
    if (typeof record.tokenId !== 'string' || !record.tokenId.trim()) return []
    const tools = Array.isArray(record.tools) ? record.tools.filter(isAiToolId) : []
    const policy = record.commandPolicy
    return [{
      tokenId: record.tokenId,
      serverId: record.serverId,
      serverName: typeof record.serverName === 'string' ? record.serverName : record.serverId,
      host: typeof record.host === 'string' ? record.host : '',
      username: typeof record.username === 'string' ? record.username : '',
      tools,
      commandPolicy: policy === 'read-only' || policy === 'allowlist' || policy === 'approval-required' ? policy : 'approval-required',
      requireApproval: record.requireApproval !== false,
      expiresAt: asString(record.expiresAt),
    }]
  })
}

export function isAiToolId(value: unknown): value is AiToolId {
  return typeof value === 'string' && AI_TOOL_DEFINITIONS.some(tool => tool.id === value)
}

export async function fetchAiTerminalSnapshot(invokeFn: AiInvoke): Promise<AiTerminalSnapshot> {
  try {
    return normalizeAiTerminalSnapshot(await invokeFn<unknown>('ai_terminal_status'))
  } catch {
    return emptyAiTerminalSnapshot()
  }
}

export async function fetchAiExecutionDetail(invokeFn: AiInvoke, id: string): Promise<AiExecutionDetail> {
  const raw = await invokeFn<unknown>('ai_terminal_execution_get', { id })
  if (!raw || typeof raw !== 'object') throw new Error('Invalid execution detail response')
  const record = raw as Record<string, unknown>
  if (record.id !== id || typeof record.stdout !== 'string' || typeof record.stderr !== 'string') {
    throw new Error('Invalid execution detail response')
  }
  return {
    id,
    stdout: redactSensitiveText(record.stdout),
    stderr: redactSensitiveText(record.stderr),
    exitCode: normalizeExitCode(record.exitCode),
    error: typeof record.error === 'string' ? redactSensitiveText(record.error) : null,
    truncated: record.truncated === true,
    stdoutTruncated: record.stdoutTruncated === true,
    stderrTruncated: record.stderrTruncated === true,
  }
}

export async function fetchAiAuthorizations(invokeFn: AiInvoke): Promise<AiAuthorization[]> {
  try {
    return normalizeAiAuthorizations(await invokeFn<unknown>('ai_terminal_authorizations_get'))
  } catch {
    // Desktop builds have no MCP backend; keep a read-only compatibility path for old local data.
    const raw = await invokeFn<string>('ui_state_get', { key: AI_AUTHORIZATION_STORAGE_KEY }).catch(() => '')
    if (!raw) return []
    try {
      return normalizeAiAuthorizations(JSON.parse(raw))
    } catch {
      return []
    }
  }
}

export async function persistAiAuthorizations(invokeFn: AiInvoke, authorizations: AiAuthorization[]): Promise<void> {
  try {
    await invokeFn('ai_terminal_authorizations_set', { authorizations })
  } catch (error) {
    if (typeof window === 'undefined' || !('__TAURI_INTERNALS__' in window)) throw error
    // Desktop has no MCP backend; keep the draft in the existing local settings table.
    await invokeFn('ui_state_set', { key: AI_AUTHORIZATION_STORAGE_KEY, value: JSON.stringify(authorizations) })
  }
}

function tryRedactJsonString(raw: string): string | null {
  try {
    let changed = false
    const parsed: unknown = JSON.parse(raw, (key: string, item: unknown) => {
      if (/(?:password|passwd|passphrase|token|secret|api[_-]?key|private[_-]?key|credential)/i.test(key)) {
        changed = true
        return '***'
      }
      if (typeof item === 'string') {
        const safe = redactSensitiveText(item)
        if (safe !== item) changed = true
        return safe
      }
      return item
    })
    return changed ? JSON.stringify(parsed) : raw
  } catch {
    return null
  }
}

export function redactSensitiveText(value: string): string {
  // Structured MCP output may contain JSON encoded again in content[].text,
  // optionally preceded by a log prefix (e.g. "MCP output:\n{...}").
  if (/^\s*[\[{]/.test(value)) {
    const redactedJson = tryRedactJsonString(value)
    if (redactedJson !== null) return redactedJson
  } else {
    const lineJsonMatch = /(?:^|\n)([ \t]*[\[{])/.exec(value)
    if (lineJsonMatch) {
      const start = lineJsonMatch.index + (lineJsonMatch[0].startsWith('\n') ? 1 : 0)
      const tailRedacted = tryRedactJsonString(value.slice(start))
      if (tailRedacted !== null) {
        return redactSensitiveText(value.slice(0, start)) + tailRedacted
      }
    }
  }
  return value
    // Redact complete PEM blocks (including literal \\n in JSON) and incomplete keys.
    .replace(/-----BEGIN ((?:[A-Z0-9]+ )*PRIVATE KEY)-----[\s\S]*?(?:-----END \1-----|$)/gi, '***')
    // Consume whole quoted values, including escaped quotes and embedded spaces.
    // The EOF alternatives fail closed for incomplete quoted credential values.
    .replace(/((?:["']?\b)[\w-]*(?:password|passwd|passphrase|token|secret|api[_-]?key|private[_-]?key|credential)[\w-]*["']?\s*[=:]\s*)(?:"(?:\\[\s\S]|[^"\\])*(?:"|$)|'(?:\\[\s\S]|[^'\\])*(?:'|$)|[^\s,;}\]]+)/gi, '$1***')
    .replace(/(\bBearer\s+)[A-Za-z0-9._~+/=-]+/gi, '$1***')
    .replace(/\bmcp_[A-Za-z0-9_-]{8,}\b/g, '***')
}

export function formatAiDateTime(value: string | null): string {
  if (!value) return '—'
  const date = new Date(value)
  return Number.isNaN(date.getTime()) ? value : date.toLocaleString()
}
