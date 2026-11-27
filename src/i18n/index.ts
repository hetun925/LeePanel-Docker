import i18n from 'i18next'
import { initReactI18next } from 'react-i18next'
import { invoke } from '../sudoPrompt'
import { systemToAppLocale } from './locale'
import { isSupportedLanguage } from './languages'
import en from './en.json'
import zhCN from './zh-CN.json'
import zhTW from './zh-TW.json'
import ja from './ja.json'
import fr from './fr.json'
import de from './de.json'
import ru from './ru.json'
import ar from './ar.json'
import pt from './pt.json'
import ko from './ko.json'

const LANGUAGE_STORAGE_KEY = 'leepanel_language'
const LANGUAGE_EXPLICIT_KEY = 'leepanel_language_explicit'

/**
 * Read the language chosen in this browser. localStorage is synchronous and
 * survives both logout and server-side sessions, so the login page and the
 * first render use the right language before any authenticated API call.
 */
export function readStoredLanguage(): string | null {
  try {
    const code = localStorage.getItem(LANGUAGE_STORAGE_KEY)
    return isSupportedLanguage(code) ? code : null
  } catch {
    return null
  }
}

function isLanguageExplicit(): boolean {
  try {
    return localStorage.getItem(LANGUAGE_EXPLICIT_KEY) === '1'
  } catch {
    return false
  }
}

/**
 * `explicit` marks a choice made in the language switcher. An auto-detected
 * value is stored for the next page load but must not override a preference
 * synced from SQLite on a different browser.
 */
export function storeLanguage(code: string, explicit = false): void {
  if (!isSupportedLanguage(code)) return
  try {
    localStorage.setItem(LANGUAGE_STORAGE_KEY, code)
    if (explicit) localStorage.setItem(LANGUAGE_EXPLICIT_KEY, '1')
  } catch {
    /* storage disabled - the in-memory language still applies */
  }
}

export function applyLanguage(code: string, explicit = false): void {
  if (!isSupportedLanguage(code)) return
  if (i18n.language !== code) void i18n.changeLanguage(code)
  storeLanguage(code, explicit)
}

/** Language for the login page and the very first render. */
export function preferredLanguage(): string {
  const stored = readStoredLanguage()
  if (stored) return stored
  const detected = typeof navigator !== 'undefined' ? systemToAppLocale(navigator.language) : null
  return detected || 'en'
}

export function isChinesePreferred(): boolean {
  return preferredLanguage().toLowerCase().startsWith('zh')
}

const initialLanguage = preferredLanguage()

i18n.use(initReactI18next).init({
  resources: {
    en: { translation: en },
    'zh-CN': { translation: zhCN },
    'zh-TW': { translation: zhTW },
    'ja': { translation: ja },
    'fr': { translation: fr },
    'de': { translation: de },
    'ru': { translation: ru },
    'ar': { translation: ar },
    'pt': { translation: pt },
    'ko': { translation: ko },
  },
  lng: initialLanguage,
  fallbackLng: 'en',
  interpolation: { escapeValue: false },
})

// Persist the auto-detected language locally on first run, so later visits do
// not depend on navigator.language (which may change between browsers).
storeLanguage(initialLanguage)

/**
 * Reconcile the SQLite preference once the session is authenticated. Until
 * then `ui_state_get` returns 401 and localStorage remains authoritative.
 * When this browser already has an explicit choice, keep it and push it back
 * to SQLite (the stored row may be stale); otherwise adopt the SQLite value.
 */
export async function syncLanguageFromBackend(): Promise<void> {
  const local = readStoredLanguage()
  const explicit = isLanguageExplicit()
  try {
    const saved = await invoke<string>('ui_state_get', { key: 'language' })
    if (isSupportedLanguage(saved)) {
      if (explicit) {
        // The user picked a language in this browser; keep it and repair a
        // stale SQLite row.
        if (saved !== local) {
          await invoke('ui_state_set', { key: 'language', value: local }).catch(() => {})
        }
      } else {
        // First visit or only an auto-detected value: adopt the saved choice.
        applyLanguage(saved)
      }
      return
    }
    if (local) {
      await invoke('ui_state_set', { key: 'language', value: local }).catch(() => {})
    }
  } catch {
    /* unauthenticated or offline: keep the localStorage choice */
  }
}

// Best-effort: works when the session cookie is still valid; otherwise the
// post-login call in bootstrap.tsx retries.
void syncLanguageFromBackend()

export default i18n
