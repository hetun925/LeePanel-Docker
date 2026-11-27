// Web authentication helpers for the headless LeePanel server.
//
// The session itself lives in an HttpOnly cookie set by the server. The CSRF
// token is kept in memory only (never localStorage/sessionStorage) and is
// re-fetched from /api/auth/me after a page reload.

export interface SessionInfo {
  authenticated?: boolean
  username?: string
  csrf?: string
  csrfToken?: string
}

export type AuthErrorCode = 'invalid' | 'rate' | 'network' | 'unknown'

export class AuthError extends Error {
  code: AuthErrorCode
  status: number

  constructor(message: string, code: AuthErrorCode, status = 0) {
    super(message)
    this.name = 'AuthError'
    this.code = code
    this.status = status
  }
}

let csrfToken: string | null = null
let lastAuthEvent = 0

function rememberToken(data: unknown): void {
  if (!data || typeof data !== 'object') return
  const record = data as Record<string, unknown>
  const token = record.csrf ?? record.csrfToken
  if (typeof token === 'string' && token.length > 0) csrfToken = token
}

export function getCsrfToken(): string | null {
  return csrfToken
}

export function clearCsrfToken(): void {
  csrfToken = null
}

/** Notify the shell that the session is no longer valid. */
export function notifyAuthExpired(): void {
  const now = Date.now()
  if (now - lastAuthEvent < 500) return
  lastAuthEvent = now
  clearCsrfToken()
  window.dispatchEvent(new Event('leepanel:auth-expired'))
}

async function readBody(response: Response): Promise<unknown> {
  const text = await response.text()
  if (!text) return null
  try {
    return JSON.parse(text)
  } catch {
    return text
  }
}

function errorMessage(body: unknown, fallback: string): string {
  if (body && typeof body === 'object') {
    const record = body as Record<string, unknown>
    if (typeof record.error === 'string' && record.error) return record.error
    if (typeof record.message === 'string' && record.message) return record.message
  }
  if (typeof body === 'string' && body) return body
  return fallback
}

export interface ApiOptions {
  /** Return the whole JSON body (login/me) instead of body.data. */
  raw?: boolean
  /** Do not emit leepanel:auth-expired for an expected 401. */
  quietAuth?: boolean
}

/** Same-origin JSON request with the in-memory CSRF token attached. */
export async function apiFetch(path: string, init: RequestInit = {}, options: ApiOptions = {}): Promise<unknown> {
  const method = (init.method ?? 'GET').toUpperCase()
  const headers = new Headers(init.headers)
  if (init.body !== undefined && !headers.has('Content-Type')) {
    headers.set('Content-Type', 'application/json')
  }
  if (method !== 'GET' && method !== 'HEAD' && csrfToken) {
    headers.set('X-CSRF-Token', csrfToken)
  }

  let response: Response
  try {
    response = await fetch(path, {
      credentials: 'same-origin',
      ...init,
      headers,
    })
  } catch (error) {
    throw new AuthError(String(error), 'network')
  }

  const body = await readBody(response)

  if (response.status === 401) {
    if (!options.quietAuth) notifyAuthExpired()
    throw new AuthError(errorMessage(body, 'session expired'), 'invalid', 401)
  }
  if (!response.ok) {
    const code: AuthErrorCode = response.status === 429 ? 'rate' : 'unknown'
    throw new AuthError(errorMessage(body, `HTTP ${response.status}`), code, response.status)
  }

  if (body && typeof body === 'object') {
    const record = body as Record<string, unknown>
    if (record.ok === false) {
      throw new AuthError(errorMessage(body, 'request failed'), 'unknown', response.status)
    }
    if (!options.raw && Object.prototype.hasOwnProperty.call(record, 'data')) {
      return record.data
    }
  }
  return body
}

export async function fetchSession(): Promise<SessionInfo | null> {
  try {
    const body = await apiFetch('/api/auth/me', {}, { raw: true, quietAuth: true })
    if (!body || typeof body !== 'object') return null
    const info = body as SessionInfo
    if (info.authenticated === false) return null
    rememberToken(info)
    return info
  } catch (error) {
    if (error instanceof AuthError && error.status === 401) return null
    throw error
  }
}

export async function login(password: string): Promise<SessionInfo> {
  const body = await apiFetch(
    '/api/auth/login',
    { method: 'POST', body: JSON.stringify({ password }) },
    { raw: true, quietAuth: true },
  )
  if (!body || typeof body !== 'object') {
    throw new AuthError('invalid login response', 'unknown')
  }
  rememberToken(body)
  return body as SessionInfo
}

export async function logout(): Promise<void> {
  try {
    await apiFetch('/api/auth/logout', { method: 'POST' }, { quietAuth: true })
  } catch {
    // Logging out locally must succeed even if the session already expired.
  } finally {
    clearCsrfToken()
  }
}

/** Copy a request body as raw bytes with the CSRF header (used for keys/uploads). */
export async function rawFetch(path: string): Promise<Response> {
  const headers = new Headers()
  if (csrfToken) headers.set('X-CSRF-Token', csrfToken)
  const response = await fetch(path, {
    method: 'POST',
    credentials: 'same-origin',
    headers,
  })
  if (response.status === 401) {
    notifyAuthExpired()
    throw new AuthError('session expired', 'invalid', 401)
  }
  return response
}

/** Upload raw bytes (private keys) to the server vault. */
export async function uploadKey(name: string, data: Blob): Promise<string> {
  const headers = new Headers({ 'Content-Type': 'application/octet-stream' })
  if (csrfToken) headers.set('X-CSRF-Token', csrfToken)
  let response: Response
  try {
    response = await fetch(`/api/keys?name=${encodeURIComponent(name)}`, {
      method: 'POST',
      credentials: 'same-origin',
      headers,
      body: data,
    })
  } catch (error) {
    throw new AuthError(String(error), 'network')
  }
  if (response.status === 401) {
    notifyAuthExpired()
    throw new AuthError('session expired', 'invalid', 401)
  }
  const body = await readBody(response)
  if (!response.ok) {
    throw new AuthError(errorMessage(body, 'key upload failed'), 'unknown', response.status)
  }
  const record = body && typeof body === 'object' ? (body as Record<string, unknown>) : null
  const dataRecord = record && record.data && typeof record.data === 'object'
    ? (record.data as Record<string, unknown>)
    : null
  const ref = dataRecord?.ref ?? record?.ref
  if (typeof ref !== 'string' || !ref) {
    throw new AuthError('server did not return a key reference', 'unknown')
  }
  return ref
}

export async function readKeyText(ref: string): Promise<string> {
  const id = ref.startsWith('vault-key:') ? ref.slice('vault-key:'.length) : ref
  const response = await fetch(`/api/keys/${encodeURIComponent(id)}`, {
    credentials: 'same-origin',
  })
  if (response.status === 401) {
    notifyAuthExpired()
    throw new AuthError('session expired', 'invalid', 401)
  }
  const text = await response.text()
  if (!response.ok) {
    let parsed: unknown = text
    try { parsed = JSON.parse(text) } catch { /* plain text error */ }
    throw new AuthError(errorMessage(parsed, 'key download failed'), 'unknown', response.status)
  }
  try {
    const parsed = JSON.parse(text) as Record<string, unknown>
    const data = parsed.data && typeof parsed.data === 'object'
      ? (parsed.data as Record<string, unknown>)
      : parsed
    if (typeof data.content === 'string') return data.content
  } catch {
    // Plain text response is the expected format.
  }
  return text
}
