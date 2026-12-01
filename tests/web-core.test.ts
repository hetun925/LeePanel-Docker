// @vitest-environment jsdom
import { afterEach, beforeAll, expect, it, vi } from 'vitest'
class Socket {
  onmessage: ((event: { data: string }) => void) | null = null
  close() {}
}
let core: typeof import('../src/lib/web/core')
let events: typeof import('../src/lib/web/event')
beforeAll(async () => {
  vi.stubGlobal('WebSocket', Socket)
  core = await import('../src/lib/web/core')
  events = await import('../src/lib/web/event')
})
afterEach(() => { events.resetEvents(); vi.unstubAllGlobals() })

it('seeds retained output from discovery before a recovered terminal subscribes', async () => {
  const descriptor = { sessionId: 'live', configId: 'target', host: '127.0.0.1', port: 2222,
    username: 'fixture', output: 'output before refresh', outputSequence: 7 }
  vi.stubGlobal('WebSocket', Socket)
  vi.stubGlobal('fetch', async () => new Response(JSON.stringify({ ok: true, data: [descriptor] }), {
    status: 200, headers: { 'content-type': 'application/json' },
  }))
  const received: unknown[] = []
  expect(await core.invoke('ssh_sessions_list')).toEqual([descriptor])
  const stop = await events.listen<{ data: string }>('ssh-output', event => received.push(event.payload.data))
  await new Promise(resolve => setTimeout(resolve, 5))
  stop()
  expect(received).toEqual(['output before refresh'])
})

it('rejects a late discovery response from the previous login before seeding its output', async () => {
  vi.stubGlobal('WebSocket', Socket)
  let resolve!: (response: Response) => void
  vi.stubGlobal('fetch', () => new Promise<Response>(done => { resolve = done }))
  const pending = core.invoke('ssh_sessions_list').then(value => ({ value }), error => ({ error }))
  events.resetEvents()
  events.ensureEvents()
  const received: unknown[] = []
  const stop = await events.listen('ssh-output', event => received.push(event.payload))
  resolve(new Response(JSON.stringify({ ok: true, data: [{ sessionId: 'previous-login-shell',
    output: 'PREVIOUS_LOGIN_RETAINED_OUTPUT', outputSequence: 7 }] }), { status: 200 }))
  const result = await pending
  await new Promise(done => setTimeout(done, 5))
  stop()
  expect(received).toEqual([])
  expect(result).toHaveProperty('error')
})

it('publishes the replacement session ID only after successful explicit reconnect', async () => {
  vi.stubGlobal('WebSocket', Socket)
  vi.stubGlobal('fetch', async () => new Response(JSON.stringify({ ok: true, data: 'new-live-shell' }), { status: 200 }))
  const received: unknown[] = []
  const stop = await events.listen('web-ssh-reconnected', event => received.push(event.payload))
  expect(await core.invoke('ssh_reconnect', { sessionId: 'old-shell' })).toBe('new-live-shell')
  stop()
  expect(received).toEqual([{ oldSessionId: 'old-shell', sessionId: 'new-live-shell' }])
})
