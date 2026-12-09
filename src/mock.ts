// Browser preview only (`pnpm dev` without the native shell): a fake core with sample
// data, so the UI can be worked on in a normal browser tab. Never loaded inside Tauri and
// never part of a production build.
//
// `?phase=recording` or `?phase=transcribing` in the URL starts the preview in that phase.
import { emit } from '@tauri-apps/api/event'
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks'
import type { HistoryEntry, Meeting, ModelInfo, Phase, Rule, Settings, Snapshot } from './api'

const minutesAgo = (m: number) => new Date(Date.now() - m * 60_000).toISOString()

const settings: Settings = {
  hotkey: 'Ctrl+Super',
  hotkeyMode: 'hold',
  language: 'auto',
  modelId: 'cohere-transcribe-2',
  dropFillers: false,
  inputDevice: null,
  autoPaste: true,
  restoreClipboard: true,
  cleanupWithLlm: false,
  llmBaseUrl: 'http://localhost:11434/v1',
  llmModel: '',
  llmApiKey: '',
  meetingCaptureSystem: true,
  keepAudio: true,
  phoneAccess: false,
  phonePort: 8765,
  phoneKey: '',
}

const models: ModelInfo[] = [
  {
    id: 'cohere-transcribe-2',
    name: 'Cohere Transcribe 2',
    maker: 'Cohere',
    tagline: 'Most accurate · detects the language by itself',
    description:
      'The December 2026 2B-parameter encoder-decoder. About a quarter fewer English errors than the first Cohere Transcribe, and it stays quiet on silence. Slower than Parakeet.',
    license: 'Apache-2.0',
    autoLanguage: true,
    canDropFillers: true,
    totalBytes: 1_404_711_296,
    installed: true,
  },
  {
    id: 'parakeet-v3',
    name: 'Parakeet TDT 0.6B v3',
    maker: 'NVIDIA',
    tagline: 'Fast · detects English and French by itself',
    description:
      'A 600M-parameter transducer covering 25 European languages. Punctuation and capitals come built in, and it runs many times faster than real time on CPU.',
    license: 'CC-BY-4.0',
    autoLanguage: true,
    canDropFillers: false,
    totalBytes: 670_619_706,
    installed: true,
  },
  {
    id: 'cohere-transcribe',
    name: 'Cohere Transcribe',
    maker: 'Cohere',
    tagline: 'First generation · needs a fixed language',
    description:
      'The March 2026 2B-parameter encoder-decoder. Slower than Parakeet, and it cannot guess the language: pick EN or FR.',
    license: 'Apache-2.0',
    autoLanguage: false,
    canDropFillers: false,
    totalBytes: 1_994_857_346,
    installed: false,
  },
]

let history: HistoryEntry[] = [
  {
    id: 'h1',
    text: 'Can you move the stand-up to ten thirty tomorrow? I have the dentist at nine.',
    createdAt: minutesAgo(4),
    audioMs: 5200,
    transcribeMs: 310,
    modelId: 'parakeet-v3',
    words: 15,
    rawText: 'Can you move the stand-up to ten thirty tomorrow? I have the dentist at nine.',
    corrected: false,
    hasAudio: true,
  },
  {
    id: 'h2',
    text: "Bonjour Camille, je vous confirme la réunion de jeudi à quatorze heures. N'hésitez pas à m'envoyer l'ordre du jour avant.",
    createdAt: minutesAgo(38),
    audioMs: 7900,
    transcribeMs: 450,
    modelId: 'parakeet-v3',
    words: 20,
    rawText: '',
    corrected: true,
    hasAudio: true,
  },
  {
    id: 'h3',
    text: 'The consumer lag comes from the rebalance, not from the broker. Bump the session timeout and keep the batch size as it is.',
    createdAt: minutesAgo(60 * 26),
    audioMs: 8600,
    transcribeMs: 480,
    modelId: 'parakeet-v3',
    words: 23,
    rawText: '',
    corrected: false,
    hasAudio: false,
  },
]

let rules: Rule[] = [
  { id: 'r1', from: 'the carrier', to: 'Zakaria', enabled: true, hits: 14, source: 'learned', createdAt: minutesAgo(900) },
  { id: 'r2', from: 'scalar', to: 'Scala', enabled: true, hits: 6, source: 'learned', createdAt: minutesAgo(700) },
  { id: 'r3', from: 'cube net', to: 'Kubernetes', enabled: false, hits: 0, source: 'manual', createdAt: minutesAgo(60) },
]

let meetings: Meeting[] = [
  {
    id: 'm1',
    title: 'Platform sync · Kafka migration',
    startedAt: minutesAgo(60 * 3),
    durationSecs: 1860,
    modelId: 'parakeet-v3',
    state: 'done',
    segments: [
      { start: 0, end: 24, text: 'Okay, let us start. First point is the migration of the payments topics to the new cluster.' },
      { start: 24, end: 49, text: "On a fini les tests de charge hier, le débit tient sans problème jusqu'à douze mille messages par seconde." },
      { start: 49, end: 76, text: 'Good. Then we cut over on Tuesday night, and Inès keeps the old cluster in read-only for a week in case we roll back.' },
    ],
    notes:
      '## Summary\nThe team agreed to move the payments topics to the new Kafka cluster next Tuesday night. Load tests passed at twelve thousand messages a second.\n\n## Decisions\n- Cut over on **Tuesday night**.\n- Keep the old cluster read-only for one week.\n\n## Action items\n- [ ] Inès — keep the old cluster in read-only for a week\n- [x] Load tests on the new cluster',
  },
  {
    id: 'm2',
    title: 'Meeting · 25 Nov 2026, 10:02',
    startedAt: minutesAgo(60 * 50),
    durationSecs: 742,
    modelId: 'parakeet-v3',
    state: 'done',
    segments: [{ start: 0, end: 21, text: 'Quick one today: the release notes are ready, we only wait for the security review.' }],
    notes: '',
  },
]

export function installMock() {
  const startPhase = (new URLSearchParams(location.search).get('phase') as Phase | null) ?? 'idle'
  let phase: Phase = startPhase
  let levelTimer: number | undefined

  const setPhase = (next: Phase) => {
    phase = next
    emit('phase', { phase, notice: null })
    clearInterval(levelTimer)
    if (phase === 'recording') {
      // A plausible speech envelope: syllable bumps under a slower phrase contour.
      levelTimer = window.setInterval(() => {
        const t = performance.now() / 1000
        emit('level', 0.05 * Math.max(0, Math.sin(t * 2.1)) * (0.6 + 0.4 * Math.abs(Math.sin(t * 13))) + 0.004)
      }, 40)
    }
  }

  let startsWithWindows = false

  mockWindows('main', 'overlay')
  mockIPC(
    (cmd, payload) => {
      const args = (payload ?? {}) as Record<string, unknown>
      switch (cmd) {
        case 'snapshot':
          return {
            settings,
            phase,
            engine: { state: 'ready', modelId: settings.modelId, message: '' },
            models,
            downloading: [],
            history,
            activeMeetingId: null,
            hotkeyError: null,
            version: '0.1.0',
          } satisfies Snapshot
        case 'save_settings': {
          const next = Object.assign(settings, args.settings)
          if (next.phoneAccess && !next.phoneKey) next.phoneKey = crypto.randomUUID().replaceAll('-', '')
          return next
        }
        case 'phone_status':
          return {
            running: settings.phoneAccess,
            address: settings.phoneAccess ? `http://100.101.102.103:${settings.phonePort}` : null,
            tailscale: true,
            error: null,
          }
        case 'phone_new_key':
          settings.phoneKey = crypto.randomUUID().replaceAll('-', '')
          return settings
        case 'list_models':
          return models
        case 'list_inputs':
          return ['Microphone Array (Realtek Audio)', 'Headset (Jabra Evolve2 65)']
        case 'list_meetings':
          return meetings
        case 'delete_history':
          history = args.id ? history.filter((h) => h.id !== args.id) : []
          return history
        case 'correct_history': {
          history = history.map((h) => (h.id === args.id ? { ...h, text: args.text as string, corrected: true } : h))
          // The real diff runs in the Rust core; the preview shows one canned replacement.
          return { entry: history.find((h) => h.id === args.id), suggestions: [{ from: 'stand-up', to: 'standup' }] }
        }
        case 'dictionary_list':
          return rules
        case 'dictionary_add':
          rules = [
            { id: crypto.randomUUID(), from: args.from as string, to: args.to as string, enabled: true, hits: 0, source: args.source as Rule['source'], createdAt: new Date().toISOString() },
            ...rules,
          ]
          return rules
        case 'dictionary_set_enabled':
          rules = rules.map((r) => (r.id === args.id ? { ...r, enabled: args.enabled as boolean } : r))
          return rules
        case 'dictionary_delete':
          rules = rules.filter((r) => r.id !== args.id)
          return rules
        case 'autostart_status':
          return { enabled: startsWithWindows, available: true }
        case 'autostart_set':
          startsWithWindows = args.enabled as boolean
          return { enabled: startsWithWindows, available: true }
        case 'dataset_stats':
          return { samples: 212, seconds: 1540, corrected: 31, path: 'C:\\Users\\you\\AppData\\Roaming\\lu.zakaria.zbwhisper\\dataset' }
        case 'dataset_export':
          return 'C:\\Users\\you\\AppData\\Roaming\\lu.zakaria.zbwhisper\\dataset\\manifest.jsonl'
        case 'dataset_clear':
          return history
        case 'save_meeting': {
          meetings = meetings.map((m) =>
            m.id === args.id ? { ...m, title: args.title as string, notes: args.notes as string } : m,
          )
          return meetings.find((m) => m.id === args.id)
        }
        case 'delete_meeting':
          meetings = meetings.filter((m) => m.id !== args.id)
          return null
        case 'dictation_toggle':
          if (phase === 'idle') setPhase('recording')
          else if (phase === 'recording') {
            setPhase('transcribing')
            setTimeout(() => {
              const entry: HistoryEntry = {
                id: crypto.randomUUID(),
                text: 'This is the browser preview, so nothing was really transcribed.',
                createdAt: new Date().toISOString(),
                audioMs: 3100,
                transcribeMs: 240,
                modelId: settings.modelId,
                words: 10,
                rawText: '',
                corrected: false,
                hasAudio: false,
              }
              history = [entry, ...history]
              emit('history-added', entry)
              setPhase('idle')
            }, 900)
          }
          return null
        case 'hotkey_capture_start':
          // The preview cannot hook the keyboard; pretend the user pressed Ctrl+Alt+D.
          setTimeout(() => emit('hotkey-captured', 'Ctrl+Alt+KeyD'), 900)
          return null
        case 'llm_models':
        case 'generate_notes':
        case 'meeting_start':
        case 'download_model':
          throw 'Not available in the browser preview — run the desktop app.'
        default:
          return null
      }
    },
    { shouldMockEvents: true },
  )

  if (startPhase !== 'idle') setPhase(startPhase)
}
