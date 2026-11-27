// Browser replacement for @tauri-apps/plugin-updater.
//
// The web edition is updated by pulling a new Docker image; the desktop
// updater has no meaning here. `check()` returns null so the UI reports that
// no update is available (see UpdatePanel/App).

export interface Update {
  available: boolean
  version: string
  currentVersion?: string
  body?: string
  date?: string
  download: (callback?: (event: unknown) => void) => Promise<void>
  install: () => Promise<void>
  downloadAndInstall: (callback?: (event: unknown) => void) => Promise<void>
  close: () => Promise<void>
}

export interface CheckOptions {
  proxy?: string
  timeout?: number
  headers?: Record<string, string>
}

export async function check(_options?: CheckOptions): Promise<Update | null> {
  return null
}
