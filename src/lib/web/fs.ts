// Browser replacement for the small @tauri-apps/plugin-fs surface used by the
// app. Only vault-backed references are supported; arbitrary local paths no
// longer exist in the browser.

import { readKeyText } from './auth'

export async function readTextFile(path: string): Promise<string> {
  if (path.startsWith('vault-key:')) {
    return readKeyText(path)
  }
  throw new Error(`unsupported web file reference: ${path}`)
}

export async function readFile(path: string): Promise<Uint8Array> {
  const text = await readTextFile(path)
  return new TextEncoder().encode(text)
}
