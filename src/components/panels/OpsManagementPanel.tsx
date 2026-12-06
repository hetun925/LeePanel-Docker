import { useCallback, useEffect, useRef, useState } from 'react'
import { invoke } from '../../sudoPrompt'
import { type AiServerOption, type AiTokenSummary } from '../../lib/aiTerminal'
import {
  OPS_TOOLS, fetchOpsOverview, fetchOpsPlan, grantInput, isPendingPlan, operationLabels, opsTime, parseOpsOverview,
  safeOpsText, statusLabels, type OpsGrantInput, type OpsOverview, type OpsPlan, type OpsRisk,
} from '../../lib/ops'
import './OpsManagementPanel.css'

interface Props { servers: AiServerOption[]; tokens: AiTokenSummary[]; language: string; desktopRuntime?: boolean }
type View = 'overview' | 'capabilities' | 'grants' | 'plans'

export default function OpsManagementPanel({ servers, tokens, language, desktopRuntime = false }: Props) {
  const zh = language.toLowerCase().startsWith('zh')
  const t = (cn: string, en: string) => zh ? cn : en
  const label = (operation: string) => operationLabels[operation]?.[zh ? 0 : 1] || operation
  const status = (plan: OpsPlan) => statusLabels[plan.status]?.[zh ? 0 : 1] || plan.status
  const [view, setView] = useState<View>('overview')
  const [data, setData] = useState<OpsOverview | null>(null)
  const [loading, setLoading] = useState(!desktopRuntime)
  const [error, setError] = useState('')
  const [notice, setNotice] = useState('')
  const [busy, setBusy] = useState(false)
  const mutation = useRef(false)
  const mounted = useRef(true)
  const refreshInFlight = useRef(false)
  const [serverId, setServerId] = useState(servers[0]?.id || '')
  const [tokenId, setTokenId] = useState('')
  const [capabilities, setCapabilities] = useState<Record<string, unknown> | null>(null)
  const [capServer, setCapServer] = useState('')
  const [checking, setChecking] = useState(false)
  const capabilityRequest = useRef(0)
  const [allowPlan, setAllowPlan] = useState(false)
  const [tools, setTools] = useState<string[]>(['ops_capabilities', 'ops_plan_status'])
  const [operations, setOperations] = useState<string[]>([])
  const [riskCeiling, setRiskCeiling] = useState<OpsRisk>('medium')
  const [hours, setHours] = useState(24)
  const [draftRevision, setDraftRevision] = useState<number | null>(null)
  const [detail, setDetail] = useState<OpsPlan | null>(null)
  const [detailLoading, setDetailLoading] = useState(false)
  const [detailCurrent, setDetailCurrent] = useState(false)
  const [confirmation, setConfirmation] = useState('')
  const [showHistory, setShowHistory] = useState(false)
  const activeTokens = tokens.filter(token => !token.revokedAt && (!token.expiresAt || Date.parse(token.expiresAt) > Date.now()))

  const refresh = useCallback(async (quiet = false) => {
    if (desktopRuntime || refreshInFlight.current) return
    refreshInFlight.current = true
    if (!quiet) setLoading(true)
    try {
      const next = await fetchOpsOverview(invoke)
      if (mounted.current) { setData(next); if (!quiet) setError('') }
    } catch (err) {
      if (mounted.current) setError(safeOpsText(err instanceof Error ? err.message : String(err)))
    } finally {
      refreshInFlight.current = false
      if (mounted.current) setLoading(false)
    }
  }, [desktopRuntime])

  useEffect(() => {
    mounted.current = true
    void refresh()
    const interval = window.setInterval(() => { if (!mutation.current) void refresh(true) }, 5000)
    return () => { mounted.current = false; window.clearInterval(interval) }
  }, [refresh])
  useEffect(() => {
    if (!serverId && servers[0]) setServerId(servers[0].id)
    if (!activeTokens.some(token => token.id === tokenId)) setTokenId(activeTokens[0]?.id || '')
  }, [servers, tokens, serverId, tokenId])
  const detailId = detail?.id
  useEffect(() => {
    if (!detailId || !data) return
    let active = true
    // Overview deliberately omits outputs and prechecks. Refresh the selected
    // plan through its detail endpoint instead of replacing it with a summary.
    void fetchOpsPlan(invoke, detailId).then(next => {
      if (active) { setDetail(next); setDetailCurrent(true) }
    }).catch(err => {
      if (active) { setDetailCurrent(false); setError(safeOpsText(err instanceof Error ? err.message : String(err))) }
    })
    return () => { active = false }
  }, [data, detailId])

  const runMutation = async (action: () => Promise<unknown>, success: string) => {
    if (mutation.current) return
    mutation.current = true
    setBusy(true); setError(''); setNotice('')
    try {
      await action()
      if (mounted.current) setNotice(success)
      await refresh(true)
    } catch (err) {
      if (mounted.current) setError(safeOpsText(err instanceof Error ? err.message : String(err)))
    } finally {
      mutation.current = false
      if (mounted.current) setBusy(false)
    }
  }

  const openPlan = async (planId: string) => {
    if (detailLoading) return
    setDetailLoading(true); setError(''); setConfirmation(''); setDetail(null); setDetailCurrent(false)
    try {
      const next = await fetchOpsPlan(invoke, planId)
      if (mounted.current) { setDetail(next); setDetailCurrent(true) }
    } catch (err) {
      if (mounted.current) setError(safeOpsText(err instanceof Error ? err.message : String(err)))
    } finally { if (mounted.current) setDetailLoading(false) }
  }

  const decide = (approve: boolean) => {
    if (!detail || !detailCurrent || !isPendingPlan(detail) || (approve && !data?.enabled)) return
    const plan = detail
    if (approve && plan.risk === 'high' && confirmation !== plan.serverId) return
    void runMutation(async () => {
      await invoke('ops_plan_decide', { planId: plan.id, hash: plan.hash, approve,
        ...(approve && plan.risk === 'high' ? { confirmTarget: confirmation } : {}) })
      const next = await fetchOpsPlan(invoke, plan.id)
      if (mounted.current) { setDetail(next); setConfirmation('') }
    }, approve ? t('计划已批准，结果将在执行记录中更新。', 'Plan approved. Execution history will show the result.') : t('已拒绝该计划。', 'Plan rejected.'))
  }

  const cancel = (plan: OpsPlan) => {
    void runMutation(async () => {
      await invoke('ops_plan_cancel', { planId: plan.id })
      if (detail?.id === plan.id) setDetail(await fetchOpsPlan(invoke, plan.id))
    }, t('计划已取消。', 'Plan canceled.'))
  }

  const saveGrant = () => {
    if (!data || !serverId || !tokenId || !tools.length || (allowPlan && (!operations.length || !tools.includes('ops_plan')))) {
      setError(t('请选择服务器、Token 和工具；允许计划时还需选择操作及 ops_plan 工具。', 'Select a server, token and tools; planning also requires operations and the ops_plan tool.'))
      return
    }
    const next: OpsGrantInput = { tokenId, serverId, tools, operations: allowPlan ? operations : [], riskCeiling,
      expiresAt: Math.floor(Date.now() / 1000) + hours * 3600, allowPlan }
    const grants = [...data.grants.filter(grant => grant.tokenId !== tokenId || grant.serverId !== serverId).map(grantInput), next]
    void runMutation(async () => { setData(parseOpsOverview(await invoke('ops_grants_set', { grants, expectedRevision: draftRevision ?? data.grantsRevision }))); setDraftRevision(null) },
      t('授权已保存。受影响的未执行计划已失效。', 'Grant saved. Affected unexecuted plans have been invalidated.'))
  }

  const checkCapabilities = async () => {
    if (!serverId || checking) return
    const target = serverId
    const request = ++capabilityRequest.current
    setChecking(true); setError(''); setCapabilities(null); setCapServer(target)
    try {
      const result = await invoke<unknown>('ops_capabilities_get', { serverId: target })
      if (!result || typeof result !== 'object' || Array.isArray(result) || (result as Record<string, unknown>).serverId !== target) throw new Error('Capability response does not match the requested server')
      if (mounted.current && capabilityRequest.current === request) setCapabilities(result as Record<string, unknown>)
    } catch (err) { if (mounted.current && capabilityRequest.current === request) setError(safeOpsText(err instanceof Error ? err.message : String(err))) }
    finally { if (mounted.current && capabilityRequest.current === request) setChecking(false) }
  }

  if (desktopRuntime) return <div className="ai-terminal-empty" role="status">{t('审批式运维仅支持 Web/Docker 版，请打开已部署的 LeePanel Web。', 'Approved operations are available in Web/Docker. Open your deployed LeePanel Web instance.')}</div>

  const pending = data?.plans.filter(plan => plan.status === 'pending_approval') || []
  const history = data?.plans.filter(plan => plan.status !== 'pending_approval') || []
  const target = detail ? `${String(detail.identity.username || '')}@${String(detail.identity.host || detail.serverName)}:${String(detail.identity.port || '')}` : ''
  const toggleItem = (items: string[], value: string) => items.includes(value) ? items.filter(item => item !== value) : [...items, value]
  const serverName = (id: string) => safeOpsText(servers.find(server => server.id === id)?.name || id)
  const tokenName = (id: string) => safeOpsText(tokens.find(token => token.id === id)?.name || id)
  const detectedSystem = capabilities?.system && typeof capabilities.system === 'object' ? capabilities.system as Record<string, unknown> : {}
  const detectedFirewall = capabilities?.firewall && typeof capabilities.firewall === 'object' ? capabilities.firewall as Record<string, unknown> : {}
  const capabilityRows: Array<[string, unknown]> = capabilities ? [
    [t('系统 / 版本', 'System / version'), [detectedSystem.id, detectedSystem.version].filter(Boolean).join(' ') || null],
    [t('CPU 架构', 'CPU architecture'), detectedSystem.architecture], [t('软件包管理器', 'Package manager'), capabilities.packageManager],
    ['Docker', typeof capabilities.dockerInstalled === 'boolean' ? (capabilities.dockerInstalled ? capabilities.dockerVersion || null : t('未安装', 'Not installed')) : null],
    ['Compose', capabilities.composeVersion || null], ['systemd', typeof capabilities.systemd === 'boolean' ? (capabilities.systemd ? t('已检测到', 'Detected') : t('未检测到', 'Not detected')) : null],
    [t('SSH 用户 / 端口', 'SSH user / port'), `${String(capabilities.username || '—')} / ${String(capabilities.sshPort || '—')}`],
    [t('非交互 sudo 权限', 'Non-interactive sudo'), typeof capabilities.sudoNonInteractive === 'boolean' ? (capabilities.sudoNonInteractive ? t('可用', 'Available') : t('不可用', 'Unavailable')) : null],
    [t('防火墙', 'Firewall'), detectedFirewall.summary || null],
    [t('实机验证状态', 'System validation'), t('未验证；只读检测结果', 'Unverified; read-only detection result')],
  ] : []

  return <div className="ops-management">
    <div className="ops-toolbar">
      <nav className="ops-tabs" aria-label={t('运维管理区域', 'Operations sections')}>
        {(['overview', 'capabilities', 'grants', 'plans'] as const).map((key, index) => <button key={key} type="button" className={view === key ? 'active' : ''} aria-pressed={view === key} onClick={() => setView(key)}>
          {[t('概览', 'Overview'), t('服务器能力', 'Capabilities'), t('运维授权', 'Grants'), t('审批与历史', 'Approval & history')][index]}
          {key === 'plans' && pending.length > 0 && <span className="ops-count">{pending.length}</span>}
        </button>)}
      </nav>
      <button className="btn-secondary" onClick={() => { setDraftRevision(null); void refresh() }} disabled={loading || busy}>{t('刷新运维状态', 'Refresh operations')}</button>
    </div>
    {error && <div role="alert" className="ai-terminal-error ops-message">{t('操作未完成：', 'Operation did not complete: ')}{error}</div>}
    {notice && <div role="status" className="ops-message">{notice}</div>}
    {loading && !data && <p role="status">{t('正在读取运维状态…', 'Loading operations…')}</p>}
    {!loading && !data && <div className="ai-terminal-empty">{t('无法读取运维后端。请确认服务版本后重试刷新。', 'Operations backend is unavailable. Check the server version, then refresh.')}</div>}
    {data && <>
      {view === 'overview' && <section className="ai-terminal-section">
        <div className="ai-terminal-section-head"><h3>{t('审批式运维', 'Approved operations')}</h3>
          <span className={`ai-terminal-badge ai-terminal-badge-${data.enabled ? 'running' : 'stopped'}`}>{data.enabled ? t('已开启', 'Enabled') : t('已停用', 'Disabled')}</span></div>
        <p className="ai-terminal-hint">{t('AI 先提交结构化计划。你在此核对目标、预检查与执行步骤，批准后由后台执行。MCP 客户端不能自行批准。', 'AI submits a structured plan. Review the target, prechecks and steps here; approval starts a background task. MCP clients cannot approve plans.')}</p>
        <dl className="ops-summary">{[[t('待审批', 'Pending'), data.counts.pending], [t('执行中', 'Executing'), data.counts.executing], [t('成功', 'Succeeded'), data.counts.succeeded], [t('失败', 'Failed'), data.counts.failed]].map(([name, count]) => <div key={name}><dt>{name}</dt><dd>{count}</dd></div>)}</dl>
        <div className="ai-terminal-actions"><button className={data.enabled ? 'btn-danger' : 'btn-primary'} disabled={busy} onClick={() => void runMutation(async () => setData(parseOpsOverview(await invoke('ops_set_enabled', { enabled: !data.enabled }))), data.enabled ? t('已紧急停用，未执行计划已失效。', 'Emergency stop enabled; unexecuted plans invalidated.') : t('已开启；每个 Token 仍需独立授权。', 'Enabled; each token still requires a separate grant.'))}>
          {data.enabled ? t('紧急停用管理操作', 'Emergency stop operations') : t('开启审批式运维', 'Enable approved operations')}</button>
          <span className="ai-terminal-muted">{t('停用阻止新任务并使未执行计划失效；已开始的包管理不会被强行中断。', 'Stopping blocks new tasks and invalidates unexecuted plans. Package operations already running are not forcibly interrupted.')}</span></div>
        <h4>{t('已授权服务器', 'Authorized servers')}</h4>
        {data.grants.length ? <ul className="ops-compact-list">{data.grants.map(grant => <li key={`${grant.tokenId}:${grant.serverId}`}><strong>{serverName(grant.serverId)}</strong> · {tokenName(grant.tokenId)} · {grant.allowPlan ? t('可提交审批计划', 'May request plans') : t('只读', 'Read only')} · {t('到期', 'Expires')} {opsTime(grant.expiresAt)}</li>)}</ul> : <p className="ai-terminal-empty">{t('尚无运维授权。先在运维授权中为 Token 和服务器设置权限。', 'No operation grants yet. Configure a token and server in Grants.')}</p>}
        <h4>{t('AI 工具', 'AI tools')}</h4><p className="ops-tool-list">{OPS_TOOLS.map(tool => <code key={tool}>{tool}</code>)}</p>
        <p className="ai-terminal-muted">{t('检测结果只代表当前环境。后端会拒绝 fnOS 写操作，以及不满足系统、权限和预检查条件的操作。', 'Detection describes the current environment. The backend rejects fnOS writes and operations that fail system, privilege or precheck requirements.')}</p>
      </section>}

      {view === 'capabilities' && <section className="ai-terminal-section"><h3>{t('服务器能力', 'Server capabilities')}</h3>
        <div className="ops-form-row"><label className="ai-terminal-field"><span>{t('检测服务器', 'Server to inspect')}</span><select className="ai-terminal-select" value={serverId} onChange={e => { ++capabilityRequest.current; setServerId(e.target.value); setCapabilities(null); setChecking(false) }}><option value="">{t('请选择服务器', 'Select a server')}</option>{servers.map(server => <option key={server.id} value={server.id}>{server.name} · {server.host}:{server.port}</option>)}</select></label>
          <button className="btn-primary" disabled={!serverId || checking} onClick={() => void checkCapabilities()}>{checking ? t('检测中…', 'Inspecting…') : t('只读检测能力', 'Inspect capabilities')}</button></div>
        {!capabilities && !checking && <p className="ai-terminal-empty">{t('未验证。选择服务器并运行只读检测，不会安装软件或修改配置。', 'Unverified. Select a server and run a read-only inspection; no software or configuration changes are made.')}</p>}
        {capabilities && <><h4>{serverName(capServer)}</h4><dl className="ops-details-grid">{capabilityRows.map(([key, value]) => <div key={key}><dt>{key}</dt><dd>{value == null ? t('未验证', 'Unverified') : safeOpsText(value)}</dd></div>)}</dl>
          {capabilities.isFnos === true && <p className="ai-terminal-error">{t('检测到 fnOS：由飞牛管理 Docker，禁止安装、替换或修改其服务与软件源。', 'fnOS detected: Docker is managed by fnOS. Installing, replacing or modifying its services and repositories is prohibited.')}</p>}
          <h4>{t('当前可用操作', 'Currently available operations')}</h4><p>{Array.isArray(capabilities.supportedOperations) && capabilities.supportedOperations.length ? capabilities.supportedOperations.map(operation => label(String(operation))).join(', ') : t('无可用写操作', 'No writable operations available')}</p>
          {Array.isArray(capabilities.blockedReasons) && capabilities.blockedReasons.length > 0 && <ul className="ops-compact-list">{capabilities.blockedReasons.map((reason, index) => <li key={index}>{safeOpsText(reason)}</li>)}</ul>}
          <details className="ops-disclosure"><summary>{t('完整能力与限制', 'Full capabilities and restrictions')}</summary><pre>{safeOpsText(capabilities)}</pre></details></>}
      </section>}

      {view === 'grants' && <section className="ai-terminal-section" onChangeCapture={() => setDraftRevision(previous => previous ?? data.grantsRevision)}><h3>{t('按 Token 和服务器授权', 'Grant access per token and server')}</h3>
        <p className="ai-terminal-hint">{t('默认只读。允许提交计划仍不等于允许执行；每次修改都需要人工审批。修改授权将使相关未执行计划失效。若服务器地址、用户或主机指纹变化，请编辑该服务器授权并更新有效期后重新保存，以确认新的服务器身份。', 'Read only by default. Planning permission does not grant execution; every change requires approval. Updating grants invalidates affected unexecuted plans. If the server address, user or host key changes, edit that server grant, update its lifetime and save again to confirm the new identity.')}</p>
        <div className="ops-form-row"><label className="ai-terminal-field"><span>MCP Token</span><select className="ai-terminal-select" value={tokenId} onChange={e => setTokenId(e.target.value)}><option value="">{t('请选择有效 Token', 'Select an active token')}</option>{activeTokens.map(token => <option key={token.id} value={token.id}>{token.name}</option>)}</select></label>
          <label className="ai-terminal-field"><span>{t('目标服务器', 'Target server')}</span><select className="ai-terminal-select" value={serverId} onChange={e => setServerId(e.target.value)}><option value="">{t('请选择服务器', 'Select a server')}</option>{servers.map(server => <option key={server.id} value={server.id}>{server.name} · {server.host}:{server.port}</option>)}</select></label></div>
        <label className="ai-terminal-check"><input type="checkbox" checked={allowPlan} onChange={e => { setAllowPlan(e.target.checked); setTools(e.target.checked ? [...new Set([...tools, 'ops_plan'])] : tools.filter(tool => tool !== 'ops_plan')) }} /><span>{t('允许此 Token 为此服务器提交写操作计划', 'Allow this token to request change plans for this server')}</span></label>
        <fieldset className="ops-fieldset"><legend>{t('工具权限', 'Tool permissions')}</legend><div className="ops-checks">{OPS_TOOLS.map(tool => <label className="ai-terminal-check" key={tool}><input type="checkbox" checked={tools.includes(tool)} disabled={tool === 'ops_plan' && !allowPlan} onChange={() => setTools(toggleItem(tools, tool))} /><span><code>{tool}</code></span></label>)}</div></fieldset>
        {allowPlan && <fieldset className="ops-fieldset"><legend>{t('可申请的操作', 'Allowed operations')}</legend><div className="ops-checks">{data.operations.map(operation => <label className="ai-terminal-check" key={operation}><input type="checkbox" checked={operations.includes(operation)} onChange={() => setOperations(toggleItem(operations, operation))} /><span>{label(operation)}</span></label>)}</div><p className="ai-terminal-muted">{t('授权不保证目标支持该操作，预检查不通过时后端会拒绝生成或执行计划。', 'A grant does not guarantee support. Failed prechecks prevent plan creation or execution.')}</p></fieldset>}
        <div className="ops-form-row"><label className="ai-terminal-field"><span>{t('风险上限', 'Risk ceiling')}</span><select className="ai-terminal-select" value={riskCeiling} onChange={e => setRiskCeiling(e.target.value as OpsRisk)} disabled={!allowPlan}><option value="medium">{t('中风险', 'Medium')}</option><option value="high">{t('高风险（需要额外确认）', 'High (additional confirmation)')}</option></select></label>
          <label className="ai-terminal-field"><span>{t('授权有效期', 'Grant lifetime')}</span><select className="ai-terminal-select" value={hours} onChange={e => setHours(Number(e.target.value))}><option value={1}>{t('1 小时', '1 hour')}</option><option value={24}>{t('24 小时', '24 hours')}</option><option value={168}>{t('7 天', '7 days')}</option></select></label>
          <button className="btn-primary" disabled={busy || !serverId || !tokenId} onClick={saveGrant}>{t('保存此服务器授权', 'Save server grant')}</button></div>
        <div className="table-wrapper"><table className="data-table"><thead><tr><th>Token</th><th>{t('服务器', 'Server')}</th><th>{t('权限 / 到期时间', 'Permissions / expiry')}</th><th>{t('操作', 'Actions')}</th></tr></thead><tbody>{data.grants.map(grant => <tr key={`${grant.tokenId}:${grant.serverId}`}><td>{tokenName(grant.tokenId)}</td><td>{serverName(grant.serverId)}</td><td><div>{grant.allowPlan ? grant.operations.map(label).join(', ') : t('只读', 'Read only')}</div><small>{grant.tools.join(', ')}<br />{opsTime(grant.expiresAt)}</small></td><td><button className="btn-secondary" disabled={busy} onClick={() => { setDraftRevision(data.grantsRevision); setTokenId(grant.tokenId); setServerId(grant.serverId); setAllowPlan(grant.allowPlan); setTools(grant.tools); setOperations(grant.operations); setRiskCeiling(grant.riskCeiling) }}>{t('编辑', 'Edit')}</button> <button className="btn-secondary" disabled={busy} onClick={() => void runMutation(async () => setData(parseOpsOverview(await invoke('ops_grants_set', { grants: data.grants.filter(item => item !== grant).map(grantInput), expectedRevision: data.grantsRevision }))), t('已撤回授权。', 'Grant revoked.'))}>{t('撤回授权', 'Revoke grant')}</button></td></tr>)}</tbody></table></div>
        {!data.grants.length && <p className="ai-terminal-muted">{t('尚无运维授权。已有 SSH 工具授权保持独立。', 'No operation grants. Existing SSH tool grants remain separate.')}</p>}
      </section>}

      {view === 'plans' && <section className="ai-terminal-section"><div className="ai-terminal-section-head"><h3>{t('审批与执行历史', 'Approval and execution history')}</h3><label className="ai-terminal-check"><input type="checkbox" checked={showHistory} onChange={e => setShowHistory(e.target.checked)} /><span>{t('显示执行历史', 'Show history')}</span></label></div>
        <p className="ai-terminal-hint">{t('先查看完整计划再批准。页面每 5 秒查询状态；刷新不会重复执行。', 'Review the complete plan before approval. Status refreshes every 5 seconds; refreshing never repeats execution.')}</p>
        <div className="ops-plan-list">{(showHistory ? history : pending).map(plan => <article className="ops-plan-row" key={plan.id}><div><strong>{label(plan.operation)} · {safeOpsText(plan.serverName)}</strong><p>{safeOpsText(plan.tokenName)} · {status(plan)} · {plan.risk === 'high' ? t('高风险', 'High risk') : t('中风险', 'Medium risk')}</p><small>{t('创建', 'Created')} {opsTime(plan.createdAt)} · {t('到期', 'Expires')} {opsTime(plan.expiresAt)}</small></div><button className="btn-secondary" disabled={detailLoading || busy} onClick={() => void openPlan(plan.id)}>{t('查看计划', 'Review plan')}</button></article>)}</div>
        {!(showHistory ? history : pending).length && <p className="ai-terminal-empty">{showHistory ? t('暂无执行历史。', 'No execution history yet.') : t('暂无待审批计划。AI 可通过 ops_plan 提交已授权的操作。', 'No plans awaiting approval. AI can request authorized operations with ops_plan.')}</p>}
        {detailLoading && <p role="status">{t('正在读取完整计划…', 'Loading the complete plan…')}</p>}
        {detail && <article className="ops-plan-detail" aria-label={t('操作计划详情', 'Operation plan details')}>
          <div className="ai-terminal-section-head"><h3>{label(detail.operation)} · {safeOpsText(detail.serverName)}</h3><button className="btn-secondary" onClick={() => { setDetail(null); setConfirmation('') }}>{t('关闭详情', 'Close details')}</button></div>
          <dl className="ops-details-grid"><div><dt>{t('目标身份', 'Target identity')}</dt><dd>{safeOpsText(target)}</dd></div><div><dt>{t('状态 / 风险', 'Status / risk')}</dt><dd>{status(detail)} · {detail.risk === 'high' ? t('高风险', 'High risk') : t('中风险', 'Medium risk')}</dd></div><div><dt>{t('请求来源', 'Requested by')}</dt><dd>{safeOpsText(detail.tokenName)}</dd></div><div><dt>{t('审批人', 'Approved by')}</dt><dd>{safeOpsText(detail.approvedBy || '—')}</dd></div><div><dt>{t('预计时间 / 权限', 'Estimate / privilege')}</dt><dd>{detail.estimatedSeconds}s · {detail.privileged ? t('需要管理员权限', 'Administrator privilege required') : t('当前 SSH 用户', 'Current SSH user')}</dd></div><div><dt>{t('审批到期', 'Approval expires')}</dt><dd>{opsTime(detail.expiresAt)}{!isPendingPlan(detail) && detail.status === 'pending_approval' ? ` · ${t('已过期', 'Expired')}` : ''}</dd></div></dl>
          <h4>{t('预期影响', 'Expected impact')}</h4><p>{safeOpsText(detail.impact)}</p><h4>{t('实际执行步骤', 'Execution steps')}</h4><ol className="ops-steps">{detail.steps.map((step, index) => <li key={index}>{safeOpsText(step)}</li>)}</ol><h4>{t('回滚方式', 'Rollback')}</h4><p>{safeOpsText(detail.rollback)}</p>
          <details className="ops-disclosure" open><summary>{t('参数与预检查', 'Parameters and prechecks')}</summary><pre>{safeOpsText({ parameters: detail.parameters, precheck: detail.precheck })}</pre></details>
          <details className="ops-disclosure"><summary>{t('计划标识与完整性', 'Plan identity and integrity')}</summary><dl><dt>Plan ID</dt><dd><code>{detail.id}</code></dd><dt>SHA-256</dt><dd><code>{detail.hash}</code></dd><dt>{t('服务器身份', 'Server identity')}</dt><dd><pre>{safeOpsText(detail.identity)}</pre></dd></dl></details>
          {detail.status === 'pending_approval' && <div className="ops-approval-actions">
            {detail.risk === 'high' && <label className="ai-terminal-field"><span>{t('高风险确认：输入目标服务器 ID', 'High-risk confirmation: enter the target server ID')} <code>{detail.serverId}</code></span><input className="ai-terminal-input" autoComplete="off" value={confirmation} onChange={e => setConfirmation(e.target.value)} /></label>}
            {!data.enabled && <p className="ai-terminal-error">{t('管理操作已停用，不能批准执行。', 'Operations are disabled; execution cannot be approved.')}</p>}
            <div className="ai-terminal-actions"><button className="btn-primary" disabled={busy || !detailCurrent || !data.enabled || !isPendingPlan(detail) || (detail.risk === 'high' && confirmation !== detail.serverId)} onClick={() => decide(true)}>{t('批准并执行', 'Approve and execute')} {label(detail.operation)} · {safeOpsText(detail.serverName)}</button><button className="btn-secondary" disabled={busy || !detailCurrent || !isPendingPlan(detail)} onClick={() => decide(false)}>{t('拒绝计划', 'Reject plan')}</button><button className="btn-secondary" disabled={busy || !detailCurrent || !isPendingPlan(detail)} onClick={() => cancel(detail)}>{t('取消计划', 'Cancel plan')}</button></div>
          </div>}
          <div className="ops-execution"><p><strong>{t('执行进度', 'Progress')}</strong> · {safeOpsText(detail.progress || status(detail))}</p><dl className="ops-details-grid"><div><dt>{t('开始 / 结束', 'Started / finished')}</dt><dd>{opsTime(detail.startedAt)} / {opsTime(detail.finishedAt)}</dd></div><div><dt>{t('退出码 / 回滚状态', 'Exit code / rollback state')}</dt><dd>{detail.exitCode ?? t('未知', 'Unknown')} / {safeOpsText(detail.rollbackStatus || t('无', 'None'))}</dd></div></dl>
            {detail.uncertain && <p role="status" className="ai-terminal-error">{t('远端最终状态不确定。请核对服务器实际状态，不要重复提交相同变更。', 'Remote state is uncertain. Inspect the server before submitting the same change again.')}</p>}
            {['executing', 'rollback_pending'].includes(detail.status) && <p className="ai-terminal-muted">{t('后台正在执行。此处不提供强制中断包管理；可离开页面后重新查看。', 'Execution continues in the background. Package operations cannot be forcibly interrupted here; return later to view status.')}</p>}
            {(detail.stdout || detail.stderr) && <details className="ops-disclosure"><summary>{t('查看脱敏输出', 'View redacted output')}</summary>{detail.stdout && <><h4>stdout</h4><pre>{safeOpsText(detail.stdout)}</pre></>}{detail.stderr && <><h4>stderr</h4><pre>{safeOpsText(detail.stderr)}</pre></>}</details>}
          </div>
        </article>}
      </section>}
    </>}
  </div>
}
