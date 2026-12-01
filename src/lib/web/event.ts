// Tauri event API replacement for the web build.
//
// A single authenticated WebSocket (/api/ws) multiplexes every server event.
// `listen()` keeps the Tauri shape: it returns a Promise that resolves to an
// unlisten function. `emit()` dispatches a local event (the original desktop
// app uses this for a few frontend-only notifications such as ssl-installed).

export interface WebEvent<T> {
  event: string
  id: number
  payload: T
}

type Handler<T> = (event: WebEvent<T>) => void
type AnyHandler = Handler<unknown>

interface SshOutputPayload {
  sessionId?: unknown
  data?: unknown
  sequence?: unknown
  replay?: unknown
}

interface ListenerEntry {
  handler: AnyHandler
  generation: number
  replaying: boolean
  queuedLive: WebEvent<unknown>[]
  replayTimer: number | null
  deliveredSeqBySession: Map<string, number>
}

interface CachedOutputEntry {
  message: WebEvent<unknown>
  sessionId: string | null
  sequence: number | null
}

const listeners = new Map<string, Set<ListenerEntry>>()
// Terminal components mount after ssh_connect / ssh_sessions_list returns, so
// retained output or early prompts can arrive before any listener exists. Keep
// a bounded rolling history and replay it in order without duplicating live
// chunks that arrive while deferred replay is queued.
const SSH_OUTPUT_HISTORY = 400
const sshOutputHistory: CachedOutputEntry[] = []
const highestSeqBySession = new Map<string, number>()

let socket: WebSocket | null = null
let reconnectTimer: number | null = null
let backoffMs = 500
let nextEventId = 1
let stopped = false
let eventGeneration = 0

function wsUrl(): string {
  const scheme = window.location.protocol === 'https:' ? 'wss' : 'ws'
  return `${scheme}://${window.location.host}/api/ws`
}

function parseSshOutput(payload: unknown): { sessionId: string | null; sequence: number | null; replay: boolean } {
  if (!payload || typeof payload !== 'object') {
    return { sessionId: null, sequence: null, replay: false }
  }
  const record = payload as SshOutputPayload
  const sessionId = typeof record.sessionId === 'string' && record.sessionId.length > 0 ? record.sessionId : null
  const sequence = typeof record.sequence === 'number' && Number.isSafeInteger(record.sequence) && record.sequence >= 0
    ? record.sequence
    : null
  const replay = record.replay === true
  return { sessionId, sequence, replay }
}

function shouldSkipBySequence(
  tracker: Map<string, number>,
  sessionId: string | null,
  sequence: number | null,
  replay: boolean,
): boolean {
  if (!sessionId || sequence === null) return false
  const prev = tracker.get(sessionId)
  if (prev !== undefined) {
    if (replay) {
      if (sequence < prev) return true
    } else if (sequence <= prev) {
      return true
    }
  }
  tracker.set(sessionId, prev === undefined ? sequence : Math.max(prev, sequence))
  return false
}

function recordSshOutputHistory(message: WebEvent<unknown>, sessionId: string | null, sequence: number | null, replay: boolean): boolean {
  if (sessionId && sequence !== null) {
    const prev = highestSeqBySession.get(sessionId)
    if (replay) {
      if (prev !== undefined && sequence < prev) {
        return false
      }
      // Replace older cached fragments for this session with the authoritative snapshot.
      for (let i = sshOutputHistory.length - 1; i >= 0; i -= 1) {
        const entry = sshOutputHistory[i]
        if (entry.sessionId === sessionId && (entry.sequence === null || entry.sequence <= sequence)) {
          sshOutputHistory.splice(i, 1)
        }
      }
      highestSeqBySession.set(sessionId, prev === undefined ? sequence : Math.max(prev, sequence))
    } else {
      if (prev !== undefined && sequence <= prev) {
        return false
      }
      highestSeqBySession.set(sessionId, sequence)
    }
  }

  sshOutputHistory.push({ message, sessionId, sequence })
  while (sshOutputHistory.length > SSH_OUTPUT_HISTORY) {
    sshOutputHistory.shift()
  }
  return true
}

function deliverToEntry(entry: ListenerEntry, message: WebEvent<unknown>): void {
  if (entry.generation !== eventGeneration) return
  if (message.event === 'ssh-output') {
    const meta = parseSshOutput(message.payload)
    if (shouldSkipBySequence(entry.deliveredSeqBySession, meta.sessionId, meta.sequence, meta.replay)) {
      return
    }
  }
  try {
    entry.handler(message)
  } catch (error) {
    console.error(`event handler for ${message.event} failed`, error)
  }
}

function dispatch(event: string, payload: unknown): void {
  if (event === 'web-session-expired') {
    resetEvents()
    if (typeof window !== 'undefined') {
      window.dispatchEvent(new Event('leepanel:auth-expired'))
    }
    return
  }

  const message: WebEvent<unknown> = { event, id: nextEventId++, payload }
  if (event === 'ssh-output') {
    const meta = parseSshOutput(payload)
    if (!recordSshOutputHistory(message, meta.sessionId, meta.sequence, meta.replay)) {
      return
    }
  }

  const set = listeners.get(event)
  if (!set) return
  for (const entry of Array.from(set)) {
    if (entry.generation !== eventGeneration) continue
    if (entry.replaying) {
      entry.queuedLive.push(message)
    } else {
      deliverToEntry(entry, message)
    }
  }
}

function scheduleReconnect(gen: number): void {
  if (stopped || gen !== eventGeneration || reconnectTimer !== null) return
  reconnectTimer = window.setTimeout(() => {
    reconnectTimer = null
    if (stopped || gen !== eventGeneration) return
    connect()
  }, backoffMs)
  backoffMs = Math.min(backoffMs * 2, 30_000)
}

function connect(): void {
  if (stopped || socket) return
  const myGen = eventGeneration
  let ws: WebSocket
  try {
    ws = new WebSocket(wsUrl())
  } catch {
    scheduleReconnect(myGen)
    return
  }
  socket = ws

  ws.onopen = () => {
    if (socket !== ws || myGen !== eventGeneration) return
    backoffMs = 500
  }

  ws.onmessage = (message) => {
    if (socket !== ws || myGen !== eventGeneration) return
    if (typeof message.data !== 'string') return
    let parsed: unknown
    try {
      parsed = JSON.parse(message.data)
    } catch {
      return
    }
    if (!parsed || typeof parsed !== 'object') return
    const record = parsed as Record<string, unknown>
    if (typeof record.event !== 'string') return
    dispatch(record.event, record.payload)
  }

  ws.onerror = () => {
    // onclose follows and handles the reconnect.
  }

  ws.onclose = () => {
    if (socket !== ws || myGen !== eventGeneration) return
    socket = null
    scheduleReconnect(myGen)
  }
}

/** Current authenticated event generation; increments on resetEvents(). */
export function getEventGeneration(): number {
  return eventGeneration
}

/** Seed retained SSH output snapshot from authenticated session discovery. */
export function seedSshOutput(sessionId: string, data: string, sequence?: number): void {
  if (!sessionId || !data) return
  dispatch('ssh-output', {
    sessionId,
    data,
    ...(typeof sequence === 'number' && Number.isSafeInteger(sequence) && sequence >= 0 ? { sequence } : {}),
    replay: true,
  })
}

/** Open the event socket eagerly (after login) so no early events are missed. */
export function ensureEvents(): void {
  stopped = false
  connect()
}

/** Close the socket, invalidate listeners, and stop reconnecting (logout / session expiry). */
export function resetEvents(): void {
  eventGeneration += 1
  stopped = true
  if (reconnectTimer !== null) {
    window.clearTimeout(reconnectTimer)
    reconnectTimer = null
  }
  if (socket) {
    const ws = socket
    socket = null
    try {
      ws.onopen = null
      ws.onmessage = null
      ws.onerror = null
      ws.onclose = null
      ws.close()
    } catch {
      /* ignore */
    }
  }
  for (const set of listeners.values()) {
    for (const entry of set) {
      if (entry.replayTimer !== null) {
        window.clearTimeout(entry.replayTimer)
        entry.replayTimer = null
      }
      entry.queuedLive.length = 0
    }
  }
  listeners.clear()
  sshOutputHistory.length = 0
  highestSeqBySession.clear()
  backoffMs = 500
}

export async function listen<T>(event: string, handler: Handler<T>): Promise<() => void> {
  ensureEvents()
  const myGen = eventGeneration
  let set = listeners.get(event)
  if (!set) {
    set = new Set<ListenerEntry>()
    listeners.set(event, set)
  }
  const snapshot = event === 'ssh-output' && sshOutputHistory.length > 0
    ? sshOutputHistory.map(item => item.message)
    : []
  const entry: ListenerEntry = {
    handler: handler as AnyHandler,
    generation: myGen,
    replaying: snapshot.length > 0,
    queuedLive: [],
    replayTimer: null,
    deliveredSeqBySession: new Map(),
  }
  set.add(entry)

  if (snapshot.length > 0) {
    // Replay cached history after the caller finishes wiring up, while queuing
    // any live output arriving in the meantime so order is preserved without
    // redelivering live messages.
    entry.replayTimer = window.setTimeout(() => {
      entry.replayTimer = null
      if (myGen !== eventGeneration || !set?.has(entry)) {
        entry.queuedLive.length = 0
        entry.replaying = false
        return
      }
      const deliveredIds = new Set<number>()
      for (const message of snapshot) {
        if (myGen !== eventGeneration || !set?.has(entry)) break
        deliveredIds.add(message.id)
        deliverToEntry(entry, message)
      }
      const queued = entry.queuedLive.splice(0)
      entry.replaying = false
      for (const message of queued) {
        if (myGen !== eventGeneration || !set?.has(entry)) break
        if (deliveredIds.has(message.id)) continue
        deliverToEntry(entry, message)
      }
    }, 0)
  }

  return () => {
    if (entry.replayTimer !== null) {
      window.clearTimeout(entry.replayTimer)
      entry.replayTimer = null
    }
    entry.queuedLive.length = 0
    entry.replaying = false
    set?.delete(entry)
  }
}

/** Local dispatch with the same event shape as the server. */
export async function emit<T>(event: string, payload?: T): Promise<void> {
  dispatch(event, payload)
}

export function emitLocal<T>(event: string, payload: T): void {
  dispatch(event, payload)
}

// Reconnect immediately when the browser comes back online.
if (typeof window !== 'undefined') {
  window.addEventListener('online', () => {
    if (stopped) return
    if (reconnectTimer !== null) {
      window.clearTimeout(reconnectTimer)
      reconnectTimer = null
    }
    backoffMs = 500
    connect()
  })
  window.addEventListener('leepanel:auth-expired', () => {
    resetEvents()
  })
}
