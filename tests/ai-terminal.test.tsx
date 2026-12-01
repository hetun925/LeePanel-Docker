// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import React, { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'

const { invokeMock } = vi.hoisted(() => ({
  invokeMock: vi.fn(async () => ''),
}))
vi.mock('../src/sudoPrompt', () => ({ invoke: invokeMock }))

const AiTerminalPanel = (await import('../src/components/panels/AiTerminalPanel')).default
const i18n = (await import('../src/i18n')).default
const { normalizeAiTerminalSnapshot, redactSensitiveText } = await import('../src/lib/aiTerminal')

Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })

// Assemble unmistakably synthetic PEM text; no real key material is used.
function syntheticPem(body: string, kind = 'RSA'): string {
  return [`-----BEGIN ${kind} PRIVATE KEY-----`, body, `-----END ${kind} PRIVATE KEY-----`].join('\n')
}

let root: Root | null = null
let host: HTMLDivElement

async function render() {
  host = document.createElement('div')
  document.body.appendChild(host)
  root = createRoot(host)
  await act(async () => { root!.render(<AiTerminalPanel />) })
  await act(async () => { await new Promise(resolve => setTimeout(resolve, 0)) })
}

function button(label: string): HTMLButtonElement {
  const found = Array.from(host.querySelectorAll('button')).find(item => item.textContent?.includes(label))
  if (!found) throw new Error(`button not found: ${label}`)
  return found
}

beforeEach(async () => {
  await i18n.changeLanguage('zh-CN')
  invokeMock.mockReset()
  invokeMock.mockImplementation(async (command: string) => {
    if (command === 'ai_terminal_status') throw 'unknown command: ai_terminal_status'
    if (command === 'config_list') return []
    if (command === 'ui_state_get') return ''
    if (command === 'ui_state_set') return null
    return null
  })
})

afterEach(async () => {
  await act(async () => { root?.unmount(); root = null })
  document.body.innerHTML = ''
})

it('shows the AI terminal sections and an honest unconfigured MCP state', async () => {
  await render()
  const text = host.textContent || ''
  expect(text).toContain('MCP 服务状态')
  expect(text).toContain('未配置')
  expect(text).toContain('AI 客户端连接')
  expect(text).toContain('JSON-RPC 2.0 over HTTP')
  expect(text).toContain('SSH 服务器授权')
  expect(text).toContain('可供 AI 调用的工具')
  expect(text).toContain('ssh_exec')
  expect(text).toContain('docker_restart')
  expect(text).toContain('执行记录')
  expect(text).toContain('暂无执行记录')
})

it('adds a token-scoped server authorization without reading or storing credentials', async () => {
  invokeMock.mockImplementation(async (command: string) => {
    if (command === 'ai_terminal_status') return {
      state: 'running', endpoint: '/api/mcp', connectedClients: 1, lastConnectionAt: null,
      clients: [], tokens: [{
        id: 't1', name: 'Codex', prefix: 'mcp_abc123', createdAt: '2026-11-29T00:00:00Z',
        lastUsedAt: null, revokedAt: null, expiresAt: null,
      }], approvals: [], executions: [],
    }
    if (command === 'config_list') return [{ id: 's1', name: 'NAS', host: '10.0.0.5', port: 22, username: 'root' }]
    if (command === 'ai_terminal_authorizations_get') return []
    if (command === 'ai_terminal_authorizations_set') return { ok: true }
    if (command === 'ui_state_get') return ''
    if (command === 'ui_state_set') return null
    return null
  })
  await render()

  const serverSelect = host.querySelectorAll('select')[1] as HTMLSelectElement
  expect(serverSelect).toBeTruthy()
  await act(async () => {
    serverSelect.value = 's1'
    serverSelect.dispatchEvent(new Event('change', { bubbles: true }))
  })

  const toolChecks = host.querySelectorAll('.ai-terminal-check input[type="checkbox"]')
  expect(toolChecks.length).toBeGreaterThan(2)
  await act(async () => { (toolChecks[2] as HTMLInputElement).click() })
  await act(async () => { button('添加授权草稿').click() })

  expect(host.textContent).toContain('NAS')
  expect(host.textContent).toContain('ssh_exec')

  await act(async () => { button('保存授权').click() })
  await act(async () => { await new Promise(resolve => setTimeout(resolve, 0)) })

  const saveCall = invokeMock.mock.calls.find(call => call[0] === 'ai_terminal_authorizations_set')
  expect(saveCall).toBeTruthy()
  const authorizations = (saveCall?.[1] as Record<string, unknown>)?.authorizations as Array<Record<string, unknown>>
  expect(authorizations).toHaveLength(1)
  expect(authorizations[0].tokenId).toBe('t1')
  expect(authorizations[0].serverId).toBe('s1')
  expect(authorizations[0].tools).toContain('ssh_exec')
  expect(JSON.stringify(authorizations)).not.toContain('password')
  expect(JSON.stringify(authorizations)).not.toContain('private_key')
})

it('creates a token and exposes the one-time value without storing it in the snapshot', async () => {
  invokeMock.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
    if (command === 'ai_terminal_status') return {
      state: 'not_configured', endpoint: '/api/mcp', connectedClients: 0, lastConnectionAt: null,
      clients: [], tokens: [], approvals: [], executions: [],
    }
    if (command === 'ai_terminal_create_token') {
      expect(args).toEqual({ name: 'Claude Code' })
      return { id: 't1', name: 'Claude Code', prefix: 'mcp_abc123', endpoint: '/api/mcp', token: 'mcp_one_time_secret' }
    }
    if (command === 'config_list') return []
    if (command === 'ui_state_get') return ''
    return null
  })
  await render()
  const input = host.querySelector('.ai-terminal-input') as HTMLInputElement
  expect(input).toBeTruthy()
  await act(async () => {
    const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!
    setter.call(input, 'Claude Code')
    input.dispatchEvent(new Event('input', { bubbles: true }))
  })
  await act(async () => { button('创建令牌').click() })
  await act(async () => { await new Promise(resolve => setTimeout(resolve, 0)) })
  expect(host.textContent).toContain('mcp_one_time_secret')
  expect(host.textContent).toContain('只显示一次')
})

it('approves a pending high-risk action through the backend', async () => {
  invokeMock.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
    if (command === 'ai_terminal_status') return {
      state: 'running', endpoint: '/api/mcp', connectedClients: 1, lastConnectionAt: '2026-11-29T02:00:00Z',
      clients: [], tokens: [], approvals: [{
        id: 'a1', tokenId: 't1', tokenName: 'Codex', tool: 'docker_restart', serverId: 's1',
        command: 'docker restart web', createdAt: '2026-11-29T02:00:00Z', expiresAt: '2026-11-29T02:10:00Z',
      }], executions: [],
    }
    if (command === 'ai_terminal_approve') {
      expect(args).toEqual({ id: 'a1' })
      return { ok: true }
    }
    if (command === 'config_list') return []
    if (command === 'ui_state_get') return ''
    return null
  })
  await render()
  expect(host.textContent).toContain('docker_restart')
  await act(async () => { button('批准').click() })
  await act(async () => { button('再次点击确认重启').click() })
  await act(async () => { await new Promise(resolve => setTimeout(resolve, 0)) })
  expect(invokeMock.mock.calls.some(call => call[0] === 'ai_terminal_approve')).toBe(true)
})

it('copies a real endpoint with a token placeholder from the connection buttons', async () => {
  const writeText = vi.fn(async () => {})
  Object.defineProperty(navigator, 'clipboard', {
    value: { writeText },
    configurable: true,
  })
  invokeMock.mockImplementation(async (command: string) => {
    if (command === 'ai_terminal_status') return {
      state: 'running', endpoint: '/api/mcp', connectedClients: 1, lastConnectionAt: null,
      clients: [], tokens: [{
        id: 't1', name: 'Codex', prefix: 'mcp_abc123', createdAt: '2026-11-29T00:00:00Z',
        lastUsedAt: null, revokedAt: null, expiresAt: null,
      }], approvals: [], executions: [],
    }
    if (command === 'config_list') return []
    if (command === 'ui_state_get') return ''
    if (command === 'ui_state_set') return null
    return null
  })
  await render()

  const copyButtons = Array.from(host.querySelectorAll('button'))
    .filter(item => item.textContent?.includes('复制连接配置')) as HTMLButtonElement[]
  expect(copyButtons).toHaveLength(4)
  expect(copyButtons.every(item => !item.disabled)).toBe(true)

  await act(async () => { copyButtons[1].click() })
  await act(async () => { await new Promise(resolve => setTimeout(resolve, 0)) })

  expect(writeText).toHaveBeenCalled()
  const copied = String(writeText.mock.calls[0][0])
  expect(copied).toContain('/api/mcp')
  expect(copied).toContain('JSON-RPC 2.0 over HTTP')
  expect(copied).toContain('Bearer')
  expect(copied).toContain('Codex')
  expect(copied).not.toContain('mcp_abc123')
})

it('renders backend status, masked client configs and execution records when available', async () => {
  invokeMock.mockImplementation(async (command: string) => {
    if (command === 'ai_terminal_status') return {
      state: 'running',
      endpoint: 'http://127.0.0.1:18090/mcp',
      startedAt: '2026-11-29T01:00:00Z',
      connectedClients: 2,
      lastConnectionAt: '2026-11-29T02:00:00Z',
      clients: [{ id: 'claude-code', config: '{"token":"should-not-render"}' }],
      executions: [{
        id: 'e1',
        tokenName: 'Claude Code',
        serverName: 'NAS',
        tool: 'ssh_get_status',
        command: 'uptime',
        executedAt: '2026-11-29T02:00:00Z',
        result: 'up 3 days',
        status: 'success',
        approval: 'not-required',
      }],
    }
    if (command === 'config_list') return []
    if (command === 'ui_state_get') return ''
    if (command === 'ui_state_set') return null
    return null
  })
  await render()

  const text = host.textContent || ''
  expect(text).toContain('运行中')
  expect(text).toContain('http://127.0.0.1:18090/mcp')
  expect(text).toContain('2')
  expect(text).toContain('配置已由后端生成')
  expect(text).not.toContain('should-not-render')
  expect(text).toContain('uptime')
  expect(text).toContain('成功')
  expect(text).toContain('免审批')
})

const execution = {
  id: 'e-detail', client: 'Codex', server: 'NAS', tool: 'ssh_exec', command: 'uptime',
  executedAt: '2026-11-30T02:00:00Z', result: 'Command completed', status: 'success',
  approval: 'approved', exitCode: 0, truncated: false, hasDetails: true,
}
const detail = {
  id: 'e-detail', stdout: 'retained stdout\n' + 'long output '.repeat(100), stderr: '',
  exitCode: 0, error: null, truncated: false, stdoutTruncated: false, stderrTruncated: false,
}

function executionBackend(
  records: Array<Record<string, unknown>> = [execution],
  getDetail: (args?: Record<string, unknown>) => unknown = () => detail,
) {
  invokeMock.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
    if (command === 'ai_terminal_status') return {
      state: 'running', endpoint: '/api/mcp', startedAt: null, connectedClients: 1,
      lastConnectionAt: null, clients: [], tokens: [], approvals: [], executions: records,
    }
    if (command === 'config_list' || command === 'ai_terminal_authorizations_get') return []
    if (command === 'ai_terminal_execution_get') return getDetail(args)
    throw new Error(`Unexpected external command: ${command}`)
  })
}

function executionSection(): HTMLElement {
  const heading = Array.from(host.querySelectorAll('h3')).find(item =>
    item.textContent === '执行记录' || item.textContent === 'Execution records')
  if (!heading?.parentElement) throw new Error('execution section not found')
  return heading.parentElement
}

function detailCalls() {
  return invokeMock.mock.calls.filter(call => call[0] === 'ai_terminal_execution_get')
}

it('fetches retained output only on expansion and removes collapsed detail DOM while caching per ID', async () => {
  executionBackend()
  await render()
  expect(executionSection().textContent).toContain('Command completed')
  expect(host.textContent).not.toContain(detail.stdout)
  expect(host.querySelectorAll('pre')).toHaveLength(0)
  expect(detailCalls()).toHaveLength(0)
  expect(button('展开详情').getAttribute('aria-expanded')).toBe('false')

  await act(async () => { button('展开详情').click() })
  expect(detailCalls()).toEqual([['ai_terminal_execution_get', { id: 'e-detail' }]])
  expect(executionSection().textContent).toContain(detail.stdout)
  expect(button('收起详情').getAttribute('aria-expanded')).toBe('true')
  await act(async () => { button('收起详情').click() })
  expect(host.textContent).not.toContain(detail.stdout)
  expect(host.querySelectorAll('pre')).toHaveLength(0)
  await act(async () => { button('展开详情').click() })
  expect(executionSection().textContent).toContain(detail.stdout)
  expect(detailCalls()).toHaveLength(1)
  expect(invokeMock.mock.calls.map(call => call[0])).toEqual([
    'ai_terminal_status', 'config_list', 'ai_terminal_authorizations_get', 'ai_terminal_execution_get',
  ])
})

it('deduplicates an in-flight detail fetch across collapse and rapid re-expansion', async () => {
  let resolve!: (value: typeof detail) => void
  const pending = new Promise<typeof detail>(done => { resolve = done })
  executionBackend([execution], () => pending)
  await render()
  await act(async () => { button('展开详情').click() })
  expect(executionSection().textContent).toContain('正在读取详情')
  await act(async () => { button('收起详情').click() })
  expect(executionSection().textContent).not.toContain('正在读取详情')
  await act(async () => { button('展开详情').click(); button('展开详情').click() })
  expect(detailCalls()).toHaveLength(1)
  await act(async () => { resolve(detail) })
  expect(executionSection().textContent).toContain(detail.stdout)
})

it('keeps a response arriving after collapse out of the DOM and caches it for the correct ID', async () => {
  let resolve!: (value: typeof detail) => void
  const pending = new Promise<typeof detail>(done => { resolve = done })
  executionBackend([execution, { ...execution, id: 'second', result: 'Second result' }], args => {
    return args?.id === 'second' ? { ...detail, id: 'second', stdout: 'second output' } : pending
  })
  await render()
  await act(async () => { button('展开详情').click() })
  await act(async () => { button('收起详情').click() })
  const secondButton = executionSection().querySelectorAll('button')[1] as HTMLButtonElement
  await act(async () => { secondButton.click() })
  await act(async () => { resolve(detail) })
  expect(executionSection().textContent).toContain('second output')
  expect(executionSection().textContent).not.toContain(detail.stdout)
  await act(async () => { button('展开详情').click() })
  expect(executionSection().textContent).toContain(detail.stdout)
  expect(detailCalls()).toHaveLength(2)
})

it('redacts failed lookup errors and retries without re-executing SSH or approvals', async () => {
  let attempts = 0
  executionBackend([execution], () => {
    if (++attempts === 1) throw new Error('Detail unavailable: {"token":"lookup secret"}')
    return detail
  })
  await render()
  await act(async () => { button('展开详情').click() })
  expect(executionSection().textContent).toContain('无法读取详情')
  expect(executionSection().textContent).toContain('Detail unavailable')
  expect(host.textContent).not.toContain('lookup secret')
  await act(async () => { button('重试').click() })
  expect(executionSection().textContent).toContain(detail.stdout)
  expect(executionSection().textContent).not.toContain('无法读取详情')
  expect(detailCalls()).toHaveLength(2)
  expect(invokeMock.mock.calls.some(call => /ssh_exec|approve|deny/.test(String(call[0])))).toBe(false)
})

it('shows nonzero exit, stderr, errors and individual truncation warnings without promising discarded output', async () => {
  executionBackend([{ ...execution, status: 'failed', exitCode: 17, truncated: true }], () => ({
    ...detail, stdout: 'partial stdout', stderr: 'partial stderr', exitCode: 17,
    error: 'Remote command failed', truncated: true, stdoutTruncated: true, stderrTruncated: true,
  }))
  await render()
  expect(executionSection().textContent).toContain('失败')
  expect(executionSection().textContent).toContain('退出码: 17')
  expect(executionSection().textContent).toContain('输出已截断')
  expect(executionSection().textContent).not.toContain('partial stderr')
  await act(async () => { button('展开详情').click() })
  const region = executionSection().querySelector('[role="region"]')!
  expect(region.getAttribute('aria-label')).toBe('执行详情')
  expect(region.textContent).toContain('标准输出')
  expect(region.textContent).toContain('标准错误')
  expect(region.textContent).toContain('执行错误')
  expect(region.textContent).toContain('partial stderr')
  expect(region.textContent).toContain('Remote command failed')
  expect(region.textContent).toContain('标准输出已截断')
  expect(region.textContent).toContain('标准错误已截断')
  expect(region.textContent).toContain('已丢弃的输出无法恢复')
})

it('renders English controls, success exit zero and genuinely unknown exits without inventing success', async () => {
  await i18n.changeLanguage('en')
  executionBackend([execution, { ...execution, id: 'unknown', exitCode: null, hasDetails: false }])
  await render()
  expect(executionSection().textContent).toContain('Exit code: 0')
  expect(executionSection().textContent).toContain('Exit code: unknown')
  const expand = button('Show details')
  expect(expand).toBeTruthy()
  await act(async () => { expand.click() })
  expect(executionSection().querySelector('[role="region"]')?.getAttribute('aria-label')).toBe('Execution details')
  expect(executionSection().textContent).toContain('Standard output')
  await act(async () => { button('Hide details').click() })
  expect(host.textContent).not.toContain(detail.stdout)
})

it('keeps legacy summaries concise, redacts quoted JSON and PEM and expands retained legacy text without invoking details', async () => {
  const legacy = 'legacy first line\nsecond\nthird\nfourth\nlegacy tail ' + 'x'.repeat(600)
    + '\n{"password":"legacy quoted secret"}\n' + syntheticPem('LEGACY_KEY_BODY')
  const { exitCode: _exit, truncated: _truncated, hasDetails: _has, ...oldExecution } = execution
  executionBackend([{ ...oldExecution, result: legacy, command: 'run --token="command with spaces"' }])
  await render()
  expect(executionSection().textContent).toContain('legacy first line')
  expect(executionSection().textContent).not.toContain('legacy tail')
  expect(executionSection().textContent).not.toContain('command with spaces')
  expect(executionSection().textContent).not.toContain('输出已截断')
  await act(async () => { button('展开详情').click() })
  expect(executionSection().textContent).toContain('legacy tail')
  expect(host.textContent).not.toContain('legacy quoted secret')
  expect(host.textContent).not.toContain('LEGACY_KEY_BODY')
  expect(detailCalls()).toHaveLength(0)
  await act(async () => { button('收起详情').click() })
  expect(host.textContent).not.toContain('legacy tail')
})

it('redacts all displayed execution identity, command, summary and detail channels without persisting secrets', async () => {
  // i18n legitimately persists the selected language before this workflow.
  const localBefore = { ...localStorage }
  const sessionBefore = { ...sessionStorage }
  const storageWrite = vi.spyOn(Storage.prototype, 'setItem')
  const sensitive = '{"api_key":"json detail secret","password":"quoted spaces secret"}\n'
    + "token='single quoted secret'\nAuthorization: Bearer BEARER_DETAIL\n"
    + syntheticPem('PEM_DETAIL_BODY', 'OPENSSH')
  executionBackend([{
    ...execution, client: 'password="client secret"', server: 'token="server secret"',
    command: 'TOKEN="command secret"', result: '{"secret":"summary secret"}',
  }], () => ({ ...detail, stdout: sensitive, stderr: sensitive, error: sensitive }))
  await render()
  await act(async () => { button('展开详情').click() })
  for (const secret of ['json detail secret', 'quoted spaces secret', 'single quoted secret',
    'BEARER_DETAIL', 'PEM_DETAIL_BODY', 'client secret', 'server secret', 'command secret', 'summary secret']) {
    expect(host.innerHTML).not.toContain(secret)
  }
  expect(executionSection().textContent).toContain('***')
  expect(invokeMock.mock.calls.some(call => /_set$/.test(String(call[0])))).toBe(false)
  expect(storageWrite).not.toHaveBeenCalled()
  expect({ ...localStorage }).toEqual(localBefore)
  expect({ ...sessionStorage }).toEqual(sessionBefore)
  storageWrite.mockRestore()
})

it('rejects a mismatched detail ID instead of displaying another execution output', async () => {
  executionBackend([execution], () => ({ ...detail, id: 'wrong-id', stdout: 'unrelated private output' }))
  await render()
  await act(async () => { button('展开详情').click() })
  expect(host.textContent).not.toContain('unrelated private output')
  expect(executionSection().textContent).toContain('无法读取详情')
  expect(button('重试')).toBeTruthy()
})

it('normalizes metadata strictly, bounds Unicode summaries to four lines and leaves legacy exits unknown', () => {
  const records = normalizeAiTerminalSnapshot({ executions: [
    { ...execution, result: '😀'.repeat(600) },
    { ...execution, id: 'lines', result: 'one\ntwo\nthree\nfour\nfive', exitCode: null },
    { id: 'legacy', result: 'short legacy result', status: 'success' },
    { ...execution, id: 'invalid', exitCode: '0', truncated: 'false', hasDetails: 'false' },
    { ...execution, id: 'invalid-number', exitCode: 1.5 },
  ] }).executions
  expect(Array.from(records[0].result).length).toBeLessThanOrEqual(512)
  expect(records[0].result).not.toContain('�')
  expect(records[1].result.split('\n').length).toBeLessThanOrEqual(4)
  expect(records[1].result).not.toContain('five')
  expect(records[0]).toMatchObject({ exitCode: 0, truncated: false, hasDetails: true })
  expect(records[2]).toMatchObject({ result: 'short legacy result', exitCode: null, truncated: false, hasDetails: false })
  expect(records[3]).toMatchObject({ exitCode: null, truncated: false, hasDetails: false })
  expect(records[4]).toMatchObject({ exitCode: null })
})

it.each(['', 'MCP output:\n'])('redacts credentials inside serialized MCP text content with log prefix %j', async (prefix) => {
  const serialized = JSON.stringify({ content: [{ type: 'text', text: JSON.stringify({
    password: 'NESTED_JSON_SYNTHETIC_SECRET', ok: 'preserved nested context',
    credentials: { key: 'NESTED_OBJECT_SYNTHETIC_SECRET' },
  }) }] })
  executionBackend([execution], () => ({ ...detail, stdout: prefix + serialized }))
  await render()
  await act(async () => { button('展开详情').click() })
  expect(host.innerHTML).not.toContain('NESTED_JSON_SYNTHETIC_SECRET')
  expect(host.innerHTML).not.toContain('NESTED_OBJECT_SYNTHETIC_SECRET')
  expect(executionSection().textContent).toContain('preserved nested context')
})

it('redacts JSON, escaped quotes, shell values and multiline or incomplete private keys while keeping ordinary output', () => {
  const value = '{"password": "JSON SPACED SECRET", "token": "escaped \\"quote\\" SECRET", "ok": 42}\n'
    + "api_key='SHELL SPACED SECRET' password=plain-secret; healthy=yes\n"
    + JSON.stringify({ private_key: syntheticPem('ESCAPED_KEY_BODY') }) + '\n'
    + syntheticPem('MULTILINE_KEY_BODY', 'EC') + '\n'
    + '-----BEGIN OPENSSH PRIVATE KEY-----\nUNTERMINATED_KEY_BODY'
  const redacted = redactSensitiveText(value)
  for (const secret of ['JSON SPACED SECRET', 'SECRET', 'plain-secret', 'ESCAPED_KEY_BODY', 'MULTILINE_KEY_BODY', 'UNTERMINATED_KEY_BODY']) {
    expect(redacted).not.toContain(secret)
  }
  expect(redacted).toContain('"ok": 42')
  expect(redacted).toContain('healthy=yes')
})
