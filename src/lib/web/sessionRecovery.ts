// Web-only authenticated SSH session recovery helpers.
//
// Discovers already-live backend SSH sessions owned by the current Web login
// via `ssh_sessions_list` without reconnecting, sending shell input, or
// handling any SSH credentials.

import { useEffect, useRef } from 'react'
import { listen } from './event'

export interface RestoredSshSession {
  sessionId: string
  configId: string
  name: string
  hostKey: string
  username: string
  initialSection: string
  output: string
  outputSequence: number
}

export type RecoveryInvoke = <T>(command: string, args?: Record<string, unknown>) => Promise<T>

function nonEmptyString(value: unknown): string | null {
  return typeof value === 'string' && value.trim().length > 0 ? value : null
}

function validPort(value: unknown): number {
  return typeof value === 'number' && Number.isInteger(value) && value >= 1 && value <= 65535
    ? value
    : 22
}

function validSequence(value: unknown): number {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0
    ? value
    : 0
}

/**
 * Discover already-live SSH sessions owned by the current authenticated Web
 * login. Strictly whitelists safe metadata fields and never copies credentials.
 */
export async function readRestoredSessions(invokeFn: RecoveryInvoke): Promise<RestoredSshSession[]> {
  const raw = await invokeFn<unknown>('ssh_sessions_list')
  if (!Array.isArray(raw)) return []

  const seen = new Set<string>()
  const restored: RestoredSshSession[] = []

  for (const item of raw) {
    if (!item || typeof item !== 'object') continue
    const record = item as Record<string, unknown>
    const sessionId = nonEmptyString(record.sessionId)
    const host = nonEmptyString(record.host)
    if (!sessionId || !host || seen.has(sessionId)) continue
    seen.add(sessionId)

    const port = validPort(record.port)
    const configId = nonEmptyString(record.configId) ?? `web-session-${sessionId}`
    const name = nonEmptyString(record.name) ?? host
    const username = typeof record.username === 'string' ? record.username : ''
    const output = typeof record.output === 'string' ? record.output : ''
    const outputSequence = validSequence(record.outputSequence)

    restored.push({
      sessionId,
      configId,
      name,
      hostKey: `${host}_${port}`,
      username,
      initialSection: 'terminal',
      output,
      outputSequence,
    })
  }

  return restored
}

/**
 * React hook for Web-only live SSH session recovery on initial mount.
 * Deduplicates discovery across StrictMode double-effects and ignores
 * responses arriving after unmount.
 */
export function useSshRecovery(
  enabled: boolean,
  invokeFn: RecoveryInvoke,
  restore: (sessions: RestoredSshSession[]) => void,
  fail: (error: unknown) => void,
  onReplacement?: (oldSessionId: string, newSessionId: string) => void,
): void {
  const requestRef = useRef<Promise<RestoredSshSession[]> | null>(null)
  const restoreRef = useRef(restore)
  const failRef = useRef(fail)
  const replacementRef = useRef(onReplacement)

  restoreRef.current = restore
  failRef.current = fail
  replacementRef.current = onReplacement

  useEffect(() => {
    if (!enabled) return
    let cancelled = false
    if (!requestRef.current) {
      requestRef.current = readRestoredSessions(invokeFn)
    }
    requestRef.current.then(
      (sessions) => {
        if (!cancelled) restoreRef.current(sessions)
      },
      (error) => {
        if (!cancelled) failRef.current(error)
      },
    )
    return () => {
      cancelled = true
    }
  }, [enabled, invokeFn])

  useEffect(() => {
    if (!enabled || !replacementRef.current) return
    let cancelled = false
    let unlistenFn: (() => void) | null = null

    listen<{ oldSessionId?: unknown; sessionId?: unknown }>('web-ssh-reconnected', (event) => {
      if (cancelled) return
      const oldSessionId = nonEmptyString(event.payload?.oldSessionId)
      const sessionId = nonEmptyString(event.payload?.sessionId)
      if (oldSessionId && sessionId) {
        replacementRef.current?.(oldSessionId, sessionId)
      }
    }).then((fn) => {
      if (cancelled) fn()
      else unlistenFn = fn
    }).catch(() => {})

    return () => {
      cancelled = true
      unlistenFn?.()
    }
  }, [enabled])
}
