// @vitest-environment jsdom
import { act, StrictMode, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import * as recovery from '../src/lib/web/sessionRecovery'
import { resetEvents } from '../src/lib/web/event'

Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })
let root: Root | undefined
const host = document.createElement('div')
document.body.appendChild(host)
beforeEach(() => { vi.stubGlobal('WebSocket', class { close() {} }) })
afterEach(async () => { if (root) await act(async () => root!.unmount()); root = undefined; resetEvents(); vi.unstubAllGlobals() })

const descriptor = { sessionId: 'live-shell', configId: 'saved-id', host: '127.0.0.1', port: 2222,
  username: 'fixture', output: 'old command output', outputSequence: 3 }

type RecoveryHook = (enabled: boolean, invoke: <T>(command: string) => Promise<T>,
  restore: (sessions: recovery.RestoredSshSession[]) => void, fail: (error: unknown) => void,
  onReplacement?: (oldSessionId: string, newSessionId: string) => void) => void
const useRecovery = (recovery as unknown as { useSshRecovery?: RecoveryHook }).useSshRecovery

it('restores a tab exactly once in StrictMode using discovery, never SSH connect or input', async () => {
  expect(useRecovery, 'the application must have a mounted recovery path').toBeTypeOf('function')
  const calls: string[] = []
  const invoke = async <T,>(command: string) => { calls.push(command); return [descriptor] as T }
  function Consumer() {
    const [sessions, setSessions] = useState<recovery.RestoredSshSession[]>([])
    useRecovery!(true, invoke, setSessions, () => {})
    return <div>{sessions.map(session => <button key={session.sessionId}>{session.sessionId}:{session.output}</button>)}</div>
  }
  root = createRoot(host)
  await act(async () => root!.render(<StrictMode><Consumer /></StrictMode>))
  expect(host.textContent).toBe('live-shell:old command output')
  expect(host.querySelectorAll('button')).toHaveLength(1)
  expect(calls).toEqual(['ssh_sessions_list'])
})

it('ignores a recovery response arriving after the authenticated component unmounts', async () => {
  expect(useRecovery).toBeTypeOf('function')
  let resolve!: (value: unknown) => void
  const pending = new Promise(done => { resolve = done })
  const received: unknown[] = []
  const invoke = <T,>() => pending as Promise<T>
  const restore = (sessions: recovery.RestoredSshSession[]) => { received.push(sessions) }
  function Consumer() { useRecovery!(true, invoke, restore, () => {}); return null }
  root = createRoot(host)
  await act(async () => root!.render(<Consumer />))
  await act(async () => root!.unmount())
  root = undefined
  await act(async () => resolve([descriptor]))
  expect(received).toEqual([])
})

it('does not request a Web-only discovery command in desktop mode', async () => {
  expect(useRecovery).toBeTypeOf('function')
  const calls: string[] = []
  const invoke = async <T,>(command: string) => { calls.push(command); return [] as T }
  function Consumer() { useRecovery!(false, invoke, () => {}, () => {}); return <div>desktop</div> }
  root = createRoot(host)
  await act(async () => root!.render(<Consumer />))
  expect(host.textContent).toBe('desktop')
  expect(calls).toEqual([])
})

it('switches only the matching tab to the explicit reconnect replacement SID', async () => {
  class Socket { close() {} }
  vi.stubGlobal('WebSocket', Socket)
  const events = await import('../src/lib/web/event')
  const invoke = async <T,>() => [descriptor] as T
  function Consumer() {
    const [sessions, setSessions] = useState<recovery.RestoredSshSession[]>([])
    useRecovery!(true, invoke, setSessions, () => {}, (oldSessionId, sessionId) => {
      setSessions(previous => previous.map(session => session.sessionId === oldSessionId ? { ...session, sessionId } : session))
    })
    return <div>{sessions.map(session => session.sessionId).join(',')}</div>
  }
  try {
    root = createRoot(host)
    await act(async () => root!.render(<Consumer />))
    expect(host.textContent).toBe('live-shell')
    await act(async () => events.emitLocal('web-ssh-reconnected', { oldSessionId: 'other', sessionId: 'ignored' }))
    expect(host.textContent).toBe('live-shell')
    await act(async () => events.emitLocal('web-ssh-reconnected', { oldSessionId: 'live-shell', sessionId: 'replacement' }))
    expect(host.textContent).toBe('replacement')
  } finally { events.resetEvents(); vi.unstubAllGlobals() }
})
