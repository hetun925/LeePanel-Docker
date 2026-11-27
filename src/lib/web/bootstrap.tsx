// Web entry gate: session check + login page, then the original <App/>.
//
// main.tsx (wired by the backend owner) calls mountWeb() in the web build.

import { StrictMode, useCallback, useEffect, useState, type CSSProperties, type FormEvent } from 'react'
import { createRoot } from 'react-dom/client'
import App from '../../App'
import { isChinesePreferred, syncLanguageFromBackend } from '../../i18n'
import { AuthError, fetchSession, login, logout } from './auth'
import { ensureEvents, resetEvents } from './event'

// Browsers only expose crypto.randomUUID()/navigator.clipboard in secure
// contexts (HTTPS or localhost). A NAS accessed over plain http://<LAN-IP> is
// not one, so connection creation and copy would break. Provide small
// fallbacks; TOTP still needs Web Crypto and is documented under HTTPS.
function legacyCopy(text: string): boolean {
  const area = document.createElement('textarea')
  area.value = text
  area.setAttribute('readonly', '')
  area.style.position = 'fixed'
  area.style.top = '0'
  area.style.opacity = '0'
  document.body.appendChild(area)
  area.select()
  let ok = false
  try {
    ok = document.execCommand('copy')
  } catch {
    ok = false
  }
  area.remove()
  return ok
}

function installInsecureOriginCompat(): void {
  const webCrypto = window.crypto as Crypto & { randomUUID?: () => string }
  if (typeof webCrypto.randomUUID !== 'function') {
    try {
      Object.defineProperty(webCrypto, 'randomUUID', {
        configurable: true,
        value: () => {
          const bytes = new Uint8Array(16)
          webCrypto.getRandomValues(bytes)
          bytes[6] = (bytes[6] & 0x0f) | 0x40
          bytes[8] = (bytes[8] & 0x3f) | 0x80
          const hex = Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('')
          return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`
        },
      })
    } catch {
      /* object is frozen; App will surface the original error */
    }
  }
  if (!navigator.clipboard) {
    try {
      Object.defineProperty(navigator, 'clipboard', {
        configurable: true,
        value: {
          writeText: async (text: string) => {
            if (!legacyCopy(text)) throw new Error('clipboard copy unavailable')
          },
          readText: async () => {
            throw new Error('clipboard read requires a secure context; paste with Ctrl+V')
          },
        },
      })
    } catch {
      /* leave as-is */
    }
  }
}

installInsecureOriginCompat()

type Phase = 'loading' | 'login' | 'app'

function isChinese(): boolean {
  return isChinesePreferred()
}

function describeLoginError(error: unknown): string {
  const zh = isChinese()
  if (error instanceof AuthError) {
    if (error.code === 'invalid') return zh ? '口令错误' : 'Incorrect password'
    if (error.code === 'rate') return zh ? '尝试次数过多，请稍后再试' : 'Too many attempts. Try again later.'
    if (error.code === 'network') return zh ? '无法连接服务器' : 'Cannot reach the server'
  }
  return String(error)
}

const page: CSSProperties = {
  minHeight: '100vh',
  display: 'flex',
  alignItems: 'center',
  justifyContent: 'center',
  background: 'var(--bg, #0d1117)',
  color: 'var(--text, #c9d1d9)',
  padding: 24,
  boxSizing: 'border-box',
}

const card: CSSProperties = {
  width: '100%',
  maxWidth: 380,
  background: 'var(--bg-panel, #161b22)',
  border: '1px solid var(--border, #30363d)',
  borderRadius: 12,
  padding: 28,
  boxShadow: '0 12px 40px rgba(0,0,0,0.35)',
}

const inputStyle: CSSProperties = {
  width: '100%',
  boxSizing: 'border-box',
  padding: '10px 12px',
  borderRadius: 8,
  border: '1px solid var(--border, #30363d)',
  background: 'var(--bg-subtle, #21262d)',
  color: 'var(--text-strong, #e6edf3)',
  fontSize: 14,
  outline: 'none',
}

const buttonStyle: CSSProperties = {
  width: '100%',
  padding: '10px 12px',
  borderRadius: 8,
  border: 'none',
  background: 'var(--accent-strong, #1f6feb)',
  color: '#fff',
  fontSize: 14,
  fontWeight: 600,
  cursor: 'pointer',
}

function WebGate() {
  const [phase, setPhase] = useState<Phase>('loading')
  const [password, setPassword] = useState('')
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const zh = isChinese()

  useEffect(() => {
    let cancelled = false
    fetchSession()
      .then((session) => {
        if (cancelled) return
        if (session) {
          ensureEvents()
          void syncLanguageFromBackend()
          setPhase('app')
        } else {
          setPhase('login')
        }
      })
      .catch((err) => {
        if (cancelled) return
        setError(String(err))
        setPhase('login')
      })

    const onExpired = () => {
      resetEvents()
      setError(zh ? '会话已过期，请重新登录' : 'Session expired. Please sign in again.')
      setPhase('login')
    }
    const onLoggedOut = () => {
      resetEvents()
      setPassword('')
      setError('')
      setPhase('login')
    }
    window.addEventListener('leepanel:auth-expired', onExpired)
    window.addEventListener('leepanel:logged-out', onLoggedOut)
    return () => {
      cancelled = true
      window.removeEventListener('leepanel:auth-expired', onExpired)
      window.removeEventListener('leepanel:logged-out', onLoggedOut)
    }
  }, [zh])

  const submit = useCallback(async (event: FormEvent) => {
    event.preventDefault()
    if (busy || !password) return
    setBusy(true)
    setError('')
    try {
      await login(password)
      setPassword('')
      await syncLanguageFromBackend()
      ensureEvents()
      setPhase('app')
    } catch (err) {
      setError(describeLoginError(err))
    } finally {
      setBusy(false)
    }
  }, [busy, password])

  if (phase === 'loading') {
    return (
      <div style={page}>
        <div style={{ color: 'var(--text-muted, #8b949e)', fontSize: 14 }}>
          {zh ? '正在加载 LeePanel…' : 'Loading LeePanel…'}
        </div>
      </div>
    )
  }

  if (phase === 'login') {
    return (
      <div style={page}>
        <form style={card} onSubmit={submit}>
          <div style={{ fontSize: 22, fontWeight: 700, color: 'var(--text-heading, #f0f6fc)' }}>
            LeePanel <span style={{ color: 'var(--accent, #58a6ff)' }}>Web</span>
          </div>
          <div style={{ marginTop: 6, marginBottom: 20, fontSize: 13, color: 'var(--text-muted, #8b949e)' }}>
            {zh ? '请输入管理员口令（默认用户名 admin）' : 'Enter the administrator password (default user: admin)'}
          </div>
          <input
            style={inputStyle}
            type="password"
            autoFocus
            autoComplete="current-password"
            placeholder={zh ? '管理员口令' : 'Administrator password'}
            value={password}
            disabled={busy}
            onChange={(event) => setPassword(event.target.value)}
          />
          {error ? (
            <div style={{ marginTop: 10, fontSize: 13, color: 'var(--red, #f85149)' }}>{error}</div>
          ) : null}
          <button
            style={{ ...buttonStyle, marginTop: 18, opacity: busy || !password ? 0.6 : 1 }}
            type="submit"
            disabled={busy || !password}
          >
            {busy ? (zh ? '登录中…' : 'Signing in…') : (zh ? '登录' : 'Sign in')}
          </button>
          <div style={{ marginTop: 16, fontSize: 12, color: 'var(--text-dim, #6e7681)', lineHeight: 1.6 }}>
            {zh
              ? '仅通过 HTTPS 或可信内网访问。登录失败会被限速。'
              : 'Use HTTPS or a trusted LAN. Failed sign-ins are rate limited.'}
          </div>
        </form>
      </div>
    )
  }

  return <App />
}

/** Log out and return to the login page; safe to expose to the Sidebar. */
export async function requestLogout(): Promise<void> {
  try {
    await logout()
  } finally {
    resetEvents()
    window.dispatchEvent(new Event('leepanel:logged-out'))
  }
}

declare global {
  interface Window {
    __leepanelLogout?: () => Promise<void>
  }
}

window.__leepanelLogout = requestLogout

/** Mount the web gate. Called from main.tsx when the web build is active. */
export function mountWeb(): void {
  const root = document.getElementById('root')
  if (!root) throw new Error('#root element not found')
  createRoot(root).render(
    <StrictMode>
      <WebGate />
    </StrictMode>,
  )
}
