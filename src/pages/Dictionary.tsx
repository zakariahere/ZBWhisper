import { useEffect, useState, type FormEvent } from 'react'
import { Button, Callout, DisplayHeadline, Kicker, StatLedger, TextField } from '@zakaria/brand-kit'
import type { AppData } from '../App'
import { api, message, type DatasetStats, type Rule } from '../api'
import { Row, Switch } from '../components/controls'
import { count, duration } from '../format'

export function DictionaryPage({ data }: { data: AppData }) {
  const { settings } = data
  const [rules, setRules] = useState<Rule[]>([])
  const [stats, setStats] = useState<DatasetStats | null>(null)
  const [from, setFrom] = useState('')
  const [to, setTo] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [exported, setExported] = useState<string | null>(null)
  const [confirmClear, setConfirmClear] = useState(false)

  useEffect(() => {
    api.dictionaryList().then(setRules)
    api.datasetStats().then(setStats)
  }, [])

  /** Run a dictionary change and show the list it returns, or the reason it failed. */
  const change = async (work: Promise<Rule[]>) => {
    setError(null)
    try {
      setRules(await work)
      return true
    } catch (e) {
      setError(message(e))
      return false
    }
  }

  const add = async (e: FormEvent) => {
    e.preventDefault()
    if (await change(api.dictionaryAdd(from, to, 'manual'))) {
      setFrom('')
      setTo('')
    }
  }

  const exportManifest = async () => {
    setError(null)
    try {
      setExported(await api.datasetExport())
    } catch (e) {
      setError(message(e))
    }
  }

  const clearRecordings = async () => {
    setConfirmClear(false)
    try {
      data.setHistory(await api.datasetClear())
      setStats(await api.datasetStats())
      setExported(null)
    } catch (e) {
      setError(message(e))
    }
  }

  const uses = rules.reduce((n, r) => n + r.hits, 0)

  return (
    <div className="page">
      <header className="page__head">
        <Kicker tone="signal">03 / Dictionary</Kicker>
        <DisplayHeadline size="page" level={1} accent="It remembers.">
          Teach it once.
        </DisplayHeadline>
        <p className="page__lead">
          Names, products and jargon the model mishears. Each rule rewrites one phrase, in dictations and in
          meetings. The quickest way to add one: fix a dictation under History and keep the fix.
        </p>
      </header>

      {error && (
        <Callout tone="danger" role="alert">
          {error}
        </Callout>
      )}

      <form className="rule-form" onSubmit={add}>
        <TextField
          label="When it writes"
          value={from}
          onChange={(e) => setFrom(e.target.value)}
          placeholder="the carrier"
          spellCheck={false}
        />
        <span className="rule-form__arrow" aria-hidden="true">
          →
        </span>
        <TextField
          label="Write instead"
          value={to}
          onChange={(e) => setTo(e.target.value)}
          placeholder="Zakaria"
          spellCheck={false}
        />
        <Button variant="primary" type="submit" disabled={!from.trim() || !to.trim()}>
          Add rule
        </Button>
      </form>

      <section className="log" aria-label="Rules">
        <div className="log__head">
          <Kicker>
            {rules.length === 0 ? 'Rules' : `${count(rules.length)} rule${rules.length === 1 ? '' : 's'} · used ${count(uses)} time${uses === 1 ? '' : 's'}`}
          </Kicker>
        </div>
        {rules.length === 0 ? (
          <p className="empty">
            No rules yet. When a dictation gets a word wrong, open it under History, choose Edit and fix it.
            ZBWhisper shows what you changed and offers to do it for you from then on.
          </p>
        ) : (
          <ul className="rules">
            {rules.map((r) => (
              <li key={r.id} className={`rule${r.enabled ? '' : ' rule--off'}`}>
                <div className="rule__pair">
                  <span className="rule__from">{r.from}</span>
                  <span className="rule__arrow" aria-hidden="true">
                    →
                  </span>
                  <b className="rule__to">{r.to}</b>
                </div>
                <small className="rule__meta">
                  {r.source === 'learned' ? 'Learned from a fix' : 'Added by hand'} ·{' '}
                  {r.hits === 0 ? 'not used yet' : `used ${count(r.hits)} time${r.hits === 1 ? '' : 's'}`}
                </small>
                <Switch
                  label={`Use the rule ${r.from} to ${r.to}`}
                  checked={r.enabled}
                  onChange={(v) => change(api.dictionarySetEnabled(r.id, v))}
                />
                <button className="quiet quiet--danger" onClick={() => change(api.dictionaryDelete(r.id))}>
                  Delete
                </button>
              </li>
            ))}
          </ul>
        )}
      </section>

      <section className="group">
        <h2 className="group__title">Training set</h2>
        <p className="group__note">
          Optional, and it stays on this PC. With this on, each dictation's recording is kept next to its text,
          and your fixes make that text trustworthy. A few hours of it is what fine-tuning the speech model on
          your own voice would need.
        </p>
        <Row
          title="Keep my recordings"
          hint="Off: nothing you say is written to disk. Deleting a dictation from History deletes its recording."
        >
          <Switch
            label="Keep my recordings"
            checked={settings.keepAudio}
            onChange={async (v) => setError(await data.updateSettings({ keepAudio: v }))}
          />
        </Row>
        {stats && stats.samples > 0 && (
          <>
            <StatLedger
              columns={3}
              items={[
                { value: count(stats.samples), label: 'recordings kept' },
                { value: duration(stats.seconds), label: 'of speech' },
                { value: count(stats.corrected), label: 'fixed by you, the most valuable ones' },
              ]}
            />
            <div className="dataset__actions">
              <Button size="sm" onClick={() => api.datasetReveal()}>
                Open folder
              </Button>
              <Button size="sm" onClick={exportManifest}>
                Export manifest
              </Button>
              {confirmClear ? (
                <>
                  <button className="quiet quiet--danger" onClick={clearRecordings}>
                    Delete all {count(stats.samples)} recordings for good
                  </button>
                  <button className="quiet" onClick={() => setConfirmClear(false)}>
                    Keep them
                  </button>
                </>
              ) : (
                <button className="quiet" onClick={() => setConfirmClear(true)}>
                  Delete recordings
                </button>
              )}
            </div>
            {exported && (
              <Callout tone="success">
                Manifest written, in the format NVIDIA NeMo trains from: <code className="bk-code">{exported}</code>
              </Callout>
            )}
          </>
        )}
      </section>
    </div>
  )
}
