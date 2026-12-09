import { useMemo, useState } from 'react'
import { Button, Callout, DisplayHeadline, Kicker, SegmentedControl, StatLedger } from '@zakaria/brand-kit'
import type { AppData } from '../App'
import { api, message, type Settings, type Suggestion } from '../api'
import { SignalMeter } from '../components/SignalMeter'
import { count, duration, hotkeyParts, when } from '../format'

/** Typing speed used for the "time saved" figure: a brisk 45 words a minute. */
const TYPING_WPM = 45

export function Dictation({ data }: { data: AppData }) {
  const { settings, phase, notice, engine, history, models } = data
  const [copied, setCopied] = useState<string | null>(null)
  const [editing, setEditing] = useState<string | null>(null)
  const [draft, setDraft] = useState('')
  const [editError, setEditError] = useState<string | null>(null)
  /** Replacements found in the latest fix of each dictation, waiting for a yes or no. */
  const [offers, setOffers] = useState<Record<string, Suggestion[]>>({})
  const [remembered, setRemembered] = useState<string[]>([])
  const model = models.find((m) => m.id === settings.modelId)

  const stats = useMemo(() => {
    const words = history.reduce((n, h) => n + h.words, 0)
    const spokenSecs = history.reduce((n, h) => n + h.audioMs, 0) / 1000
    const computeSecs = history.reduce((n, h) => n + h.transcribeMs, 0) / 1000
    const savedSecs = Math.max(0, (words / TYPING_WPM) * 60 - spokenSecs)
    return [
      { value: count(words), label: 'words dictated' },
      { value: count(history.length), label: 'dictations kept' },
      { value: history.length ? duration(savedSecs) : '—', label: `saved against typing at ${TYPING_WPM} wpm` },
      {
        value: computeSecs > 0 ? `${(spokenSecs / computeSecs).toFixed(0)}×` : '—',
        label: 'faster than real time, on this CPU',
      },
    ]
  }, [history])

  const copy = async (id: string, text: string) => {
    await api.copyText(text)
    setCopied(id)
    setTimeout(() => setCopied((c) => (c === id ? null : c)), 1400)
  }

  const saveFix = async (id: string) => {
    setEditError(null)
    try {
      const { entry, suggestions } = await api.correctHistory(id, draft)
      data.setHistory(history.map((h) => (h.id === id ? entry : h)))
      setOffers((all) => ({ ...all, [id]: suggestions }))
      setEditing(null)
    } catch (e) {
      setEditError(message(e))
    }
  }

  const remember = async (s: Suggestion) => {
    try {
      await api.dictionaryAdd(s.from, s.to, 'learned')
      setRemembered((all) => [...all, `${s.from}\u0000${s.to}`])
    } catch (e) {
      setEditError(message(e))
    }
  }

  const keys = hotkeyParts(settings.hotkey)
  const busy = phase !== 'idle'

  return (
    <div className="page">
      <header className="page__head">
        <Kicker tone="signal">01 / Dictation</Kicker>
        <DisplayHeadline size="page" level={1} accent="It lands at your cursor.">
          Speak anywhere.
        </DisplayHeadline>
        <p className="page__lead">
          {settings.hotkeyMode === 'hold' ? 'Hold ' : 'Press '}
          <span className="keys">
            {keys.map((k) => (
              <kbd key={k}>{k}</kbd>
            ))}
          </span>
          {settings.hotkeyMode === 'hold'
            ? ' in any app, talk, and let go. The text is typed where your cursor is.'
            : ' in any app, talk, and press it again. The text is typed where your cursor is.'}
        </p>
      </header>

      {engine.state === 'missing' && (
        <div className="row">
          <Callout tone="warning" role="note">
            No speech model is installed yet. {model?.name ?? 'The model'} is a one-time download; after that
            nothing leaves this PC.
          </Callout>
          <Button variant="primary" size="sm" onClick={() => data.go('models')}>
            Get a model
          </Button>
        </div>
      )}
      {data.hotkeyError && (
        <div className="row">
          <Callout tone="danger" role="alert">
            The shortcut is not active. {data.hotkeyError}
          </Callout>
          <Button variant="primary" size="sm" onClick={() => data.go('settings')}>
            Change shortcut
          </Button>
        </div>
      )}
      {engine.state === 'error' && (
        <Callout tone="danger" role="alert">
          The speech model did not load: {engine.message}
        </Callout>
      )}
      {notice && phase === 'idle' && <Callout tone="warning">{notice}</Callout>}

      <section className={`console${busy ? ' console--live' : ''}`} aria-label="Dictation console">
        <div className="console__meter">
          <SignalMeter
            mode={phase === 'recording' ? 'live' : phase === 'transcribing' ? 'busy' : 'still'}
            width={300}
            height={64}
          />
        </div>
        <div className="console__body">
          <span className="console__state">
            {phase === 'recording' ? 'Listening' : phase === 'transcribing' ? 'Writing' : 'Standing by'}
          </span>
          <div className="console__controls">
            <SegmentedControl
              label="Spoken language"
              tone="accent"
              value={settings.language}
              onChange={(v) => data.updateSettings({ language: v as Settings['language'] })}
              options={[
                { value: 'auto', label: 'Auto' },
                { value: 'en', label: 'English' },
                { value: 'fr', label: 'Français' },
              ]}
            />
            <Button
              variant={phase === 'recording' ? 'primary' : 'ghost'}
              size="sm"
              disabled={engine.state !== 'ready' || phase === 'transcribing'}
              onClick={() => api.dictationToggle()}
            >
              {phase === 'recording' ? 'Stop' : 'Test the microphone'}
            </Button>
          </div>
          {model && !model.autoLanguage && settings.language === 'auto' && (
            <small className="console__hint">
              {model.name} cannot detect the language, so Auto means English. Choose Français to dictate in French.
            </small>
          )}
        </div>
      </section>

      <StatLedger items={stats} />

      <section className="log" aria-label="History">
        <div className="log__head">
          <Kicker>History</Kicker>
          {history.length > 0 && (
            <button className="quiet" onClick={async () => data.setHistory(await api.deleteHistory())}>
              Clear all
            </button>
          )}
        </div>
        {history.length === 0 ? (
          <p className="empty">
            Nothing dictated yet. Your transcripts will be kept here, on this PC only, so a paste that went to the
            wrong window is never lost.
          </p>
        ) : (
          <ol className="log__list">
            {history.map((h) => (
              <li key={h.id} className="log__item">
                <time className="log__time">{when(h.createdAt)}</time>
                <div className="log__text">
                  {editing === h.id ? (
                    <div className="log__edit">
                      <textarea
                        className="bk-field__control"
                        aria-label="Corrected text"
                        rows={Math.min(8, Math.max(2, Math.ceil(draft.length / 80)))}
                        value={draft}
                        autoFocus
                        onChange={(e) => setDraft(e.target.value)}
                        onKeyDown={(e) => {
                          if (e.key === 'Escape') setEditing(null)
                          if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) saveFix(h.id)
                        }}
                      />
                      {editError && <small className="log__error">{editError}</small>}
                      <div className="log__edit-actions">
                        <Button size="sm" variant="primary" disabled={!draft.trim() || draft.trim() === h.text} onClick={() => saveFix(h.id)}>
                          Save fix
                        </Button>
                        <Button size="sm" onClick={() => setEditing(null)}>
                          Cancel
                        </Button>
                      </div>
                    </div>
                  ) : (
                    <p>{h.text}</p>
                  )}
                  <small>
                    {h.source === 'phone' && 'From the phone · '}
                    {h.words} words · {(h.audioMs / 1000).toFixed(1)} s spoken · written in {h.transcribeMs} ms
                    {h.corrected && ' · fixed by you'}
                    {h.hasAudio && ' · recording kept'}
                  </small>
                  {(offers[h.id]?.length ?? 0) > 0 && (
                    <div className="fix" role="group" aria-label="Remember this fix">
                      <span>Always do this?</span>
                      {offers[h.id].map((s) => {
                        const done = remembered.includes(`${s.from}\u0000${s.to}`)
                        return (
                          <button key={`${s.from}>${s.to}`} className="fix__chip" disabled={done} onClick={() => remember(s)}>
                            <span className="fix__from">{s.from}</span>
                            <span aria-hidden="true">→</span>
                            <b>{s.to}</b>
                            <i>{done ? 'Remembered' : 'Remember'}</i>
                          </button>
                        )
                      })}
                    </div>
                  )}
                </div>
                <div className="log__actions">
                  <button className="quiet" onClick={() => copy(h.id, h.text)}>
                    {copied === h.id ? 'Copied' : 'Copy'}
                  </button>
                  <button
                    className="quiet"
                    onClick={() => {
                      setDraft(h.text)
                      setEditError(null)
                      setEditing(h.id)
                    }}
                  >
                    Edit
                  </button>
                  <button
                    className="quiet quiet--danger"
                    aria-label={h.hasAudio ? 'Delete this dictation and its recording' : 'Delete this dictation'}
                    onClick={async () => data.setHistory(await api.deleteHistory(h.id))}
                  >
                    Delete
                  </button>
                </div>
              </li>
            ))}
          </ol>
        )}
      </section>
    </div>
  )
}
