// Binary transfer bridge between the original Tauri commands and HTTP.
//
// The original frontend calls `ssh_upload_chunk` with a Uint8Array and the
// save/download commands with a local path. In the web build those commands
// are routed to streaming HTTP endpoints instead of JSON invoke, avoiding a
// base64/JSON size penalty and native file dialogs.

import { getCsrfToken, notifyAuthExpired } from './auth'
import { emitLocal } from './event'

function requireString(args: Record<string, unknown>, key: string): string {
  const value = args[key]
  if (typeof value !== 'string' || !value) throw `missing argument: ${key}`
  return value
}

function fileNameOf(args: Record<string, unknown>, fallback: string): string {
  const name = args.fileName ?? args.file_name
  return typeof name === 'string' && name ? name : fallback
}

function triggerDownload(blob: Blob, fileName: string): void {
  const url = URL.createObjectURL(blob)
  const anchor = document.createElement('a')
  anchor.href = url
  anchor.download = fileName
  anchor.rel = 'noopener'
  document.body.appendChild(anchor)
  anchor.click()
  anchor.remove()
  // Give the browser a moment to start the download before revoking.
  window.setTimeout(() => URL.revokeObjectURL(url), 10_000)
}

async function responseError(response: Response): Promise<string> {
  const text = await response.text().catch(() => '')
  if (!text) return `HTTP ${response.status}`
  try {
    const parsed = JSON.parse(text) as Record<string, unknown>
    if (typeof parsed.error === 'string' && parsed.error) return parsed.error
    if (typeof parsed.message === 'string' && parsed.message) return parsed.message
  } catch {
    // Plain text error body.
  }
  return text
}

/** Upload one chunk as raw bytes: /api/transfer/upload?sessionId&remotePath&offset */
export async function uploadChunk(args: Record<string, unknown>): Promise<void> {
  const sessionId = requireString(args, 'sessionId')
  const remotePath = requireString(args, 'remotePath')
  const offset = Number(args.offset ?? 0)
  const raw = args.data
  let body: Blob
  if (raw instanceof Uint8Array) {
    body = new Blob([new Uint8Array(raw)])
  } else if (raw instanceof ArrayBuffer) {
    body = new Blob([raw])
  } else if (Array.isArray(raw)) {
    body = new Blob([new Uint8Array(raw as number[])])
  } else {
    throw 'missing argument: data'
  }

  const query = new URLSearchParams({
    sessionId,
    remotePath,
    offset: String(offset),
  })
  const headers = new Headers({ 'Content-Type': 'application/octet-stream' })
  const csrf = getCsrfToken()
  if (csrf) headers.set('X-CSRF-Token', csrf)

  const response = await fetch(`/api/transfer/upload?${query.toString()}`, {
    method: 'POST',
    credentials: 'same-origin',
    headers,
    body,
  })
  if (response.status === 401) {
    notifyAuthExpired()
    throw 'session expired'
  }
  if (!response.ok) {
    throw await responseError(response)
  }
  await response.arrayBuffer().catch(() => undefined)
}

async function downloadToBrowser(path: string, fileName: string): Promise<string> {
  const response = await fetch(path, { credentials: 'same-origin' })
  if (response.status === 401) {
    notifyAuthExpired()
    throw 'session expired'
  }
  if (!response.ok) {
    throw await responseError(response)
  }

  const total = Number(response.headers.get('content-length') ?? 0)
  const contentType = response.headers.get('content-type') ?? 'application/octet-stream'
  let blob: Blob

  if (response.body) {
    const reader = response.body.getReader()
    const chunks: Uint8Array[] = []
    let uploaded = 0
    for (;;) {
      const { done, value } = await reader.read()
      if (done) break
      if (value) {
        chunks.push(value)
        uploaded += value.byteLength
        emitLocal('save-local-progress', { uploaded, total: total || uploaded })
      }
    }
    blob = new Blob(chunks as BlobPart[], { type: contentType })
  } else {
    blob = await response.blob()
  }

  triggerDownload(blob, fileName)
  return fileName
}

/** ssh_save_as_local / ssh_download_to_local: remote file to a browser download. */
export async function downloadRemoteFile(args: Record<string, unknown>): Promise<string> {
  const sessionId = requireString(args, 'sessionId')
  const remotePath = requireString(args, 'remotePath')
  const fileName = fileNameOf(args, remotePath.split('/').pop() || 'download')
  const query = new URLSearchParams({ sessionId, remotePath, fileName })
  return downloadToBrowser(`/api/transfer/download?${query.toString()}`, fileName)
}

/** server_save_db_backup_to_local: database backup to a browser download. */
export async function downloadDbBackup(args: Record<string, unknown>): Promise<string> {
  const sessionId = requireString(args, 'sessionId')
  const backupFilename = requireString(args, 'backupFilename')
  const query = new URLSearchParams({ sessionId, backupFilename })
  return downloadToBrowser(`/api/transfer/db-backup?${query.toString()}`, backupFilename)
}

function base64Utf8(value: string): string {
  const bytes = new TextEncoder().encode(value)
  let binary = ''
  for (const byte of bytes) binary += String.fromCharCode(byte)
  return btoa(binary)
}

/**
 * server_import_database_from_file_bytes: upload a SQL dump as raw bytes.
 * The database password travels in a base64 header, never in the URL.
 */
export async function importDatabase(args: Record<string, unknown>): Promise<string> {
  const sessionId = requireString(args, 'sessionId')
  const dbName = requireString(args, 'dbName')
  const dbUser = requireString(args, 'dbUser')
  const dbPassword = requireString(args, 'dbPassword')
  const fileName = requireString(args, 'fileName')
  const raw = args.fileBytes
  let body: Blob
  if (raw instanceof ArrayBuffer) {
    body = new Blob([raw])
  } else if (raw instanceof Uint8Array) {
    body = new Blob([new Uint8Array(raw)])
  } else if (Array.isArray(raw)) {
    body = new Blob([new Uint8Array(raw as number[])])
  } else {
    throw 'missing argument: fileBytes'
  }

  const query = new URLSearchParams({ sessionId, dbName, dbUser, fileName })
  const headers = new Headers({
    'Content-Type': 'application/octet-stream',
    'X-Db-Password-B64': base64Utf8(dbPassword),
  })
  const csrf = getCsrfToken()
  if (csrf) headers.set('X-CSRF-Token', csrf)

  const response = await fetch(`/api/transfer/db-import?${query.toString()}`, {
    method: 'POST',
    credentials: 'same-origin',
    headers,
    body,
  })
  if (response.status === 401) {
    notifyAuthExpired()
    throw 'session expired'
  }
  if (!response.ok) {
    throw await responseError(response)
  }
  const text = await response.text()
  if (!text) return ''
  try {
    const parsed = JSON.parse(text) as Record<string, unknown>
    if (parsed.ok === false) return Promise.reject(parsed.error ?? 'database import failed')
    if (typeof parsed.data === 'string') return parsed.data
  } catch {
    // Fall through to the plain text body.
  }
  return text
}

/** save_key_to_local: generated private key content, created entirely in the browser. */
export async function saveTextContent(args: Record<string, unknown>): Promise<string> {
  const content = requireString(args, 'content')
  const fileName = fileNameOf(args, 'id_key')
  triggerDownload(new Blob([content], { type: 'text/plain;charset=utf-8' }), fileName)
  return fileName
}
