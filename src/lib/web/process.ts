// Browser replacement for @tauri-apps/plugin-process.
//
// A web page cannot restart the server; reloading the page is the closest
// equivalent and is only used by the desktop update flow.

export async function relaunch(): Promise<void> {
  window.location.reload()
}

export async function exit(_code?: number): Promise<void> {
  window.location.reload()
}
