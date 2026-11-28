import { useCallback, useEffect, useState } from 'react'
import { LiveDot, SignalPaths, ZBMonogram } from '@zakaria/brand-kit'
import {
  api,
  message,
  on,
  type EngineStatus,
  type HistoryEntry,
  type ModelInfo,
  type ModelProgress,
  type Phase,
  type PhaseEvent,
  type Settings,
  type Snapshot,
} from './api'
import { hotkeyParts } from './format'
import { Dictation } from './pages/Dictation'
import { DictionaryPage } from './pages/Dictionary'
import { Meetings } from './pages/Meetings'
import { Models } from './pages/Models'
import { SettingsPage } from './pages/Settings'

type Page = 'dictation' | 'meetings' | 'dictionary' | 'models' | 'settings'

const NAV: { id: Page; num: string; label: string }[] = [
  { id: 'dictation', num: '01', label: 'Dictation' },
  { id: 'meetings', num: '02', label: 'Meetings' },
  { id: 'dictionary', num: '03', label: 'Dictionary' },
  { id: 'models', num: '04', label: 'Models' },
  { id: 'settings', num: '05', label: 'Settings' },
]

/** Everything the pages share, kept in step with the Rust core through events. */
export interface AppData {
  settings: Settings
  phase: Phase
  notice: string | null
  engine: EngineStatus
  models: ModelInfo[]
  progress: Record<string, ModelProgress>
  downloading: string[]
  history: HistoryEntry[]
  activeMeetingId: string | null
  hotkeyError: string | null
  version: string
  updateSettings: (patch: Partial<Settings>) => Promise<string | null>
  setHistory: (history: HistoryEntry[]) => void
  setActiveMeetingId: (id: string | null) => void
  startDownload: (id: string) => Promise<string | null>
  refreshModels: () => void
  go: (page: Page) => void
}

const ENGINE_LABEL: Record<EngineStatus['state'], string> = {
  ready: 'Ready',
  loading: 'Loading model',
  missing: 'No model yet',
  error: 'Model error',
}

export function App() {
  const [page, setPage] = useState<Page>('dictation')
  const [snap, setSnap] = useState<Snapshot | null>(null)
  const [notice, setNotice] = useState<string | null>(null)
  const [progress, setProgress] = useState<Record<string, ModelProgress>>({})

  useEffect(() => {
    api.snapshot().then(setSnap)
    const patch = (p: Partial<Snapshot>) => setSnap((s) => (s ? { ...s, ...p } : s))
    const offs = [
      on<PhaseEvent>('phase', (e) => {
        patch({ phase: e.phase })
        setNotice(e.notice)
      }),
      on<EngineStatus>('engine-status', (engine) => patch({ engine })),
      on<HistoryEntry>('history-added', (entry) =>
        setSnap((s) => (s ? { ...s, history: [entry, ...s.history.filter((h) => h.id !== entry.id)] } : s)),
      ),
      on<ModelProgress>('model-progress', (p) => setProgress((all) => ({ ...all, [p.id]: p }))),
      on<null>('models-changed', () => api.listModels().then((models) => patch({ models }))),
    ]
    return () => offs.forEach((off) => off())
  }, [])

  const updateSettings = useCallback(
    async (change: Partial<Settings>) => {
      if (!snap) return null
      const previous = snap.settings
      const next = { ...previous, ...change }
      setSnap((s) => (s ? { ...s, settings: next } : s)) // optimistic: toggles should feel instant
      try {
        const saved = await api.saveSettings(next)
        // A save that went through means the shortcut is armed (the core retries it).
        setSnap((s) => (s ? { ...s, settings: saved, hotkeyError: null } : s))
        return null
      } catch (e) {
        setSnap((s) => (s ? { ...s, settings: previous } : s))
        return message(e)
      }
    },
    [snap],
  )

  const startDownload = useCallback(async (id: string) => {
    setSnap((s) => (s ? { ...s, downloading: [...new Set([...s.downloading, id])] } : s))
    try {
      await api.downloadModel(id)
      return null
    } catch (e) {
      return message(e)
    } finally {
      setSnap((s) => (s ? { ...s, downloading: s.downloading.filter((d) => d !== id) } : s))
      setProgress((all) => {
        const { [id]: _done, ...rest } = all
        return rest
      })
    }
  }, [])

  if (!snap) return <div className="boot" />

  const data: AppData = {
    ...snap,
    notice,
    progress,
    updateSettings,
    startDownload,
    setHistory: (history) => setSnap((s) => (s ? { ...s, history } : s)),
    setActiveMeetingId: (activeMeetingId) => setSnap((s) => (s ? { ...s, activeMeetingId } : s)),
    refreshModels: () => api.listModels().then((models) => setSnap((s) => (s ? { ...s, models } : s))),
    go: setPage,
  }

  const model = snap.models.find((m) => m.id === snap.settings.modelId)
  const engineTone = snap.engine.state === 'ready' ? 'success' : 'accent'

  return (
    <div className="shell">
      <aside className="rail">
        <div className="rail__brand">
          <ZBMonogram size={56} title="ZB" />
          <div className="rail__word">
            ZBWhisper
            <small>Systems in Motion</small>
          </div>
        </div>

        <nav className="rail__nav" aria-label="Sections">
          {NAV.map((item) => (
            <button
              key={item.id}
              className="rail__link"
              aria-current={page === item.id ? 'page' : undefined}
              onClick={() => setPage(item.id)}
            >
              <span>{item.num}</span>
              {item.label}
              {item.id === 'meetings' && snap.activeMeetingId && <i className="rail__rec" aria-label="recording" />}
            </button>
          ))}
        </nav>

        <div className="rail__status">
          <div className="rail__engine">
            <span className={snap.engine.state === 'error' ? 'dot dot--danger' : undefined}>
              {snap.engine.state !== 'error' && <LiveDot tone={engineTone} />}
            </span>
            <div>
              <b>{ENGINE_LABEL[snap.engine.state]}</b>
              <small>{model?.name ?? snap.settings.modelId}</small>
            </div>
          </div>
          <div className="rail__keys" aria-label={`Shortcut ${snap.settings.hotkey}`}>
            {hotkeyParts(snap.settings.hotkey).map((k) => (
              <kbd key={k}>{k}</kbd>
            ))}
            <small>{snap.settings.hotkeyMode === 'hold' ? 'hold to talk' : 'press to toggle'}</small>
          </div>
          <small className="rail__version">v{snap.version} · everything stays on this PC</small>
        </div>
      </aside>

      <main className="stage">
        {/* Remounted per page so the ice pulse runs once on each arrival. */}
        <div className="stage__backdrop">
          <SignalPaths key={page} className="stage__signal" />
        </div>
        {page === 'dictation' && <Dictation data={data} />}
        {page === 'meetings' && <Meetings data={data} />}
        {page === 'dictionary' && <DictionaryPage data={data} />}
        {page === 'models' && <Models data={data} />}
        {page === 'settings' && <SettingsPage data={data} />}
      </main>
    </div>
  )
}
