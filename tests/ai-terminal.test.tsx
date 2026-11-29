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
