import React from 'react'
import ReactDOM from 'react-dom/client'
import App from './App'
import './i18n'
import './App.css'

if (import.meta.env.MODE === 'web') {
  // Web/Docker build: login gate + browser shims for the @tauri-apps modules.
  import('./lib/web/bootstrap')
    .then(({ mountWeb }) => mountWeb())
    .catch((error) => {
      console.error('Failed to start LeePanel Web:', error)
      document.getElementById('root')!.textContent = `LeePanel Web failed to start: ${String(error)}`
    })
} else {
  ReactDOM.createRoot(document.getElementById('root')!).render(
    <React.StrictMode>
      <App />
    </React.StrictMode>,
  )
}
