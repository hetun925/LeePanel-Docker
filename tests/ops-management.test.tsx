// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import React, { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import type { OpsOverview, OpsPlan } from '../src/lib/ops'

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }))
vi.mock('../src/sudoPrompt', () => ({ invoke: invokeMock }))
const OpsManagementPanel = (await import('../src/components/panels/OpsManagementPanel')).default
Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })

const servers = [
  { id: 's1', name: 'VPS', host: '192.0.2.1', port: 2222, username: 'ops' },
  { id: 's2', name: 'NAS', host: '192.0.2.2', port: 22, username: 'nas' },
]
const tokens = [{ id: 't1', name: 'Codex', prefix: 'prefix', createdAt: '2026-01-01', lastUsedAt: null, revokedAt: null, expiresAt: null }]
const basePlan: OpsPlan = {
  id: 'plan-1', tokenId: 't1', tokenName: 'Codex', serverId: 's1', serverName: 'VPS',
  identity: { host: '192.0.2.1', port: 2222, username: 'ops', fingerprint: 'test-fingerprint' },
  operation: 'service.restart', operationVersion: 1, parameters: { unit: 'test.service' }, risk: 'high',
  precheck: { supported: true }, steps: ['sudo -n systemctl restart test.service'], impact: 'Restart the selected service',
  privileged: true, estimatedSeconds: 15, rollback: 'No automatic rollback', createdAt: 1_800_000_000,
  expiresAt: 2_000_000_000, hash: 'frozen-plan-hash', status: 'pending_approval', approvedBy: null,
  startedAt: null, finishedAt: null, progress: 'Waiting for approval', stdout: '', stderr: '', exitCode: null,
  rollbackStatus: '', uncertain: false,
}
let overview: OpsOverview
let root: Root | null
let host: HTMLDivElement
let currentPlan: OpsPlan

async function render(desktopRuntime = false) {
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
  await act(async () => root!.render(<OpsManagementPanel servers={servers} tokens={tokens} language="zh-CN" desktopRuntime={desktopRuntime} />))
}
function button(label: string): HTMLButtonElement {
  const item = [...host.querySelectorAll('button')].find(button => button.textContent?.includes(label))
  if (!item) throw new Error(`Missing button: ${label}`)
  return item
}
async function click(label: string) { await act(async () => button(label).click()) }
async function input(element: HTMLInputElement, value: string) {
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(element, value)
    element.dispatchEvent(new Event('input', { bubbles: true }))
  })
}
function calls(command: string) { return invokeMock.mock.calls.filter(call => call[0] === command) }

beforeEach(() => {
  vi.useFakeTimers()
  vi.setSystemTime(new Date('2026-12-06T02:00:00Z'))
  currentPlan = structuredClone(basePlan)
  overview = { enabled: true, grantsRevision: 1, grants: [], plans: [currentPlan], counts: { pending: 1, executing: 0, succeeded: 0, failed: 0 }, operations: ['package.install', 'service.restart'] }
  invokeMock.mockReset()
  invokeMock.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
    if (command === 'ops_overview') return { ...structuredClone(overview), plans: overview.plans.map(plan => ({ ...plan, stdout: '', stderr: '', precheck: null })) }
    if (command === 'ops_plan_get') return structuredClone(currentPlan)
    if (command === 'ops_plan_decide') {
      currentPlan = { ...currentPlan, status: args?.approve ? 'executing' : 'rejected', approvedBy: 'admin', progress: 'Starting' }
      overview = { ...overview, plans: [currentPlan], counts: { ...overview.counts, pending: 0, executing: args?.approve ? 1 : 0 } }
      return currentPlan
    }
    if (command === 'ops_plan_cancel') { currentPlan = { ...currentPlan, status: 'canceled' }; overview.plans = [currentPlan]; return currentPlan }
    if (command === 'ops_set_enabled') { overview.enabled = args?.enabled === true; overview.plans = []; overview.counts.pending = 0; return structuredClone(overview) }
    if (command === 'ops_grants_set') { overview.grants = args!.grants as OpsOverview['grants']; return structuredClone(overview) }
    throw new Error(`Unexpected command: ${command}`)
  })
})
afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
  document.body.innerHTML = ''
  vi.useRealTimers()
})

it('requires the exact server confirmation and submits only the immutable plan identity once', async () => {
  await render()
  await click('审批与历史')
  await click('查看计划')
  expect(host.textContent).toContain('ops@192.0.2.1:2222')
  expect(host.textContent).toContain('sudo -n systemctl restart test.service')
  expect(host.textContent).toContain('"supported": true')
  expect(button('批准并执行').disabled).toBe(true)
  const confirm = host.querySelector('.ops-approval-actions input') as HTMLInputElement
  await input(confirm, 's2')
  expect(button('批准并执行').disabled).toBe(true)
  await input(confirm, 's1')
  const approve = button('批准并执行')
  await act(async () => { approve.click(); approve.click() })
  expect(calls('ops_plan_decide')).toHaveLength(1)
  expect(calls('ops_plan_decide')[0][1]).toEqual({ planId: 'plan-1', hash: 'frozen-plan-hash', approve: true, confirmTarget: 's1' })
  expect(host.textContent).toContain('执行中')
  expect(host.querySelector('.ops-approval-actions')).toBeNull()
})

it('cancels an unexecuted plan and emergency stop invalidates pending work without replay', async () => {
  await render()
  await click('审批与历史')
  await click('查看计划')
  await click('取消计划')
  expect(calls('ops_plan_cancel')[0][1]).toEqual({ planId: 'plan-1' })
  expect(calls('ops_plan_decide')).toHaveLength(0)
  await click('概览')
  await click('紧急停用管理操作')
  expect(calls('ops_set_enabled')[0][1]).toEqual({ enabled: false })
  expect(host.textContent).toContain('已停用')
  expect(host.textContent).toContain('已开始的包管理不会被强行中断')
})

it('refreshes persisted execution state while keeping output collapsed and redacted', async () => {
  currentPlan = { ...currentPlan, status: 'executing', progress: 'Installing', startedAt: 1_800_000_010 }
  overview.plans = [currentPlan]
  await render()
  await click('审批与历史')
  const history = host.querySelector('input[type=checkbox]') as HTMLInputElement
  await act(async () => history.click())
  await click('查看计划')
  currentPlan = { ...currentPlan, status: 'failed', progress: 'Check remote package state', stdout: 'password=TEST_SECRET_VALUE\npartial changes', exitCode: 1, uncertain: true, finishedAt: 1_800_000_020 }
  overview.plans = [currentPlan]
  await act(async () => vi.advanceTimersByTimeAsync(5000))
  expect(host.textContent).toContain('远端最终状态不确定')
  expect(host.textContent).not.toContain('TEST_SECRET_VALUE')
  const output = [...host.querySelectorAll('details')].find(detail => detail.querySelector('summary')?.textContent?.includes('脱敏输出'))!
  expect(output.open).toBe(false)
  expect(output.textContent).toContain('partial changes')
  expect(host.textContent).toContain('"supported": true')
  expect(calls('ops_plan_decide')).toHaveLength(0)
  expect(calls('ops_overview').length).toBeGreaterThan(1)
})

it('preserves another server grant for the same token when adding a default read-only grant', async () => {
  overview.grants = [{ tokenId: 't1', serverId: 's2', tools: ['ops_capabilities'], operations: [], riskCeiling: 'medium', expiresAt: 2_000_000_000, allowPlan: false, revision: 1, identity: {} }]
  // Return backend identity metadata, never ask the UI to supply it.
  invokeMock.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
    if (command === 'ops_overview') return structuredClone(overview)
    if (command === 'ops_grants_set') {
      overview.grants = (args!.grants as OpsOverview['grants']).map(grant => ({ ...grant, revision: 2, identity: {} }))
      return structuredClone(overview)
    }
    throw new Error(command)
  })
  await render()
  await click('运维授权')
  await click('保存此服务器授权')
  const grants = calls('ops_grants_set')[0][1].grants as OpsOverview['grants']
  expect(calls('ops_grants_set')[0][1].expectedRevision).toBe(1)
  expect(grants).toHaveLength(2)
  expect(grants.map(grant => grant.serverId)).toEqual(['s2', 's1'])
  expect(grants[1]).toMatchObject({ tokenId: 't1', serverId: 's1', allowPlan: false, operations: [], tools: ['ops_capabilities', 'ops_plan_status'] })
  expect(grants[0]).not.toHaveProperty('identity')
  expect(grants[0]).not.toHaveProperty('revision')
})

it('fails closed for a mismatched plan detail and expired approval', async () => {
  currentPlan = { ...currentPlan, id: 'another-plan' }
  await render()
  await click('审批与历史')
  await click('查看计划')
  expect(host.querySelector('.ops-plan-detail')).toBeNull()
  expect(host.querySelector('[role=alert]')?.textContent).toContain('identity')
  currentPlan = { ...basePlan, expiresAt: 1_000_000_000 }
  overview.plans = [currentPlan]
  await click('刷新运维状态')
  await click('查看计划')
  expect(button('批准并执行').disabled).toBe(true)
  expect(calls('ops_plan_decide')).toHaveLength(0)
})

it('keeps the editing revision when polling observes another administrator change', async () => {
  overview.grants = [{ tokenId: 't1', serverId: 's1', tools: ['ops_capabilities'], operations: [], riskCeiling: 'medium', expiresAt: 2_000_000_000, allowPlan: false, revision: 1, identity: {} }]
  await render()
  await click('运维授权')
  await click('编辑')
  overview.grantsRevision = 2
  await act(async () => vi.advanceTimersByTimeAsync(5000))
  const fallback = invokeMock.getMockImplementation()!
  invokeMock.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
    if (command === 'ops_grants_set') throw new Error('Grants changed; refresh before saving')
    return fallback(command, args)
  })
  await click('保存此服务器授权')
  expect(calls('ops_grants_set')[0][1].expectedRevision).toBe(1)
  expect(host.querySelector('[role=alert]')?.textContent).toContain('refresh before saving')
  await act(async () => vi.advanceTimersByTimeAsync(5000))
  expect(host.querySelector('[role=alert]')?.textContent).toContain('refresh before saving')
})

it('does not call web management APIs in the desktop runtime', async () => {
  await render(true)
  expect(host.textContent).toContain('仅支持 Web/Docker')
  expect(invokeMock).not.toHaveBeenCalled()
})

it('does not turn a failed capability query into a supported capability', async () => {
  const fallback = invokeMock.getMockImplementation()!
  invokeMock.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
    if (command === 'ops_capabilities_get') throw new Error('sudo unavailable password=DO_NOT_RENDER')
    return fallback(command, args)
  })
  await render()
  await click('服务器能力')
  await click('只读检测能力')
  expect(host.textContent).toContain('未验证')
  expect(host.querySelector('[role=alert]')?.textContent).toContain('sudo unavailable')
  expect(host.textContent).not.toContain('DO_NOT_RENDER')
})

it('rejects capability results for another server and leaves absent capability fields unverified', async () => {
  const fallback = invokeMock.getMockImplementation()!
  let result = { serverId: 's2' }
  invokeMock.mockImplementation(async (command: string, args?: Record<string, unknown>) => command === 'ops_capabilities_get' ? result : fallback(command, args))
  await render()
  await click('服务器能力')
  await click('只读检测能力')
  expect(host.querySelector('[role=alert]')?.textContent).toContain('does not match')
  expect(host.querySelector('.ops-details-grid')).toBeNull()
  result = { serverId: 's1' }
  await click('只读检测能力')
  const rows = [...host.querySelectorAll('.ops-details-grid > div')]
  for (const label of ['Docker', 'systemd', '非交互 sudo 权限']) {
    expect(rows.find(row => row.querySelector('dt')?.textContent === label)?.querySelector('dd')?.textContent).toBe('未验证')
  }
})

it('discards an in-flight capability result after the selected target changes', async () => {
  const fallback = invokeMock.getMockImplementation()!
  let finish: (value: unknown) => void = () => {}
  invokeMock.mockImplementation(async (command: string, args?: Record<string, unknown>) => command === 'ops_capabilities_get' ? new Promise(resolve => { finish = resolve }) : fallback(command, args))
  await render()
  await click('服务器能力')
  await click('只读检测能力')
  const select = host.querySelector('select') as HTMLSelectElement
  await act(async () => { select.value = 's2'; select.dispatchEvent(new Event('change', { bubbles: true })) })
  await act(async () => finish({ serverId: 's1', system: { id: 'ubuntu', version: '24.04' } }))
  expect(host.querySelector('.ops-details-grid')).toBeNull()
  expect(host.textContent).toContain('未验证')
  expect(button('只读检测能力').disabled).toBe(false)
})
