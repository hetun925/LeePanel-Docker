export interface AppLanguage {
  code: string
  label: string
}

/** Languages bundled in src/i18n/index.ts. Keep this list in sync with the imports there. */
export const APP_LANGUAGES: readonly AppLanguage[] = [
  { code: 'en', label: 'English' },
  { code: 'zh-CN', label: '简体中文' },
  { code: 'zh-TW', label: '繁體中文' },
  { code: 'ja', label: '日本語' },
  { code: 'fr', label: 'Français' },
  { code: 'de', label: 'Deutsch' },
  { code: 'ru', label: 'Русский' },
  { code: 'ar', label: 'العربية' },
  { code: 'pt', label: 'Português' },
  { code: 'ko', label: '한국어' },
]

export function isSupportedLanguage(code: string | null | undefined): code is string {
  return !!code && APP_LANGUAGES.some((language) => language.code === code)
}

export function languageLabel(code: string): string {
  return APP_LANGUAGES.find((language) => language.code === code)?.label || 'Language'
}
