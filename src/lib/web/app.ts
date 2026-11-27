// Browser replacement for @tauri-apps/api/app.

declare const __LEEPANEL_VERSION__: string

export async function getVersion(): Promise<string> {
  return `web-${__LEEPANEL_VERSION__}`
}

export async function getName(): Promise<string> {
  return 'LeePanel'
}

export async function getTauriVersion(): Promise<string> {
  return ''
}
