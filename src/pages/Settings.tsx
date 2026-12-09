import { useEffect, useState } from 'react'
import { Button, Callout, DisplayHeadline, Kicker, SegmentedControl, TextField } from '@zakaria/brand-kit'
import type { AppData } from '../App'
import { api, message, on, type AutostartStatus, type PhoneStatus, type Settings } from '../api'
import { Row, Switch } from '../components/controls'
import { hotkeyParts } from '../format'

export function SettingsPage({ data }: { data: AppData }) {
  const { settings } = data
  const [capturing, setCapturing] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [inputs, setInputs] = useState<string[]>([])
  const [llm, setLlm] = useState({ url: settings.llmBaseUrl, key: settings.llmApiKey })
  const [llmModels, setLlmModels] = useState<string[] | null>(null)
  const [llmState, setLlmState] = useState<{ tone: 'success' | 'danger' | 'mute'; text: string } | null>(null)
  const [checking, setChecking] = useState(false)
  const [autostart, setAutostart] = useState<AutostartStatus | null>(null)
  const [phone, setPhone] = useState<PhoneStatus | null>(null)
  const [showKey, setShowKey] = useState(false)
  const [copied, setCopied] = useState<string | null>(null)

  useEffect(() => {
    api.listInputs().then(setInputs)
    api.autostartStatus().then(setAutostart)
  }, [])

  // Tailscale can come up or drop while this page is open, so look again every few seconds.
  useEffect(() => {
    api.phoneStatus().then(setPhone)
    if (!settings.phoneAccess) return
    const timer = window.setInterval(() => api.phoneStatus().then(setPhone), 4000)
    return () => window.clearInterval(timer)
  }, [settings.phoneAccess, settings.phoneKey])

  const copy = async (what: string, text: string) => {
    try {
      await api.copyText(text)
      setCopied(what)
      window.setTimeout(() => setCopied(null), 1600)
    } catch (e) {
      setError(message(e))
    }
  }

  const newPhoneKey = async () => {
    try {
      const saved = await api.phoneNewKey()
      await data.updateSettings({ phoneKey: saved.phoneKey })
      setShowKey(true)
    } catch (e) {
      setError(message(e))
    }
  }

  const setStartWithWindows = async (enabled: boolean) => {
    try {
      setAutostart(await api.autostartSet(enabled))
      setError(null)
    } catch (e) {
      setError(message(e))
    }
  }

  const update = async (patch: Partial<Settings>) => {
    const failed = await data.updateSettings(patch)
    setError(failed)
  }

  // The core reads the keys itself while capturing (and keeps them from Windows, so
  // pressing Win does not open the Start menu); the chord comes back as an event.
  useEffect(
    () =>
      on<string | null>('hotkey-captured', (combo) => {
        setCapturing(false)
        if (combo) update({ hotkey: combo })
      }),
    // `update` only closes over stable setters and the latest settings via data.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [data.updateSettings],
  )

  const startCapture = () => {
    setCapturing(true)
    api.hotkeyCaptureStart()
  }

  const stopCapture = () => {
    if (!capturing) return
    setCapturing(false)
    api.hotkeyCaptureStop()
  }

  const checkLlm = async () => {
    setChecking(true)
    setLlmState(null)
    const candidate = { ...settings, llmBaseUrl: llm.url.trim(), llmApiKey: llm.key.trim() }
    try {
      const found = await api.llmModels(candidate)
      setLlmModels(found)
      const patch: Partial<Settings> = { llmBaseUrl: candidate.llmBaseUrl, llmApiKey: candidate.llmApiKey }
      // Keep the chosen model if the server still has it; otherwise take the first one offered.
      if (found.length > 0 && !found.includes(settings.llmModel)) patch.llmModel = found[0]
      await update(patch)
      setLlmState(
        found.length > 0
          ? { tone: 'success', text: `Connected. ${found.length} model${found.length === 1 ? '' : 's'} available.` }
          : { tone: 'mute', text: 'Connected, but the server has no models yet. Pull one, then check again.' },
      )
    } catch (e) {
      setLlmModels(null)
      setLlmState({ tone: 'danger', text: message(e) })
    } finally {
      setChecking(false)
    }
  }

  const modelChoices = llmModels ?? (settings.llmModel ? [settings.llmModel] : [])

  // Dropping fillers is something the speech model does itself, and not every model can.
  const speechModel = data.models.find((m) => m.id === settings.modelId)
  const canDropFillers = speechModel?.canDropFillers ?? false
  const fillerModels = data.models.filter((m) => m.canDropFillers).map((m) => m.name)

  return (
    <div className="page">
      <header className="page__head">
        <Kicker tone="signal">05 / Settings</Kicker>
        <DisplayHeadline size="page" level={1} accent="your rules.">
          Your keys,
        </DisplayHeadline>
      </header>

      {(error ?? data.hotkeyError) && (
        <Callout tone="danger" role="alert">
          {error ?? `The shortcut is not active. ${data.hotkeyError}`}
        </Callout>
      )}

      <section className="group">
        <h2 className="group__title">Shortcut</h2>
        <Row
          title="Dictation shortcut"
          hint="Works in every app. Two or more of Ctrl, Alt, Shift and Win on their own, or a modifier plus a key."
        >
          <button
            type="button"
            className={`hotkey${capturing ? ' hotkey--capturing' : ''}`}
            aria-label={capturing ? 'Press the new shortcut' : `Change shortcut, currently ${settings.hotkey}`}
            onClick={startCapture}
            onBlur={stopCapture}
          >
            {capturing ? (
              <span>Press the keys, then let go · Esc cancels</span>
            ) : (
              hotkeyParts(settings.hotkey).map((k) => <kbd key={k}>{k}</kbd>)
            )}
          </button>
        </Row>
        <Row title="How it triggers" hint="Hold is push-to-talk. Toggle suits long dictations.">
          <SegmentedControl
            label="Trigger mode"
            value={settings.hotkeyMode}
            onChange={(v) => update({ hotkeyMode: v as Settings['hotkeyMode'] })}
            options={[
              { value: 'hold', label: 'Hold to talk' },
              { value: 'toggle', label: 'Press to toggle' },
            ]}
          />
        </Row>
      </section>

      <section className="group">
        <h2 className="group__title">Startup</h2>
        <Row
          title="Start with Windows"
          hint={
            autostart?.available === false
              ? 'Only offered by the installed app. This is a development build.'
              : 'Opens in the tray when you sign in, shortcut armed. No window pops up.'
          }
        >
          <Switch
            label="Start ZBWhisper with Windows"
            checked={autostart?.enabled ?? false}
            disabled={!autostart?.available}
            onChange={setStartWithWindows}
          />
        </Row>
      </section>

      <section className="group">
        <h2 className="group__title">Voice</h2>
        <Row title="Spoken language" hint="Auto lets the model detect the language. For very short dictations a fixed language is more reliable.">
          <SegmentedControl
            label="Spoken language"
            value={settings.language}
            onChange={(v) => update({ language: v as Settings['language'] })}
            options={[
              { value: 'auto', label: 'Auto' },
              { value: 'en', label: 'English' },
              { value: 'fr', label: 'Français' },
            ]}
          />
        </Row>
        <Row
          title="Leave out fillers"
          hint={
            canDropFillers
              ? 'The speech model skips uh, um, repeats and false starts as it writes. No extra wait.'
              : `${speechModel?.name ?? 'This model'} writes every word it hears. Only ${fillerModels.join(' and ')} can skip fillers.`
          }
        >
          <Switch
            label="Leave out fillers and false starts"
            checked={canDropFillers && settings.dropFillers}
            disabled={!canDropFillers}
            onChange={(v) => update({ dropFillers: v })}
          />
        </Row>
        <Row title="Microphone" hint="Follows the Windows default unless you pin one.">
          <select
            className="select"
            aria-label="Microphone"
            value={settings.inputDevice ?? ''}
            onChange={(e) => update({ inputDevice: e.target.value || null })}
          >
            <option value="">Windows default</option>
            {inputs.map((name) => (
              <option key={name} value={name}>
                {name}
              </option>
            ))}
          </select>
        </Row>
      </section>

      <section className="group">
        <h2 className="group__title">Output</h2>
        <Row title="Type into the focused app" hint="Off: the text is only copied to the clipboard.">
          <Switch label="Type into the focused app" checked={settings.autoPaste} onChange={(v) => update({ autoPaste: v })} />
        </Row>
        <Row title="Give my clipboard back" hint="Restores what you had copied, right after the paste.">
          <Switch
            label="Restore the clipboard after pasting"
            checked={settings.restoreClipboard}
            onChange={(v) => update({ restoreClipboard: v })}
          />
        </Row>
      </section>

      <section className="group">
        <h2 className="group__title">Phone</h2>
        <Row
          title="Allow my phone"
          hint="The phone app sends its recordings to this PC over Tailscale and gets the text back. Only your own devices can reach it, and only with the key."
        >
          <Switch label="Allow my phone to dictate through this PC" checked={settings.phoneAccess} onChange={(v) => update({ phoneAccess: v })} />
        </Row>
        {settings.phoneAccess && phone && (
          <div className="phone">
            {phone.error ? (
              <Callout tone="danger" role="alert">
                {phone.error}
              </Callout>
            ) : !phone.tailscale ? (
              <Callout tone="mute" role="status">
                Tailscale is not running on this PC. Install it, sign in, and the address shows up here.
              </Callout>
            ) : null}
            <dl className="phone__pair">
              <dt>Address</dt>
              <dd>
                <code>{phone.address ?? 'Waiting for Tailscale'}</code>
                {phone.address && (
                  <Button size="sm" variant="ghost" onClick={() => copy('address', phone.address!)}>
                    {copied === 'address' ? 'Copied' : 'Copy'}
                  </Button>
                )}
              </dd>
              <dt>Key</dt>
              <dd>
                <code>{showKey ? settings.phoneKey : '•'.repeat(16)}</code>
                <Button size="sm" variant="ghost" onClick={() => setShowKey(!showKey)}>
                  {showKey ? 'Hide' : 'Show'}
                </Button>
                <Button size="sm" variant="ghost" onClick={() => copy('key', settings.phoneKey)}>
                  {copied === 'key' ? 'Copied' : 'Copy'}
                </Button>
                <Button size="sm" variant="ghost" onClick={newPhoneKey}>
                  New key
                </Button>
              </dd>
            </dl>
            <p className="group__note">
              Phone dictations use the model, language, fillers setting and dictionary above, and show up in the
              history with a phone mark.
            </p>
          </div>
        )}
      </section>

      <section className="group">
        <h2 className="group__title">Meetings</h2>
        <Row
          title="Record what the speakers play"
          hint="Captures the other side of a call through Windows loopback, mixed with your microphone."
        >
          <Switch
            label="Record system audio in meetings"
            checked={settings.meetingCaptureSystem}
            onChange={(v) => update({ meetingCaptureSystem: v })}
          />
        </Row>
      </section>

      <section className="group">
        <h2 className="group__title">Language model</h2>
        <p className="group__note">
          Optional. Meeting notes and dictation cleanup use any OpenAI-compatible server on your machine: Ollama,
          llama-server or LM Studio. Transcription never needs it.
        </p>
        <div className="llm">
          <TextField
            label="Server address"
            value={llm.url}
            onChange={(e) => setLlm({ ...llm, url: e.target.value })}
            placeholder="http://localhost:11434/v1"
            spellCheck={false}
          />
          <TextField
            label="API key"
            optional
            type="password"
            value={llm.key}
            onChange={(e) => setLlm({ ...llm, key: e.target.value })}
            hint="Local servers do not need one."
          />
          <div className="llm__row">
            <label className="bk-field">
              <span className="bk-field__label">Model</span>
              <select
                className="select select--wide"
                value={settings.llmModel}
                disabled={modelChoices.length === 0}
                onChange={(e) => update({ llmModel: e.target.value })}
              >
                {modelChoices.length === 0 && <option value="">Check the connection first</option>}
                {modelChoices.map((m) => (
                  <option key={m} value={m}>
                    {m}
                  </option>
                ))}
              </select>
            </label>
            <Button size="sm" loading={checking} onClick={checkLlm}>
              Check connection
            </Button>
          </div>
          {llmState && (
            <Callout tone={llmState.tone} role={llmState.tone === 'danger' ? 'alert' : 'status'}>
              {llmState.text}
            </Callout>
          )}
        </div>
        <Row
          title="Clean up dictations"
          hint="Removes fillers and false starts before typing. Adds the model's thinking time to every dictation."
        >
          <Switch
            label="Clean up dictations with the language model"
            checked={settings.cleanupWithLlm}
            onChange={(v) => update({ cleanupWithLlm: v })}
          />
        </Row>
      </section>
    </div>
  )
}
