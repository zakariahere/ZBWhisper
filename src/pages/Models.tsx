import { useState } from 'react'
import { Badge, Button, Callout, DisplayHeadline, Kicker, Tag } from '@zakaria/brand-kit'
import type { AppData } from '../App'
import { api, message } from '../api'
import { bytes } from '../format'

export function Models({ data }: { data: AppData }) {
  const { models, settings, engine, downloading, progress } = data
  const [error, setError] = useState<string | null>(null)
  const [confirming, setConfirming] = useState<string | null>(null)

  const download = async (id: string) => {
    setError(null)
    const failed = await data.startDownload(id)
    if (failed) setError(failed)
    data.refreshModels()
  }

  const remove = async (id: string) => {
    setConfirming(null)
    try {
      await api.deleteModel(id)
    } catch (e) {
      setError(message(e))
    }
    data.refreshModels()
  }

  return (
    <div className="page">
      <header className="page__head">
        <Kicker tone="signal">04 / Models</Kicker>
        <DisplayHeadline size="page" level={1} accent="running on your own CPU.">
          Open speech models,
        </DisplayHeadline>
        <p className="page__lead">
          Models are downloaded once from Hugging Face and then run offline through ONNX Runtime. No audio or text
          is sent anywhere.
        </p>
      </header>

      {error && (
        <Callout tone="danger" role="alert">
          {error}
        </Callout>
      )}

      <div className="models">
        {models.map((m) => {
          const active = settings.modelId === m.id
          const isDownloading = downloading.includes(m.id)
          const p = progress[m.id]
          const pct = p ? Math.min(100, (p.downloaded / p.total) * 100) : 0
          return (
            <article key={m.id} className={`model${active ? ' model--active' : ''}`}>
              <div className="model__head">
                <div>
                  <span className="model__maker">{m.maker}</span>
                  <h2>{m.name}</h2>
                </div>
                {active && m.installed ? (
                  <Badge tone={engine.state === 'ready' ? 'success' : engine.state === 'error' ? 'danger' : 'accent'}>
                    {engine.state === 'ready' ? 'In use' : engine.state === 'error' ? 'Failed to load' : 'Loading'}
                  </Badge>
                ) : m.installed ? (
                  <Badge>Installed</Badge>
                ) : null}
              </div>
              <p className="model__tagline">{m.tagline}</p>
              <p className="model__text">{m.description}</p>
              <div className="stack">
                <Tag>{bytes(m.totalBytes)}</Tag>
                <Tag>{m.license}</Tag>
                <Tag>{m.autoLanguage ? 'Auto EN / FR' : 'EN or FR, fixed'}</Tag>
              </div>

              {isDownloading && (
                <div className="progress" role="progressbar" aria-valuenow={Math.round(pct)} aria-valuemin={0} aria-valuemax={100}>
                  <div className="progress__track">
                    <div className="progress__bar" style={{ width: `${pct}%` }} />
                  </div>
                  <small>
                    {p ? `${bytes(p.downloaded)} of ${bytes(p.total)}` : 'Connecting…'}
                    <span>{p ? `${pct.toFixed(0)}%` : ''}</span>
                  </small>
                </div>
              )}

              <div className="model__actions">
                {!m.installed && !isDownloading && (
                  <Button variant="primary" size="sm" onClick={() => download(m.id)}>
                    Download {bytes(m.totalBytes)}
                  </Button>
                )}
                {isDownloading && (
                  <Button size="sm" loading>
                    Downloading
                  </Button>
                )}
                {m.installed && !active && (
                  <Button variant="primary" size="sm" onClick={() => data.updateSettings({ modelId: m.id })}>
                    Use this model
                  </Button>
                )}
                {!m.installed && !active && !isDownloading && (
                  <button className="quiet" onClick={() => data.updateSettings({ modelId: m.id })}>
                    Set as default
                  </button>
                )}
                {m.installed &&
                  (confirming === m.id ? (
                    <>
                      <button className="quiet quiet--danger" onClick={() => remove(m.id)}>
                        Delete {bytes(m.totalBytes)} from disk
                      </button>
                      <button className="quiet" onClick={() => setConfirming(null)}>
                        Keep
                      </button>
                    </>
                  ) : (
                    <button className="quiet" onClick={() => setConfirming(m.id)}>
                      Remove
                    </button>
                  ))}
              </div>
              {active && engine.state === 'error' && <p className="model__error">{engine.message}</p>}
            </article>
          )
        })}
      </div>
    </div>
  )
}
