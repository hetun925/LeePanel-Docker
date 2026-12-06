import { useCallback, useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { invoke } from '../../sudoPrompt'
import OpsManagementPanel from './OpsManagementPanel'
import {
  AI_PANEL_TEXT,
  AI_TOOL_DEFINITIONS,
  aiText,
  buildMcpConnectionText,
  emptyAiTerminalSnapshot,
  fetchAiAuthorizations,
  fetchAiExecutionDetail,
  fetchAiTerminalSnapshot,
  formatAiDateTime,
  normalizeAiServerOptions,
  persistAiAuthorizations,
  redactSensitiveText,
  type AiExecutionDetail,
  type AiApprovalStatus,
  type AiAuthorization,
  type AiClientGuide,
  type AiCommandPolicy,
  type AiExecutionRecord,
  type AiRisk,
  type AiServerOption,
  type AiServiceState,
  type AiTerminalSnapshot,
  type AiTokenSummary,
  type AiToolId,
} from '../../lib/aiTerminal'

type ExpiryChoice = '1h' | '24h' | '7d' | '30d' | 'never'
type ExecutionDetailState =
  | { status: 'loading' }
  | { status: 'ready'; detail: AiExecutionDetail }
  | { status: 'error'; error: string }

function expiryToIso(value: ExpiryChoice): string | null {
  switch (value) {
    case '1h': return new Date(Date.now() + 60 * 60 * 1000).toISOString()
    case '24h': return new Date(Date.now() + 24 * 60 * 60 * 1000).toISOString()
    case '7d': return new Date(Date.now() + 7 * 24 * 60 * 60 * 1000).toISOString()
    case '30d': return new Date(Date.now() + 30 * 24 * 60 * 60 * 1000).toISOString()
    case 'never': return null
  }
}

function serviceStateClass(state: AiServiceState): string {
  return `ai-terminal-badge ai-terminal-badge-${state}`
}

function statusClass(status: AiExecutionRecord['status']): string {
  return `ai-terminal-badge ai-terminal-badge-${status}`
}

function approvalClass(status: AiApprovalStatus): string {
  return `ai-terminal-badge ai-terminal-badge-${status}`
}

function riskClass(risk: AiRisk): string {
  return `ai-terminal-badge ai-terminal-badge-${risk}`
}

export default function AiTerminalPanel() {
  const { i18n } = useTranslation()
  const language = i18n.language || 'en'
  const tx = (key: keyof typeof AI_PANEL_TEXT) => aiText(AI_PANEL_TEXT[key], language)

  const [snapshot, setSnapshot] = useState<AiTerminalSnapshot>(emptyAiTerminalSnapshot)
  const [activePage, setActivePage] = useState<'mcp' | 'ops'>('mcp')
  const [servers, setServers] = useState<AiServerOption[]>([])
  const [authorizations, setAuthorizations] = useState<AiAuthorization[]>([])
  const [loading, setLoading] = useState(true)
  const [selectedTokenId, setSelectedTokenId] = useState('')
  const [selectedServerId, setSelectedServerId] = useState('')
  const [selectedTools, setSelectedTools] = useState<AiToolId[]>(['ssh_list_servers', 'ssh_get_status'])
  const [policy, setPolicy] = useState<AiCommandPolicy>('approval-required')
  const [requireApproval, setRequireApproval] = useState(true)
  const [expiry, setExpiry] = useState<ExpiryChoice>('24h')
  const [formError, setFormError] = useState('')
  const [dirty, setDirty] = useState(false)
  const [saving, setSaving] = useState(false)
  const [saveMessage, setSaveMessage] = useState('')
  const [copyMessage, setCopyMessage] = useState('')
  const [tokenName, setTokenName] = useState('Codex')
  const [tokenBusy, setTokenBusy] = useState(false)
  const [tokenError, setTokenError] = useState('')
  const [newToken, setNewToken] = useState<{ token: string; prefix: string; endpoint: string } | null>(null)
  const [confirmingApprovalId, setConfirmingApprovalId] = useState<string | null>(null)
  const [expandedExecutions, setExpandedExecutions] = useState<Set<string>>(() => new Set())
  const [executionDetails, setExecutionDetails] = useState<Map<string, ExecutionDetailState>>(() => new Map())
  const detailCache = useRef(new Map<string, AiExecutionDetail>())
  const detailRequests = useRef(new Set<string>())
  const desktopRuntime = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window

  const load = useCallback(async (resetDraft = true) => {
    setLoading(true)
    try {
      const [nextSnapshot, rawServers, savedAuthorizations] = await Promise.all([
        fetchAiTerminalSnapshot(invoke),
        invoke<unknown>('config_list').catch(() => []),
        fetchAiAuthorizations(invoke).catch(() => []),
      ])
      const nextServers = normalizeAiServerOptions(rawServers)
      setSnapshot(nextSnapshot)
      setServers(nextServers)
      if (resetDraft) {
        setAuthorizations(savedAuthorizations)
        setDirty(false)
      }
      setSelectedServerId(previous => previous || nextServers[0]?.id || '')
      const activeTokens = nextSnapshot.tokens.filter(token => !token.revokedAt && (!token.expiresAt || new Date(token.expiresAt).getTime() > Date.now()))
      setSelectedTokenId(previous => activeTokens.some(token => token.id === previous) ? previous : activeTokens[0]?.id || '')
    } finally {
      setLoading(false)
    }
  }, [])

  useEffect(() => { void load() }, [load])

  const loadExecutionDetail = async (id: string) => {
    if (detailCache.current.has(id) || detailRequests.current.has(id)) return
    detailRequests.current.add(id)
    setExecutionDetails(previous => new Map(previous).set(id, { status: 'loading' }))
    try {
      const detail = await fetchAiExecutionDetail(invoke, id)
      detailCache.current.set(id, detail)
      setExecutionDetails(previous => new Map(previous).set(id, { status: 'ready', detail }))
    } catch (error) {
      const message = redactSensitiveText(error instanceof Error ? error.message : String(error))
      setExecutionDetails(previous => new Map(previous).set(id, { status: 'error', error: message }))
    } finally {
      detailRequests.current.delete(id)
    }
  }

  const toggleExecutionDetails = (execution: AiExecutionRecord) => {
    const expanded = expandedExecutions.has(execution.id)
    setExpandedExecutions(previous => {
      const next = new Set(previous)
      if (expanded) next.delete(execution.id)
      else next.add(execution.id)
      return next
    })
    if (!expanded && execution.hasDetails) void loadExecutionDetail(execution.id)
  }

  const selectedServer = servers.find(server => server.id === selectedServerId) || null
  const tokenActive = (token: AiTokenSummary) => !token.revokedAt && (!token.expiresAt || new Date(token.expiresAt).getTime() > Date.now())
  const activeTokens = snapshot.tokens.filter(tokenActive)
  const selectedToken = activeTokens.find(token => token.id === selectedTokenId) || null
  const pageOrigin = typeof window !== 'undefined' ? window.location.origin : ''
  const connectionInfo = buildMcpConnectionText(snapshot.endpoint, pageOrigin, language)
  const firstAvailableConfig = snapshot.clients.find(client => client.config)?.config || connectionInfo

  const toggleTool = (toolId: AiToolId) => {
    setSelectedTools(previous => previous.includes(toolId)
      ? previous.filter(id => id !== toolId)
      : [...previous, toolId])
    setFormError('')
  }

  const addAuthorization = () => {
    if (!selectedServer) {
      setFormError(tx('noServers'))
      return
    }
    if (!selectedToken) {
      setFormError(tx('noTokens'))
      return
    }
    if (selectedTools.length === 0) {
      setFormError(tx('noToolsSelected'))
      return
    }
    const next: AiAuthorization = {
      tokenId: selectedToken.id,
      serverId: selectedServer.id,
      serverName: selectedServer.name,
      host: selectedServer.host,
      username: selectedServer.username,
      tools: [...selectedTools],
      commandPolicy: policy,
      requireApproval: policy === 'approval-required' ? true : requireApproval,
      expiresAt: expiryToIso(expiry),
    }
    setAuthorizations(previous => [
      ...previous.filter(item => !(item.tokenId === next.tokenId && item.serverId === next.serverId)),
      next,
    ])
    setDirty(true)
    setSaveMessage('')
    setFormError('')
  }

  const removeAuthorization = (tokenId: string, serverId: string) => {
    setAuthorizations(previous => previous.filter(item => !(item.tokenId === tokenId && item.serverId === serverId)))
    setDirty(true)
    setSaveMessage('')
  }

  const saveAuthorizations = async () => {
    setSaving(true)
    setSaveMessage('')
    try {
      await persistAiAuthorizations(invoke, authorizations)
      setDirty(false)
      setSaveMessage(tx('saved'))
    } catch (error) {
      setSaveMessage(`${tx('saveFailed')}: ${String(error)}`)
    } finally {
      setSaving(false)
    }
  }

  const createToken = async () => {
    if (!tokenName.trim() || tokenBusy) return
    setTokenBusy(true)
    setTokenError('')
    try {
      const reply = await invoke<{ token: string; prefix: string; endpoint: string }>('ai_terminal_create_token', { name: tokenName.trim() })
      setNewToken(reply)
      setTokenName('Codex')
      await load(false)
    } catch (error) {
      setTokenError(String(error))
    } finally {
      setTokenBusy(false)
    }
  }

  const revokeToken = async (token: AiTokenSummary) => {
    setTokenBusy(true)
    setTokenError('')
    try {
      await invoke('ai_terminal_revoke_token', { id: token.id })
      await load(false)
    } catch (error) {
      setTokenError(String(error))
    } finally {
      setTokenBusy(false)
    }
  }

  const decideApproval = async (id: string, approve: boolean, requireSecondClick = false) => {
    if (approve && requireSecondClick && confirmingApprovalId !== id) {
      setConfirmingApprovalId(id)
      return
    }
    setConfirmingApprovalId(null)
    setTokenBusy(true)
    setTokenError('')
    try {
      await invoke(approve ? 'ai_terminal_approve' : 'ai_terminal_deny', { id })
      await load(false)
    } catch (error) {
      setTokenError(String(error))
    } finally {
      setTokenBusy(false)
    }
  }

  const copyText = async (value: string | null) => {
    if (!value) return
    try {
      if (!navigator.clipboard?.writeText) throw new Error('clipboard unavailable')
      await navigator.clipboard.writeText(value)
      setCopyMessage(tx('copied'))
    } catch {
      setCopyMessage(tx('copyFailed'))
    }
  }

  const copyClientConfig = (client: AiClientGuide) => {
    void copyText(client.config || buildMcpConnectionText(snapshot.endpoint, pageOrigin, language, client.name))
  }

  const stateLabel = (state: AiServiceState) => {
    switch (state) {
      case 'running': return tx('running')
      case 'stopped': return tx('stopped')
      case 'error': return tx('error')
      default: return tx('notConfigured')
    }
  }

  const policyLabel = (value: AiCommandPolicy) => {
    switch (value) {
      case 'read-only': return tx('policyReadOnly')
      case 'allowlist': return tx('policyAllowlist')
      default: return tx('policyApproval')
    }
  }

  const riskLabel = (risk: AiRisk) => {
    switch (risk) {
      case 'read': return tx('riskRead')
      case 'write': return tx('riskWrite')
      default: return tx('riskDangerous')
    }
  }

  const executionApprovalLabel = (status: AiApprovalStatus) => {
    switch (status) {
      case 'approved': return tx('approvalApproved')
      case 'denied': return tx('approvalDenied')
      case 'pending': return tx('approvalPending')
      default: return tx('approvalNotRequired')
    }
  }

  const executionStatusLabel = (status: AiExecutionRecord['status']) => {
    switch (status) {
      case 'success': return tx('executionSuccess')
      case 'failed': return tx('executionFailed')
      case 'denied': return tx('executionDenied')
      default: return tx('executionPending')
    }
  }

  const renderExecutionResult = (execution: AiExecutionRecord) => {
    const expanded = expandedExecutions.has(execution.id)
    const state = executionDetails.get(execution.id)
    const detail = execution.legacyDetail || (state?.status === 'ready' ? state.detail : null)
    const regionId = `ai-execution-detail-${encodeURIComponent(execution.id)}`
    return (
      <>
        <div style={{ whiteSpace: 'pre-wrap', overflowWrap: 'anywhere' }}>{execution.result}</div>
        <div className="ai-terminal-muted">{tx('exitCode')}: {execution.exitCode ?? tx('unknownExit')}</div>
        {execution.truncated && <div className="ai-terminal-error">{tx('outputTruncated')} · {tx('discardedOutput')}</div>}
        {(execution.hasDetails || execution.legacyDetail) && (
          <button className="btn-secondary" aria-expanded={expanded} aria-controls={regionId} onClick={() => toggleExecutionDetails(execution)}>
            {tx(expanded ? 'hideDetails' : 'showDetails')}
          </button>
        )}
        {expanded && (
          <div id={regionId} role="region" aria-label={tx('executionDetails')} aria-busy={state?.status === 'loading'}>
            {state?.status === 'loading' && <div className="ai-terminal-muted" role="status">{tx('detailsLoading')}</div>}
            {state?.status === 'error' && (
              <div role="alert">
                <div className="ai-terminal-error">{tx('detailsFailed')}: {state.error}</div>
                <button className="btn-secondary" onClick={() => void loadExecutionDetail(execution.id)}>{tx('retryDetails')}</button>
              </div>
            )}
            {detail && (
              <>
                <div className="ai-terminal-muted">{tx('exitCode')}: {detail.exitCode ?? tx('unknownExit')}</div>
                {(detail.truncated || detail.stdoutTruncated || detail.stderrTruncated) && (
                  <div className="ai-terminal-error">{tx('outputTruncated')} · {tx('discardedOutput')}</div>
                )}
                {([
                  { label: 'stdout', text: detail.stdout || tx('noOutput'), truncated: detail.stdoutTruncated },
                  { label: 'stderr', text: detail.stderr, truncated: detail.stderrTruncated },
                  { label: 'executionError', text: detail.error, truncated: false },
                ] as const).map(channel => channel.text && (
                  <div key={channel.label}>
                    <strong className={channel.label === 'stdout' ? 'ai-terminal-muted' : 'ai-terminal-error'}>{tx(channel.label)}</strong>
                    {channel.truncated && <div className="ai-terminal-error">{tx(channel.label === 'stdout' ? 'stdoutTruncated' : 'stderrTruncated')}</div>}
                    <pre className="ai-terminal-code" style={{ whiteSpace: 'pre-wrap', overflowWrap: 'anywhere', maxHeight: 320, overflow: 'auto' }}>{channel.text}</pre>
                  </div>
                ))}
              </>
            )}
          </div>
        )}
      </>
    )
  }

  return (
    <div className="ai-terminal">
      <div className="ai-terminal-header">
        <div>
          <h2>{tx('title')}</h2>
          <p>{tx('subtitle')}</p>
        </div>
        <button className="sp-refresh-btn" onClick={() => void load()} disabled={loading}>
          {tx('refresh')}
        </button>
      </div>

      <nav className="ops-tabs" aria-label={language.startsWith('zh') ? 'AI 终端子页面' : 'AI terminal pages'}>
        <button className={activePage === 'mcp' ? 'active' : ''} aria-pressed={activePage === 'mcp'} onClick={() => setActivePage('mcp')}>MCP / {language.startsWith('zh') ? '连接与授权' : 'Connections & access'}</button>
        <button className={activePage === 'ops' ? 'active' : ''} aria-pressed={activePage === 'ops'} onClick={() => setActivePage('ops')}>{language.startsWith('zh') ? '审批式运维' : 'Approved operations'}</button>
      </nav>
      {activePage === 'ops' ? <OpsManagementPanel servers={servers} tokens={snapshot.tokens} language={language} desktopRuntime={desktopRuntime} /> : <>
      <div className="ai-terminal-phase" role="status">
        <span className="ai-terminal-phase-icon">🤖</span>
        <span>{tx('phaseNotice')}</span>
      </div>

      {loading ? (
        <div className="sp-loading">{tx('loading')}</div>
      ) : (
        <>
          <section className="ai-terminal-section">
            <div className="ai-terminal-section-head">
              <h3>{tx('serviceStatus')}</h3>
              <div className="ai-terminal-actions">
                <button className="btn-secondary" onClick={() => void copyText(firstAvailableConfig)} disabled={!firstAvailableConfig} title={!firstAvailableConfig ? tx('copyUnavailable') : undefined}>
                  {tx('copyConfig')}
                </button>
                {copyMessage && <span className="ai-terminal-muted">{copyMessage}</span>}
              </div>
            </div>
            <div className="ai-terminal-status-grid">
              <div className="ai-terminal-card">
                <span className="ai-terminal-label">{tx('serviceState')}</span>
                <span className={serviceStateClass(snapshot.state)}>{stateLabel(snapshot.state)}</span>
                {snapshot.startedAt && <span className="ai-terminal-muted">{formatAiDateTime(snapshot.startedAt)}</span>}
              </div>
              <div className="ai-terminal-card">
                <span className="ai-terminal-label">{tx('endpoint')}</span>
                <code className="ai-terminal-value">{snapshot.endpoint || tx('notAvailable')}</code>
              </div>
              <div className="ai-terminal-card">
                <span className="ai-terminal-label">{tx('connectedClients')}</span>
                <span className="ai-terminal-value">{snapshot.connectedClients === null ? tx('notAvailable') : String(snapshot.connectedClients)}</span>
              </div>
              <div className="ai-terminal-card">
                <span className="ai-terminal-label">{tx('lastConnection')}</span>
                <span className="ai-terminal-value">{formatAiDateTime(snapshot.lastConnectionAt)}</span>
              </div>
            </div>
          </section>

          <section className="ai-terminal-section">
            <h3>{tx('tokens')}</h3>
            {desktopRuntime ? (
              <div className="ai-terminal-empty">{tx('webOnly')}</div>
            ) : (
            <div className="ai-terminal-card">
              <p className="ai-terminal-hint">{tx('tokenHint')}</p>
              <div className="ai-terminal-token-create">
                <label className="ai-terminal-field">
                  <span>{tx('tokenName')}</span>
                  <input
                    className="ai-terminal-input"
                    value={tokenName}
                    onChange={event => setTokenName(event.target.value)}
                    maxLength={64}
                  />
                </label>
                <button className="btn-primary" onClick={() => void createToken()} disabled={tokenBusy || !tokenName.trim()}>
                  {tx('createToken')}
                </button>
              </div>
              {tokenError && <span className="ai-terminal-error">{tokenError}</span>}
              {newToken && (
                <div className="ai-terminal-new-token">
                  <strong>{tx('tokenCreated')}</strong>
                  <code className="ai-terminal-token-value">{newToken.token}</code>
                  <div className="ai-terminal-actions">
                    <button className="btn-secondary" onClick={() => void copyText(newToken.token)}>{tx('copyConfig')}</button>
                    <span className="ai-terminal-muted">{newToken.endpoint}</span>
                  </div>
                  <span className="ai-terminal-error">{tx('tokenOnce')}</span>
                </div>
              )}
            </div>
            )}
            {snapshot.tokens.length === 0 ? (
              <div className="ai-terminal-empty">{tx('noTokens')}</div>
            ) : (
              <div className="table-wrapper">
                <table className="data-table">
                  <thead>
                    <tr>
                      <th>{tx('tokenName')}</th>
                      <th>{tx('tokenPrefix')}</th>
                      <th>{tx('tokenCreatedAt')}</th>
                      <th>{tx('tokenExpires')}</th>
                      <th>{tx('tokenLastUsed')}</th>
                      <th>{tx('statusColumn')}</th>
                      <th>{tx('actionsColumn')}</th>
                    </tr>
                  </thead>
                  <tbody>
                    {snapshot.tokens.map(token => (
                      <tr key={token.id}>
                        <td><strong>{token.name}</strong></td>
                        <td><code className="ai-terminal-code">{token.prefix}</code></td>
                        <td>{formatAiDateTime(token.createdAt)}</td>
                        <td>{formatAiDateTime(token.expiresAt)}</td>
                        <td>{formatAiDateTime(token.lastUsedAt)}</td>
                        <td>
                          <span className={`ai-terminal-badge ${!tokenActive(token) ? 'ai-terminal-badge-denied' : 'ai-terminal-badge-running'}`}>
                            {token.revokedAt ? tx('tokenRevoked') : tokenActive(token) ? tx('tokenActive') : tx('tokenExpired')}
                          </span>
                        </td>
                        <td>
                          <button className="btn-secondary" onClick={() => void revokeToken(token)} disabled={tokenBusy || Boolean(token.revokedAt)}>
                            {tx('revokeToken')}
                          </button>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </section>

          <section className="ai-terminal-section">
            <h3>{tx('approvalQueue')}</h3>
            <p className="ai-terminal-hint">{tx('approvalHint')}</p>
            {snapshot.approvals.length === 0 ? (
              <div className="ai-terminal-empty">{tx('noApprovals')}</div>
            ) : (
              <div className="ai-terminal-approval-list">
                {snapshot.approvals.map(approval => (
                  <article className="ai-terminal-card" key={approval.id}>
                    <div className="ai-terminal-card-head">
                      <strong>{approval.tool}</strong>
                      <span className="ai-terminal-badge ai-terminal-badge-pending">{tx('approvalPending')}</span>
                    </div>
                    <p className="ai-terminal-muted">{approval.tokenName || approval.tokenId} · {approval.serverId}</p>
                    <code className="ai-terminal-code">{approval.command}</code>
                    <div className="ai-terminal-params">
                      {tx('approvalRequested')}: {formatAiDateTime(approval.createdAt)} · {tx('approvalExpires')}: {formatAiDateTime(approval.expiresAt)}
                    </div>
                    <div className="ai-terminal-form-footer">
                      <button
                        className="btn-primary"
                        onClick={() => void decideApproval(approval.id, true, approval.tool === 'docker_restart')}
                        disabled={tokenBusy}
                      >
                        {approval.tool === 'docker_restart' && confirmingApprovalId === approval.id ? tx('confirmRestart') : tx('approve')}
                      </button>
                      <button className="btn-secondary" onClick={() => void decideApproval(approval.id, false)} disabled={tokenBusy}>{tx('deny')}</button>
                    </div>
                  </article>
                ))}
              </div>
            )}
          </section>

          <section className="ai-terminal-section">
            <h3>{tx('clientConnection')}</h3>
            <div className="ai-terminal-client-grid">
              {snapshot.clients.map(client => (
                <article className="ai-terminal-card" key={client.id}>
                  <div className="ai-terminal-card-head">
                    <strong>{client.name}</strong>
                    <code className="ai-terminal-code">{client.id}</code>
                  </div>
                  <p className="ai-terminal-muted">{aiText(client.description, language)}</p>
                  <div className="ai-terminal-config">
                    {client.config ? tx('configHidden') : tx('configPending')}
                  </div>
                  <button className="btn-secondary" onClick={() => copyClientConfig(client)} disabled={!(client.config || connectionInfo)} title={!(client.config || connectionInfo) ? tx('copyUnavailable') : undefined}>
                    {tx('copyConfig')}
                  </button>
                </article>
              ))}
            </div>
          </section>

          <section className="ai-terminal-section">
            <h3>{tx('sshAuthorization')}</h3>
            <p className="ai-terminal-hint">{tx('authorizationHint')}</p>
            {servers.length === 0 ? (
              <div className="ai-terminal-empty">{tx('noServers')}</div>
            ) : activeTokens.length === 0 ? (
              <div className="ai-terminal-empty">{tx('noTokens')}</div>
            ) : (
              <div className="ai-terminal-card">
                <div className="ai-terminal-form-grid">
                  <label className="ai-terminal-field">
                    <span>{tx('authorizationToken')}</span>
                    <select value={selectedTokenId} onChange={event => setSelectedTokenId(event.target.value)}>
                      {activeTokens.map(token => (
                        <option key={token.id} value={token.id}>{token.name} ({token.prefix})</option>
                      ))}
                    </select>
                  </label>
                  <label className="ai-terminal-field">
                    <span>{tx('selectServer')}</span>
                    <select value={selectedServerId} onChange={event => setSelectedServerId(event.target.value)}>
                      {servers.map(server => (
                        <option key={server.id} value={server.id}>
                          {server.name} ({server.username ? `${server.username}@` : ''}{server.host}:{server.port})
                        </option>
                      ))}
                    </select>
                  </label>
                  <label className="ai-terminal-field">
                    <span>{tx('commandPolicy')}</span>
                    <select value={policy} onChange={event => setPolicy(event.target.value as AiCommandPolicy)}>
                      <option value="read-only">{tx('policyReadOnly')}</option>
                      <option value="allowlist">{tx('policyAllowlist')}</option>
                      <option value="approval-required">{tx('policyApproval')}</option>
                    </select>
                  </label>
                  <label className="ai-terminal-field">
                    <span>{tx('expiry')}</span>
                    <select value={expiry} onChange={event => setExpiry(event.target.value as ExpiryChoice)}>
                      <option value="1h">{tx('expiry1h')}</option>
                      <option value="24h">{tx('expiry24h')}</option>
                      <option value="7d">{tx('expiry7d')}</option>
                      <option value="30d">{tx('expiry30d')}</option>
                      <option value="never">{tx('expiryNever')}</option>
                    </select>
                  </label>
                </div>
                <div className="ai-terminal-field ai-terminal-field-wide">
                  <span>{tx('selectTools')}</span>
                  <div className="ai-terminal-check-grid">
                    {AI_TOOL_DEFINITIONS.map(tool => (
                      <label className="ai-terminal-check" key={tool.id}>
                        <input
                          type="checkbox"
                          checked={selectedTools.includes(tool.id)}
                          onChange={() => toggleTool(tool.id)}
                        />
                        <span>{aiText(tool.name, language)}</span>
                      </label>
                    ))}
                  </div>
                </div>
                <label className="ai-terminal-check ai-terminal-approval-toggle">
                  <input
                    type="checkbox"
                    checked={policy === 'approval-required' || requireApproval}
                    disabled={policy === 'approval-required'}
                    onChange={event => setRequireApproval(event.target.checked)}
                  />
                  <span>{tx('requireApproval')}</span>
                </label>
                <div className="ai-terminal-form-footer">
                  <button className="btn-primary" onClick={addAuthorization}>{tx('addAuthorization')}</button>
                  {formError && <span className="ai-terminal-error">{formError}</span>}
                </div>
              </div>
            )}

            {authorizations.length === 0 ? (
              <div className="ai-terminal-empty">{tx('noAuthorizations')}</div>
            ) : (
              <>
                <div className="table-wrapper">
                  <table className="data-table">
                    <thead>
                      <tr>
                        <th>{tx('authorizationToken')}</th>
                        <th>{tx('serverColumn')}</th>
                        <th>{tx('toolsColumn')}</th>
                        <th>{tx('policyColumn')}</th>
                        <th>{tx('approvalColumn')}</th>
                        <th>{tx('expiryColumn')}</th>
                        <th>{tx('actionsColumn')}</th>
                      </tr>
                    </thead>
                    <tbody>
                      {authorizations.map(authorization => (
                        <tr key={`${authorization.tokenId}:${authorization.serverId}`}>
                          <td>{snapshot.tokens.find(token => token.id === authorization.tokenId)?.name || authorization.tokenId}</td>
                          <td>
                            <strong>{authorization.serverName}</strong>
                            <div className="ai-terminal-muted">{authorization.username ? `${authorization.username}@` : ''}{authorization.host}</div>
                          </td>
                          <td>{authorization.tools.map(toolId => AI_TOOL_DEFINITIONS.find(tool => tool.id === toolId) ? aiText(AI_TOOL_DEFINITIONS.find(tool => tool.id === toolId)!.name, language) : toolId).join(', ')}</td>
                          <td>{policyLabel(authorization.commandPolicy)}</td>
                          <td>{authorization.requireApproval ? tx('approvalRequired') : tx('approvalNotRequired')}</td>
                          <td>{authorization.expiresAt ? formatAiDateTime(authorization.expiresAt) : tx('neverExpires')}</td>
                          <td>
                            <button className="btn-secondary" onClick={() => removeAuthorization(authorization.tokenId, authorization.serverId)}>{tx('remove')}</button>
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              </>
            )}
            {(dirty || saveMessage) && (
              <div className="ai-terminal-form-footer">
                <button className="btn-primary" onClick={() => void saveAuthorizations()} disabled={!dirty || saving}>
                  {tx('saveAuthorizations')}
                </button>
                {saveMessage && <span className={saveMessage.startsWith(tx('saveFailed')) ? 'ai-terminal-error' : 'ai-terminal-muted'}>{saveMessage}</span>}
              </div>
            )}
          </section>

          <section className="ai-terminal-section">
            <h3>{tx('toolsAvailable')}</h3>
            <div className="ai-terminal-tool-grid">
              {AI_TOOL_DEFINITIONS.map(tool => (
                <article className="ai-terminal-card" key={tool.id}>
                  <div className="ai-terminal-card-head">
                    <strong>{aiText(tool.name, language)}</strong>
                    <code className="ai-terminal-code">{tool.id}</code>
                  </div>
                  <p className="ai-terminal-muted">{aiText(tool.description, language)}</p>
                  <div className="ai-terminal-tags">
                    <span className={riskClass(tool.risk)}>{riskLabel(tool.risk)}</span>
                    <span className="ai-terminal-badge ai-terminal-badge-muted">
                      {tool.requiresApproval ? tx('approvalRequired') : tx('approvalNotRequired')}
                    </span>
                  </div>
                  <div className="ai-terminal-params">
                    <span>{tx('toolParameters')}:</span>{' '}
                    {tool.parameters.length > 0 ? tool.parameters.join(', ') : tx('noParameters')}
                  </div>
                </article>
              ))}
            </div>
          </section>

          <section className="ai-terminal-section">
            <h3>{tx('executionRecords')}</h3>
            {snapshot.executions.length === 0 ? (
              <div className="ai-terminal-empty">{tx('noExecutions')}</div>
            ) : (
              <div className="table-wrapper">
                <table className="data-table">
                  <thead>
                    <tr>
                      <th>{tx('clientColumn')}</th>
                      <th>{tx('serverColumn')}</th>
                      <th>{tx('toolColumn')}</th>
                      <th>{tx('commandColumn')}</th>
                      <th>{tx('timeColumn')}</th>
                      <th>{tx('resultColumn')}</th>
                      <th>{tx('statusColumn')}</th>
                      <th>{tx('approvalColumnShort')}</th>
                    </tr>
                  </thead>
                  <tbody>
                    {snapshot.executions.map(execution => (
                      <tr key={execution.id}>
                        <td>{execution.client}</td>
                        <td>{execution.server}</td>
                        <td><code className="ai-terminal-code">{execution.tool}</code></td>
                        <td><code className="ai-terminal-code">{execution.command}</code></td>
                        <td>{formatAiDateTime(execution.executedAt)}</td>
                        <td>{renderExecutionResult(execution)}</td>
                        <td><span className={statusClass(execution.status)}>{executionStatusLabel(execution.status)}</span></td>
                        <td><span className={approvalClass(execution.approval)}>{executionApprovalLabel(execution.approval)}</span></td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </section>
        </>
      )}
      </>}
    </div>
  )
}
