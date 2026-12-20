import {
  useCallback,
  useDeferredValue,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
  type PointerEvent,
} from 'react'
import {
  AudioLines,
  Crosshair,
  FolderPlus,
  Headphones,
  Map as MapIcon,
  Minus,
  Music2,
  Palette,
  Pause,
  Pencil,
  Play,
  Plus,
  RefreshCw,
  Search,
  Square,
  Trash2,
  X,
} from 'lucide-react'
import { call, native, op, onEvent, sessionCall } from './bridge'
import { device } from './device'
import './library.css'

type View = 'map' | 'palette' | 'music'
type Props = { view: View; open: (view: View) => void; ask: (prompt: string) => void }
type Controls = Omit<Props, 'view'> & {
  busy: boolean
  active: () => boolean
  run: (job: () => Promise<string | void>, refresh?: boolean) => void
  play: (file: { id: string } | { path: string }) => void
  stop: () => void
  notify: (message: string) => void
}

type FileEntry = { name: string; path: string; size: number; mtime: number; song: boolean; class?: string }
type Collection = { name: string; reach: number; files: FileEntry[]; reached?: string[] }
type Catalog = { name: string; current: boolean; items: number }[]
type Learning = {
  status: {
    state: 'off' | 'learning' | 'paused' | 'done' | 'elsewhere'
    folders: string[]
    songs: number
    full: number
    light: number
    skipped: number
    cloud?: number
    said?: string
  }
  held: boolean
  found?: { folder: string; songs: number; capped: boolean; cloud: number }
}

// The column layout from kumi::map::Page avoids copying each point's metadata.
type Position = { x: number[]; y: number[] }
type Layer = {
  kind: 'sounds' | 'songs'
  title: string
  points: Position & { id: number[]; group: number[]; name: string[]; place: number[]; tags: number[] }
  arrangements: (Position & { id: string; labels: [string, number, number][] })[]
  places: string[]
  tags: string[]
  groups: { name: string; color: string; count: number }[]
  empty?: string
}
type Page = { layers: Layer[]; palette: boolean; actions: { action: string; label: string }[] }

async function read(view: View) {
  switch (view) {
    case 'map':
      return { view, page: await op<Page>('map') } as const
    case 'palette': {
      const [palette, catalog] = await Promise.all([op<Collection | null>('palette'), op<Catalog>('palette-names')])
      return { view, palette, catalog } as const
    }
    case 'music':
      return { view, music: await op<Learning>('music') } as const
  }
}

const names = { map: 'Map', palette: 'Palette', music: 'Music' }
const icons = { map: MapIcon, palette: Palette, music: Music2 }
const filename = (path: string) => path.split(/[/\\]/).pop() || path

export default function Library(props: Props) {
  // A different tab owns different file permissions and preview lifetimes.
  return <LibraryPane key={props.view} {...props} />
}

function LibraryPane({ view, open, ask }: Props) {
  const [data, setData] = useState<Awaited<ReturnType<typeof read>>>()
  const [notice, notify] = useState('')
  const [busy, setBusy] = useState(false)
  const active = useRef(false)
  const playing = useRef(false)
  const pending = useRef(false)
  const stop = useCallback(() => {
    if (playing.current) void call('preview_stop').catch((error) => notify(String(error)))
    playing.current = false
  }, [])
  const play = useCallback((file: { id: string } | { path: string }) => {
    playing.current = true
    void sessionCall('preview', file).catch((error) => notify(String(error)))
  }, [])
  const run = useCallback(
    async (job: () => Promise<string | void>, refresh = false) => {
      if (pending.current) return
      pending.current = true
      setBusy(true)
      notify('')
      try {
        const message = await job()
        if (!active.current) return
        if (message) notify(message)
        if (refresh) {
          stop()
          if (view === 'map') setData(undefined)
          setData(await read(view))
        }
      } catch (error) {
        notify(String(error))
      } finally {
        pending.current = false
        setBusy(false)
      }
    },
    [stop, view],
  )
  const refresh = useCallback(() => {
    void run(async () => {}, true)
  }, [run])
  useEffect(
    () =>
      onEvent((event) => {
        if (event.type === 'palette' && view === 'palette') refresh()
      }),
    [view, refresh],
  )
  useEffect(() => {
    active.current = true
    if (native) refresh()
    return () => {
      active.current = false
      stop()
    }
  }, [refresh, stop])

  const learning = data?.view === 'music' && data.music.status.state === 'learning'
  useEffect(() => {
    if (!learning) return
    const timer = window.setInterval(refresh, 6_000)
    return () => window.clearInterval(timer)
  }, [learning, refresh])

  const controls = {
    busy,
    run,
    play,
    stop,
    notify,
    open,
    active: () => active.current,
    ask: (prompt: string) => {
      if (active.current) ask(prompt)
    },
  }
  return (
    <section className="klib" aria-label="Library">
      <nav aria-label="Library views">
        {(Object.keys(names) as View[]).map((id) => {
          const Icon = icons[id]
          return (
            <button key={id} aria-pressed={id === view} onClick={() => open(id)}>
              <Icon />
              {names[id]}
            </button>
          )
        })}
        {native && (
          <button title="Refresh" aria-label="Refresh" className="kl-end" disabled={busy} onClick={refresh}>
            <RefreshCw />
          </button>
        )}
      </nav>
      {notice && (
        <div className="kl-notice" role="status">
          {notice}
          <button aria-label="Dismiss" onClick={() => notify('')}>
            <X />
          </button>
        </div>
      )}
      {!native ? (
        <div className="kl-empty">
          <AudioLines />
          Open the desktop app to browse your local library.
        </div>
      ) : !data ? (
        <div className="kl-empty">{busy ? 'Opening ' + names[view] + '…' : 'Connect to a session and refresh.'}</div>
      ) : data.view === 'palette' ? (
        <PalettePanel {...controls} {...data} />
      ) : data.view === 'music' ? (
        <MusicPanel {...controls} music={data.music} />
      ) : (
        <MapPanel {...controls} page={data.page} />
      )}
    </section>
  )
}

function PalettePanel({
  palette,
  catalog,
  busy,
  run,
  play,
  stop,
  open,
  ask,
  active,
}: Controls & {
  palette: Collection | null
  catalog: Catalog
}) {
  const [mode, setMode] = useState<'new' | 'rename' | 'forget' | ''>('')
  const [name, setName] = useState('')
  const [reach, setReach] = useState(5)
  const [filter, setFilter] = useState('')
  const [page, setPage] = useState(0)
  const current = palette?.name
  useEffect(() => {
    setMode('')
    setFilter('')
    setPage(0)
  }, [current])
  useEffect(() => {
    setReach(palette?.reach || 5)
  }, [palette])
  const query = useDeferredValue(filter.trim().toLowerCase())
  const files = useMemo(
    () =>
      (palette?.files || []).filter(
        (f) => !query || [f.name, f.path, f.class].some((s) => s?.toLowerCase().includes(query)),
      ),
    [query, palette],
  )
  const pages = Math.ceil(files.length / 100)
  const offset = Math.min(page, Math.max(0, pages - 1)) * 100
  const command = (words: string) =>
    run(async () => {
      const message = await op<string>('palette-command', { words })
      setMode('')
      return message
    }, true)
  const add = () =>
    run(async () => {
      const paths = await call<string[]>('files')
      if (active() && paths.length)
        return op<string>('palette-gather', {
          files: paths.map((path) => ({ name: filename(path), path, song: false })),
        })
    }, true)
  const remove = (f: FileEntry) =>
    run(async () => {
      const { path, size, mtime } = f
      const removed = await op<boolean>('palette-remove', { path, size, mtime })
      return removed ? 'Removed ' + f.name + ' from the palette.' : 'That item changed. Review the current palette.'
    }, true)
  return (
    <div className="kl-panel">
      <div className="kl-row">
        <h2>Palette</h2>
        {catalog.length > 0 && (
          <select
            aria-label="Choose palette"
            disabled={busy}
            value={current ?? ''}
            onChange={(e) => command('use ' + e.target.value)}
          >
            {!current && (
              <option value="" disabled>
                Choose a palette
              </option>
            )}
            {catalog.map((c) => (
              <option key={c.name} value={c.name}>
                {c.name} · {c.items}
              </option>
            ))}
          </select>
        )}
        <button
          className="kl-end"
          onClick={() => {
            setMode('new')
            setName('')
          }}
        >
          <Plus />
          New
        </button>
        {palette && (
          <>
            <button
              aria-label="Rename palette"
              title="Rename palette"
              onClick={() => {
                setMode('rename')
                setName(palette.name)
              }}
            >
              <Pencil />
            </button>
            <button aria-label="Forget palette" title="Forget palette" onClick={() => setMode('forget')}>
              <Trash2 />
            </button>
          </>
        )}
      </div>
      {mode && (
        <form
          className="kl-row kl-box"
          onSubmit={(e) => {
            e.preventDefault()
            if (!busy && (mode === 'forget' || name.trim()))
              command(mode + ' ' + (mode === 'forget' ? current : name.trim()))
          }}
        >
          {mode === 'forget' ? (
            <span>Forget “{current}”? The source files stay on disk.</span>
          ) : (
            <input
              autoFocus
              placeholder="Palette name"
              aria-label="Palette name"
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
          )}
          <button
            type="submit"
            className={mode === 'forget' ? 'kl-danger' : 'kl-primary'}
            disabled={busy || (mode !== 'forget' && !name.trim())}
          >
            {mode === 'new' ? 'Create' : mode === 'forget' ? 'Forget' : 'Rename'}
          </button>
          <button type="button" onClick={() => setMode('')}>
            Cancel
          </button>
        </form>
      )}
      <div className="kl-row">
        <button className="kl-primary" disabled={busy} onClick={add}>
          <Plus />
          Add files
        </button>
        <button className="kl-outline" onClick={() => open('map')}>
          <MapIcon />
          Pick on map
        </button>
        {palette && (
          <>
            <button className="kl-end" disabled={busy} aria-pressed={!palette.reach} onClick={() => command('strict')}>
              Strict
            </button>
            <button
              disabled={busy || !Number.isInteger(reach) || reach < 1 || reach > 50}
              aria-pressed={!!palette.reach}
              onClick={() => command('loose ' + reach)}
            >
              {palette.reach && reach !== palette.reach ? 'Apply loose' : 'Loose'}
            </button>
            <input
              type="number"
              min={1}
              max={50}
              value={reach || ''}
              onChange={(e) => setReach(Number(e.target.value))}
              aria-label="Nearest sounds per item"
              title="Nearest sounds per item"
            />
          </>
        )}
      </div>
      <p>
        {!palette
          ? 'Gather a set of sounds for Kumi to use. Adding files creates a palette.'
          : palette.reach
            ? `Each sound may bring its ${palette.reach} nearest neighbors. ${palette.reached?.length ?? 0} additional sounds in reach.`
            : 'Kumi will choose from this palette alone.'}
      </p>
      {palette && palette.files.length > 0 ? (
        <>
          <div className="kl-row kl-border">
            <label className="kl-search">
              <Search />
              <input
                type="search"
                value={filter}
                placeholder="Find a sound"
                onChange={(e) => {
                  setFilter(e.target.value)
                  setPage(0)
                }}
              />
            </label>
            <small>
              {files.length.toLocaleString()} {files.length === 1 ? 'item' : 'items'}
            </small>
            <button onClick={stop}>
              <Square />
              Stop
            </button>
          </div>
          <div className="kl-list">
            {files.slice(offset, offset + 100).map((f) => (
              <div key={JSON.stringify([f.path, f.size, f.mtime])} className="kl-row">
                <button
                  className="kl-file"
                  title={f.path}
                  onClick={() => play({ path: f.path })}
                  onKeyDown={(e) => {
                    if (e.key === 'x' && !e.repeat) remove(f)
                  }}
                >
                  <Play />
                  <span>{f.name}</span>
                </button>
                <small>{f.class || (f.song ? 'Song' : 'Sound')}</small>
                <button
                  disabled={busy}
                  onClick={() => remove(f)}
                  title="Remove from palette"
                  aria-label={'Remove ' + f.name}
                >
                  <X />
                </button>
              </div>
            ))}
            {!files.length && <p>Nothing matches this filter.</p>}
          </div>
          {pages > 1 && (
            <div className="kl-row">
              <button disabled={offset === 0} onClick={() => setPage(offset / 100 - 1)}>
                Previous
              </button>
              <small>
                {1 + offset / 100} / {pages}
              </small>
              <button disabled={offset / 100 + 1 === pages} onClick={() => setPage(offset / 100 + 1)}>
                Next
              </button>
            </div>
          )}
          <div className="kl-row kl-border">
            <button className="kl-outline" onClick={() => ask('Load my current palette as a kit.')}>
              Ask Kumi for a kit
            </button>
          </div>
          <Design
            key={current}
            sounds={files
              .filter((f) => !f.song)
              .slice(0, 16)
              .map((f) => ({ id: f.path, name: f.name }))}
            {...{ busy, run, active, play, ask }}
          />
        </>
      ) : (
        <div className="kl-empty">
          <Palette />
          Your palette is empty.
        </div>
      )}
    </div>
  )
}

type Made = { path: string; recipe: string; duration: number }
type DesignProps = Pick<Controls, 'busy' | 'run' | 'active' | 'play'> & {
  sounds: { id: string; name: string }[]
  map?: boolean
  ask?: Props['ask']
}

const methods = ['Blend', 'Attack', 'Resonate', 'Modulate', 'Texture', 'Loop', 'Smear', 'Stack', 'Grow']

function Design({ sounds, map, busy, run, active, play, ask }: DesignProps) {
  const [way, setWay] = useState('Blend')
  const [at, setAt] = useState(50)
  const [reverse, setReverse] = useState(false)
  const [bpm, setBpm] = useState(() => Math.max(40, Math.min(240, device.get().project?.tempo ?? 120)))
  const [made, setMade] = useState<Made[]>([])
  const [index, setIndex] = useState(0)
  const [rendering, setRendering] = useState(false)
  const grow = way === 'Grow'
  const input = grow ? sounds.slice(0, 2) : sounds
  if (grow && reverse) input.reverse()
  const selected = made[index]
  const make = () =>
    run(async () => {
      const ids = input.map((s) => s.id)
      setRendering(true)
      try {
        const result = await sessionCall<Made>('make_sound', {
          source: map ? { map: ids } : { palette: ids },
          way: way.toLowerCase(),
          at: grow ? at / 100 : undefined,
          bpm: way === 'Loop' ? bpm : undefined,
        })
        if (!active()) return
        setMade((prev) => [result, ...prev.slice(0, 15)])
        setIndex(0)
        play({ path: result.path })
      } finally {
        setRendering(false)
      }
    })
  const keep = () =>
    run(
      () =>
        op<string>('palette-gather', {
          files: [{ path: selected.path, name: filename(selected.path).replace(/\.wav$/i, ''), song: false }],
        }),
      !map,
    )

  return (
    <details className="kl-design">
      <summary>Make or grow a sound {made.length > 0 && `· ${made.length} made`}</summary>
      <div className="kl-row">
        <select aria-label="Make method" value={way} disabled={busy} onChange={(e) => setWay(e.target.value)}>
          {methods.map((m) => (
            <option key={m}>{m}</option>
          ))}
        </select>
        {way === 'Loop' && (
          <label>
            <input
              type="number"
              min={40}
              max={240}
              step="any"
              value={bpm || ''}
              aria-label="Loop tempo"
              onChange={(e) => setBpm(Number(e.target.value))}
            />{' '}
            BPM
          </label>
        )}
        {grow && (
          <>
            <input
              type="range"
              aria-label="Grow amount"
              min={0}
              max={100}
              value={at}
              onChange={(e) => setAt(Number(e.target.value))}
            />
            <span>{at}%</span>
            <button onClick={() => setReverse(!reverse)}>Swap</button>
          </>
        )}
        <button
          className="kl-primary kl-end"
          disabled={busy || input.length < 2 || (way === 'Loop' && (bpm < 40 || bpm > 240))}
          onClick={make}
        >
          {rendering ? 'Making…' : grow ? 'Grow' : 'Make'}
        </button>
        {ask && (
          <button onClick={() => ask(`Use ${way} to make a new sound from my current palette.`)}>
            Ask Kumi to make
          </button>
        )}
      </div>
      <p>
        {input.length < 2
          ? map
            ? 'Pick at least two sounds on the map.'
            : 'Add at least two sounds to the palette.'
          : grow
            ? `${input[0].name} → ${input[1].name}`
            : `First ${input.length} ${map ? 'selected' : 'matching'} sounds · ${input.map((s) => s.name).join(', ')}`}
      </p>
      <p>Each render saves a WAV in Kumi’s design folder. Make again for another variation.</p>
      {selected && (
        <>
          <div className="kl-row">
            <select
              className="kl-grow"
              aria-label="Made sounds"
              value={index}
              title={selected.path}
              onChange={(e) => setIndex(Number(e.target.value))}
            >
              {made.map((m, i) => (
                <option key={i} value={i}>
                  {filename(m.path)}
                </option>
              ))}
            </select>
            <button onClick={() => play({ path: selected.path })}>
              <Play />
              Listen
            </button>
            <button className="kl-outline" disabled={busy} onClick={keep}>
              Keep in palette
            </button>
          </div>
          <p>
            {selected.duration.toFixed(1)} s · {selected.recipe}
          </p>
        </>
      )}
    </details>
  )
}

function MusicPanel({ music, run, busy, open, ask }: Controls & { music: Learning }) {
  const [folders, setFolders] = useState<string[]>([])
  const [forget, setForget] = useState(false)
  const { status, held, found } = music
  const heard = status.light + status.full
  const hasFolders = status.folders.length > 0
  const add = () =>
    run(async () => {
      const all = await op<string[]>('music-folders')
      await op('learn-music', { folders: [...new Set([...all, ...folders])] })
      setFolders([])
    }, true)
  const remove = (path: string) =>
    run(async () => {
      const all = await op<string[]>('music-folders')
      await op('set-music-folders', { folders: all.filter((f) => f !== path) })
    }, true)
  return (
    <div className="kl-panel">
      <div className="kl-row">
        <h2>Your music</h2>
        <span className="kl-badge">{status.state}</span>
        {hasFolders && (
          <button
            className="kl-end kl-outline"
            disabled={busy}
            onClick={() =>
              run(async () => {
                await op('hold-music', { held: !held })
              }, true)
            }
          >
            {held ? (
              <>
                <Play />
                Resume
              </>
            ) : (
              <>
                <Pause />
                Pause
              </>
            )}
          </button>
        )}
      </div>
      <div className="kl-box">
        <div className="kl-row">
          <h3>
            {heard.toLocaleString()} of {status.songs.toLocaleString()} songs heard
          </h3>
          <button className="kl-end" onClick={() => open('map')}>
            <MapIcon />
            Open map
          </button>
        </div>
        <progress value={heard} max={Math.max(status.songs, 1)} />
        <p>
          {status.full} in full · {status.light} in part · {status.skipped} skipped · {status.cloud ?? 0} cloud only
        </p>
        {status.said && <p>{status.said}</p>}
      </div>
      <p>
        Kumi learns your taste on this computer. Song and artist names may reach your model when your taste is used.
        Your files stay local.
      </p>
      <div className="kl-row">
        <h3>Music folders</h3>
        <button
          className="kl-end kl-primary"
          disabled={busy}
          onClick={() =>
            run(async () => {
              const selected = await call<string[]>('folders')
              if (selected.length) {
                setForget(false)
                setFolders(selected)
              }
            })
          }
        >
          <FolderPlus />
          Choose folders
        </button>
      </div>
      {status.folders.map((folder) => (
        <div key={folder} className="kl-row">
          <span className="kl-grow">{folder}</span>
          <button
            disabled={busy}
            onClick={() => remove(folder)}
            aria-label={'Stop learning from ' + folder}
            title="Stop learning from this folder"
          >
            <X />
          </button>
        </div>
      ))}
      {!hasFolders && found && !folders.length && (
        <button
          className="kl-outline"
          onClick={() => {
            setForget(false)
            setFolders([found.folder])
          }}
        >
          Review {found.songs}
          {found.capped ? '+' : ''} songs in {found.folder}
        </button>
      )}
      {!!folders.length && (
        <div className="kl-box">
          <h3>Learn from these folders?</h3>
          {folders.map((f) => (
            <p key={f}>{f}</p>
          ))}
          <div className="kl-row">
            <button className="kl-primary" disabled={busy} onClick={add}>
              Start learning
            </button>
            <button onClick={() => setFolders([])}>Cancel</button>
          </div>
        </div>
      )}
      {!!heard && (
        <button
          className="kl-outline"
          onClick={() => ask('What styles stand out in my music? Give me a few reference tracks.')}
        >
          Ask Kumi about my taste
        </button>
      )}
      {(hasFolders || !!status.songs) && (
        <div className="kl-row kl-border">
          {forget && (
            <p>Delete Kumi’s learned song data, references and music map? Your original files stay on disk.</p>
          )}
          <button
            className="kl-danger"
            disabled={busy}
            onClick={() => {
              if (!forget) {
                setFolders([])
                setForget(true)
                return
              }
              run(async () => {
                await op('forget-music')
                setForget(false)
              }, true)
            }}
          >
            {forget ? 'Yes, forget everything learned' : 'Forget my music…'}
          </button>
          {forget && <button onClick={() => setForget(false)}>Cancel</button>}
        </div>
      )}
    </div>
  )
}

const cap = 10_000
const base = { x: 0.5, y: 0.5, zoom: 1 }
const cells = 96
const cell = (x: number) => Math.min(cells - 1, Math.max(0, Math.floor(x * cells)))
type Bounds = { x: number; y: number; width: number; height: number }
type Drag = { x: number; y: number; start: typeof base; pan: boolean; add: boolean }
type MapProps = Controls & { page: Page }

function MapPanel(props: MapProps) {
  const { layers } = props.page
  const [index, setIndex] = useState(() =>
    Math.max(
      0,
      layers.findIndex((l) => l.points.x.length),
    ),
  )
  return (
    <SoundMap
      {...props}
      key={index}
      layer={layers[index]}
      switchTo={(i) => {
        props.stop()
        props.notify('')
        setIndex(i)
      }}
    />
  )
}

function SoundMap({
  active,
  layer,
  page,
  open,
  play,
  stop,
  run,
  ask,
  busy,
  notify,
  switchTo,
}: MapProps & {
  layer: Layer
  switchTo: (index: number) => void
}) {
  const points = layer.points
  const [layout, setLayout] = useState(-1)
  const [filter, setFilter] = useState('')
  const [hidden, setHidden] = useState(new Set<number>())
  const [selection, select] = useState<number[]>([])
  const [cursor, focus] = useState(-1)
  const [hover, toggleHover] = useState(false)
  const [pan, setPan] = useState(false)
  const [size, setSize] = useState({ w: 1, h: 1 })
  const [view, setView] = useState(base)
  const canvas = useRef<HTMLCanvasElement>(null)
  const search = useRef<HTMLInputElement>(null)
  const drag = useRef<Drag | null>(null)
  const box = useRef<HTMLDivElement>(null)
  const tip = useRef<HTMLDivElement>(null)
  const timer = useRef<number | undefined>(undefined)
  const hoverStop = useRef<number | undefined>(undefined)
  const hovered = useRef(-1)
  const arrangement = layer.arrangements[layout]
  const pos = arrangement || points
  const pointId = (i: number) => layer.kind + ':' + points.id[i]
  const query = useDeferredValue(filter.trim().toLowerCase())
  const detail = (i: number) =>
    [layer.groups[points.group[i]].name, layer.places[points.place[i]], layer.tags[points.tags[i]]]
      .filter(Boolean)
      .join(' · ')

  // Hit testing and zoom use the same spatial bins. Pointer movement
  // never searches an entire library or creates a React node per point.
  const scene = useMemo(() => {
    const words = query.split(/\s+/)
    const bins: number[][] = Array.from({ length: cells * cells }, () => [])
    const visible: number[] = []
    for (let i = 0; i < pos.x.length; i++) {
      if (hidden.has(points.group[i])) continue
      if (query) {
        const text = (points.name[i] + ' ' + detail(i)).toLowerCase()
        if (!words.every((w) => text.includes(w))) continue
      }
      visible.push(i)
      bins[cell(pos.y[i]) * cells + cell(pos.x[i])].push(i)
    }
    return { visible, bins }
  }, [layer, pos, hidden, query])

  const clamp = (n: number) => Math.max(0, Math.min(1, n))
  const w = Math.max(1, size.w - 40) * view.zoom
  const h = Math.max(1, size.h - 40) * view.zoom
  const x = (i: number) => (pos.x[i] - view.x) * w + size.w / 2
  const y = (i: number) => (view.y - pos.y[i]) * h + size.h / 2
  const unitX = (px: number) => view.x + (px - size.w / 2) / w
  const unitY = (py: number) => view.y - (py - size.h / 2) / h

  function visit(rect: Bounds, each: (i: number) => void, density = Infinity) {
    const right = rect.x + rect.width,
      bottom = rect.y + rect.height
    const maxX = cell(unitX(right)),
      maxY = cell(unitY(rect.y))
    for (let row = cell(unitY(bottom)); row <= maxY; row++) {
      for (let col = cell(unitX(rect.x)); col <= maxX; col++) {
        const bin = scene.bins[row * cells + col]
        const stride = Math.ceil(bin.length / density) || 1
        for (let j = 0; j < bin.length; j += stride) {
          const i = bin[j]
          if (x(i) >= rect.x && x(i) <= right && y(i) >= rect.y && y(i) <= bottom) each(i)
        }
      }
    }
  }

  useLayoutEffect(() => {
    const node = canvas.current!
    setSize({ w: node.clientWidth, h: node.clientHeight })
    const observer = new ResizeObserver(([{ contentRect }]) => {
      setSize({ w: contentRect.width, h: contentRect.height })
    })
    observer.observe(node)
    return () => observer.disconnect()
  }, [])
  useEffect(
    () => () => {
      clearTimeout(timer.current)
      clearTimeout(hoverStop.current)
    },
    [],
  )
  useEffect(() => {
    const node = canvas.current!
    const wheel = (e: WheelEvent) => {
      e.preventDefault()
      resetHover()
      const dx = (e.offsetX - size.w / 2) / Math.max(1, size.w - 40)
      const dy = (e.offsetY - size.h / 2) / Math.max(1, size.h - 40)
      setView((v) => {
        const zoom = Math.max(1, Math.min(128, v.zoom * Math.exp(-e.deltaY * 0.005)))
        const shift = 1 / v.zoom - 1 / zoom
        return zoom === 1 ? base : { x: clamp(v.x + dx * shift), y: clamp(v.y - dy * shift), zoom }
      })
    }
    node.addEventListener('wheel', wheel, { passive: false })
    return () => node.removeEventListener('wheel', wheel)
  }, [size])

  useLayoutEffect(() => {
    const node = canvas.current!
    const ctx = node.getContext('2d')
    if (!ctx || size.w < 1 || size.h < 1) return
    const frame = requestAnimationFrame(() => {
      const dpr = Math.min(window.devicePixelRatio, 2)
      const width = Math.round(size.w * dpr),
        height = Math.round(size.h * dpr)
      if (node.width !== width) node.width = width
      if (node.height !== height) node.height = height
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
      ctx.clearRect(0, 0, size.w, size.h)
      const radius = Math.max(1.5, Math.min(5, 100 / Math.sqrt(1 + scene.visible.length) + Math.log2(view.zoom) * 0.6))
      ctx.globalAlpha = radius > 2 ? 0.86 : 0.66
      // Bound dense regions by screen area. All points remain hit-testable
      // and selectable even in a cell with thousands of coincident points.
      visit(
        { x: 0, y: 0, width: size.w, height: size.h },
        (i) => {
          ctx.fillStyle = layer.groups[points.group[i]].color
          if (radius < 2) ctx.fillRect(x(i) - 1, y(i) - 1, 2, 2)
          else {
            ctx.beginPath()
            ctx.arc(x(i), y(i), radius, 0, Math.PI * 2)
            ctx.fill()
          }
        },
        Math.max(6, (w * h) / (20 * cells * cells)),
      )
      ctx.globalAlpha = 1
      ctx.font = '11px system-ui'
      ctx.textAlign = 'center'
      ctx.lineWidth = 3
      ctx.strokeStyle = '#0e1115'
      ctx.fillStyle = '#cdd4da'
      for (const [label, a, b] of arrangement?.labels || []) {
        const px = (a - view.x) * w + size.w / 2,
          py = (view.y - b) * h + size.h / 2
        ctx.strokeText(label, px, py)
        ctx.fillText(label, px, py)
      }
      const ring = (i: number, width: number, color: string) => {
        ctx.strokeStyle = color
        ctx.lineWidth = 1.4
        ctx.beginPath()
        ctx.arc(x(i), y(i), radius + width, 0, Math.PI * 2)
        ctx.stroke()
      }
      for (const i of selection) ring(i, 2, '#aaf5cc')
      if (cursor >= 0) ring(cursor, 5, 'white')
    })
    return () => cancelAnimationFrame(frame)
  }, [size, view, scene, selection, cursor])

  const clear = () => {
    select([])
    focus(-1)
  }
  const zoom = (factor: number) =>
    setView((v) => (v.zoom * factor <= 1 ? base : { ...v, zoom: Math.min(128, v.zoom * factor) }))
  function pick(values: number[], add = false) {
    const next = add ? [...new Set([...selection, ...values])] : values
    if (next.length > cap) {
      notify('Filter the map to pick at most 10,000 items.')
      return
    }
    select(next)
    focus(next[0] ?? -1)
  }
  function toggle(i: number) {
    pick(selection.includes(i) ? selection.filter((j) => j !== i) : [...selection, i])
    focus(i)
  }
  function nearest(px: number, py: number) {
    let hit = -1,
      best = 81
    visit({ x: px - 9, y: py - 9, width: 18, height: 18 }, (i) => {
      const cost = (x(i) - px) ** 2 + (y(i) - py) ** 2
      if (cost < best) {
        best = cost
        hit = i
      }
    })
    return hit
  }
  function audition(i: number, short = false) {
    if (i < 0) return
    clearTimeout(timer.current)
    clearTimeout(hoverStop.current)
    play({ id: pointId(i) })
    if (short) hoverStop.current = window.setTimeout(stop, 2000)
  }
  function resetHover() {
    clearTimeout(timer.current)
    hovered.current = -1
    if (tip.current) tip.current.hidden = true
  }
  function pointerMove(e: PointerEvent<HTMLCanvasElement>) {
    const { offsetX: px, offsetY: py } = e.nativeEvent
    const d = drag.current
    if (d) {
      if (d.pan) {
        setView({ x: clamp(d.start.x - (px - d.x) / w), y: clamp(d.start.y + (py - d.y) / h), zoom: d.start.zoom })
      } else {
        const style = box.current!.style
        style.left = Math.min(px, d.x) + 'px'
        style.top = Math.min(py, d.y) + 'px'
        style.width = Math.abs(d.x - px) + 'px'
        style.height = Math.abs(d.y - py) + 'px'
        box.current!.hidden = false
      }
      return
    }
    const i = nearest(px, py)
    if (i < 0) {
      resetHover()
      return
    }
    const tooltip = tip.current!
    if (hovered.current !== i) {
      tooltip.hidden = false
      tooltip.textContent = points.name[i]
      tooltip.style.left = Math.max(0, Math.min(size.w - tooltip.offsetWidth, x(i) + 12)) + 'px'
      tooltip.style.top = Math.max(0, y(i) - 33) + 'px'
      clearTimeout(timer.current)
      hovered.current = i
      if (hover) timer.current = window.setTimeout(() => audition(i, true), 140)
    }
  }
  function pointerUp(e: PointerEvent<HTMLCanvasElement>) {
    const d = drag.current
    drag.current = null
    box.current!.hidden = true
    if (!d || d.pan) return
    const { offsetX: px, offsetY: py } = e.nativeEvent
    const width = Math.abs(d.x - px),
      height = Math.abs(d.y - py)
    if (width + height < 5) {
      const i = nearest(px, py)
      if (i < 0) {
        clear()
        return
      }
      if (d.add) toggle(i)
      else {
        select([])
        focus(i)
        audition(i)
      }
    } else {
      const picked: number[] = []
      visit({ x: Math.min(d.x, px), y: Math.min(d.y, py), width, height }, (i) => picked.push(i))
      pick(picked, d.add)
    }
  }

  const targets = selection.length ? selection : cursor < 0 ? [] : [cursor]
  const ids = () => targets.map(pointId)
  const gather = () => {
    if (page.palette && targets.length) run(() => op<string>('map-gather', { ids: ids() }))
  }
  function similar() {
    if (layer.kind !== 'sounds' || !targets.length) return
    run(async () => {
      const matches = await op<string[]>('map-near', { ids: targets.slice(0, 16).map(pointId), limit: 12 })
      const wanted = new Set(matches.map((id) => Number(id.split(':')[1])))
      const nearby = scene.visible.filter((i) => wanted.has(points.id[i]))
      if (nearby.length) pick(nearby)
      else return 'No neighbors in the current filter.'
    })
  }
  function changeLayout(index: number) {
    setLayout(index)
    setView(base)
    resetHover()
  }
  function navigate(e: KeyboardEvent<HTMLCanvasElement>) {
    if (e.metaKey || e.altKey || e.ctrlKey) return
    const key = e.key.toLowerCase()
    if (key.startsWith('arrow')) {
      const dx = Number(key === 'arrowright') - Number(key === 'arrowleft')
      const dy = Number(key === 'arrowdown') - Number(key === 'arrowup')
      if (e.shiftKey) setView({ ...view, x: clamp(view.x + (dx * 40) / w), y: clamp(view.y - (dy * 40) / h) })
      else {
        const cx = cursor < 0 ? size.w / 2 : x(cursor),
          cy = cursor < 0 ? size.h / 2 : y(cursor)
        let next = -1,
          best = Infinity
        for (const i of scene.visible) {
          const a = x(i) - cx,
            b = y(i) - cy
          if (cursor >= 0 && a * dx + b * dy <= 0) continue
          const cost = Math.hypot(a, b) + 2 * Math.abs(a * dy - b * dx)
          if (cost < best) {
            next = i
            best = cost
          }
        }
        if (next >= 0) {
          focus(next)
          if (x(next) < 0 || x(next) > size.w || y(next) < 0 || y(next) > size.h) {
            setView({ ...view, x: pos.x[next], y: pos.y[next] })
          }
        }
      }
    } else if (key === 'escape') {
      stop()
      clear()
    } else if (key === 'a') pick(scene.visible)
    else if (key === 'x' && cursor >= 0) toggle(cursor)
    else if (key === ' ') audition(cursor)
    else if (key === 'n') similar()
    else if (key === 'enter') gather()
    else if (key === 'h') toggleHover((v) => !v)
    else if (key === '/') search.current?.focus()
    else if (key === '0') setView(base)
    else if (key === '+' || key === '=') zoom(1.5)
    else if (key === '-') zoom(1 / 1.5)
    else if (key === 'l') {
      const n = layer.arrangements.length + 1
      changeLayout(((layout + 1 + (e.shiftKey ? n - 1 : 1)) % n) - 1)
    } else return
    e.preventDefault()
    e.stopPropagation()
  }

  const axes: Record<string, string> = {
    character: 'Dark → Bright · Punchy ↓ Soft',
    texture: 'Tonal → Noisy · High ↓ Low',
    tempo: 'Slow → Fast',
  }
  return (
    <div className="kl-map">
      <div className="kl-row">
        {page.layers.map((l, i) => (
          <button key={l.kind} aria-pressed={layer === l} disabled={busy} onClick={() => switchTo(i)}>
            {l.title} <small>{l.points.x.length.toLocaleString()}</small>
          </button>
        ))}
        {!!layer.arrangements.length && (
          <select
            className="kl-end"
            aria-label="Map arrangement"
            value={layout}
            onChange={(e) => changeLayout(Number(e.target.value))}
          >
            <option value="-1">Similarity</option>
            {layer.arrangements.map((l, i) => (
              <option value={i} key={l.id}>
                {l.id[0].toUpperCase() + l.id.slice(1)}
              </option>
            ))}
          </select>
        )}
      </div>
      <div className="kl-row">
        <label className="kl-search">
          <Search />
          <input
            type="search"
            ref={search}
            placeholder="Name, folder or tag"
            value={filter}
            onChange={(e) => {
              clear()
              setFilter(e.target.value)
            }}
          />
        </label>
        <button
          onClick={() => toggleHover((v) => !v)}
          aria-pressed={hover}
          title="Play points on hover"
          aria-label="Play on hover"
        >
          <Headphones />
        </button>
        <button onClick={() => setPan((v) => !v)} aria-pressed={pan} title="Pan the map when dragging">
          Pan
        </button>
        <button aria-label="Zoom out" onClick={() => zoom(1 / 1.5)}>
          <Minus />
        </button>
        <button aria-label="Fit map" title="Fit map" onClick={() => setView(base)}>
          <Crosshair />
        </button>
        <button aria-label="Zoom in" onClick={() => zoom(1.5)}>
          <Plus />
        </button>
      </div>
      {layer.groups.some((g) => g.count) && (
        <div className="kl-groups">
          <button
            aria-pressed={!hidden.size}
            onClick={() => {
              setHidden(new Set())
              clear()
            }}
          >
            All
          </button>
          {layer.groups.map(
            (g, i) =>
              g.count > 0 && (
                <button
                  key={i}
                  aria-pressed={!hidden.has(i)}
                  title={g.name + ' · ' + g.count}
                  onClick={() => {
                    const next = new Set(hidden)
                    if (next.has(i)) next.delete(i)
                    else next.add(i)
                    setHidden(next)
                    clear()
                  }}
                >
                  <span style={{ background: g.color }} />
                  {g.name}
                </button>
              ),
          )}
        </div>
      )}
      <div className="kl-plane">
        <canvas
          ref={canvas}
          tabIndex={0}
          aria-label="Sound map. Arrow keys move, Space plays, X selects and Enter adds to palette."
          style={{ cursor: pan ? 'grab' : 'crosshair' }}
          onKeyDown={navigate}
          onPointerDown={(e) => {
            if (e.button > 1 || !e.isPrimary) return
            resetHover()
            e.currentTarget.focus()
            e.currentTarget.setPointerCapture(e.pointerId)
            drag.current = {
              x: e.nativeEvent.offsetX,
              y: e.nativeEvent.offsetY,
              start: view,
              pan: pan || e.button === 1,
              add: e.shiftKey || e.metaKey || e.ctrlKey,
            }
          }}
          onPointerMove={pointerMove}
          onPointerLeave={resetHover}
          onPointerUp={pointerUp}
          onPointerCancel={() => {
            drag.current = null
            box.current!.hidden = true
          }}
        />
        <div className="kl-boxpick" hidden ref={box} />
        <div className="kl-tip" hidden ref={tip} />
        {!scene.visible.length && (
          <div className="kl-empty">
            <MapIcon />
            {layer.empty || 'No points match this filter.'}
            {layer.kind === 'songs' && !!layer.empty && (
              <button className="kl-outline" onClick={() => open('music')}>
                Music folders
              </button>
            )}
          </div>
        )}
        <div className="kl-overlay">
          {arrangement && axes[arrangement.id]}{' '}
          <span>
            {scene.visible.length.toLocaleString()} · {+view.zoom.toFixed(1)}×
          </span>
        </div>
      </div>
      <div className="kl-row">
        <div className="kl-grow">
          <h3>
            {selection.length
              ? `${selection.length} picked`
              : cursor >= 0
                ? points.name[cursor]
                : 'Click to hear · Drag a box to pick'}
          </h3>
          <p title={cursor >= 0 ? detail(cursor) : ''}>
            {cursor >= 0
              ? (selection.length ? points.name[cursor] + ' · ' : '') + detail(cursor)
              : 'Scroll to zoom. Shift-drag to extend a selection.'}
          </p>
        </div>
        {targets.length > 0 && (
          <>
            <button onClick={() => audition(cursor)} aria-label="Play focused item">
              <Play />
            </button>
            <button onClick={clear} aria-label="Clear selection">
              <X />
            </button>
          </>
        )}
        <button aria-label="Stop preview" onClick={stop}>
          <Square />
          Stop
        </button>
      </div>
      <div className="kl-row">
        <button className="kl-primary" disabled={busy || !page.palette || !targets.length} onClick={gather}>
          <Plus />
          Add to palette
        </button>
        {layer.kind === 'sounds' && (
          <button disabled={busy || !targets.length} onClick={similar}>
            Similar
          </button>
        )}
        <select
          aria-label="Ask Kumi about selection"
          value=""
          disabled={busy || !targets.length}
          onChange={(e) => {
            const action = e.target.value
            if (action)
              run(async () => {
                const prompt = await op<string>('map-ask', { action, ids: ids().slice(0, 16) })
                ask(prompt)
              })
          }}
        >
          <option value="" disabled>
            Ask Kumi…
          </option>
          {page.actions
            .filter((a) => a.action === 'more' || targets.length <= 1)
            .map((a) => (
              <option value={a.action} key={a.action}>
                {a.label}
                {targets.length > 16 && ' (first 16)'}
              </option>
            ))}
        </select>
      </div>
      {layer.kind === 'sounds' && (
        <Design
          map
          sounds={targets.slice(0, 16).map((i) => ({ id: pointId(i), name: points.name[i] }))}
          {...{ busy, run, active, play }}
        />
      )}
    </div>
  )
}
