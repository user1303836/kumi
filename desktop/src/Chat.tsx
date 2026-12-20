import { memo, useEffect, useLayoutEffect, useState, useRef } from 'react'
import {
  ArrowUp,
  AtSign,
  ChevronRight,
  CircleHelp,
  Copy,
  History,
  MessageSquarePlus,
  Paperclip,
  Square,
  SquareTerminal,
  Sparkles,
  WandSparkles,
  X,
  Layers,
  CornerDownLeft,
} from 'lucide-react'
import { native, op, save, call } from './bridge'
import { patch, current, start, useChat, clear, reply, submit, daws, type Daw, type Line } from './conversation'
import { extras } from './commands'
import { device } from './device'
import { views, focusDraft, type View, type Open } from './views'
import Voice from './Voice'
import './chat.css'

type Props = { open: Open; notify: (s: string) => void }
const shortcuts: Record<string, string> = {
  new: 'Start a conversation',
  refresh: 'Read the open project',
  undo: 'Undo the last DAW edit',
  reconnect: 'Restore the connection',
  steer: 'Send guidance mid-turn',
  btw: 'Ask a side question',
  cancel: 'Stop the current answer',
  export: 'Save as md, json or html',
  copy: 'Copy the last answer',
  voice: 'Dictate a message',
  status: 'Connection and model',
  terminal: 'Open Kumi TUI',
  daw: 'Switch to live, reaper, renoise or chat',
  login: 'Sign in',
  quit: 'Close the window',
}
for (const [key, [title]] of Object.entries(views)) shortcuts[key] = title
for (const [key, { hint }] of Object.entries(extras)) shortcuts[key] = hint

let aside = 0
async function command(text: string, open: Open, notify: Props['notify']) {
  const [name, ...rest] = text.slice(1).split(/\s+/)
  const input = text.slice(name.length + 2).trim()
  const { lines, daw, snapshot, generation } = current()
  if (name === 'chords' && input) {
    device.edit({ type: 'progression', chords: input.split(/[\s|,]+/) })
    open('chords')
  } else if (name === 'conversations' && input) await extras.resume.run(input, reply, snapshot)
  else if (Object.hasOwn(views, name)) open(name as View)
  else if (name === 'terminal' || name === 'update' || name === 'willington') open('terminal')
  else if (name === 'login' || (!input && ['model', 'logout'].includes(name))) open('models')
  else if (!input && name === 'resume') open('conversations')
  else if (name === 'new') {
    await op('new-conversation')
    clear()
    if (input) await op('rename-conversation', { name: input })
  } else if (name === 'voice') document.querySelector<HTMLButtonElement>('.kv-mic')?.click()
  else if (name === 'copy') {
    const last = [...lines].reverse().find((l) => l.role === 'assistant')
    if (!last) throw Error('No answer to copy.')
    await navigator.clipboard.writeText(last.text)
    notify('Copied answer')
  } else if (name === 'quit') await call('quit')
  else if (name === 'daw') {
    if (!Object.hasOwn(daws, input)) throw Error('Choose chat, live, reaper or renoise.')
    if (current().busy) throw Error('Stop the current answer before switching.')
    await start(input as Daw)
  } else if (name === 'status') {
    reply(
      [daws[daw], snapshot?.status?.connection, snapshot?.models?.current?.model, snapshot?.status?.observation]
        .filter(Boolean)
        .join(' · '),
    )
  } else if (name === 'export') {
    const format = rest[0] || 'md'
    if (!['md', 'html', 'json'].includes(format)) throw Error('Use md, html or json.')
    const data = await op<any>('conversation-to-export', { format })
    if (await save(data.name, new TextEncoder().encode(data.text))) notify('Conversation saved')
  } else if (name === 'btw') {
    if (!input) throw Error('Add a question after /btw.')
    reply('Aside · ' + input)
    await op('aside', { id: ++aside, question: input })
  } else if (name === 'steer') {
    if (!input || !(await op<boolean>('steer', { text: input }))) throw Error('No active turn to steer.')
  } else if (['refresh', 'reconnect', 'cancel', 'undo'].includes(name)) {
    const result = await op<any>(name, name === 'undo' && input ? { id: input } : {})
    if (name === 'undo' && result) notify(result.title || 'Change undone')
  } else if (Object.hasOwn(extras, name)) {
    await extras[name].run(
      input,
      (t) => {
        if (current().generation === generation) reply(t)
      },
      snapshot,
    )
  } else throw Error('Unknown command. Type / for a list.')
}

const Bubble = memo(function Bubble({ line }: { line: Line }) {
  const { role, text } = line
  if (role === 'tool')
    return (
      <div className="trace">
        <SquareTerminal />
        {text}
      </div>
    )
  if (role === 'error' || role === 'notice') return <div className={'line ' + role}>{text}</div>
  return (
    <article className={role}>
      <div>
        <b>{role === 'assistant' ? 'Kumi' : role === 'user' ? 'You' : 'Aside'}</b>
        <button title="Copy message" onClick={() => void navigator.clipboard.writeText(text)}>
          <Copy />
        </button>
      </div>
      <div className="words">
        {text
          .split(/(```[^]*?```|\*\*[^*]+\*\*|`[^`\n]+`)/g)
          .map((t, i) =>
            i % 2 === 0 ? (
              t
            ) : t.startsWith('**') ? (
              <b key={i}>{t.slice(2, -2)}</b>
            ) : t.startsWith('```') ? (
              <pre key={i}>{t.slice(3, -3)}</pre>
            ) : (
              <code key={i}>{t.slice(1, -1)}</code>
            ),
          )}
      </div>
    </article>
  )
})

const starters = [
  [
    Sparkles,
    'Give me three variations',
    'In Chord Workshop propose three different voicings. Keep the bass line and let me compare them.',
  ],
  [
    Layers,
    'Build around my project',
    'Read the open project and suggest a progression that works with its tempo, key and current instruments. Try it in Chord Workshop.',
  ],
  [
    WandSparkles,
    'Write a new progression',
    'In Chord Workshop write an eight-chord progression. Start in F minor and surprise me on the way back.',
  ],
] as const

export default function Chat({ open, notify }: Props) {
  const {
    lines,
    busy,
    ready,
    error,
    working,
    draft,
    snapshot,
    pinned,
    files,
    references,
    daw,
    generation,
    composer,
    events,
  } = useChat()
  const area = useRef<HTMLTextAreaElement>(null)
  const scroll = useRef<HTMLDivElement>(null)
  const tail = useRef(true)
  const [candidates, setCandidates] = useState<any[]>([])
  const [index, setIndex] = useState(0)
  const slash = draft.match(/^\/([\w-]*)$/)
  const at = draft.match(/(?:^|\s)@([^@\n]*)$/)
  const query = references.some((r) => at?.[1].startsWith(r.label + ' ')) ? undefined : at?.[1]
  const options = slash
    ? Object.keys(shortcuts)
        .filter((k) => k.startsWith(slash[1]))
        .map((label) => ({ label, detail: shortcuts[label] }))
    : query !== undefined
      ? candidates
      : []
  const choice = index % Math.max(1, options.length)
  const [decided, setDecided] = useState<unknown>(null)
  const offer = events.find((e) => e.type === 'technique')
  const ask = events.find((e) => e.type === 'set-asked')?.ask
  useLayoutEffect(() => {
    if (tail.current && scroll.current) scroll.current.scrollTop = scroll.current.scrollHeight
  }, [lines, working])
  useLayoutEffect(() => {
    const el = area.current!
    el.style.height = 'auto'
    el.style.height = Math.min(el.scrollHeight, 192) + 'px'
  }, [draft])
  useEffect(() => {
    setCandidates([])
    if (query === undefined || !ready) return
    let current = true
    const timeout = setTimeout(
      () =>
        op<any[]>('references', { query, limit: 12 })
          .then((items) => {
            if (current) setCandidates(items)
          })
          .catch(() => {}),
      90,
    )
    return () => {
      current = false
      clearTimeout(timeout)
    }
  }, [query, ready, composer])
  useEffect(() => {
    document.querySelector('.hints .active')?.scrollIntoView({ block: 'nearest' })
  }, [choice])
  const choose = (c: any) => {
    if (slash) patch({ draft: '/' + c.label + ' ' })
    else patch({ references: [...references, c], draft: draft.slice(0, draft.lastIndexOf('@')) + '@' + c.label + ' ' })
    setIndex(0)
    area.current?.focus()
  }
  const fail = (e: unknown) => notify(String(e))
  const send = async () => {
    const text = draft.trim()
    if (!text) return
    patch({ draft: '' })
    tail.current = true
    try {
      if (text.startsWith('/')) await command(text, open, notify)
      else await submit(text)
    } catch (e) {
      if (!current().draft && current().generation === generation) patch({ draft: text })
      fail(e)
    }
  }
  const model = snapshot?.models?.current?.model
  return (
    <section aria-label="Agent chat" className="chat">
      <header className="row">
        <h3 className="grow">Conversation</h3>
        <button title="Conversations" onClick={() => open('conversations')}>
          <History />
        </button>
        <button
          title="New conversation"
          disabled={!ready || busy}
          onClick={() => command('/new', open, notify).catch(fail)}
        >
          <MessageSquarePlus />
        </button>
      </header>
      <div
        ref={scroll}
        className="transcript"
        onScroll={(e) => {
          const s = e.currentTarget
          tail.current = s.scrollHeight - s.scrollTop - s.clientHeight < 64
        }}
      >
        {!!error && (
          <div className="line error">
            {error}
            <div className="row">
              <button onClick={() => start(daw)}>Reconnect</button>
              <button onClick={() => open('terminal')}>Open terminal</button>
            </div>
          </div>
        )}
        {!lines.length && (
          <div className="welcome">
            <img src={new URL('../../docs/assets/kumi-logo.svg', import.meta.url).href} alt="Kumi" />
            <h1>What are we making?</h1>
            <p>Work on the progression together, or ask Kumi about the project open in your DAW.</p>
            {starters.map(([Icon, name, text]) => (
              <button key={name} onClick={() => focusDraft(text)}>
                <Icon />
                {name}
                <ChevronRight />
              </button>
            ))}
            {!native && <p>Browser preview · Use the desktop build to connect a model, DAW or MIDI device.</p>}
            {ready && !model && (
              <button className="tinted" onClick={() => open('models')}>
                Choose a model
              </button>
            )}
          </div>
        )}
        {lines.map((line, i) => (
          <Bubble key={i} line={line} />
        ))}
        {busy && (
          <div className="trace working">
            <span />
            {working || 'Working…'}
          </div>
        )}
      </div>
      {offer?.action === 'offered' && offer !== decided && (
        <div className="cross-project">
          <b>{offer.technique.name}</b> · {offer.technique.fits}
          <div className="row">
            {[true, false].map((keep) => (
              <button
                disabled={busy}
                key={String(keep)}
                onClick={() => {
                  op<boolean>('answer-technique', { keep })
                    .then((ok) => {
                      setDecided(offer)
                      if (!ok) notify('This offer has expired.')
                    })
                    .catch(fail)
                }}
              >
                {keep ? 'Keep technique' : 'Discard'}
              </button>
            ))}
          </div>
        </div>
      )}
      {ask && (
        <div className="cross-project">
          This conversation belongs to another project.
          <div className="row">
            {['open', 'copy', 'cancel'].map((c) => (
              <button key={c} onClick={() => op('answer-set', { choice: c }).catch(fail)}>
                {c}
              </button>
            ))}
          </div>
        </div>
      )}
      <div className="compose">
        {options.length > 0 && (
          <div className="hints">
            {options.map((c, i) => (
              <button key={i} className={choice === i ? 'active' : ''} onClick={() => choose(c)}>
                <b>
                  {slash ? '/' : '@'}
                  {c.label}
                </b>
                <span>{c.detail ?? c.kind}</span>
                {choice === i && <CornerDownLeft />}
              </button>
            ))}
          </div>
        )}
        <div className="tokens">
          {pinned && (
            <button onClick={() => patch({ pinned: null })}>
              {pinned.name || 'Pinned'}
              <X />
            </button>
          )}
          {references.map((r, i) => (
            <button key={i} onClick={() => patch({ references: references.filter((_, j) => i !== j) })}>
              @{r.label}
              <X />
            </button>
          ))}
          {files.map((file, i) => (
            <button key={i} onClick={() => patch({ files: files.filter((_, j) => i !== j) })}>
              {file.name ?? file.path?.split(/[\\/]/).pop() ?? 'File'}
              <X />
            </button>
          ))}
        </div>
        <textarea
          ref={area}
          id="draft"
          aria-label="Message Kumi"
          rows={2}
          placeholder={busy ? 'Steer Kumi…' : 'Message Kumi, / for commands'}
          value={draft}
          onChange={(e) => {
            setIndex(0)
            const text = e.target.value
            patch({ draft: text, references: references.filter((r) => text.includes('@' + r.label)) })
          }}
          onKeyDown={(e) => {
            if (e.nativeEvent.isComposing) return
            if (options.length > 0) {
              if (
                e.key === 'Tab' ||
                (e.key === 'Enter' && !e.shiftKey && (at || !Object.hasOwn(shortcuts, slash?.[1] || '')))
              ) {
                e.preventDefault()
                choose(options[choice])
                return
              }
              if (e.key === 'ArrowUp' || e.key === 'ArrowDown') {
                e.preventDefault()
                setIndex((choice + (e.key === 'ArrowUp' ? -1 : 1) + options.length) % options.length)
                return
              }
              if (e.key === 'Escape') {
                e.preventDefault()
                patch({ draft: slash ? '' : draft.slice(0, draft.lastIndexOf('@')) })
                return
              }
            }
            if (e.key === 'Enter' && !e.shiftKey) {
              e.preventDefault()
              void send()
            }
          }}
        />
        <div className="row compose-controls">
          <button
            title="Attach files"
            disabled={!ready}
            onClick={() =>
              call<any[]>('attachments')
                .then((incoming) => {
                  if (composer === current().composer) patch({ files: [...current().files, ...incoming] })
                })
                .catch(fail)
            }
          >
            <Paperclip />
          </button>
          <button
            title="Mention a track or sound"
            disabled={!ready}
            onClick={() => focusDraft(draft + (draft ? ' ' : '') + '@')}
          >
            <AtSign />
          </button>
          <Voice key={composer} append={(text) => focusDraft((current().draft + ' ' + text).trim())} notify={notify} />
          <div className="grow" />
          {busy && (
            <button className="stop" title="Cancel answer" onClick={() => op('cancel').catch(fail)}>
              <Square fill="currentColor" />
            </button>
          )}
          <button
            className="primary"
            title={busy ? 'Steer' : 'Send'}
            disabled={!draft.trim() || (!ready && !draft.startsWith('/'))}
            onClick={send}
          >
            <ArrowUp />
          </button>
        </div>
      </div>
      <footer className="row">
        <button className="model" onClick={() => open('models')}>
          {model ?? 'Models & sign-in'}
        </button>
        <div className="grow" />
        <button title="Help and shortcuts" onClick={() => open('help')}>
          <CircleHelp />
        </button>
      </footer>
    </section>
  )
}
