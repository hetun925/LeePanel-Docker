// Browser replacement for @tauri-apps/plugin-shell.open.

function isChinese(): boolean {
  return (navigator.language || '').toLowerCase().startsWith('zh')
}

export async function open(target: string): Promise<void> {
  if (/^https?:\/\//i.test(target)) {
    window.open(target, '_blank', 'noopener,noreferrer')
    return
  }
  if (/^ssh:\/\//i.test(target)) {
    try {
      await navigator.clipboard.writeText(target)
      window.alert(isChinese() ? 'SSH 地址已复制到剪贴板' : 'SSH address copied to clipboard')
    } catch {
      window.prompt(isChinese() ? '复制 SSH 地址' : 'Copy SSH address', target)
    }
    return
  }
  window.alert(isChinese() ? `Web 版无法打开：${target}` : `Cannot open this target in the web edition: ${target}`)
}
