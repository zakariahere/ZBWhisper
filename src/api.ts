// Typed bridge to the Rust core: commands, events and the shapes they carry.
import { invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'

export type Phase = 'idle' | 'recording' | 'transcribing'

export interface Settings {
  hotkey: string
  hotkeyMode: 'hold' | 'toggle'
  language: 'auto' | 'en' | 'fr'
  modelId: string
  dropFillers: boolean
  inputDevice: string | null
  autoPaste: boolean
  restoreClipboard: boolean
  cleanupWithLlm: boolean
  llmBaseUrl: string
  llmModel: string
  llmApiKey: string
  meetingCaptureSystem: boolean
  keepAudio: boolean
  phoneAccess: boolean
  phonePort: number
  phoneKey: string
}

export interface EngineStatus {
  state: 'missing' | 'loading' | 'ready' | 'error'
  modelId: string
  message: string
}

export interface ModelInfo {
  id: string
  name: string
  maker: string
  tagline: string
  description: string
  license: string
  autoLanguage: boolean
  canDropFillers: boolean
  totalBytes: number
  installed: boolean
}

export interface HistoryEntry {
  id: string
  text: string
  createdAt: string
  audioMs: number
  transcribeMs: number
  modelId: string
  words: number
  /** What the speech model produced, before the dictionary and any cleanup. */
  rawText: string
  corrected: boolean
  hasAudio: boolean
  /** `phone` for a dictation sent by the phone app; absent for one made on this PC. */
  source?: 'phone'
}

export interface Rule {
  id: string
  from: string
  to: string
  enabled: boolean
  hits: number
  source: 'learned' | 'manual'
  createdAt: string
}

/** A replacement found in a hand-made fix. */
export interface Suggestion {
  from: string
  to: string
}

export interface Correction {
  entry: HistoryEntry
  suggestions: Suggestion[]
}

export interface DatasetStats {
  samples: number
  seconds: number
  corrected: number
  path: string
}

export interface Segment {
  start: number
  end: number
  text: string
}

export interface Meeting {
  id: string
  title: string
  startedAt: string
  durationSecs: number
  segments: Segment[]
  notes: string
  modelId: string
  state: 'recording' | 'transcribing' | 'done'
}

export interface Snapshot {
  settings: Settings
  phase: Phase
  engine: EngineStatus
  models: ModelInfo[]
  downloading: string[]
  history: HistoryEntry[]
  activeMeetingId: string | null
  hotkeyError: string | null
  version: string
}

/** Whether Windows launches the app at sign-in. Read from the registry, never stored. */
export interface AutostartStatus {
  enabled: boolean
  /** False in development builds, which must not register themselves. */
  available: boolean
}

/** The endpoint the phone app talks to. */
export interface PhoneStatus {
  running: boolean
  /** What to type in the phone app, e.g. `http://100.101.102.103:8765`. */
  address: string | null
  /** Tailscale is up on this PC. */
  tailscale: boolean
  error: string | null
}

export interface PhaseEvent {
  phase: Phase
  notice: string | null
}

export interface ModelProgress {
  id: string
  downloaded: number
  total: number
  file: string
}

export const api = {
  snapshot: () => invoke<Snapshot>('snapshot'),
  saveSettings: (settings: Settings) => invoke<Settings>('save_settings', { settings }),
  listModels: () => invoke<ModelInfo[]>('list_models'),
  downloadModel: (id: string) => invoke<void>('download_model', { id }),
  deleteModel: (id: string) => invoke<void>('delete_model', { id }),
  hotkeyCaptureStart: () => invoke<void>('hotkey_capture_start'),
  hotkeyCaptureStop: () => invoke<void>('hotkey_capture_stop'),
  listInputs: () => invoke<string[]>('list_inputs'),
  dictationToggle: () => invoke<void>('dictation_toggle'),
  dictationCancel: () => invoke<void>('dictation_cancel'),
  copyText: (text: string) => invoke<void>('copy_text', { text }),
  deleteHistory: (id?: string) => invoke<HistoryEntry[]>('delete_history', { id: id ?? null }),
  correctHistory: (id: string, text: string) => invoke<Correction>('correct_history', { id, text }),
  dictionaryList: () => invoke<Rule[]>('dictionary_list'),
  dictionaryAdd: (from: string, to: string, source: Rule['source']) =>
    invoke<Rule[]>('dictionary_add', { from, to, source }),
  dictionarySetEnabled: (id: string, enabled: boolean) => invoke<Rule[]>('dictionary_set_enabled', { id, enabled }),
  dictionaryDelete: (id: string) => invoke<Rule[]>('dictionary_delete', { id }),
  datasetStats: () => invoke<DatasetStats>('dataset_stats'),
  datasetExport: () => invoke<string>('dataset_export'),
  datasetClear: () => invoke<HistoryEntry[]>('dataset_clear'),
  datasetReveal: () => invoke<void>('dataset_reveal'),
  meetingStart: (title?: string) => invoke<Meeting>('meeting_start', { title: title ?? null }),
  meetingStop: () => invoke<string>('meeting_stop'),
  listMeetings: () => invoke<Meeting[]>('list_meetings'),
  saveMeeting: (id: string, title: string, notes: string) => invoke<Meeting>('save_meeting', { id, title, notes }),
  deleteMeeting: (id: string) => invoke<void>('delete_meeting', { id }),
  generateNotes: (id: string) => invoke<Meeting>('generate_notes', { id }),
  llmModels: (settings: Settings) => invoke<string[]>('llm_models', { settings }),
  autostartStatus: () => invoke<AutostartStatus>('autostart_status'),
  autostartSet: (enabled: boolean) => invoke<AutostartStatus>('autostart_set', { enabled }),
  phoneStatus: () => invoke<PhoneStatus>('phone_status'),
  phoneNewKey: () => invoke<Settings>('phone_new_key'),
}

/** Subscribe to a core event; returns the unsubscribe function for a React effect. */
export function on<T>(event: string, handler: (payload: T) => void): () => void {
  let unlisten: UnlistenFn | undefined
  let cancelled = false
  listen<T>(event, (e) => handler(e.payload)).then((fn) => {
    if (cancelled) fn()
    else unlisten = fn
  })
  return () => {
    cancelled = true
    unlisten?.()
  }
}

/** Tauri rejects with a plain string; anything else is a bug worth seeing verbatim. */
export function message(error: unknown): string {
  return typeof error === 'string' ? error : error instanceof Error ? error.message : String(error)
}
