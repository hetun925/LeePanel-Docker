// Browser replacement for @tauri-apps/plugin-dialog.
//
// `open()` uploads the selected file to the server vault and returns a
// `vault-key:<id>` reference, so existing code that stores a key path keeps
// working. `readTextFile()` (plugin-fs shim) resolves the same reference.

import { uploadKey } from './auth'

export interface DialogFilter {
  name?: string
  extensions: string[]
}

export interface OpenDialogOptions {
  multiple?: boolean
  directory?: boolean
  filters?: DialogFilter[]
  title?: string
}

export interface SaveDialogOptions {
  defaultPath?: string
  filters?: DialogFilter[]
  title?: string
}

export interface MessageDialogOptions {
  title?: string
  kind?: string
}

/** Select local file(s), upload them to the server vault and return refs. */
export async function open(options: OpenDialogOptions = {}): Promise<string | string[] | null> {
  return new Promise((resolve, reject) => {
    const input = document.createElement('input')
    input.type = 'file'
    input.style.display = 'none'
    if (options.multiple) input.multiple = true
    if (options.directory) input.webkitdirectory = true
    if (options.filters && options.filters.length > 0) {
      input.accept = options.filters
        .flatMap((filter) => filter.extensions.map((ext) => `.${ext.replace(/^\./, '')}`))
        .join(',')
    }

    let settled = false
    const finish = (value: string | string[] | null) => {
      if (settled) return
      settled = true
      input.remove()
      resolve(value)
    }

    input.addEventListener('change', () => {
      const files = Array.from(input.files ?? [])
      if (files.length === 0) {
        finish(null)
        return
      }
      void (async () => {
        try {
          const refs: string[] = []
          for (const file of files) {
            refs.push(await uploadKey(file.name, file))
          }
          finish(options.multiple ? refs : refs[0] ?? null)
        } catch (error) {
          settled = true
          input.remove()
          reject(error)
        }
      })()
    })

    // Modern browsers fire `cancel` when the picker is dismissed.
    input.addEventListener('cancel', () => finish(null), { once: true })

    document.body.appendChild(input)
    input.click()
  })
}

/** Browser download via a prompt for the file name (rarely used). */
export async function save(options: SaveDialogOptions = {}): Promise<string | null> {
  const suggested = options.defaultPath ?? 'download'
  return window.prompt(options.title ?? 'File name', suggested)
}

/** Tauri's ask() returns a boolean. */
export async function ask(message: string, _options?: MessageDialogOptions): Promise<boolean> {
  return window.confirm(message)
}

export async function confirm(message: string, options?: MessageDialogOptions): Promise<boolean> {
  return ask(message, options)
}

export async function message(text: string, _options?: MessageDialogOptions): Promise<void> {
  window.alert(text)
}
