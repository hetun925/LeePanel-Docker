// Replacement for @tauri-apps/api/core.invoke in the web build.
//
// Keeps the original signature so components (and the sudo wrapper in
// src/sudoPrompt.tsx) do not need to change. Commands that used native file
// dialogs are routed to the HTTP transfer bridge instead.

import { apiFetch, AuthError } from './auth'
import {
  downloadDbBackup,
  downloadRemoteFile,
  importDatabase,
  saveTextContent,
  uploadChunk,
} from './transfer'

function isChinese(): boolean {
  return (navigator.language || '').toLowerCase().startsWith('zh')
}

function stringifyError(error: unknown): string {
  if (error instanceof AuthError) return error.message
  return String(error)
}

export async function invoke<T>(
  command: string,
  args: Record<string, unknown> = {},
  _options?: unknown,
): Promise<T> {
  try {
    switch (command) {
      case 'ssh_upload_chunk':
        await uploadChunk(args)
        return undefined as T

      case 'ssh_upload': {
        const data = args.data
        if (!(data instanceof Uint8Array) && !Array.isArray(data)) {
          throw 'missing argument: data'
        }
        await uploadChunk({ ...args, offset: 0 })
        return undefined as T
      }

      case 'ssh_save_as_local':
      case 'ssh_download_to_local':
        return (await downloadRemoteFile(args)) as T

      case 'server_save_db_backup_to_local':
        return (await downloadDbBackup(args)) as T

      case 'server_import_database_from_file_bytes':
        return (await importDatabase(args)) as T

      case 'save_key_to_local':
        return (await saveTextContent(args)) as T

      case 'open_data_dir': {
        const dir = await invoke<string>('get_data_dir')
        window.alert(isChinese() ? `Web 版数据目录：${dir}` : `Web data directory: ${dir}`)
        return undefined as T
      }

      default: {
        const body = await apiFetch('/api/invoke', {
          method: 'POST',
          body: JSON.stringify({ command, args }),
        })
        return body as T
      }
    }
  } catch (error) {
    // Tauri rejects invoke() with a string; keep that behavior.
    throw stringifyError(error)
  }
}
