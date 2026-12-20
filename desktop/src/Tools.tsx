import { useEffect, useRef, useState, type ReactNode } from 'react'
import {
  AudioLines,
  Bot,
  Brain,
  Check,
  Copy,
  Headphones,
  KeyRound,
  ListMusic,
  LoaderCircle,
  Monitor,
  Pencil,
  Pin,
  PinOff,
  Play,
  RefreshCw,
  Search,
  Trash2,
  Undo2,
  Zap,
} from 'lucide-react'
import { native, onEvent, op } from './bridge'
import './tools.css'

const views = {
  models: { title: 'Models', icon: Bot },
  memory: { title: 'Memory', icon: Brain },
  recipes: { title: 'Recipes', icon: ListMusic },
  slots: { title: 'Listening', icon: Headphones },
  audio: { title: 'Audio models', icon: AudioLines },
}

type Notify = (text: string) => void
type Props = {
  view: keyof typeof views
  snapshot: any
  event: any
  notify: Notify
}
let nextRequest = 0x40000000

export default function Tools(props: Props) {
  const { view, snapshot, event, notify } = props
  const { title, icon: Icon } = views[view]
  return (
    <section className="kt" aria-label={title}>
      <div className="kt-page">
        <header>
          <Icon />
          <h2>{title}</h2>
        </header>
        {!native ? (
          <p>Open the desktop app to manage {title.toLowerCase()} in your Kumi session.</p>
        ) : !snapshot ? (
          <p>Waiting for the session…</p>
        ) : view === 'models' ? (
          <Models state={snapshot.models} event={event} notify={notify} />
        ) : view === 'memory' ? (
          <Memory notify={notify} />
        ) : view === 'recipes' ? (
          <Recipes idle={snapshot.status?.state === 'idle'} notify={notify} />
        ) : view === 'slots' ? (
          <Slots event={event} notify={notify} />
        ) : (
          <Audio notify={notify} />
        )}
      </div>
    </section>
  )
}

function useRead<T>(load: () => Promise<T>) {
  const [data, setData] = useState<T>()
  const [error, setError] = useState('')
  const [count, setCount] = useState(0)
  const [pending, setPending] = useState(true)
  useEffect(() => {
    let live = true
    setError('')
    setPending(true)
    void load()
      .then((value) => {
        if (live) setData(value)
      })
      .catch((reason) => {
        if (live) setError(String(reason))
      })
      .finally(() => {
        if (live) setPending(false)
      })
    return () => {
      live = false
    }
  }, [load, count])
  return {
    data,
    reload: () => setCount((n) => n + 1),
    status: error ? (
      <div role="alert">
        {error} <button onClick={() => setCount((n) => n + 1)}>Retry</button>
      </div>
    ) : pending && data === undefined ? (
      <p role="status">Loading…</p>
    ) : null,
  }
}

function useAction(notify: Notify) {
  const [busy, setBusy] = useState(false)
  const pending = useRef(false)
  function run(action: () => Promise<void>) {
    if (pending.current) return
    pending.current = true
    setBusy(true)
    void action()
      .catch((reason) => notify(String(reason)))
      .finally(() => {
        pending.current = false
        setBusy(false)
      })
  }
  return { run, busy }
}

function Destructive({ label, onConfirm, disabled }: { label: string; onConfirm: () => void; disabled?: boolean }) {
  const [confirm, setConfirm] = useState(false)
  return confirm ? (
    <span className="kt-actions">
      <button
        type="button"
        disabled={disabled}
        className="kt-danger"
        onClick={() => {
          setConfirm(false)
          onConfirm()
        }}
      >
        Confirm {label.toLowerCase()}
      </button>
      <button type="button" onClick={() => setConfirm(false)}>
        Cancel
      </button>
    </span>
  ) : (
    <button type="button" title={label} disabled={disabled} onClick={() => setConfirm(true)}>
      <Trash2 />
      {label}
    </button>
  )
}

function CopyValue({ value, label, notify }: { value: string; label: string; notify: Notify }) {
  return (
    <div className="kt-line">
      <input className="kt-grow" readOnly aria-label={label} value={value} onFocus={(e) => e.target.select()} />
      <button
        type="button"
        onClick={async () => {
          try {
            await navigator.clipboard.writeText(value)
            notify(label + ' copied')
          } catch {
            notify('Select the field and copy manually.')
          }
        }}
      >
        <Copy />
        Copy {label.toLowerCase()}
      </button>
    </div>
  )
}

// Keep credentials out of React state, logs and the conversation. Clear immediately on submission.
function Secret({
  label,
  placeholder,
  disabled,
  save,
}: {
  label: string
  placeholder: string
  disabled: boolean
  save: (key: string) => void
}) {
  return (
    <form
      autoComplete="off"
      className="kt-line"
      onSubmit={(e) => {
        e.preventDefault()
        const input = e.currentTarget.elements.namedItem('credential') as HTMLInputElement
        const key = input.value.trim()
        input.value = ''
        if (key && !disabled) save(key)
      }}
    >
      <input
        className="kt-grow"
        name="credential"
        type="password"
        aria-label={placeholder}
        placeholder={placeholder}
        autoComplete="new-password"
        required
        spellCheck={false}
        disabled={disabled}
      />
      <button className="kt-primary" disabled={disabled}>
        <KeyRound />
        {label}
      </button>
    </form>
  )
}

type Model = { id: string; name: string; tools?: boolean; context?: number; loaded?: boolean; description?: string }
type Provider = {
  id: string
  name: string
  signedIn: boolean
  signIn: string
  via?: string
  keyEnv?: string
  keyPage?: string
}
type Local = { id: string; name: string; where: string; running: boolean; start?: string }
type ModelsState = {
  current: {
    provider?: string
    model?: string
    name?: string
    effort?: string
    defaultEffort?: string
    efforts: { effort: string; description?: string }[]
    pinned: boolean
    fast?: { name: string }
  }
  fallback?: string
  fast: boolean
  servers: [string, string][]
}
const providers = () => op<Provider[]>('providers')
const localModels = () => op<Local[]>('local-models')

function Models({ state, event, notify }: { state?: ModelsState; event: any; notify: Notify }) {
  const cloud = useRead(providers)
  const local = useRead(localModels)
  const [choice, setChoice] = useState('')
  const { run, busy } = useAction(notify)
  const current = state?.current
  const preferred = choice || current?.provider
  const id =
    preferred && (cloud.data?.some((p) => p.id === preferred) || local.data?.some((s) => s.id === preferred))
      ? preferred
      : cloud.data?.find((p) => p.signedIn)?.id ||
        local.data?.find((s) => s.running)?.id ||
        cloud.data?.[0]?.id ||
        local.data?.[0]?.id
  const provider = cloud.data?.find((p) => p.id === id)
  const server = local.data?.find((p) => p.id === id)
  const reload = () => {
    cloud.reload()
    local.reload()
  }
  return (
    <>
      <section>
        <div className="kt-line">
          <div className="kt-grow">
            <small>Current model</small>
            <h3>{current?.name || current?.model || 'Choose a model'}</h3>
            {current?.name && <p>{current.model}</p>}
          </div>
          {current?.model && (
            <button
              className="kt-outline"
              disabled={busy}
              aria-pressed={!!state?.fast}
              title="Uses the faster tier where offered. Additional usage charges may apply."
              onClick={() =>
                run(async () => {
                  const tier = await op<{ name: string } | null>('set-fast', { on: !state?.fast })
                  notify(
                    state?.fast ? 'Fast mode off' : tier ? tier.name + ' enabled' : 'No faster tier for this model.',
                  )
                })
              }
            >
              <Zap />
              {current.fast?.name || 'Fast'}
              {state?.fast ? ' on' : ''}
            </button>
          )}
        </div>
        {!!current?.efforts?.length && (
          <label className="kt-line">
            <span className="kt-grow">Reasoning effort</span>
            <select
              disabled={busy}
              value={current.effort || ''}
              onChange={(e) => {
                const effort = e.target.value || null
                run(() => op('set-effort', { effort }))
              }}
            >
              <option value="">Default{current.defaultEffort ? ' · ' + current.defaultEffort : ''}</option>
              {current.efforts.map((e) => (
                <option value={e.effort} key={e.effort} title={e.description}>
                  {e.effort}
                </option>
              ))}
            </select>
          </label>
        )}
        {current?.pinned && <p>KUMI_MODEL is set. A new model choice lasts for this session.</p>}
        {state?.fallback && (
          <div className="kt-line">
            <div className="kt-grow">
              <small>Fallback when unavailable</small>
              <p>{state.fallback}</p>
            </div>
            <button disabled={busy} onClick={() => run(() => op('set-fallback', { model: null }))}>
              Clear fallback
            </button>
          </div>
        )}
      </section>
      <section>
        <div className="kt-line">
          <label className="kt-grow" htmlFor="kt-provider">
            Provider or local server
          </label>
          <button onClick={reload}>
            <RefreshCw />
            Refresh
          </button>
        </div>
        {cloud.status}
        {local.status}
        {id && (
          <select id="kt-provider" value={id} onChange={(e) => setChoice(e.target.value)}>
            <optgroup label="Providers">
              {cloud.data?.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name}
                  {p.signedIn ? ' · connected' : ''}
                </option>
              ))}
            </optgroup>
            <optgroup label="Local servers">
              {local.data?.map((s) => (
                <option key={s.id} value={s.id}>
                  {s.name}
                  {s.running ? ' · running' : ' · stopped'}
                </option>
              ))}
            </optgroup>
          </select>
        )}
        {provider && (
          <Account key={provider.id} provider={provider} event={event} notify={notify} reload={cloud.reload} />
        )}
        {server && (
          <p>
            <Monitor /> {server.where} ·{' '}
            {server.running ? 'Running' : server.start || 'Start this server, then refresh.'}
          </p>
        )}
        {local.data?.length === 0 && <p>For local models, start Ollama or LM Studio and refresh.</p>}
      </section>
      {id && (provider?.signedIn || server?.running) && <Catalog key={id} id={id} state={state} notify={notify} />}
    </>
  )
}

function Account({
  provider,
  notify,
  event,
  reload,
}: {
  provider: Provider
  event: any
  notify: Notify
  reload: () => void
}) {
  const { run, busy } = useAction(notify)
  const [request, setRequest] = useState<number>()
  const [received, setReceived] = useState<{ id: number; url?: string; code?: { url: string; code: string } }>()
  const active = useRef<number | null>(null)
  function cancel() {
    const id = active.current
    active.current = null
    if (id != null) void op('stop-sign-in', { id }).catch(() => {})
  }
  useEffect(() => cancel, [])
  // An unrelated /slots progress event can replace the shell's latest event even in the
  // same animation frame. Keep this sign-in prompt only until its request completes.
  useEffect(
    () =>
      onEvent((e) => {
        if (e.type === 'sign-in' && e.id === active.current) setReceived(e)
      }),
    [],
  )
  function signIn(byCode: boolean) {
    run(async () => {
      const id = ++nextRequest
      active.current = id
      setRequest(id)
      try {
        await op('sign-in-chatgpt', { id, byCode })
        notify('Signed in to ChatGPT. Choose a model below.')
        reload()
      } catch (error) {
        if (active.current === id) throw error
      } finally {
        active.current = null
        setReceived(undefined)
        setRequest(undefined)
      }
    })
  }
  const prompt =
    received?.id === request ? received : request && event?.type === 'sign-in' && event.id === request ? event : null
  const url = prompt?.code?.url || prompt?.url
  if (request)
    return (
      <div className="kt-stack">
        <div className="kt-line">
          <LoaderCircle className="kt-spin" />
          <p className="kt-grow">
            {url ? 'Open this address in your browser to finish signing in.' : 'Waiting for ChatGPT…'}
          </p>
          <button onClick={cancel}>Cancel</button>
        </div>
        {url && <CopyValue label="Address" value={url} notify={notify} />}
        {prompt?.code && <CopyValue label="Code" value={prompt.code.code} notify={notify} />}
      </div>
    )
  return (
    <>
      {provider.signedIn && (
        <div className="kt-line">
          <p className="kt-grow">
            <Check /> Connected via {provider.via === 'environment' ? provider.keyEnv : provider.via}
          </p>
          {provider.via !== 'environment' && (
            <Destructive
              label="Sign out"
              disabled={busy}
              onConfirm={() =>
                run(async () => {
                  const removed = await op<boolean>('sign-out', { provider: provider.id })
                  notify(removed ? 'Signed out of ' + provider.name : 'Already signed out')
                  reload()
                })
              }
            />
          )}
        </div>
      )}
      {provider.signIn === 'chatgpt' ? (
        !provider.signedIn && (
          <div className="kt-actions">
            <button disabled={busy} className="kt-primary" onClick={() => signIn(true)}>
              Sign in with a code
            </button>
            <button disabled={busy} onClick={() => signIn(false)}>
              Use a browser link
            </button>
          </div>
        )
      ) : (
        <>
          <Secret
            label={provider.signedIn ? 'Replace key' : 'Save key'}
            disabled={busy}
            placeholder={provider.name + ' API key'}
            save={(key) =>
              run(async () => {
                let result: string
                try {
                  result = await op<string>('save-key', { provider: provider.id, key })
                } catch {
                  throw Error('Could not check or save the key. Try again.')
                }
                if (result === 'refused') throw Error('The provider rejected this key.')
                notify(
                  result === 'ok'
                    ? 'Key verified and saved.'
                    : 'Key saved. The provider could not be reached to verify it.',
                )
                reload()
              })
            }
          />
          {provider.keyPage && (
            <p>
              Get a key at <code>{provider.keyPage}</code>
            </p>
          )}
        </>
      )}
    </>
  )
}

function Catalog({ id, state, notify }: { id: string; state?: ModelsState; notify: Notify }) {
  const [models, setModels] = useState<Model[]>([])
  const [query, setQuery] = useState('')
  const [error, setError] = useState('')
  const [refresh, setRefresh] = useState(0)
  const [loading, setLoading] = useState(true)
  const { run, busy } = useAction(notify)
  useEffect(() => {
    let live = true
    setLoading(true)
    setError('')
    void op<Model[]>('models', { provider: id, refresh: refresh > 0 })
      .then((next) => {
        if (live) setModels(next)
      })
      .catch((e) => {
        if (live) setError(String(e))
      })
      .finally(() => {
        if (live) setLoading(false)
      })
    return () => {
      live = false
    }
  }, [id, refresh])
  const filtered = models.filter((m) => (m.id + ' ' + m.name).toLowerCase().includes(query.toLowerCase().trim()))
  const choose = (model: string) =>
    run(async () => {
      const note = await op<string | null>('choose-model', { model })
      notify(note || 'Using ' + model + ' from the next message.')
    })
  return (
    <section>
      <div className="kt-line">
        <h3 className="kt-grow">Available models</h3>
        <button disabled={loading} onClick={() => setRefresh((n) => n + 1)}>
          <RefreshCw />
          Refresh list
        </button>
      </div>
      <label className="kt-line">
        <Search />
        <input
          className="kt-grow"
          type="search"
          placeholder="Filter models or enter an exact ID"
          aria-label="Model name or ID"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
        />
      </label>
      {error && <div role="alert">{error}</div>}
      {loading ? (
        <p>Checking models…</p>
      ) : (
        filtered.map((model) => {
          const selected = state?.current.model === model.id
          const fallback = state?.fallback === model.id
          return (
            <div className="kt-row" key={model.id}>
              <button
                className="kt-choice kt-grow"
                aria-pressed={selected}
                title={model.description}
                disabled={busy || selected}
                onClick={() => choose(model.id)}
              >
                {selected && <Check />}
                <span>
                  <strong>{model.name || model.id}</strong>
                  <small>
                    {[
                      model.id,
                      model.context && Math.round(model.context / 1000) + 'k context',
                      model.loaded && 'Loaded',
                      model.tools === false && 'Chat only',
                    ]
                      .filter(Boolean)
                      .join(' · ')}
                  </small>
                </span>
              </button>
              {!selected && (
                <button
                  disabled={busy}
                  aria-pressed={fallback}
                  onClick={() =>
                    run(async () => {
                      await op('set-fallback', { model: fallback ? null : model.id })
                      notify(fallback ? 'Fallback cleared.' : 'Fallback set to ' + model.id)
                    })
                  }
                >
                  {fallback ? 'Fallback' : 'Set fallback'}
                </button>
              )}
            </div>
          )
        })
      )}
      {!loading && !filtered.length && <p>No matching models. You can enter the full model ID above.</p>}
      {query.trim() && !filtered.some((m) => m.id === query.trim()) && (
        <button
          disabled={busy}
          onClick={() => choose(query.trim().startsWith(id + '/') ? query.trim() : id + '/' + query.trim())}
        >
          Use typed ID
        </button>
      )}
    </section>
  )
}

type Note = { id: string; text: string; pinned?: boolean; at: number }
type Notes = { producer: Note[]; set: Note[]; saved: boolean; setName?: string }
type Learned = { id: string; line: string }
type Matches = { settings: number; devices: number; started: number; won: number }

const readMemory = async () => {
  const [notes, taste, lessons, matches] = await Promise.all([
    op<Notes | null>('memory'),
    op<Learned[]>('taste'),
    op<Learned[]>('lessons'),
    op<Matches | null>('remembered'),
  ])
  return { notes, taste, lessons, matches }
}

function Memory({ notify }: { notify: Notify }) {
  const { data, reload, status } = useRead(readMemory)
  const { busy, run } = useAction(notify)
  function edit(id: string, change?: { text: string } | { pinned: boolean }) {
    run(async () => {
      const note = await op<Note | null>(change ? 'change-note' : 'forget', { id, change })
      if (!note) notify('This note is already gone.')
      reload()
    })
  }
  return (
    <>
      <div className="kt-line">
        <p className="kt-grow">Pin a note to keep it when memory fills up.</p>
        <button onClick={reload} disabled={busy}>
          <RefreshCw />
          Refresh
        </button>
      </div>
      {status}
      {data && !data.notes && <p>Notes are unavailable in this session.</p>}
      {data?.notes &&
        (['producer', 'set'] as const).map((scope) => {
          const notes = data.notes![scope]
          return (
            <section key={scope}>
              <h3>
                {scope === 'producer' ? 'About you' : data.notes!.setName || 'Current project'}{' '}
                <small>{notes.length}</small>
              </h3>
              {scope === 'set' && !data.notes!.saved && <p>Project notes can be kept once the project is saved.</p>}
              {!notes.length && <p>Ask Kumi to remember a preference in chat.</p>}
              {notes.map((note) => (
                <NoteRow key={note.id + note.at} note={note} edit={edit} busy={busy} />
              ))}
            </section>
          )
        })}
      {data &&
        (['taste', 'lessons'] as const).map((key) => (
          <section key={key}>
            <h3>{key === 'taste' ? 'Musical preferences' : 'Sound matching'}</h3>
            {key === 'lessons' && data.matches && (
              <p>
                {data.matches.settings} settings across {data.matches.devices} devices · {data.matches.won} wins in{' '}
                {data.matches.started} searches
              </p>
            )}
            {!data[key].length && <p>No observations saved yet.</p>}
            {data[key].map((item) => (
              <div key={item.id} className="kt-row">
                <span className="kt-grow">{item.line}</span>
                <Destructive
                  label="Forget"
                  disabled={busy}
                  onConfirm={() =>
                    run(async () => {
                      await op(key === 'taste' ? 'forget-taste' : 'forget-lesson', { id: item.id })
                      reload()
                    })
                  }
                />
              </div>
            ))}
          </section>
        ))}
    </>
  )
}

function NoteRow({
  note,
  busy,
  edit,
}: {
  note: Note
  busy: boolean
  edit: (id: string, change?: { text: string } | { pinned: boolean }) => void
}) {
  const [draft, setDraft] = useState<string>()
  return (
    <div className="kt-note">
      {draft === undefined ? (
        <>
          <div>{note.text}</div>
          <div className="kt-line">
            <small className="kt-grow">
              {note.id} · {new Date(note.at).toLocaleDateString()}
            </small>
            <button
              disabled={busy}
              onClick={() => edit(note.id, { pinned: !note.pinned })}
              aria-pressed={!!note.pinned}
            >
              {note.pinned ? (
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
            <button disabled={busy} onClick={() => setDraft(note.text)}>
              <Pencil />
              Edit
            </button>
            <Destructive label="Forget" disabled={busy} onConfirm={() => edit(note.id)} />
          </div>
        </>
      ) : (
        <>
          <textarea rows={3} value={draft} onChange={(e) => setDraft(e.target.value)} aria-label="Edit note" />
          <div className="kt-actions">
            <button
              className="kt-primary"
              disabled={busy || !draft.trim()}
              onClick={() => {
                edit(note.id, { text: draft.trim() })
                setDraft(undefined)
              }}
            >
              Save note
            </button>
            <button onClick={() => setDraft(undefined)}>Cancel</button>
          </div>
        </>
      )}
    </div>
  )
}

type Recipe = { name: string; about: string; steps: number; used: number; params: { name: string; about: string }[] }
type Technique = { id: string; name: string; fits: string; source?: string }
const readRecipes = async () => {
  const [recipes, techniques] = await Promise.all([op<Recipe[]>('recipes'), op<Technique[]>('techniques')])
  return { recipes, techniques }
}

// Match /recipe. An unquoted number or boolean is typed, a quoted value stays text.
function parameter(value: string) {
  try {
    const parsed = JSON.parse(value)
    if (typeof parsed === 'boolean' || typeof parsed === 'string' || Number.isFinite(parsed)) return parsed
  } catch {
    /* Plain words. */
  }
  return value.trim()
}

function Recipes({ idle, notify }: { idle: boolean; notify: Notify }) {
  const { data, status, reload } = useRead(readRecipes)
  const { busy, run } = useAction(notify)
  const [result, setResult] = useState<{ name: string; text: string; isError: boolean }>()
  return (
    <>
      <div className="kt-line">
        <p className="kt-grow">Run saved steps directly in the open project.</p>
        <button disabled={busy} onClick={reload}>
          <RefreshCw />
          Refresh
        </button>
      </div>
      {status}
      {data && !data.recipes.length && <p>Ask Kumi to save a sequence of changes as a recipe.</p>}
      {data?.recipes.map((recipe) => (
        <section key={recipe.name}>
          <div className="kt-line">
            <h3 className="kt-grow">{recipe.name}</h3>
            <small>
              {recipe.steps} steps · {recipe.used} runs
            </small>
          </div>
          <p>{recipe.about}</p>
          <form
            className="kt-stack"
            onSubmit={(e) => {
              e.preventDefault()
              if (!idle || busy) return
              const values = new FormData(e.currentTarget)
              const args = Object.fromEntries(
                recipe.params.map((p) => [p.name, parameter(String(values.get(p.name) ?? ''))]),
              )
              if (Object.values(args).some((v) => typeof v === 'string' && !v.trim()))
                return notify('Fill out every recipe field.')
              run(async () => {
                setResult(undefined)
                const outcome = await op<{ text: string; isError: boolean }>('run-recipe', {
                  name: recipe.name,
                  with: args,
                })
                setResult({ name: recipe.name, ...outcome })
                reload()
              })
            }}
          >
            {recipe.params.map((p) => (
              <label key={p.name} className="kt-stack">
                {p.name}
                <input required name={p.name} placeholder={p.about} autoComplete="off" />
              </label>
            ))}
            <div className="kt-line">
              <button className="kt-primary" disabled={busy || !idle}>
                <Play />
                {idle ? 'Run in project' : 'Session busy'}
              </button>
              <Destructive
                label="Forget recipe"
                disabled={busy}
                onConfirm={() =>
                  run(async () => {
                    await op('forget-recipe', { name: recipe.name })
                    reload()
                  })
                }
              />
            </div>
          </form>
          {result?.name === recipe.name && <div role={result.isError ? 'alert' : 'status'}>{result.text}</div>}
        </section>
      ))}
      {data && (
        <section>
          <h3>Learned techniques</h3>
          {!data.techniques.length && <p>No techniques saved yet.</p>}
          {data.techniques.map((item) => (
            <div className="kt-row" key={item.id}>
              <div className="kt-grow">
                <strong>{item.name}</strong>
                <p>{item.fits}</p>
                {item.source && <small>{item.source}</small>}
              </div>
              <Destructive
                label="Forget"
                disabled={busy}
                onConfirm={() =>
                  run(async () => {
                    await op('forget-technique', { id: item.id })
                    reload()
                  })
                }
              />
            </div>
          ))}
        </section>
      )}
    </>
  )
}

type SlotStatus = { lines: string[]; footer?: string }
const slots = (words = '', id = ++nextRequest) => op<SlotStatus>('slots', { id, words })

function Slots({ event, notify }: { event: any; notify: Notify }) {
  const { data, status, reload } = useRead(slots)
  const [slot, setSlot] = useState('listening')
  const [choice, setChoice] = useState('default')
  const [custom, setCustom] = useState('')
  const [id, setId] = useState<number>()
  const [message, setMessage] = useState('')
  const active = useRef<number | null>(null)
  const { busy, run } = useAction(notify)
  function cancel() {
    const id = active.current
    active.current = null
    if (id != null) void op('stop-slots', { id }).catch(() => {})
  }
  useEffect(() => cancel, [])
  function apply(words: string) {
    run(async () => {
      const request = ++nextRequest
      active.current = request
      setMessage('')
      setId(request)
      try {
        const result = await slots(words, request)
        setMessage(result.lines.join('\n'))
      } catch (error) {
        if (active.current === request) throw error
      } finally {
        setId(undefined)
        active.current = null
        reload()
      }
    })
  }
  const listening = slot === 'listening'
  return (
    <>
      {status}
      {data && (
        <section>
          <div className="kt-line">
            <h3 className="kt-grow">Current assignments</h3>
            <button disabled={busy} onClick={reload}>
              <RefreshCw />
              Refresh
            </button>
          </div>
          {data.lines.map((line, i) => (
            <p key={i}>{line}</p>
          ))}
        </section>
      )}
      <section>
        <h3>Change a model</h3>
        <p>The session handles stems and transcription. Choose how Kumi listens and compares sounds.</p>
        <label className="kt-stack">
          Task
          <select
            disabled={busy}
            value={slot}
            onChange={(e) => {
              setSlot(e.target.value)
              setChoice('default')
              setCustom('')
              setMessage('')
            }}
          >
            <option value="listening">Listening</option>
            <option value="embeddings">Sound similarity</option>
          </select>
        </label>
        <label className="kt-stack">
          Model
          <select disabled={busy} value={choice} onChange={(e) => setChoice(e.target.value)}>
            <option value="default">Default</option>
            {listening && (
              <>
                <option value="gemini">Gemini</option>
                <option value="openai">OpenAI</option>
              </>
            )}
            <option value="custom">{listening ? 'Local server' : 'ONNX model'}</option>
            <option value="off">{listening ? 'Off · meters only' : 'Off'}</option>
          </select>
        </label>
        {choice === 'custom' && (
          <input
            disabled={busy}
            value={custom}
            onChange={(e) => setCustom(e.target.value)}
            aria-label={listening ? 'Server and model' : 'ONNX file path or HTTPS address'}
            placeholder={listening ? 'http://127.0.0.1:8080/v1#model' : 'Path or HTTPS address ending in .onnx'}
          />
        )}
        {listening && ['gemini', 'openai'].includes(choice) && (
          <p>
            Requires an API key. Checks use a test clip. Listening sends audio to the provider and may incur charges.
          </p>
        )}
        {!listening && choice !== 'off' && (
          <p>Model downloads and similarity searches can use substantial disk space and memory.</p>
        )}
        <div className="kt-actions">
          {busy ? (
            <>
              <LoaderCircle className="kt-spin" />
              <p role="status" className="kt-grow">
                {event?.type === 'slots-progress' && event.id === id ? event.line : 'Checking…'}
              </p>
              <button onClick={cancel}>Cancel</button>
            </>
          ) : (
            <>
              <button
                className="kt-primary"
                disabled={choice === 'custom' && !custom.trim()}
                onClick={() => apply(slot + ' ' + (choice === 'custom' ? custom.trim() : choice))}
              >
                Apply
              </button>
              <button onClick={() => apply('back ' + slot)}>
                <Undo2 />
                Undo last change
              </button>
            </>
          )}
        </div>
        {message && <div role="status">{message}</div>}
      </section>
    </>
  )
}

const tasks = {
  'text-to-sfx': 'Text to sound effects',
  'video-to-sfx': 'Video to sound effects',
  extend: 'Extend audio',
  inpaint: 'Inpaint audio',
  'audio-to-midi': 'Audio to MIDI',
}
type AudioTask = keyof typeof tasks
type Endpoint = { protocol: 'mirelo' | 'muscriptor'; model: string | null; url: string }
type TaskConfig = { autoMirelo: boolean; local: Endpoint | null; fallback: boolean }
type AudioStatus = {
  config: { tasks: Partial<Record<AudioTask, TaskConfig>>; acknowledged: boolean }
  mireloConfigured: boolean
  keySource?: string
}
const audioStatus = () => op<AudioStatus>('audio-status')
const taskDefault: TaskConfig = { autoMirelo: true, local: null, fallback: false }

function Toggle({
  children,
  checked,
  update,
}: {
  children: ReactNode
  checked: boolean
  update: (on: boolean) => void
}) {
  return (
    <label className="kt-line">
      <span className="kt-grow">{children}</span>
      <input type="checkbox" role="switch" checked={checked} onChange={(e) => update(e.target.checked)} />
    </label>
  )
}

function Audio({ notify }: { notify: Notify }) {
  const { data, reload, status } = useRead(audioStatus)
  const { busy, run } = useAction(notify)
  const [task, setTask] = useState<AudioTask>('text-to-sfx')
  const [consent, setConsent] = useState(false)
  useEffect(() => setConsent(false), [data])
  if (!data) return status
  const config = data.config.tasks[task] ?? taskDefault
  const enabled = data.mireloConfigured && data.config.acknowledged
  const enable = (key?: string) =>
    run(async () => {
      if (!consent) return
      try {
        if (key) await op('save-mirelo-key', { key })
        else await op('acknowledge-mirelo')
      } catch {
        throw Error('Could not validate the Mirelo key. Check the key and connection.')
      }
      setConsent(false)
      reload()
      notify('Mirelo enabled for allowed tasks.')
    })
  return (
    <>
      {status}
      <section>
        <h3>Generation and transcription</h3>
        <select
          value={task}
          aria-label="Audio task"
          disabled={busy}
          onChange={(e) => setTask(e.target.value as AudioTask)}
        >
          {Object.entries(tasks).map(([id, label]) => (
            <option value={id} key={id}>
              {label}
            </option>
          ))}
        </select>
        <AudioTaskForm
          key={task + JSON.stringify(config)}
          task={task}
          config={config}
          enabled={enabled}
          busy={busy}
          run={run}
          reload={reload}
          notify={notify}
        />
      </section>
      <section>
        <div className="kt-line">
          <h3 className="kt-grow">Mirelo</h3>
          <small>
            {enabled ? 'Enabled' : 'Disabled'}
            {data.keySource ? ' · ' + data.keySource : ''}
          </small>
        </div>
        <p>
          Each creation spends Mirelo credits and uploads supplied media. Allowed tasks can use Mirelo automatically.
          Free accounts cannot opt out of training. Paid accounts can opt out in Mirelo settings.
        </p>
        <p>
          Allowed tasks ·{' '}
          {(Object.keys(tasks) as AudioTask[])
            .filter((t) => (data.config.tasks[t] ?? taskDefault).autoMirelo)
            .map((t) => tasks[t])
            .join(', ') || 'None'}
        </p>
        <Toggle checked={consent} update={setConsent}>
          I agree to paid use and media uploads for these tasks.
        </Toggle>
        {!enabled && data.mireloConfigured && (
          <button className="kt-outline" disabled={!consent || busy} onClick={() => enable()}>
            Enable existing key
          </button>
        )}
        <Secret placeholder="Mirelo API key" label="Save and enable" disabled={busy || !consent} save={enable} />
        {data.mireloConfigured && (
          <Destructive
            label="Disable and remove saved key"
            disabled={busy}
            onConfirm={() =>
              run(async () => {
                await op('remove-mirelo-key')
                reload()
                setConsent(false)
                notify('Mirelo disabled. Environment variables are unchanged.')
              })
            }
          />
        )}
      </section>
    </>
  )
}

function AudioTaskForm({
  task,
  config,
  enabled,
  busy,
  run,
  reload,
  notify,
}: {
  task: AudioTask
  config: TaskConfig
  enabled: boolean
  busy: boolean
  run: (action: () => Promise<void>) => void
  reload: () => void
  notify: Notify
}) {
  const [auto, setAuto] = useState(config.autoMirelo)
  const [fallback, setFallback] = useState(config.fallback)
  const [endpoint, setEndpoint] = useState(config.local)
  const midi = task === 'audio-to-midi'
  function save() {
    run(async () => {
      const local = endpoint && {
        ...endpoint,
        url: endpoint.url.trim(),
        model: endpoint.model?.trim() || null,
      }
      if (local && !local.url) throw Error('Enter the server address.')
      if (local?.protocol === 'mirelo' && !local.model && !midi) throw Error('Enter the exact model release.')
      // Read again before committing to preserve the current consent and other task assignments.
      const latest = (await audioStatus()).config
      if (JSON.stringify(latest.tasks[task] ?? taskDefault) !== JSON.stringify(config)) {
        reload()
        throw Error('This task changed. Review the updated settings.')
      }
      const next = { autoMirelo: auto, fallback: !!local && fallback, local }
      await op('configure-audio', { config: { ...latest, tasks: { ...latest.tasks, [task]: next } } })
      reload()
      notify(tasks[task] + ' settings saved.')
    })
  }
  const saveCredential = (key: string) =>
    run(async () => {
      try {
        await op('save-local-audio-key', { task, key })
      } catch {
        throw Error('Could not update the key for this endpoint.')
      }
      notify(key ? 'Endpoint key saved.' : 'Endpoint key removed.')
    })
  return (
    <>
      <Toggle checked={auto} update={setAuto}>
        Allow Mirelo for this task
      </Toggle>
      {auto && (
        <p>
          {enabled
            ? 'Mirelo can upload media and spend credits for this task.'
            : 'Requires Mirelo consent and a key below.'}
        </p>
      )}
      {!endpoint ? (
        <button
          className="kt-outline"
          disabled={busy}
          onClick={() =>
            setEndpoint({
              protocol: midi ? 'muscriptor' : 'mirelo',
              url: midi ? 'http://127.0.0.1:8222' : '',
              model: null,
            })
          }
        >
          Add alternative endpoint
        </button>
      ) : (
        <>
          <label className="kt-stack">
            Alternative endpoint
            <input
              type="url"
              placeholder="http://127.0.0.1:…"
              value={endpoint.url}
              onChange={(e) => setEndpoint({ ...endpoint, url: e.target.value })}
            />
          </label>
          <label className="kt-stack">
            Protocol
            <select
              value={endpoint.protocol}
              onChange={(e) => setEndpoint({ ...endpoint, protocol: e.target.value as Endpoint['protocol'] })}
            >
              {midi && <option value="muscriptor">MuScriptor</option>}
              <option value="mirelo">Mirelo compatible</option>
            </select>
          </label>
          {endpoint.protocol === 'muscriptor' && (
            <p>
              Run <code>uvx muscriptor serve</code> after accepting the model’s CC BY-NC 4.0 license.
            </p>
          )}
          <label className="kt-stack">
            Model release
            <input
              value={endpoint.model ?? ''}
              placeholder={midi ? 'Optional' : 'Exact release name'}
              onChange={(e) => setEndpoint({ ...endpoint, model: e.target.value || null })}
            />
          </label>
          <Toggle checked={fallback} update={setFallback}>
            Use this endpoint if Mirelo fails before submission
          </Toggle>
          <button
            disabled={busy}
            onClick={() => {
              setEndpoint(null)
              setFallback(false)
            }}
          >
            Remove endpoint
          </button>
        </>
      )}
      {config.local && config.local.url !== endpoint?.url && (
        <p>Changing or removing the endpoint clears its saved credential.</p>
      )}
      <button className="kt-primary" onClick={save} disabled={busy}>
        Save task settings
      </button>
      {config.local && JSON.stringify(endpoint) === JSON.stringify(config.local) && (
        <>
          <Secret placeholder="Optional endpoint key" label="Save key" save={saveCredential} disabled={busy} />
          <Destructive label="Remove endpoint key" onConfirm={() => saveCredential('')} disabled={busy} />
        </>
      )}
    </>
  )
}
