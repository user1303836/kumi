import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react'
import {
  Activity as Pulse,
  Check,
  ChevronDown,
  Crosshair,
  Download,
  GitFork,
  History as Clock,
  MessagesSquare,
  Pencil,
  Pin,
  PinOff,
  Plus,
  RefreshCw,
  RotateCcw,
  Search,
  Square,
  Trash2,
  Undo2,
} from 'lucide-react'
import { native, op, save } from './bridge'
import './activity.css'

const pages = {
  history: ['History', Clock],
  conversations: ['Conversations', MessagesSquare],
  jobs: ['Background jobs', Pulse],
  focus: ['Focus', Crosshair],
} as const

type Notify = (text: string) => void
type Props = {
  view: keyof typeof pages
  snapshot: any
  events: any[]
  job: any
  notify: Notify
  clear: () => void
}
type Pane = Props & { idle: boolean }

export default function Activity(props: Props) {
  const { view, snapshot } = props
  const [title, Icon] = pages[view]
  const pane = { ...props, idle: snapshot?.status?.state === 'idle' }
  return (
    <section aria-label={title} className="ka">
      <div className="ka-page" key={view}>
        <div className="ka-heading">
          <Icon />
          <h2>{title}</h2>
        </div>
        {!native ? (
          <p>Open Kumi Desktop to see your session here.</p>
        ) : !snapshot ? (
          <p>Waiting for your session…</p>
        ) : view === 'history' ? (
          <History {...pane} />
        ) : view === 'conversations' ? (
          <Conversations {...pane} />
        ) : view === 'jobs' ? (
          <Jobs {...pane} />
        ) : (
          <Focus {...pane} />
        )}
      </div>
    </section>
  )
}

function useRequest<T>(read: () => Promise<T>, trigger?: unknown) {
  const [data, setData] = useState<T>()
  const [error, setError] = useState('')
  const [count, setCount] = useState(0)
  const [loading, setLoading] = useState(true)
  const reload = () => setCount((n) => n + 1)
  useEffect(() => {
    let live = true
    setError('')
    setLoading(true)
    void read()
      .then((value) => {
        if (live) setData(value)
      })
      .catch((e) => {
        if (live) {
          setData(undefined)
          setError(String(e))
        }
      })
      .finally(() => {
        if (live) setLoading(false)
      })
    return () => {
      live = false
    }
  }, [read, count, trigger])
  return {
    data,
    reload,
    loading,
    status: error ? (
      <div role="alert">
        {error} <button onClick={reload}>Retry</button>
      </div>
    ) : loading && data === undefined ? (
      <p>Loading…</p>
    ) : null,
  }
}

function useCommand(notify: Notify) {
  const [pending, setPending] = useState(false)
  const lock = useRef(false)
  function run(work: () => Promise<void>) {
    if (lock.current) return
    lock.current = true
    setPending(true)
    void work()
      .catch((e) => notify(String(e)))
      .finally(() => {
        lock.current = false
        setPending(false)
      })
  }
  return { run, pending }
}

function Confirm({
  label,
  question,
  disabled,
  action,
}: {
  label: ReactNode
  question: string
  disabled: boolean
  action: () => void
}) {
  const [opened, setOpened] = useState(false)
  return opened && !disabled ? (
    <div className="ka-line">
      <p className="ka-fill">{question}</p>
      <button
        className="ka-warn"
        onClick={() => {
          setOpened(false)
          action()
        }}
      >
        Confirm
      </button>
      <button onClick={() => setOpened(false)}>Cancel</button>
    </div>
  ) : (
    <button onClick={() => setOpened(true)} disabled={disabled}>
      {label}
    </button>
  )
}

const when = (at: number) => new Date(at).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' })
const cleanColor = (color?: string) => (color && /^#[0-9a-f]{6}$/i.test(color) ? color : 'var(--accent)')
type Change = {
  id: string
  title: string
  state: string
  family: string
  at: number
  note?: string
  track?: { name: string; color?: string }
  clip?: { length: number; notes: Note[] }
  colors?: { from?: string; to: string }
}
type RequestSpan = { at: number; words: string; changes: Change[] }
type TakenBack = { requests: number; words?: string; undone: Change[]; failed?: Change }
const readPlan = () => op<RequestSpan[]>('take-back-plan')
// A short change ID can recur after a Kumi restart. The session log pairs it with its creation time.
const changeKey = (change: Change) => change.id + '@' + change.at

function History({ events, idle, notify }: Pane) {
  const latest = events.find((e) =>
    ['resumed', 'turn-complete', 'taken-back', 'forked', 'observation'].includes(e.type),
  )
  const { data: plan, reload, status, loading } = useRequest(readPlan, latest)
  const [result, setResult] = useState<TakenBack>()
  const [tab, setTab] = useState<'changes' | 'requests'>('changes')
  const { run, pending } = useCommand(notify)
  const locked = !idle || pending || loading
  // Stop at the last conversation transition. A change can reappear when its undo completes.
  const changes = new Map<string, Change>()
  function add(change: Change) {
    const key = changeKey(change)
    if (!changes.has(key)) changes.set(key, change)
  }
  for (const e of events) {
    if (e.type === 'change' && e.change) add(e.change)
    if (e.type === 'resumed') {
      for (const change of [...(e.changes || [])].reverse()) add(change)
      break
    }
    if (e.type === 'taken-back' || e.type === 'forked') break
  }
  for (const request of plan || []) request.changes.forEach(add)
  const rows = Array.from(changes.values()).sort((a, b) => b.at - a.at)
  function undo(id?: string) {
    run(async () => {
      const change = await op<Change | null>('undo', { id })
      notify(change?.note || (change ? change.state + ' · ' + change.title : 'No change was undone.'))
      reload()
    })
  }
  return (
    <>
      <div className="ka-line">
        <button aria-pressed={tab === 'changes'} onClick={() => setTab('changes')}>
          Changes
        </button>
        <button aria-pressed={tab === 'requests'} onClick={() => setTab('requests')}>
          Requests
        </button>
        <button disabled={locked} className="ka-end ka-outline" onClick={() => undo()}>
          <Undo2 />
          Undo latest
        </button>
        <button disabled={loading} aria-label="Refresh history" onClick={reload}>
          <RefreshCw />
        </button>
      </div>
      {tab === 'changes' ? (
        <>
          {!rows.length && (
            <p>Changes made by Kumi appear here. You can undo an applied change while the session is idle.</p>
          )}
          {rows.map((c) => (
            <article key={changeKey(c)}>
              <div className="ka-line">
                <small className="ka-fill">
                  {c.family} · {when(c.at)}
                </small>
                <span className="ka-tag" data-state={c.state}>
                  {c.state}
                </span>
              </div>
              <div className="ka-line">
                <strong className="ka-fill">{c.title}</strong>
                {c.colors && (
                  <span className="ka-chips">
                    {[c.colors.from, c.colors.to].map(
                      (color, i) => color && <i key={i} style={{ backgroundColor: cleanColor(color) }} title={color} />,
                    )}
                  </span>
                )}
                {c.state === 'applied' && (
                  <button disabled={locked} onClick={() => undo(c.id)}>
                    <Undo2 />
                    Undo
                  </button>
                )}
              </div>
              {c.track && (
                <p>
                  <i className="ka-dot" style={{ backgroundColor: cleanColor(c.track.color) }} /> {c.track.name}
                </p>
              )}
              {c.clip?.notes.length ? <Roll notes={c.clip.notes} length={c.clip.length} /> : null}
              {c.note && <p>{c.note}</p>}
            </article>
          ))}
        </>
      ) : (
        <>
          <p>
            Taking back a request removes it and all later requests. Kumi undoes their reversible changes, stopping if
            an undo fails. Fork to keep the original and leave the project unchanged.
          </p>
          {status}
          {result && (
            <div className="ka-result" role="status">
              {result.requests} requests removed · {result.undone.length} changes undone
              {result.failed && <p className="ka-warn">{result.failed.note || result.failed.title}</p>}
              {result.words && (
                <textarea
                  aria-label="Request to reuse"
                  readOnly
                  value={result.words}
                  rows={3}
                  onFocus={(e) => e.target.select()}
                />
              )}
            </div>
          )}
          {plan?.length === 0 && <p>No requests to take back.</p>}
          {plan?.map((span, i) => (
            <article key={span.at}>
              <small>
                {when(span.at)} · {span.changes.length} changes
              </small>
              <div className="ka-text">{span.words}</div>
              {span.changes.map((c) => (
                <p key={changeKey(c)}>
                  {c.title} · {changes.get(changeKey(c))?.state || c.state}
                </p>
              ))}
              <div className="ka-line">
                <button
                  disabled={locked}
                  onClick={() =>
                    run(async () => {
                      const copy = await op<string | null>('fork-conversation', { before: span.at })
                      notify(copy ? 'Continuing in a copy before this request.' : 'Nothing to copy yet.')
                      reload()
                    })
                  }
                >
                  <GitFork />
                  Fork before
                </button>
                <Confirm
                  disabled={locked}
                  key={plan[0]?.at}
                  label={
                    <>
                      <RotateCcw />
                      Take back
                    </>
                  }
                  question={'Remove ' + (i + 1) + (i ? ' requests' : ' request') + ' and undo applicable changes?'}
                  action={() =>
                    run(async () => {
                      const next = await op<TakenBack>('take-back', { to: span.at })
                      setResult(next)
                      if (next.failed) notify(next.failed.note || 'Undo stopped at ' + next.failed.title)
                      reload()
                    })
                  }
                />
              </div>
            </article>
          ))}
        </>
      )}
    </>
  )
}

type Summary = {
  id: string
  current: boolean
  pinned?: boolean
  first: string
  name?: string
  set?: string
  place: string
  savedAt: number
  turns: number
  imported?: boolean
  forkedFrom?: string
}
type Transcript = { role: string; text: string; tools?: string[] }
function Preview({ id }: { id: string }) {
  const read = useCallback(() => op<Transcript[]>('conversation-lines', { id }), [id])
  const { data, status } = useRequest(read)
  return (
    <div className="ka-preview">
      {status}
      {data?.map((line, index) => (
        <div key={index}>
          <small>{line.role === 'user' ? 'You' : 'Kumi'}</small>
          <div className="ka-text">{line.text}</div>
          {line.tools?.length ? <small>{line.tools.join(' · ')}</small> : null}
        </div>
      ))}
    </div>
  )
}

function Conversations({ events, idle, notify, clear }: Pane) {
  const [all, setAll] = useState(false)
  const [query, setQuery] = useState('')
  const [preview, setPreview] = useState('')
  const [renaming, setRenaming] = useState('')
  const [format, setFormat] = useState('markdown')
  const updated = events.find((e) =>
    ['turn-complete', 'resumed', 'forked', 'taken-back', 'observation'].includes(e.type),
  )
  const ask = events.find((e) => e.type === 'set-asked')?.ask
  const read = useCallback(async () => {
    const [now, rows] = await Promise.all([
      op<{ id: string; title: string } | null>('conversation-now'),
      op<Summary[]>(all ? 'all-conversations' : 'conversations'),
    ])
    return { now, rows }
  }, [all])
  const { data, reload, loading, status } = useRequest(read, updated)
  const { run, pending } = useCommand(notify)
  const locked = !idle || pending || loading
  const rows = data?.rows
    .filter((row) => [row.name, row.first, row.id, row.set].join(' ').toLowerCase().includes(query.toLowerCase()))
    .sort((a, b) => Number(!!b.pinned) - Number(!!a.pinned))
  function mutate(action: string, args: Record<string, unknown>) {
    run(async () => {
      const ok = await op<boolean>(action, args)
      if (!ok) notify('Conversation unavailable. Refresh and try again.')
      setRenaming('')
      setPreview('')
      reload()
    })
  }
  return (
    <>
      <article>
        <div className="ka-line">
          <h3 className="ka-fill">{data?.now?.title || 'Current conversation'}</h3>
          <button
            className="ka-primary"
            disabled={locked}
            onClick={() =>
              run(async () => {
                await op('new-conversation')
                clear()
                setPreview('')
                reload()
              })
            }
          >
            <Plus />
            New chat
          </button>
        </div>
        <div className="ka-line">
          <select aria-label="Export as" value={format} onChange={(e) => setFormat(e.target.value)}>
            <option value="markdown">Markdown</option>
            <option value="json">Kumi JSON</option>
            <option value="html">HTML</option>
          </select>
          <button
            disabled={locked}
            onClick={() =>
              run(async () => {
                const file = await op<{ name: string; text: string }>('conversation-to-export', { format })
                const path = await save(file.name, new TextEncoder().encode(file.text))
                if (path) notify('Saved ' + path)
              })
            }
          >
            <Download />
            Export
          </button>
          {data?.now && (
            <button
              disabled={locked}
              onClick={() =>
                run(async () => {
                  const id = await op<string | null>('fork-conversation')
                  notify(id ? 'Continuing in a copy.' : 'Nothing to copy yet.')
                  reload()
                })
              }
            >
              <GitFork />
              Fork chat
            </button>
          )}
        </div>
      </article>
      {ask && (
        <article className="ka-result">
          <strong>
            {ask.title} belongs to {ask.set || 'another project'}.
          </strong>
          <p>
            {ask.byHand
              ? 'Open it in ' + ask.daw + ' or carry on in a copy.'
              : 'Open the original project or continue in a copy.'}
          </p>
          <div className="ka-line">
            {['copy', 'open', 'cancel'].map((choice, i) =>
              choice === 'open' && ask.byHand ? null : (
                <button
                  className="ka-outline"
                  disabled={pending}
                  key={choice}
                  onClick={() =>
                    run(async () => {
                      await op('answer-set', { choice })
                      reload()
                    })
                  }
                >
                  {['Copy here', 'Open project', 'Cancel'][i]}
                </button>
              ),
            )}
          </div>
        </article>
      )}
      <div className="ka-line">
        <button aria-pressed={!all} onClick={() => setAll(false)}>
          This project
        </button>
        <button aria-pressed={all} onClick={() => setAll(true)}>
          All projects
        </button>
        <button className="ka-end" disabled={loading} onClick={reload}>
          <RefreshCw />
          Refresh
        </button>
      </div>
      <label className="ka-line">
        <Search />
        <input
          className="ka-fill"
          type="search"
          aria-label="Filter conversations"
          placeholder="Search conversations"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
        />
      </label>
      {status}
      {rows?.length === 0 && <p>{query ? 'No conversations match.' : 'No saved conversations here yet.'}</p>}
      {rows?.map((row) => {
        const current = row.current || row.id === data?.now?.id
        const title = row.name || row.first || 'Untitled'
        return (
          <article key={row.id}>
            <div className="ka-line">
              <small className="ka-fill">
                {row.set || 'Unsaved'} · {when(row.savedAt)} · {row.turns} turns
              </small>
              {current && (
                <span className="ka-tag" data-state="running">
                  Current
                </span>
              )}
            </div>
            {renaming === row.id ? (
              <form
                className="ka-line"
                onSubmit={(e) => {
                  e.preventDefault()
                  const name = String(new FormData(e.currentTarget).get('title') || '').trim()
                  mutate('rename-conversation', { id: row.id, name: name || null })
                }}
              >
                <input
                  className="ka-fill"
                  aria-label="Name"
                  name="title"
                  defaultValue={row.name}
                  placeholder="Use first message"
                />
                <button className="ka-primary" disabled={locked}>
                  <Check />
                  Save
                </button>
                <button type="button" onClick={() => setRenaming('')}>
                  Cancel
                </button>
              </form>
            ) : (
              <button
                className="ka-preview-toggle"
                aria-expanded={preview === row.id}
                onClick={() => setPreview(preview === row.id ? '' : row.id)}
              >
                <ChevronDown />
                <strong>{title}</strong>
              </button>
            )}
            {preview === row.id && <Preview id={row.id} />}
            <div className="ka-line">
              {!current && (
                <button
                  className="ka-outline"
                  disabled={locked}
                  onClick={() => mutate('resume-conversation', { id: row.id })}
                >
                  Resume
                </button>
              )}
              <button onClick={() => setRenaming(row.id)} disabled={locked}>
                <Pencil />
                Rename
              </button>
              <button
                disabled={locked}
                aria-pressed={!!row.pinned}
                onClick={() => mutate('pin-conversation', { id: row.id, pinned: !row.pinned })}
              >
                {row.pinned ? (
                  <>
                    <PinOff />
                    Unpin
                  </>
                ) : (
                  <>
                    <Pin />
                    Pin
                  </>
                )}
              </button>
              {!current && (
                <Confirm
                  label={
                    <>
                      <Trash2 />
                      Delete
                    </>
                  }
                  question="Permanently delete this conversation?"
                  disabled={locked}
                  action={() => mutate('delete-conversation', { id: row.id })}
                />
              )}
            </div>
          </article>
        )
      })}
    </>
  )
}

type JobInfo = {
  id: number
  title: string
  state: string
  startedAt: number
  whenDone: string
  doing?: string
  tool?: string
  steps: number
  sources: number
  line?: string
}
type JobDetail = { status: JobInfo; asked: string; steps: { state: string; text: string }[]; report?: string }

function Jobs({ snapshot, job, notify, idle }: Pane) {
  const jobs: JobInfo[] = [...(snapshot.jobs || [])].reverse()
  const [selected, select] = useState<number>()
  const [error, setError] = useState('')
  const { run, pending } = useCommand(notify)
  const watched = selected === -1 ? undefined : (selected ?? jobs[0]?.id)
  // The native channel carries the watched number alongside its latest detail.
  const latest = Array.isArray(job) ? job[1] : job
  const detail: JobDetail | null = latest?.status?.id === watched ? latest : null
  useEffect(() => {
    let live = true
    setError('')
    const frame = requestAnimationFrame(() => {
      void op('watch-job', { id: watched ?? null }).catch((e) => {
        if (live) setError(String(e))
      })
    })
    return () => {
      live = false
      cancelAnimationFrame(frame)
    }
  }, [watched])
  useEffect(
    () => () => {
      void op('watch-job', { id: null }).catch(() => {})
    },
    [],
  )
  return (
    <>
      <div className="ka-line">
        <p className="ka-fill">
          {jobs.filter((j) => j.state === 'running').length} running · {jobs.length} total
        </p>
        <button
          disabled={pending || !snapshot.canBackground}
          className="ka-outline"
          onClick={() =>
            run(async () => {
              const result = await op<number | { Ok?: number; Err?: string }>('background')
              if (typeof result !== 'number' && result.Err) throw Error(result.Err)
              select(typeof result === 'number' ? result : result.Ok)
            })
          }
        >
          Move step to background
        </button>
      </div>
      {!jobs.length && (
        <p>Ask Kumi to research a sound or explore your library in the background while you keep working.</p>
      )}
      {error && <div role="alert">{error}</div>}
      {jobs.map((j) => (
        <article key={j.id}>
          <button
            className="ka-preview-toggle"
            aria-expanded={watched === j.id}
            onClick={() => select(watched === j.id ? -1 : j.id)}
          >
            <ChevronDown />
            <strong className="ka-fill">{j.title}</strong>
            <span className="ka-tag" data-state={j.state}>
              {j.state}
            </span>
          </button>
          <small>
            #{j.id} · {when(j.startedAt)} · {j.steps} steps · {j.sources} sources
          </small>
          {(j.doing || j.line || j.tool) && <p>{j.doing || j.line || j.tool}</p>}
          {watched === j.id && (
            <>
              {detail && (
                <div className="ka-preview">
                  {detail.asked && <p>{detail.asked}</p>}
                  {detail.steps.map((step, i) => (
                    <div className="ka-line" key={i}>
                      <span className="ka-tag" data-state={step.state}>
                        {step.state}
                      </span>
                      <span className="ka-fill">{step.text}</span>
                    </div>
                  ))}
                  {detail.report && <div className="ka-text">{detail.report}</div>}
                </div>
              )}
              <div className="ka-line">
                {j.state === 'running' ? (
                  <button
                    disabled={pending}
                    className="ka-outline"
                    onClick={() =>
                      run(async () => {
                        if (!(await op<boolean>('stop-job', { id: j.id }))) notify('This job has already stopped.')
                      })
                    }
                  >
                    <Square />
                    Stop job
                  </button>
                ) : (
                  <>
                    <button
                      disabled={pending}
                      className="ka-outline"
                      onClick={() =>
                        run(async () => {
                          select(await op<number>('run-job-again', { id: j.id }))
                        })
                      }
                    >
                      <RotateCcw />
                      Run again
                    </button>
                    {j.whenDone === 'continue' && (
                      <button
                        disabled={pending || !idle}
                        onClick={() =>
                          run(async () => {
                            if (!(await op<boolean>('carry-on', { job: j.id })))
                              notify('This job has no pending follow-up.')
                          })
                        }
                      >
                        Continue in chat
                      </button>
                    )}
                  </>
                )}
              </div>
            </>
          )}
        </article>
      ))}
    </>
  )
}

const bodyNames = {
  tree: 'Devices',
  notes: 'Notes',
  grid: 'Launcher',
  timeline: 'Timeline',
  tracker: 'Tracker',
  matrix: 'Pattern matrix',
  keyzones: 'Keyzones',
  mixer: 'Mixer',
  routing: 'Routing',
}
type Body = keyof typeof bodyNames
function focusRequest(type: Body, focus: any) {
  const trackRef: string | undefined = focus?.trackRef
  const itemRef: string | undefined = focus?.item?.itemRef || focus?.slotRef
  switch (type) {
    case 'tree':
    case 'routing':
      return trackRef && { type, trackRef }
    case 'grid':
      return trackRef && { type, trackRef, index: focus.sceneIndex ?? focus.section?.index ?? 0 }
    case 'notes':
    case 'keyzones':
      return itemRef && { type, itemRef }
    case 'mixer':
      return { type, trackRef }
    case 'tracker':
      return { type, itemRef, tracks: 8 }
    default:
      return { type }
  }
}

function Focus({ snapshot, events, notify, idle }: Pane) {
  const status = snapshot.status
  const focus = events.find((e) => e.type === 'focus')?.focus
  const transport = events.find((e) => e.type === 'transport')?.transport
  const catchUp = events.find((e) => e.type === 'catch-up')?.catchUp
  const [body, setBody] = useState<Body>()
  const [revision, setRevision] = useState(0)
  const { run, pending } = useCommand(notify)
  const connected = status?.connection === 'connected'
  const kinds = (Object.keys(bodyNames) as Body[]).filter(
    (kind) => snapshot.shows?.includes(kind) && focusRequest(kind, focus),
  )
  const kind = body && kinds.includes(body) ? body : undefined
  const request = kind ? JSON.stringify(focusRequest(kind, focus)) : undefined
  const main = focus?.mainView?.label || focus?.view
  const editor = focus?.editorView?.label || focus?.detail
  const parameter = focus?.parameter
  const details = [
    ['View', [main, editor].filter(Boolean).join(' · ')],
    ['Track', focus?.track?.name],
    ['Device', focus?.device],
    ['Chain', focus?.chain],
    ['Parameter', parameter && [parameter.owner, parameter.name, parameter.value].filter(Boolean).join(' · ')],
    ['Item', focus?.item?.name || focus?.clip],
    ['Section', focus?.section?.name || focus?.scene],
    ['Notes selected', focus?.selectedNotes],
  ].filter(([, value]) => value !== undefined && value !== null && value !== '')
  return (
    <>
      <div className="ka-line">
        <h3 className="ka-fill">{status?.observation || 'No project observed'}</h3>
        <button
          disabled={pending || !idle}
          onClick={() =>
            run(async () => {
              await op(connected ? 'refresh' : 'reconnect')
              setRevision((n) => n + 1)
            })
          }
        >
          <RefreshCw />
          {connected ? 'Refresh' : 'Reconnect'}
        </button>
      </div>
      {!connected ? (
        <p>Choose a DAW and connect its bridge to inspect the project.</p>
      ) : (
        <>
          {transport && (
            <div className="ka-line">
              <span className="ka-tag" data-state={transport.playing ? 'running' : ''}>
                {transport.playing ? 'Playing' : 'Stopped'}
              </span>
              {transport.tempo && <span>{transport.tempo} BPM</span>}
              {transport.meter && <span>{transport.meter}</span>}
              {transport.beat != null && <small>Beat {Number(transport.beat).toFixed(2)}</small>}
            </div>
          )}
          {focus?.busy && <p>{focus.busy}</p>}
          {details.length ? (
            <dl>
              {details.map(([field, value]) => (
                <div key={field}>
                  <dt>{field}</dt>
                  <dd>{value}</dd>
                </div>
              ))}
            </dl>
          ) : (
            <p>Select a track or clip in the DAW to inspect it here.</p>
          )}
          {!!kinds.length && (
            <div className="ka-line">
              {kinds.map((type) => (
                <button
                  key={type}
                  className="ka-outline"
                  aria-pressed={kind === type}
                  onClick={() => setBody(kind === type ? undefined : type)}
                >
                  {bodyNames[type]}
                </button>
              ))}
            </div>
          )}
          {kind && request && <FocusBody key={request} type={kind} request={request} revision={revision} />}
          {catchUp?.lines?.length > 0 && (
            <article>
              <h3>Since the last visit · {catchUp.set}</h3>
              {catchUp.lines.map((line: string, i: number) => (
                <p key={i}>{line}</p>
              ))}
            </article>
          )}
        </>
      )}
    </>
  )
}

function FocusBody({ type, request, revision }: { type: Body; request: string; revision: number }) {
  const [body, setBody] = useState<any>()
  const [error, setError] = useState('')
  useEffect(() => {
    let live = true
    setError('')
    setBody(undefined)
    // Coalesce DAW selection changes while the producer moves through tracks.
    const timer = window.setTimeout(() => {
      void op('focus-body', { request: JSON.parse(request) })
        .then((data) => {
          if (live) setBody(data)
        })
        .catch((e) => {
          if (live) setError(String(e))
        })
    }, 100)
    return () => {
      live = false
      window.clearTimeout(timer)
    }
  }, [request, revision])
  if (error) return <div role="alert">{error}</div>
  if (body === undefined) return <p>Reading {bodyNames[type].toLowerCase()}…</p>
  if (!body) return <p>The DAW has no {bodyNames[type].toLowerCase()} to show for this selection.</p>
  return (
    <article>
      <h3>{body.name || body.heading || bodyNames[type]}</h3>
      <Readout type={type} body={body} />
    </article>
  )
}

type Note = { pitch: number; start: number; duration: number; velocity: number; selected?: boolean }
function Roll({ notes, length }: { notes: Note[]; length: number }) {
  if (!notes.length || length <= 0) return <p>No visible notes.</p>
  const visible = notes.slice(0, 1024)
  const pitches = visible.map((n) => n.pitch)
  const bottom = Math.min(...pitches) - 1
  const top = Math.max(...pitches) + 1
  const height = Math.max(12, top - bottom + 1)
  return (
    <svg
      className="ka-roll"
      viewBox={'0 0 800 ' + height * 10}
      preserveAspectRatio="none"
      role="img"
      aria-label={visible.length + ' notes across ' + length + ' beats'}
    >
      {visible.map((note, i) => (
        <rect
          key={i}
          x={(800 * note.start) / length}
          y={10 * (top - note.pitch + (height - (top - bottom + 1)) / 2)}
          width={Math.max(1, (800 * note.duration) / length - 1)}
          height={8}
          fill={note.selected ? 'var(--text)' : 'var(--accent)'}
          opacity={0.5 + Math.min(127, note.velocity) / 254}
        >
          <title>{'MIDI ' + note.pitch + ' · ' + note.duration + ' beats'}</title>
        </rect>
      ))}
    </svg>
  )
}

function Table({ labels, rows }: { labels: string[]; rows: ReactNode[][] }) {
  return rows.length ? (
    <div className="ka-table">
      <table>
        <thead>
          <tr>
            {labels.map((label, i) => (
              <th key={i}>{label}</th>
            ))}
          </tr>
        </thead>
        <tbody>
          {rows.map((row, i) => (
            <tr key={i}>
              {row.map((cell, j) => (
                <td key={j}>{cell ?? '—'}</td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  ) : (
    <p>No entries.</p>
  )
}

function Devices({ nodes }: { nodes: any[] }) {
  return (
    <ol>
      {nodes.map((node, i) => (
        <li key={i}>
          <strong>{node.name}</strong> <small>{node.className || node.deviceType}</small>
          {node.note && <p>{node.note}</p>}
          {node.chains?.map((chain: any, j: number) => (
            <details key={j}>
              <summary>{chain.name || 'Chain ' + (j + 1)}</summary>
              {chain.devices && <Devices nodes={chain.devices} />}
            </details>
          ))}
        </li>
      ))}
    </ol>
  )
}

function Readout({ type, body }: { type: Body; body: any }) {
  switch (type) {
    case 'tree':
      return body.devices.length ? <Devices nodes={body.devices} /> : <p>No devices on this track.</p>
    case 'notes':
      return (
        <>
          <small>
            {body.noteCount ?? body.notes.length} notes · {body.length} beats
          </small>
          <Roll length={body.length} notes={body.notes} />
        </>
      )
    case 'mixer':
      return (
        <Table
          labels={['Track', 'Gain (dB)', 'Pan', 'State']}
          rows={body.strips.map((s: any) => [
            s.name,
            s.volume_db,
            s.pan,
            [s.selected && 'Selected', s.armed && 'Armed', s.solo && 'Solo', s.mute].filter(Boolean).join(' · '),
          ])}
        />
      )
    case 'grid':
      return (
        <Table
          labels={['Scene', 'Clip', 'State']}
          rows={body.slots.map((s: any) => [
            s.index + 1,
            s.clip?.name || 'Empty',
            s.playing ? 'Playing' : s.queued ? 'Queued' : '',
          ])}
        />
      )
    case 'routing':
      return (
        <>
          {body.midi_out && <p>MIDI output · {body.midi_out}</p>}
          <Table
            labels={['Route', 'Track', 'Level (dB)', 'Tap']}
            rows={body.routes.map((r: any) => [r.kind, r.other, r.muted ? 'Muted' : r.volume_db, r.tap])}
          />
        </>
      )
    case 'timeline':
      return (
        <>
          <small>
            Beat {body.position.toFixed(2)} of {body.length.toFixed(2)}
          </small>
          {!!body.locators.length && (
            <Table labels={['Marker', 'Beat']} rows={body.locators.map((l: any) => [l.name, l.position])} />
          )}
          {body.lanes && (
            <Table
              labels={['Track', 'Items']}
              rows={body.lanes.map((lane: any) => [
                lane.name,
                lane.items.map((item: any) => item.name || 'Beat ' + item.start).join(' · '),
              ])}
            />
          )}
        </>
      )
    case 'tracker':
      return (
        <Table
          labels={['Line', ...body.tracks.map((t: any) => t.name)]}
          rows={(body.tracks[0]?.cells || []).map((_: string, i: number) => [
            body.from + i,
            ...body.tracks.map((t: any) => t.cells[i]),
          ])}
        />
      )
    case 'matrix':
      return (
        <Table
          labels={['Slot', 'Pattern', 'Muted tracks']}
          rows={body.slots.map((s: any, i: number) => [
            (body.first ?? 0) + i + 1,
            s.name || s.pattern,
            s.muted.map((n: number) => body.tracks[n]).join(', '),
          ])}
        />
      )
    case 'keyzones':
      return (
        <Table
          labels={['Sample', 'Notes', 'Velocity', 'Base']}
          rows={body.zones.map((z: any) => [z.sample, z.notes.join('–'), z.velocities.join('–'), z.base])}
        />
      )
  }
}
