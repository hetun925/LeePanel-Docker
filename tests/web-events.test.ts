// @vitest-environment jsdom
import { afterEach, beforeAll, beforeEach, expect, it, vi } from 'vitest'

// The transport is the only external boundary. Exercise the actual dispatcher,
// cache and timers with late callbacks that browsers can queue before close().
class Socket {
  static instances: Socket[] = []
  onopen: (() => void) | null = null
  onclose: (() => void) | null = null
  onerror: (() => void) | null = null
  onmessage: ((message: { data: string }) => void) | null = null
  closeCalls = 0
  constructor(readonly url: string) { Socket.instances.push(this) }
  close() { this.closeCalls += 1 }
  message(event: string, payload: unknown) {
    this.onmessage?.({ data: JSON.stringify({ event, payload }) })
  }
}
let events: typeof import('../src/lib/web/event')
const unlisten: Array<() => void> = []
beforeAll(async () => {
  vi.stubGlobal('WebSocket', Socket)
  events = await import('../src/lib/web/event')
})
beforeEach(() => {
  vi.useFakeTimers()
  Socket.instances = []
  events.ensureEvents()
})
afterEach(() => {
  unlisten.splice(0).forEach(fn => fn())
  events.resetEvents()
  vi.useRealTimers()
})

it('does not deliver a late message from a socket closed at logout into a later login', async () => {
  const oldReceived: string[] = []
  const newReceived: string[] = []
  const old = Socket.instances[0]
  unlisten.push(await events.listen<{ data: string }>('ssh-output', event => oldReceived.push(event.payload.data)))
  events.resetEvents()
  expect(old.closeCalls).toBe(1)
  events.ensureEvents()
  unlisten.push(await events.listen<{ data: string }>('ssh-output', event => newReceived.push(event.payload.data)))
  const current = Socket.instances.at(-1)!
  old.message('ssh-output', { sessionId: 'old', data: 'OLD_LOGIN_OUTPUT' })
  current.message('ssh-output', { sessionId: 'current', data: 'current output' })
  expect(oldReceived).toEqual([])
  expect(newReceived).toEqual(['current output'])
})

it('clears prior-login output before a new authenticated event stream is opened', async () => {
  Socket.instances[0].message('ssh-output', { sessionId: 'old', data: 'OLD_REPLAY_OUTPUT' })
  events.resetEvents()
  events.ensureEvents()
  const received: string[] = []
  unlisten.push(await events.listen<{ data: string }>('ssh-output', event => received.push(event.payload.data)))
  vi.runOnlyPendingTimers()
  expect(received).toEqual([])
})

it('does not redeliver live output arriving between subscription and cached replay', async () => {
  const current = Socket.instances[0]
  current.message('ssh-output', { sessionId: 'live', data: 'before listener' })
  const received: string[] = []
  unlisten.push(await events.listen<{ data: string }>('ssh-output', event => received.push(event.payload.data)))
  current.message('ssh-output', { sessionId: 'live', data: 'after listener' })
  vi.runOnlyPendingTimers()
  expect(received.filter(text => text === 'after listener')).toHaveLength(1)
  expect(received).toEqual(['before listener', 'after listener'])
})

it('cancels deferred replay work when the authenticated event generation ends', async () => {
  Socket.instances[0].message('ssh-output', { sessionId: 'old', data: 'QUEUED_OLD_OUTPUT' })
  const received: string[] = []
  unlisten.push(await events.listen<{ data: string }>('ssh-output', event => received.push(event.payload.data)))
  events.resetEvents()
  vi.runOnlyPendingTimers()
  expect(received).toEqual([])
})

it('does not deliver new-login events to listeners registered by the previous login', async () => {
  const oldReceived: string[] = []
  const old = Socket.instances[0]
  unlisten.push(await events.listen<{ data: string }>('ssh-output', event => oldReceived.push(event.payload.data)))
  events.resetEvents()
  events.ensureEvents()
  const newReceived: string[] = []
  unlisten.push(await events.listen<{ data: string }>('ssh-output', event => newReceived.push(event.payload.data)))
  Socket.instances.at(-1)!.message('ssh-output', { sessionId: 'current', data: 'CURRENT_LOGIN_OUTPUT' })
  expect(oldReceived).toEqual([])
  expect(newReceived).toEqual(['CURRENT_LOGIN_OUTPUT'])
})

it('ignores a stale close instead of scheduling a reconnect for the new socket', () => {
  const old = Socket.instances[0]
  events.resetEvents()
  events.ensureEvents()
  vi.clearAllTimers()
  old.onclose?.()
  expect(vi.getTimerCount()).toBe(0)
})

it('deduplicates overlapping snapshot and live output by backend sequence', async () => {
  const received: string[] = []
  unlisten.push(await events.listen<{ data: string }>('ssh-output', event => received.push(event.payload.data)))
  Socket.instances[0].message('ssh-output', { sessionId: 'same-shell', data: 'snapshot', sequence: 3, replay: true })
  Socket.instances[0].message('ssh-output', { sessionId: 'same-shell', data: 'already in snapshot', sequence: 2 })
  Socket.instances[0].message('ssh-output', { sessionId: 'same-shell', data: 'next output', sequence: 4 })
  Socket.instances[0].message('ssh-output', { sessionId: 'same-shell', data: 'duplicate next output', sequence: 4 })
  expect(received).toEqual(['snapshot', 'next output'])
})

it('replaces cached output with a newer replay snapshot for newly mounted terminals', async () => {
  const current = Socket.instances[0]
  current.message('ssh-output', { sessionId: 'same-shell', data: 'old fragment', sequence: 1 })
  current.message('ssh-output', { sessionId: 'same-shell', data: 'complete retained snapshot', sequence: 5, replay: true })
  const received: string[] = []
  unlisten.push(await events.listen<{ data: string }>('ssh-output', event => received.push(event.payload.data)))
  vi.runOnlyPendingTimers()
  expect(received).toEqual(['complete retained snapshot'])
})

it('reports backend authentication expiry and stops the event transport', () => {
  const expired = vi.fn()
  window.addEventListener('leepanel:auth-expired', expired)
  try {
    Socket.instances[0].message('web-session-expired', {})
    expect(expired).toHaveBeenCalledTimes(1)
    expect(vi.getTimerCount()).toBe(0)
  } finally {
    window.removeEventListener('leepanel:auth-expired', expired)
  }
})
