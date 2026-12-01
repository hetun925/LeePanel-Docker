import { expect, it } from 'vitest'
import { readRestoredSessions } from '../src/lib/web/sessionRecovery'

it('rebuilds live session metadata using discovery only, without connecting or re-sending input', async () => {
  const calls: string[] = []
  const sessions = await readRestoredSessions(async <T>(command: string) => {
    calls.push(command)
    if (command !== 'ssh_sessions_list') throw new Error('Recovery must not execute or reconnect SSH')
    return [{ sessionId: 'same-live-shell', configId: 'saved-server', host: '127.0.0.1', port: 2222,
      username: 'fixture', authMode: 'direct_root', cols: 80, rows: 24,
      output: 'output already produced', outputSequence: 4 }] as T
  })
  expect(sessions).toEqual([{ sessionId: 'same-live-shell', configId: 'saved-server', name: '127.0.0.1',
    hostKey: '127.0.0.1_2222', username: 'fixture', initialSection: 'terminal',
    output: 'output already produced', outputSequence: 4 }])
  expect(calls).toEqual(['ssh_sessions_list'])
})

it('does not create a phantom tab from malformed or credential-bearing recovery data', async () => {
  const sessions = await readRestoredSessions(async <T>() => [
    null, { sessionId: 'missing-host' },
    { sessionId: 'valid', host: 'loopback', port: 22, username: 'fixture', output: '', outputSequence: 0,
      password: 'must-not-be-copied', passphrase: 'also-not-copied', privateKey: 'not-copied' },
  ] as T)
  expect(sessions).toHaveLength(1)
  expect(sessions[0].sessionId).toBe('valid')
  expect(sessions[0].configId).toBe('web-session-valid')
  expect(JSON.stringify(sessions)).not.toContain('copied')
})

it('handles empty recovery without issuing any SSH operation', async () => {
  const calls: string[] = []
  expect(await readRestoredSessions(async <T>(command: string) => { calls.push(command); return [] as T })).toEqual([])
  expect(calls).toEqual(['ssh_sessions_list'])
})
