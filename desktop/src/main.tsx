import { startTransition, lazy, Suspense, useCallback, useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { createRoot } from 'react-dom/client'
import { Activity as Pulse, Command, PanelLeft, PanelRight, RefreshCw, Search, SquareTerminal } from 'lucide-react'
import { call, native, op } from './bridge'
import { useSession, useChat, useGeneration, daws, start, patch, current, clear, type Daw } from './conversation'
import { useDevice, usePlayer } from './studio'
import { player } from './playback'
import { firstFrame, pages, views, type View, type Open, focusDraft } from './views'
import { Modal } from './Modal'
import Chat from './Chat'
import './style.css'

import Workshop from './Workshop'
function CurrentDevice({ notify }: { notify: Notify }) {
  const { project } = useDevice()
  return <Workshop key={JSON.stringify([project?.daw, project?.id, project?.openId])} {...{ ask, notify }} />
}
const Library = lazy(() => import('./Library'))
const Tools = lazy(() => import('./Tools'))
const Activity = lazy(() => import('./Activity'))
const Terminal = lazy(() => import('./Terminal'))
const Help = lazy(() => import('./Help'))

type Notify = (s: string) => void
const ask = (text: string) => focusDraft(text)
function ToolPane({ view, notify }: { view: 'models' | 'memory' | 'slots' | 'recipes' | 'audio'; notify: Notify }) {
  const { snapshot, progress } = useChat()
  return <Tools {...{ view, notify, snapshot }} event={progress} />
}
function ActivityPane({ view, notify }: { view: 'history' | 'conversations' | 'focus' | 'jobs'; notify: Notify }) {
  const { snapshot, events, job } = useChat()
  return <Activity {...{ view, snapshot, events, job, notify, clear }} />
}
function Area({ view, open, notify }: { view: View; open: Open; notify: Notify }) {
  switch (view) {
    case 'chords':
      return <CurrentDevice notify={notify} />
    case 'music':
    case 'map':
    case 'palette':
      return <Library {...{ view, open, ask }} />
    case 'models':
    case 'memory':
    case 'slots':
    case 'recipes':
    case 'audio':
      return <ToolPane {...{ view, notify }} />
    case 'history':
    case 'conversations':
    case 'focus':
    case 'jobs':
      return <ActivityPane {...{ view, notify }} />
    case 'help':
      return <Help open={open} />
  }
}
function Screen({ children }: { children: React.ReactNode }) {
  const { terminal, daw } = useChat()
  return terminal ? (
    <Suspense fallback={<div className="loading">Opening terminal…</div>}>
      <Terminal daw={daw} onExit={() => void start(daw)} />
    </Suspense>
  ) : (
    children
  )
}
function Project({ notify }: { notify: Notify }) {
  const { project } = useDevice()
  const snapshot = useSession()
  const ready = !!snapshot
  const { daw } = current()
  const [busy, setBusy] = useState(false)
  return (
    <div className="row project">
      <span className={project ? 'lit' : ready ? 'online' : ''} />
      <select
        title="Connect a DAW"
        aria-label="Connect a DAW"
        value={daw}
        disabled={busy}
        onChange={(e) => {
          if (current().busy) {
            notify('Stop the current answer before switching DAWs.')
            return
          }
          void start(e.target.value as Daw)
        }}
      >
        {Object.entries(daws).map(([key, title]) => (
          <option key={key} value={key}>
            {title}
          </option>
        ))}
      </select>
      {project && (
        <>
          <span className="project-name">{project.name}</span>
          <small>
            {[project.tempo && project.tempo + ' BPM', project.key, project.scale, project.meter]
              .filter(Boolean)
              .join(' · ')}
          </small>
        </>
      )}
      {daw !== 'chat' && (
        <button
          disabled={busy}
          title="Refresh project"
          onClick={async () => {
            setBusy(true)
            try {
              if (!current().ready) await start(daw)
              else await op(project ? 'refresh' : 'reconnect')
            } catch (e) {
              notify(String(e))
            } finally {
              setBusy(false)
            }
          }}
        >
          <RefreshCw />
        </button>
      )}
    </div>
  )
}
function Transport({ notify }: { notify: Notify }) {
  const { playing, error } = usePlayer()
  useEffect(() => {
    if (error) notify(error)
  }, [error, notify])
  return playing ? (
    <button className="active" onClick={() => void player.stop().catch((e) => notify(String(e)))}>
      <Pulse />
      Stop
    </button>
  ) : null
}
function Launcher({ open, close }: { open: Open; close: () => void }) {
  const [text, setText] = useState('')
  const [index, setIndex] = useState(0)
  const options = [...pages, 'terminal' as const]
    .map((key) => ({ key, label: key === 'terminal' ? 'Full terminal' : views[key][0] }))
    .filter((x) => (x.key + ' ' + x.label).toLowerCase().includes(text.toLowerCase()))
  const enter = (value: View | 'terminal') => {
    close()
    open(value)
  }
  return (
    <Modal title="Go to" close={close}>
      <div className="launcher">
        <input
          autoFocus
          placeholder="Search views and settings…"
          value={text}
          onChange={(e) => {
            setText(e.target.value)
            setIndex(0)
          }}
          onKeyDown={(e) => {
            if (!options.length) return
            if (e.key === 'Enter') enter(options[index].key)
            if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
              e.preventDefault()
              const next = (index + (e.key === 'ArrowDown' ? 1 : -1) + options.length) % options.length
              setIndex(next)
              document.getElementById('choice-' + next)?.scrollIntoView({ block: 'nearest' })
            }
          }}
        />
        {options.map(({ key, label }, i) => (
          <button className={index === i ? 'active' : ''} id={'choice-' + i} key={key} onClick={() => enter(key)}>
            {label}
          </button>
        ))}
      </div>
    </Modal>
  )
}

function App() {
  const [view, setView] = useState<View>('chords')
  const [launch, setLaunch] = useState(false)
  const [chat, setChat] = useState(true)
  const [pane, setPane] = useState(true)
  const [toast, setToast] = useState('')
  const timer = useRef<number>(0)
  const generation = useGeneration()
  const board = useRef<HTMLDivElement>(null)
  const notify = useCallback((s: string) => {
    setToast(s)
    window.clearTimeout(timer.current)
    timer.current = window.setTimeout(() => setToast(''), 5500)
  }, [])
  const toggleChat = () => {
    setChat((x) => !x)
    setPane(true)
  }
  const togglePane = () => {
    setPane((x) => !x)
    setChat(true)
  }
  const open = useCallback<Open>(
    (key) => {
      if (key === 'terminal') {
        if (!native) {
          notify('Open the desktop build to use Kumi’s terminal.')
          return
        }
        if (current().busy) {
          notify('Stop the current turn before opening the terminal.')
          return
        }
        void start(current().daw, true)
        return
      }
      startTransition(() => {
        setView(key)
        setPane(true)
      })
    },
    [notify],
  )
  useEffect(() => {
    const compose = (event: Event) => {
      const text = (event as CustomEvent).detail
      if (typeof text === 'string') patch({ draft: text })
      setChat(true)
      requestAnimationFrame(() => document.getElementById('draft')?.focus())
    }
    const shortcut = (event: KeyboardEvent) => {
      if (current().terminal || event.defaultPrevented || event.isComposing || document.querySelector('dialog[open]'))
        return
      const cmd = event.metaKey || event.ctrlKey
      const key = event.key.toLowerCase()
      if (cmd && key === 'k') setLaunch(true)
      else if (cmd && key === 'b') toggleChat()
      else if (cmd && key === 'j') togglePane()
      else if (cmd && key === 'l') focusDraft()
      else if (cmd && key === 'n')
        void op('new-conversation')
          .then(clear)
          .catch((e) => notify(String(e)))
      else if (key === 'escape') {
        if (player.get().playing) void player.stop().catch((e) => notify(String(e)))
        else if (current().busy) void op('cancel').catch((e) => notify(String(e)))
      } else if (cmd && /^[1-9]$/.test(key)) open(pages[+key - 1])
      else return
      event.preventDefault()
    }
    window.addEventListener('keydown', shortcut)
    window.addEventListener('compose', compose)
    return () => {
      window.removeEventListener('keydown', shortcut)
      window.removeEventListener('compose', compose)
    }
  }, [open, notify])
  useEffect(() => {
    requestAnimationFrame(() => {
      performance.mark('kumi:shell')
      if (native) {
        void call<number>('first_frame').then((value) => {
          firstFrame.ms = value
        })
        void start(current().daw)
      }
    })
  }, [])
  const size = (px: number) => {
    const el = board.current
    if (!el) return
    const width = Math.min(Math.max(285, px), el.clientWidth - 475)
    el.style.setProperty('--chat', width + 'px')
  }
  return (
    <Screen>
      <div className="studio">
        <header className="bar row">
          <button title="Toggle conversation (⌘B)" onClick={toggleChat}>
            <PanelLeft />
          </button>
          <Project key={generation} notify={notify} />
          <div className="grow" />
          <Transport notify={notify} />
          <button className="quick" title="Search views" onClick={() => setLaunch(true)}>
            <Search />
            Go to{' '}
            <kbd>
              <Command /> K
            </kbd>
          </button>
          <button title="Toggle workspace (⌘J)" onClick={togglePane}>
            <PanelRight />
          </button>
        </header>
        <nav className="rail">
          {pages.map((key, i) => {
            const [label, Icon] = views[key]
            return (
              <button
                className={pane && key === view ? 'active' : ''}
                key={key}
                title={label + (i < 9 ? '  ⌘' + (i + 1) : '')}
                aria-label={label}
                onClick={() => open(key)}
              >
                <Icon />
              </button>
            )
          })}
          <div className="grow" />
          <button title="Full Kumi terminal" onClick={() => open('terminal')}>
            <SquareTerminal />
          </button>
        </nav>
        <div ref={board} className={'board' + (pane ? '' : ' solo')}>
          <div className="chat-frame" hidden={!chat}>
            <Chat {...{ open, notify }} />
          </div>
          {chat && pane && (
            <div
              className="grip"
              role="separator"
              aria-label="Conversation width"
              aria-orientation="vertical"
              tabIndex={0}
              onPointerDown={(e) => e.currentTarget.setPointerCapture(e.pointerId)}
              onDoubleClick={() => board.current?.style.removeProperty('--chat')}
              onPointerMove={(e) => {
                if (e.currentTarget.hasPointerCapture(e.pointerId))
                  size(e.clientX - board.current!.getBoundingClientRect().left)
              }}
              onKeyDown={(e) => {
                if (['ArrowRight', 'ArrowLeft'].includes(e.key))
                  size(e.currentTarget.offsetLeft + (e.key === 'ArrowRight' ? 16 : -16))
              }}
            />
          )}
          {pane && (
            <main>
              <Suspense fallback={<div className="loading">Opening {views[view][0]}…</div>}>
                <Area key={view === 'chords' ? 'device' : generation} {...{ view, open, notify }} />
              </Suspense>
            </main>
          )}
        </div>
        {launch && <Launcher open={open} close={() => setLaunch(false)} />}
      </div>
      {toast &&
        createPortal(
          <button role="alert" className="toast" onClick={() => setToast('')}>
            {toast}
          </button>,
          document.querySelector('dialog[open]') ?? document.body,
        )}
    </Screen>
  )
}
createRoot(document.getElementById('root')!).render(<App />)
