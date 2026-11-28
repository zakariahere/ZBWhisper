import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import '@zakaria/brand-kit/brand.css'
import './app.css'
import { App } from './App'
import { ensureBackend } from './backend'

ensureBackend().then(() =>
  createRoot(document.getElementById('root')!).render(
    <StrictMode>
      <App />
    </StrictMode>,
  ),
)
