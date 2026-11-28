import { useCallback, useEffect, useRef, useState } from 'react'
import { Badge, Button, Callout, DisplayHeadline, Kicker } from '@zakaria/brand-kit'
import type { AppData } from '../App'
import { api, message, on, type Meeting, type Segment } from '../api'
import { Markdown } from '../components/Markdown'
import { SignalMeter } from '../components/SignalMeter'
import { clock, duration, when } from '../format'

export function Meetings({ data }: { data: AppData }) {
  const { activeMeetingId, engine, settings } = data
  const [meetings, setMeetings] = useState<Meeting[]>([])
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [writing, setWriting] = useState(false)
  const [editingNotes, setEditingNotes] = useState(false)
  const [draft, setDraft] = useState('')
  const [copied, setCopied] = useState<string | null>(null)
  const [confirmDelete, setConfirmDelete] = useState(false)
  const [elapsed, setElapsed] = useState(0)
  const transcriptEnd = useRef<HTMLDivElement>(null)

  const upsert = useCallback((m: Meeting) => {
    setMeetings((all) => (all.some((x) => x.id === m.id) ? all.map((x) => (x.id === m.id ? m : x)) : [m, ...all]))
  }, [])

  useEffect(() => {
    api.listMeetings().then((all) => {
      setMeetings(all)
      setSelectedId((current) => current ?? activeMeetingId ?? all[0]?.id ?? null)
    })
    const offs = [
      on<{ meetingId: string; segment: Segment }>('meeting-segment', ({ meetingId, segment }) =>
        setMeetings((all) => all.map((m) => (m.id === meetingId ? { ...m, segments: [...m.segments, segment] } : m))),
      ),
      on<Meeting>('meeting-updated', upsert),
    ]
    return () => offs.forEach((off) => off())
    // Loaded once: later changes arrive as events.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  const selected = meetings.find((m) => m.id === selectedId) ?? null
  const recording = selected !== null && selected.id === activeMeetingId

  useEffect(() => {
    if (!recording || !selected) return
    const started = new Date(selected.startedAt).getTime()
    const update = () => setElapsed((Date.now() - started) / 1000)
    update()
    const id = setInterval(update, 500)
    return () => clearInterval(id)
  }, [recording, selected?.id, selected?.startedAt])

  useEffect(() => {
    if (recording) transcriptEnd.current?.scrollIntoView({ block: 'nearest', behavior: 'smooth' })
  }, [recording, selected?.segments.length])

  useEffect(() => {
    setEditingNotes(false)
    setConfirmDelete(false)
    setError(null)
  }, [selectedId])

  const start = async () => {
    setError(null)
    try {
      const meeting = await api.meetingStart()
      upsert(meeting)
      setSelectedId(meeting.id)
      data.setActiveMeetingId(meeting.id)
    } catch (e) {
      setError(message(e))
    }
  }

  const stop = async () => {
    try {
      await api.meetingStop()
    } catch (e) {
      setError(message(e))
    }
    data.setActiveMeetingId(null)
  }

  const writeNotes = async () => {
    if (!selected) return
    setWriting(true)
    setError(null)
    try {
      upsert(await api.generateNotes(selected.id))
    } catch (e) {
      setError(message(e))
    } finally {
      setWriting(false)
    }
  }

  const saveNotes = async () => {
    if (!selected) return
    upsert(await api.saveMeeting(selected.id, selected.title, draft))
    setEditingNotes(false)
  }

  const rename = async (title: string) => {
    if (!selected || !title.trim() || title === selected.title) return
    upsert(await api.saveMeeting(selected.id, title.trim(), selected.notes))
  }

  const remove = async () => {
    if (!selected) return
    try {
      await api.deleteMeeting(selected.id)
      const rest = meetings.filter((m) => m.id !== selected.id)
      setMeetings(rest)
      setSelectedId(rest[0]?.id ?? null)
    } catch (e) {
      setError(message(e))
    }
  }

  const copy = async (what: string, text: string) => {
    await api.copyText(text)
    setCopied(what)
    setTimeout(() => setCopied(null), 1400)
  }

  const transcriptText = (m: Meeting) => m.segments.map((s) => s.text).join('\n')

  return (
    <div className="page page--wide">
      <header className="page__head page__head--split">
        <div>
          <Kicker tone="signal">02 / Meetings</Kicker>
          <DisplayHeadline size="page" level={1} accent="keep the notes.">
            Record the room,
          </DisplayHeadline>
        </div>
        {activeMeetingId ? (
          <Button variant="primary" onClick={stop}>
            Stop recording
          </Button>
        ) : (
          <Button variant="primary" disabled={engine.state !== 'ready'} onClick={start}>
            New meeting
          </Button>
        )}
      </header>

      {error && (
        <Callout tone="danger" role="alert">
          {error}
        </Callout>
      )}
      {engine.state !== 'ready' && !activeMeetingId && (
        <Callout tone="warning" role="note">
          Meetings need a speech model. Install one under Models first.
        </Callout>
      )}

      {meetings.length === 0 ? (
        <p className="empty">
          No meetings yet. Start one and ZBWhisper records your microphone
          {settings.meetingCaptureSystem ? ' and what your speakers play' : ''}, writes the transcript as people
          talk, and turns it into notes when you stop.
        </p>
      ) : (
        <div className="meet">
          <ul className="meet__list" aria-label="Meetings">
            {meetings.map((m) => (
              <li key={m.id}>
                <button
                  className="meet__item"
                  aria-current={m.id === selectedId ? 'true' : undefined}
                  onClick={() => setSelectedId(m.id)}
                >
                  <b>{m.title}</b>
                  <small>
                    {m.id === activeMeetingId ? (
                      <span className="meet__live">Recording</span>
                    ) : (
                      <>
                        {when(m.startedAt)} · {duration(m.durationSecs)}
                      </>
                    )}
                  </small>
                </button>
              </li>
            ))}
          </ul>

          {selected && (
            <article className="meet__detail">
              <div className="meet__title">
                <input
                  key={selected.id}
                  className="meet__name"
                  defaultValue={selected.title}
                  aria-label="Meeting title"
                  onBlur={(e) => rename(e.target.value)}
                  onKeyDown={(e) => e.key === 'Enter' && e.currentTarget.blur()}
                />
                {recording ? (
                  <Badge tone="danger">Recording · {clock(elapsed)}</Badge>
                ) : selected.state === 'transcribing' ? (
                  <Badge tone="accent">Finishing the transcript</Badge>
                ) : (
                  <Badge>{duration(selected.durationSecs)}</Badge>
                )}
              </div>

              {recording && (
                <div className="meet__meter">
                  <SignalMeter mode="live" width={520} height={72} />
                </div>
              )}

              <section className="meet__section">
                <div className="meet__bar">
                  <Kicker>Notes</Kicker>
                  <div className="meet__tools">
                    {selected.notes && !editingNotes && (
                      <>
                        <button className="quiet" onClick={() => copy('notes', selected.notes)}>
                          {copied === 'notes' ? 'Copied' : 'Copy'}
                        </button>
                        <button
                          className="quiet"
                          onClick={() => {
                            setDraft(selected.notes)
                            setEditingNotes(true)
                          }}
                        >
                          Edit
                        </button>
                      </>
                    )}
                    {!editingNotes && (
                      <Button
                        size="sm"
                        variant={selected.notes ? 'ghost' : 'primary'}
                        loading={writing}
                        disabled={recording || selected.state !== 'done' || selected.segments.length === 0}
                        onClick={writeNotes}
                      >
                        {writing ? 'Writing notes' : selected.notes ? 'Rewrite' : 'Write notes'}
                      </Button>
                    )}
                  </div>
                </div>
                {editingNotes ? (
                  <div className="meet__edit">
                    <textarea
                      className="bk-field__control"
                      rows={14}
                      value={draft}
                      aria-label="Notes"
                      onChange={(e) => setDraft(e.target.value)}
                    />
                    <div className="meet__tools">
                      <Button size="sm" variant="primary" onClick={saveNotes}>
                        Save
                      </Button>
                      <Button size="sm" onClick={() => setEditingNotes(false)}>
                        Cancel
                      </Button>
                    </div>
                  </div>
                ) : selected.notes ? (
                  <Markdown source={selected.notes} />
                ) : (
                  <p className="empty empty--inline">
                    {recording
                      ? 'Notes can be written once the recording stops.'
                      : settings.llmModel
                        ? `Summary, decisions and action items, written by ${settings.llmModel} on this PC.`
                        : 'Connect a local language model under Settings to turn this transcript into a summary, decisions and action items.'}
                  </p>
                )}
              </section>

              <section className="meet__section">
                <div className="meet__bar">
                  <Kicker>Transcript</Kicker>
                  <div className="meet__tools">
                    {selected.segments.length > 0 && (
                      <button className="quiet" onClick={() => copy('transcript', transcriptText(selected))}>
                        {copied === 'transcript' ? 'Copied' : 'Copy'}
                      </button>
                    )}
                  </div>
                </div>
                {selected.segments.length === 0 ? (
                  <p className="empty empty--inline">
                    {recording
                      ? 'Listening. The first lines appear after about half a minute of talk.'
                      : selected.state === 'transcribing'
                        ? 'Writing the last of the transcript…'
                        : 'Nothing was said in this recording.'}
                  </p>
                ) : (
                  <div className="transcript">
                    {selected.segments.map((s, i) => (
                      <div key={i} className="transcript__row">
                        <time>{clock(s.start)}</time>
                        <p>{s.text}</p>
                      </div>
                    ))}
                    <div ref={transcriptEnd} />
                  </div>
                )}
              </section>

              {!recording && (
                <div className="meet__foot">
                  {confirmDelete ? (
                    <>
                      <button className="quiet quiet--danger" onClick={remove}>
                        Delete this meeting for good
                      </button>
                      <button className="quiet" onClick={() => setConfirmDelete(false)}>
                        Keep it
                      </button>
                    </>
                  ) : (
                    <button className="quiet" onClick={() => setConfirmDelete(true)}>
                      Delete meeting
                    </button>
                  )}
                </div>
              )}
            </article>
          )}
        </div>
      )}
    </div>
  )
}
