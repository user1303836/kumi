import { useEffect, useRef, useState } from 'react'
import { ArrowDownToLine, GripVertical, Plus, Trash2 } from 'lucide-react'
import { call, native, save } from './bridge'
import { device } from './device'
import { midi } from './extensions/chords/engine'
import { length, useDevice, usePlayer } from './studio'

export function Handoff({ notify }: { notify: (text: string) => void }) {
  const state = device.viewed()
  const meter = useDevice().project?.meter
  const channel = usePlayer().route?.channel ?? 1
  const [file, setFile] = useState('')
  const [busy, setBusy] = useState(false)
  const down = useRef<number[] | null>(null)
  useEffect(() => {
    setFile('')
  }, [state, channel, meter])
  const prepare = async () => {
    try {
      setBusy(true)
      const path = await call<string>('prepare_midi', { bytes: Array.from(midi(state, channel, meter)) })
      if (state === device.viewed()) setFile(path)
    } catch (err) {
      notify(String(err))
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="dialog-body">
      <h3>{state.slots.map((s) => s.name).join('  ·  ')}</h3>
      <p>
        {length(state)} beats · {state.bpm} BPM · channel {channel}. The file includes the rhythm, voicings and dynamics
        you’re hearing.
      </p>
      <button
        className="primary"
        onClick={() =>
          void save('Kumi chords.mid', midi(state, channel, meter))
            .then((p) => {
              if (p) notify('Saved ' + p)
            })
            .catch((e) => notify(String(e)))
        }
      >
        <ArrowDownToLine />
        Save MIDI file
      </button>
      {native && (
        <>
          <p>Or make a permanent copy in Kumi’s MIDI folder to drag into your project.</p>
          {!file ? (
            <button className="secondary" disabled={busy} onClick={prepare}>
              Prepare for dragging
            </button>
          ) : (
            <div
              className="dragfile"
              title={file}
              onPointerDown={(e) => {
                if (e.button === 0) {
                  e.currentTarget.setPointerCapture(e.pointerId)
                  down.current = [e.clientX, e.clientY]
                }
              }}
              onPointerUp={() => {
                down.current = null
              }}
              onPointerCancel={() => {
                down.current = null
              }}
              onPointerMove={(e) => {
                if (
                  !(e.buttons & 1) ||
                  !down.current ||
                  Math.hypot(e.clientX - down.current[0], e.clientY - down.current[1]) < 4
                )
                  return
                down.current = null
                e.currentTarget.releasePointerCapture(e.pointerId)
                call('drag_midi', { file }).catch((error) => notify(String(error)))
              }}
            >
              <GripVertical />
              Drag this MIDI clip into your DAW
            </div>
          )}
        </>
      )}
    </div>
  )
}

export function Scenes({ close, notify }: { close: () => void; notify: (text: string) => void }) {
  const { scenes, history, recovered } = useDevice()
  const [title, setTitle] = useState('')
  return (
    <div className="dialog-body">
      <form
        className="row"
        onSubmit={(e) => {
          e.preventDefault()
          try {
            device.keep(title)
            setTitle('')
          } catch (error) {
            notify(String(error))
          }
        }}
      >
        <input
          placeholder={'Scene ' + (scenes.length + 1)}
          value={title}
          maxLength={48}
          onChange={(e) => setTitle(e.target.value)}
        />
        <button className="primary">
          <Plus />
          Save current
        </button>
      </form>
      {scenes.map(({ state, label }, i) => (
        <div key={i} className="row scn">
          <button
            onClick={() => {
              device.replace(state, 'Recall ' + label)
              close()
            }}
          >
            <b>{label}</b>
            {state.slots.map((s) => s.name).join(' ')}
          </button>
          <button
            title="Remove scene"
            onClick={() => {
              if (confirm('Remove “' + label + '”?')) device.removeScene(i)
            }}
          >
            <Trash2 />
          </button>
        </div>
      ))}
      <p>
        Save up to 12 ideas per project. Recalling a scene replaces the whole progression, including locks. You can undo
        that change.
      </p>
      {recovered.length > 0 && (
        <>
          <h3>Before the project was saved</h3>
          <p>This file already had a progression. You can recall the earlier draft or any of its scenes here.</p>
          {recovered.map(({ label, state }, i) => (
            <div className="row scn" key={i}>
              <button
                onClick={() => {
                  device.replace(state, 'Restore ' + label)
                  close()
                }}
              >
                <b>{label}</b>
                {state.slots.map((s) => s.name).join(' ')}
              </button>
            </div>
          ))}
        </>
      )}
      {!!history.length && (
        <>
          <h3>Recent edits</h3>
          {history.slice(0, 10).map((x) => (
            <p key={x.revision}>
              {x.actor} · {x.label} · v{x.revision}
            </p>
          ))}
        </>
      )}
    </div>
  )
}
