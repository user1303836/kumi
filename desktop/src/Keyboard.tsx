import { useState, useEffect } from 'react'
import { listen as subscribe } from '@tauri-apps/api/event'
import { ChevronLeft, ChevronRight, Play } from 'lucide-react'
import { call, native } from './bridge'
import type { Port } from './playback'
import { detect, noteName, type Slot, type Action } from './extensions/chords/engine'

type Props = { slot: Slot; notify: (s: string) => void; listen: (slot: Slot) => void; edit: (a: Action) => void }
const black = (n: number) => [1, 3, 6, 8, 10].includes(n % 12)
let inputOps = Promise.resolve()
function input(port: string | null) {
  inputOps = inputOps.catch(() => {}).then(() => call('midi_listen', { port }))
  return inputOps
}

export default function Keyboard({ slot, edit, notify, listen }: Props) {
  const [notes, setNotes] = useState(slot.notes)
  const [base, setBase] = useState(36)
  const [port, setPort] = useState('')
  const [ports, setPorts] = useState<Port[]>([])
  const [melody, setMelody] = useState<number[]>([])
  const [record, setRecord] = useState(false)
  useEffect(() => {
    setNotes(slot.notes)
  }, [slot.notes])
  useEffect(() => {
    if (native)
      call<Port[]>('midi_inputs')
        .then(setPorts)
        .catch((e) => notify(String(e)))
  }, [notify])
  useEffect(() => {
    if (!port) return
    let active = true
    let held: number[] = []
    const pending = subscribe<{ port: string; notes: number[] }>('midi-notes', ({ payload }) => {
      if (!active || payload.port !== port) return
      if (record) {
        const fresh = payload.notes.filter((n) => !held.includes(n))
        if (fresh.length) setMelody((previous) => [...previous, ...fresh].slice(0, 32))
      } else if (payload.notes.length >= held.length && payload.notes.length) setNotes(payload.notes.slice(0, 12))
      held = payload.notes
    })
    void pending
      .then(() => {
        if (active) return input(port)
      })
      .catch((e) => {
        if (active) {
          notify(String(e))
          setPort('')
        }
      })
    return () => {
      active = false
      void pending.then((f) => f()).catch(() => {})
      void input(null).catch(() => {})
    }
  }, [port, record, notify])
  let white = 0
  return (
    <div className="piano">
      <div className="row">
        <button className={record ? '' : 'active'} onClick={() => setRecord(false)}>
          Chord
        </button>
        <button className={record ? 'active' : ''} onClick={() => setRecord(true)}>
          Melody
        </button>
        {native && (
          <select aria-label="MIDI keyboard" value={port} onChange={(e) => setPort(e.target.value)}>
            <option value="">No MIDI in</option>
            {ports.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
              </option>
            ))}
          </select>
        )}
        <div className="grow" />
        <button disabled={base <= 0} onClick={() => setBase(base - 12)} title="Lower octave">
          <ChevronLeft />
        </button>
        <button disabled={base >= 84} onClick={() => setBase(base + 12)} title="Higher octave">
          <ChevronRight />
        </button>
      </div>
      <div className="keys">
        {Array.from({ length: 37 }, (_, i) => base + i).map((n) => {
          const dark = black(n)
          const left = dark ? white - 0.32 : white++
          return (
            <button
              key={n}
              title={noteName(n)}
              style={{ left: (left * 100) / 22 + '%', width: ((dark ? 0.64 : 1) * 100) / 22 + '%' }}
              className={(dark ? 'black' : 'white') + ((record ? melody : notes).includes(n) ? ' lit' : '')}
              onClick={() => {
                if (record) setMelody([...melody, n].slice(0, 32))
                else if (notes.includes(n)) setNotes(notes.filter((x) => x !== n))
                else if (notes.length < 12) setNotes([...notes, n].sort((a, b) => a - b))
                listen({ ...slot, notes: [n], beats: 0.75 })
              }}
            >
              {n % 12 === 0 && noteName(n)}
            </button>
          )
        })}
      </div>
      <div className="row">
        <b>{record ? 'Melody' : notes.length ? detect(notes) : 'Play notes'}</b>
        <small className="grow">{(record ? melody : notes).map(noteName).join(' ')}</small>
        <button onClick={() => (record ? setMelody([]) : setNotes([]))}>Clear</button>
        {!record && (
          <button title="Hear notes" disabled={!notes.length} onClick={() => listen({ ...slot, notes })}>
            <Play />
          </button>
        )}
        <button
          className="primary"
          disabled={record ? !melody.length : slot.locked || !notes.length}
          onClick={() => edit(record ? { type: 'harmonize', melody } : { type: 'notes', notes, id: slot.id })}
        >
          {record ? 'Harmonize' : 'Use notes'}
        </button>
      </div>
    </div>
  )
}
