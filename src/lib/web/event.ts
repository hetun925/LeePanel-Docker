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

const listeners = new Map<string, Set<AnyHandler>>()
// Terminal components mount after ssh_connect returns, so the shell banner and
// first prompt can arrive before any listener exists. Keep a small rolling
// history of output and replay it to newly attached terminal listeners.
// (Output produced while the WebSocket itself is down is still not replayed;
// that is documented as a known limitation.)
const SSH_OUTPUT_HISTORY = 400
const sshOutputHistory: WebEvent<unknown>[] = []
let socket: WebSocket | null = null
let reconnectTimer: number | null = null
let backoffMs = 500
let nextEventId = 1
let stopped = false

function wsUrl(): string {
  const scheme = window.location.protocol === 'https:' ? 'wss' : 'ws'
  return `${scheme}://${window.location.host}/api/ws`
}

function dispatch(event: string, payload: unknown): void {
  const message: WebEvent<unknown> = { event, id: nextEventId++, payload }
  if (event === 'ssh-output') {
    sshOutputHistory.push(message)
    if (sshOutputHistory.length > SSH_OUTPUT_HISTORY) sshOutputHistory.shift()
  }
  const set = listeners.get(event)
  if (!set) return
  for (const handler of Array.from(set)) {
    try {
      handler(message)
    } catch (error) {
      console.error(`event handler for ${event} failed`, error)
    }
  }
}

function scheduleReconnect(): void {
  if (stopped || reconnectTimer !== null) return
  reconnectTimer = window.setTimeout(() => {
    reconnectTimer = null
    connect()
  }, backoffMs)
  backoffMs = Math.min(backoffMs * 2, 30_000)
}

function connect(): void {
  if (stopped || socket) return
  let ws: WebSocket
  try {
    ws = new WebSocket(wsUrl())
  } catch {
    scheduleReconnect()
    return
  }
  socket = ws

  ws.onopen = () => {
    backoffMs = 500
  }

  ws.onmessage = (message) => {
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
    if (socket === ws) socket = null
    scheduleReconnect()
  }
}

/** Open the event socket eagerly (after login) so no early events are missed. */
export function ensureEvents(): void {
  stopped = false
  connect()
}

/** Close the socket and stop reconnecting (logout / session expiry). */
export function resetEvents(): void {
  stopped = true
  if (reconnectTimer !== null) {
    window.clearTimeout(reconnectTimer)
    reconnectTimer = null
  }
  if (socket) {
    const ws = socket
    socket = null
    try { ws.close() } catch { /* ignore */ }
  }
  sshOutputHistory.length = 0
  backoffMs = 500
}

export async function listen<T>(event: string, handler: Handler<T>): Promise<() => void> {
  let set = listeners.get(event)
  if (!set) {
    set = new Set<AnyHandler>()
    listeners.set(event, set)
  }
  set.add(handler as AnyHandler)
  ensureEvents()
  if (event === 'ssh-output' && sshOutputHistory.length > 0) {
    // Replay after the caller has finished wiring up; the terminal filters by
    // sessionId, so output from other sessions is ignored.
    window.setTimeout(() => {
      if (!set?.has(handler as AnyHandler)) return
      for (const message of sshOutputHistory) {
        try {
          handler(message as WebEvent<T>)
        } catch (error) {
          console.error('ssh-output replay handler failed', error)
          break
        }
      }
    }, 0)
  }
  return () => {
    set?.delete(handler as AnyHandler)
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
