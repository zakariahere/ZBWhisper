// The dictation pill: a small always-on-top window that never takes focus.
import { StrictMode, useEffect, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { ZBMonogram } from '@zakaria/brand-kit'
import '@zakaria/brand-kit/brand.css'
import './app.css'
import { api, on, type Phase, type PhaseEvent } from './api'
import { ensureBackend } from './backend'
import { SignalMeter } from './components/SignalMeter'

function clock(ms: number) {
  const s = Math.floor(ms / 1000)
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`
}

function Overlay() {
  const [phase, setPhase] = useState<Phase>('idle')
  const [notice, setNotice] = useState<string | null>(null)
  const [since, setSince] = useState(() => Date.now())
  const [, tick] = useState(0)

  useEffect(() => {
    api.snapshot().then((s) => setPhase(s.phase))
    return on<PhaseEvent>('phase', (e) => {
      setPhase(e.phase)
      setNotice(e.notice)
      if (e.phase === 'recording') setSince(Date.now())
    })
  }, [])

  useEffect(() => {
    if (phase !== 'recording') return
    const id = setInterval(() => tick((n) => n + 1), 500)
    return () => clearInterval(id)
  }, [phase])

  if (phase === 'idle' && notice) {
    return (
      <div className="pill pill--notice" role="status">
        <ZBMonogram size={32} />
        <span className="pill__notice">{notice}</span>
      </div>
    )
  }

  return (
    <div className="pill" role="status">
      <ZBMonogram size={32} />
      <SignalMeter mode={phase === 'recording' ? 'live' : phase === 'transcribing' ? 'busy' : 'still'} width={132} height={30} />
      <span className="pill__label">
        {phase === 'recording' ? clock(Date.now() - since) : phase === 'transcribing' ? 'Writing' : 'Ready'}
      </span>
    </div>
  )
}

ensureBackend().then(() =>
  createRoot(document.getElementById('root')!).render(
    <StrictMode>
      <Overlay />
    </StrictMode>,
  ),
)
