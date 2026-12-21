import { useState, useRef, useEffect, type CSSProperties } from 'react'
import {
  ArrowDown,
  ArrowDownToLine,
  ArrowLeft,
  ArrowRight,
  ArrowUp,
  ArrowUpFromLine,
  ArrowRightLeft,
  Check,
  Copy,
  Disc3,
  Dices,
  Headphones,
  Layers2,
  Lock,
  LockOpen,
  Music2,
  Pencil,
  Piano,
  Play,
  Plus,
  Redo2,
  Repeat2,
  Route,
  Shuffle,
  Sparkles,
  Square,
  Trash2,
  Undo2,
  Volume2,
  WandSparkles,
} from 'lucide-react'
import { device, contextSettings } from './device'
import { player } from './playback'
import { useDevice, usePlayer, length, seed, preview, toggle } from './studio'
import * as m from './extensions/chords/engine'
import { Modal } from './Modal'
import { Scenes, Handoff } from './Handoff'
import Output from './Output'
import Roll, { color } from './Roll'
import Modulate from './extensions/chords/Modulate'
import Keyboard from './Keyboard'
import './workshop.css'

type Props = { notify: (s: string) => void; ask: (s: string) => void }
const panels = ['In key', 'Next chord', 'Voicing', 'Rhythm', 'Keyboard', 'Modulate'] as const
type Panel = (typeof panels)[number]
type Popup = 'MIDI output' | 'Export MIDI' | 'Scenes' | 'Write chords'
const symbols = (s: m.State) => s.slots.map((x) => x.name).join(' ')
const accent = (n: number) => ({ '--tint': color(n) }) as CSSProperties

export default function Workshop({ notify, ask }: Props) {
  const doc = useDevice()
  const play = usePlayer()
  const { project, history, undone, takes, comparing } = doc
  const state = device.viewed()
  const { slots, bpm, key, scale, pattern } = state
  const idx = Math.max(
    0,
    slots.findIndex((s) => s.id === doc.selected),
  )
  const slot = slots[idx]
  const { id, locked } = slot
  const isTake = comparing !== -1
  const [loop, setLoop] = useState(true)
  const [panel, setPanel] = useState<Panel>('In key')
  const [popup, setPopup] = useState<Popup>()
  const [words, setWords] = useState('')
  const writing = useRef(0)
  const [sevenths, setSevenths] = useState(true)
  const [insert, setInsert] = useState(false)
  const [shuffle, setShuffle] = useState(false)
  const importRef = useRef<HTMLInputElement>(null)
  const cardList = useRef<HTMLDivElement>(null)
  useEffect(() => {
    const el = cardList.current?.children[idx] as HTMLElement | undefined
    const parent = cardList.current
    if (!el || !parent) return
    const { left, right } = el.getBoundingClientRect()
    const bounds = parent.getBoundingClientRect()
    if (right > bounds.right) parent.scrollLeft += right - bounds.right
    else if (left < bounds.left) parent.scrollLeft -= bounds.left - left
  }, [idx, slots.length])
  useEffect(() => {
    if (typeof window.requestIdleCallback === 'function') {
      const handle = requestIdleCallback(player.prepare)
      return () => cancelIdleCallback(handle)
    }
    const timer = window.setTimeout(player.prepare, 350)
    return () => clearTimeout(timer)
  }, [])
  const track = project?.tracks.find((t) => t.id === play.route?.trackId)
  const close = () => setPopup(undefined)
  const fail = (e: unknown) => notify(e instanceof Error ? e.message : String(e))
  const run = (fn: () => void | Promise<void>) => {
    try {
      void Promise.resolve(fn()).catch(fail)
    } catch (e) {
      fail(e)
    }
  }
  const edit = (a: m.Action) =>
    run(() => {
      if (isTake) throw Error('Keep this take or return to Current before editing.')
      device.edit(a)
    })
  const listen = (s: m.Slot) => run(() => preview(s))
  const select = (s: m.Slot) => {
    device.select(s.id)
    if (!play.playing || !play.repeat) listen(s)
  }
  useEffect(() => {
    const keyDown = (e: KeyboardEvent) => {
      if (
        e.defaultPrevented ||
        e.isComposing ||
        document.querySelector('dialog[open]') ||
        (e.target as HTMLElement).closest('input,textarea,select,[contenteditable]')
      )
        return
      if (e.code === 'Space' && !e.repeat) {
        e.preventDefault()
        run(() => toggle(loop))
      }
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'z') {
        e.preventDefault()
        run(() => device.undo(e.shiftKey))
      }
    }
    document.addEventListener('keydown', keyDown)
    return () => document.removeEventListener('keydown', keyDown)
  }, [loop, notify])
  const choices = panel === 'Next chord' ? m.suggest(state, idx) : m.diatonic(state, sevenths)
  const thisKey = m.detectKeys(slots.flatMap((s) => s.notes))[0]
  const piano = m.scaleNotes(state)
  const add = (choice: m.Slot) => {
    if (isTake) return
    const { root, quality, notes } = choice
    edit(insert ? { type: 'add', root, quality, notes, after: id } : { type: 'replace', id, root, quality, notes })
    if (!play.playing || !play.repeat) listen(choice)
  }
  return (
    <section className="workshop" aria-label="Chord Workshop">
      <div className="work-inner">
        <header className="work-head row">
          <div className="device-symbol">
            <Piano />
          </div>
          <div className="grow">
            <h2>Chord Workshop</h2>
            <small>
              {project?.name || 'Scratchpad'}
              {project?.meter ? ' · ' + project.meter : ''}
              {doc.dirty ? ' · Unsaved changes' : ''}
            </small>
          </div>
          <button title="Scenes and recent edits" onClick={() => setPopup('Scenes')}>
            <Layers2 />
            <span>Scenes</span>
          </button>
          <button title="Import MIDI" onClick={() => importRef.current?.click()}>
            <ArrowUpFromLine />
            <span>Import</span>
          </button>
          <input
            hidden
            ref={importRef}
            type="file"
            accept=".mid,.midi,audio/midi"
            onChange={(e) => {
              const f = e.target.files?.[0]
              e.target.value = ''
              if (!f) return
              const rev = doc.revision
              run(async () => {
                if (f.size > 2_097_152) throw Error('Choose a MIDI file up to 2 MB.')
                const next = m.importMidi(new Uint8Array(await f.arrayBuffer()))
                if (device.get().revision !== rev) throw Error('The progression changed. Choose the file again.')
                if (slots.some((s) => s.locked) && !confirm('Replace the entire progression, including locked chords?'))
                  return
                device.replace(next, 'Import MIDI')
              })
            }}
          />
          <button className="secondary" onClick={() => setPopup('Export MIDI')} title="Export MIDI">
            <ArrowDownToLine />
            MIDI
          </button>
        </header>
        <div className="transport row">
          <button
            className="primary transport-main"
            title={play.playing ? 'Stop (Space)' : 'Play (Space)'}
            onClick={() => run(() => toggle(loop))}
          >
            {play.playing ? <Square fill="currentColor" /> : <Play fill="currentColor" />}
          </button>
          <button
            className={loop ? 'active' : ''}
            title={loop ? 'Loop on' : 'Loop off'}
            aria-pressed={loop}
            onClick={() => {
              setLoop(!loop)
              if (play.playing) run(() => player.play(state, !loop))
            }}
          >
            <Repeat2 />
          </button>
          <label title="Tempo" className="speed">
            <input
              key={bpm}
              aria-label="Tempo"
              type="number"
              min={30}
              max={300}
              step="any"
              defaultValue={bpm}
              onBlur={(e) => {
                edit({ type: 'settings', bpm: e.currentTarget.valueAsNumber })
                e.currentTarget.value = String(device.viewed().bpm)
              }}
              onKeyDown={(e) => {
                if (e.key === 'Enter') e.currentTarget.blur()
              }}
            />{' '}
            BPM
          </label>
          <span className="split" />
          <div className="join">
            <select aria-label="Key" value={key} onChange={(e) => edit({ type: 'settings', key: +e.target.value })}>
              {m.keys.map((n, i) => (
                <option key={i} value={i}>
                  {n}
                </option>
              ))}
            </select>
            <select
              aria-label="Scale"
              value={scale}
              onChange={(e) => edit({ type: 'settings', scale: e.target.value })}
            >
              {m.scales.map((n) => (
                <option key={n}>{n}</option>
              ))}
            </select>
          </div>
          {project && (project.tempo || project.key) && (
            <button
              title="Use project BPM, key and scale where available"
              onClick={() => edit(contextSettings(project))}
            >
              <Disc3 />
            </button>
          )}
          <div className="grow" />
          <button className="route" title="MIDI output and target track" onClick={() => setPopup('MIDI output')}>
            {play.route ? <Route /> : <Volume2 />}
            <span>
              {play.route ? `${track?.name ?? play.route.port.name} · Ch ${play.route.channel}` : 'Local piano'}
            </span>
          </button>
        </div>
        <div className="row part">
          <h3>Progression</h3>
          <small>{length(state)} beats</small>
          {play.pending && <em>Next loop</em>}
          <div className="grow" />
          <button title="Undo chord edit" disabled={!history.length} onClick={() => device.undo()}>
            <Undo2 />
          </button>
          <button title="Redo chord edit" disabled={!undone.length} onClick={() => device.undo(true)}>
            <Redo2 />
          </button>
          <span className="split" />
          <button
            title="Type a progression"
            onClick={() => {
              writing.current = doc.revision
              setWords(symbols(state))
              setPopup('Write chords')
            }}
          >
            <Pencil />
            <span>Type</span>
          </button>
          <button
            title="Generate a fresh progression, respecting locks"
            onClick={() => edit({ type: 'generate', count: slots.length, seed: seed(), sevenths })}
          >
            <Dices />
            <span>Generate</span>
          </button>
          <button
            className="tinted"
            title="Compare three takes"
            onClick={() => run(() => device.propose(seed(), shuffle ? 'harmony' : 'voicing'))}
          >
            <Shuffle />
            Vary
          </button>
        </div>
        {!!takes.length && (
          <div className="row compare">
            {['Current', ...takes.map((x) => x.label)].map((name, i) => (
              <button key={i} className={comparing === i - 1 ? 'active' : ''} onClick={() => device.compare(i - 1)}>
                {name}
              </button>
            ))}
            <div className="grow" />
            <button className="primary" disabled={!isTake} onClick={() => run(() => device.accept(comparing))}>
              <Check />
              Keep take
            </button>
          </div>
        )}
        <div className="cards" ref={cardList}>
          {slots.map((s, i) => (
            <div
              key={s.id}
              className={`card ${i === idx ? 'chosen' : ''}`}
              style={accent(i)}
              draggable={!s.locked && !isTake}
              onDragStart={(e) => e.dataTransfer.setData('text/plain', s.id)}
              onDragOver={(e) => e.preventDefault()}
              onDrop={(e) => {
                e.preventDefault()
                const source = e.dataTransfer.getData('text/plain')
                if (slots.some((x) => x.id === source)) edit({ type: 'move', id: source, to: i })
              }}
            >
              <button
                className="card-face"
                onClick={() => select(s)}
                aria-pressed={i === idx}
                title={`${s.name} · ${s.notes.map(m.noteName).join(' ')}`}
              >
                <small>{String(i + 1).padStart(2, '0')}</small>
                <strong className={s.name.length > 6 ? 'long' : ''}>{s.name}</strong>
                <span>
                  {s.beats} {s.beats === 1 ? 'beat' : 'beats'}
                </span>
              </button>
              <button
                className="pin"
                disabled={isTake}
                title={(s.locked ? 'Unlock ' : 'Lock ') + s.name}
                onClick={() => edit({ type: 'lock', id: s.id, locked: !s.locked })}
              >
                {s.locked ? <Lock /> : <LockOpen />}
              </button>
            </div>
          ))}
          <button
            className="add-card"
            title="Append the next suggested chord"
            disabled={isTake}
            onClick={() => {
              const { root, quality, notes } = m.suggest(state, slots.length - 1)[0] ?? slot
              edit({ type: 'add', root, quality, notes })
            }}
          >
            <Plus />
          </button>
        </div>
        <Roll state={state} selected={id} select={device.select} />
        <div className="row selection" style={accent(idx)}>
          <button title="Hear selected chord" onClick={() => listen(slot)}>
            <Headphones />
            {slot.name}
          </button>
          <small title="Pitches">{slot.notes.map(m.noteName).join('  ')}</small>
          <div className="grow" />
          <label title="Duration">
            <select
              disabled={locked || isTake}
              value={slot.beats}
              aria-label="Duration"
              onChange={(e) => edit({ type: 'duration', id, beats: Number(e.target.value) })}
            >
              {Array.from({ length: 64 }, (_, i) => (i + 1) / 4).map((n) => (
                <option key={n} value={n}>
                  {n} {n === 1 ? 'beat' : 'beats'}
                </option>
              ))}
            </select>
          </label>
          <button
            title="Move left"
            disabled={!idx || locked || isTake}
            onClick={() => edit({ type: 'move', id, to: idx - 1 })}
          >
            <ArrowLeft />
          </button>
          <button
            title="Move right"
            disabled={idx === slots.length - 1 || locked || isTake}
            onClick={() => edit({ type: 'move', id, to: idx + 1 })}
          >
            <ArrowRight />
          </button>
          <button title="Duplicate chord" disabled={isTake} onClick={() => edit({ type: 'duplicate', id })}>
            <Copy />
          </button>
          <button
            title="Remove chord"
            disabled={slots.length === 1 || locked || isTake}
            onClick={() => edit({ type: 'remove', id })}
          >
            <Trash2 />
          </button>
        </div>

        <div className="editor">
          <div className="row tabs">
            {panels.map((p) => (
              <button key={p} className={p === panel ? 'selected' : ''} onClick={() => setPanel(p)}>
                {p}
              </button>
            ))}
          </div>
          {(panel === 'In key' || panel === 'Next chord') && (
            <>
              <div className="row options">
                <select
                  aria-label="Insert or replace"
                  value={insert ? 'insert' : 'replace'}
                  onChange={(e) => setInsert(e.target.value === 'insert')}
                >
                  <option value="replace">Replace {slot.name}</option>
                  <option value="insert">Add after {slot.name}</option>
                </select>
                {panel === 'In key' && (
                  <button className={sevenths ? 'active' : ''} onClick={() => setSevenths(!sevenths)}>
                    7ths
                  </button>
                )}
                <div className="grow" />
                <button
                  title="Apply the most likely key to the suggestions"
                  onClick={() => edit({ type: 'settings', key: thisKey.key, scale: thisKey.scale })}
                >
                  <WandSparkles />
                  Detect · {m.keys[thisKey.key]} {thisKey.scale}
                </button>
              </div>
              <div className="pads">
                {choices.map((c, i) => (
                  <div key={i}>
                    <button
                      className="pad"
                      disabled={(locked && !insert) || isTake}
                      onClick={() => add(c)}
                      title={c.notes.map(m.noteName).join(' ')}
                    >
                      <b>{c.name}</b>
                      <small>
                        {panel === 'In key'
                          ? (['I', 'II', 'III', 'IV', 'V', 'VI', 'VII', 'VIII'][i] ?? i + 1)
                          : piano.includes(c.root)
                            ? 'In key'
                            : 'Borrowed'}
                      </small>
                    </button>
                    <button className="ear" title={'Preview ' + c.name} onClick={() => listen(c)}>
                      <Play />
                    </button>
                  </div>
                ))}
              </div>
            </>
          )}
          {panel === 'Voicing' && (
            <>
              <div className="row controls">
                <b>{slot.name}</b>
                {(['invert', 'octave'] as const).map((type) => (
                  <div className="row" key={type}>
                    {type === 'invert' ? 'Invert' : 'Octave'}
                    {([-1, 1] as const).map((direction) => (
                      <button
                        key={direction}
                        title={type + (direction < 0 ? ' down' : ' up')}
                        onClick={() => edit({ type, id, direction })}
                      >
                        {direction < 0 ? <ArrowDown /> : <ArrowUp />}
                      </button>
                    ))}
                  </div>
                ))}
                {(['close', 'open', 'drop2'] as const).map((mode) => (
                  <button key={mode} onClick={() => edit({ type: 'voice', id, mode })}>
                    {mode === 'drop2' ? 'Drop 2' : mode}
                  </button>
                ))}
              </div>
              <div className="row controls">
                <button className="tinted" onClick={() => edit({ type: 'smooth' })}>
                  <WandSparkles />
                  Smooth changes
                </button>
                <button onClick={() => run(() => device.propose(seed(), 'voicing', id))}>
                  <Shuffle />
                  Vary {slot.name}
                </button>
                <label>
                  Transpose{' '}
                  <select value={0} onChange={(e) => edit({ type: 'transpose', semitones: Number(e.target.value) })}>
                    {Array.from({ length: 25 }, (_, i) => i - 12).map((n) => (
                      <option value={n} key={n}>
                        {n > 0 ? '+' : ''}
                        {n}
                      </option>
                    ))}
                  </select>
                </label>
              </div>
            </>
          )}
          {panel === 'Rhythm' && (
            <>
              <div className="row controls">
                {m.patterns.map((p) => (
                  <button
                    key={p}
                    className={pattern === p ? 'active' : ''}
                    onClick={() => edit({ type: 'settings', pattern: p })}
                  >
                    {m.patternNames[p]}
                  </button>
                ))}
              </div>
              <div className="row controls sliders">
                {(['velocity', 'swing', 'gate'] as const).map((k) => (
                  <label key={k}>
                    {k} · {k === 'velocity' ? state[k] : Math.round(100 * state[k]) + '%'}
                    <input
                      type="range"
                      min={k === 'velocity' ? 1 : k === 'swing' ? 0 : 10}
                      max={k === 'velocity' ? 127 : 100}
                      value={state[k] * (k === 'velocity' ? 1 : 100)}
                      onChange={(e) =>
                        edit({ type: 'settings', [k]: Number(e.target.value) / (k === 'velocity' ? 1 : 100) })
                      }
                    />
                  </label>
                ))}
              </div>
            </>
          )}
          {panel === 'Keyboard' && <Keyboard {...{ notify, slot, edit, listen }} />}
          {panel === 'Modulate' && <Modulate {...{ state, slot, edit, notify }} disabled={isTake} />}
        </div>
        <footer className="row">
          <button
            title="Ask Kumi to work on this selection"
            onClick={() =>
              ask(
                `Use Chord Workshop to suggest three alternatives for ${slot.name} at position ${idx + 1}. Keep the other chords as they are.`,
              )
            }
          >
            <Sparkles />
            Ask Kumi
          </button>
          <div className="grow" />
          <button title="Choose what Vary changes" onClick={() => setShuffle(!shuffle)}>
            <ArrowRightLeft />
            Vary {shuffle ? 'harmony' : 'voicing'}
          </button>
          <button onClick={() => setPanel('Rhythm')}>
            <Music2 />
            {m.patternNames[pattern]}
          </button>
        </footer>
      </div>
      {popup && (
        <Modal title={popup} close={close}>
          {popup === 'MIDI output' ? (
            <Output {...{ notify, ask, close }} />
          ) : popup === 'Export MIDI' ? (
            <Handoff notify={notify} />
          ) : popup === 'Scenes' ? (
            <Scenes {...{ notify, close }} />
          ) : (
            <form
              className="dialog-body"
              onSubmit={(e) => {
                e.preventDefault()
                run(() => {
                  if (isTake) throw Error('Return to Current first.')
                  if (device.get().revision !== writing.current)
                    throw Error(
                      'The progression changed while you were typing. Copy your draft and reopen this editor to review the new chords.',
                    )
                  device.edit({ type: 'progression', chords: words.trim().split(/[,\s|]+/) })
                  close()
                })
              }}
            >
              <p>Type one chord per step. Use spaces or bars to separate them.</p>
              <input
                autoFocus
                aria-label="Chord symbols"
                value={words}
                onChange={(e) => setWords(e.target.value)}
                placeholder="Fm9 Dbmaj7 Ab/C Eb6"
              />
              <button className="primary">Use progression</button>
            </form>
          )}
        </Modal>
      )}
    </section>
  )
}
