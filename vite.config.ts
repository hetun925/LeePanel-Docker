import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import { fileURLToPath } from 'node:url'
import { readFileSync } from 'node:fs'

const pkg = JSON.parse(
  readFileSync(new URL('./package.json', import.meta.url), 'utf8'),
) as { version: string }

const webModule = (file: string) =>
  fileURLToPath(new URL(`./src/lib/web/${file}`, import.meta.url))

export default defineConfig(({ mode }) => {
  const isWeb = mode === 'web'

  return {
    plugins: [react()],
    define: {
      __LEEPANEL_VERSION__: JSON.stringify(pkg.version),
    },
    server: {
      port: 5173,
      strictPort: true,
      watch: {
        ignored: ['**/src-tauri/**'],
      },
      ...(isWeb
        ? {
            proxy: {
              '/api': {
                target: 'http://127.0.0.1:8080',
                changeOrigin: true,
                ws: true,
              },
              '/healthz': {
                target: 'http://127.0.0.1:8080',
                changeOrigin: true,
              },
            },
          }
        : {}),
    },
    ...(isWeb
      ? {
          resolve: {
            alias: {
              '@tauri-apps/api/core': webModule('core.ts'),
              '@tauri-apps/api/event': webModule('event.ts'),
              '@tauri-apps/api/app': webModule('app.ts'),
              '@tauri-apps/plugin-shell': webModule('shell.ts'),
              '@tauri-apps/plugin-dialog': webModule('dialog.ts'),
              '@tauri-apps/plugin-fs': webModule('fs.ts'),
              '@tauri-apps/plugin-updater': webModule('updater.ts'),
              '@tauri-apps/plugin-process': webModule('process.ts'),
            },
          },
        }
      : {}),
  }
})
