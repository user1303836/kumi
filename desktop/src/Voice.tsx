import { Channel } from '@tauri-apps/api/core'
import { Mic, Square } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { call } from './bridge.ts'
import { device } from './device.ts'
import { Modal } from './Modal.tsx'
import './voice.css'

type Props = { append: (text: string) => void; notify: (text: string) => void }
type Options = {
  id: number
  language: string
  systemLanguage: string
  microphone: string | null
  microphones: string[]
}
type Update =
  { phase: 'listening'; level: number; seconds: number } | { phase: 'writing' } | { phase: 'progress'; text: string }
type Phase = 'closed' | 'loading' | 'ready' | 'starting' | 'listening' | 'stopping' | 'writing' | 'error'

function languageName(code: string) {
  if (code === 'auto') return 'Detect automatically'
  if (code === 'en') return 'English'
  try {
    return new Intl.DisplayNames(undefined, { type: 'language' }).of(code) ?? code
  } catch {
    return code
  }
}

function elapsed(seconds: number) {
  return Math.floor(seconds / 60) + ':' + String(Math.floor(seconds % 60)).padStart(2, '0')
}

export default function Voice({ append, notify }: Props) {
  const [phase, setPhase] = useState<Phase>('closed')
  const [options, setOptions] = useState<Options>()
  const [language, setLanguage] = useState('')
  const [microphone, setMic] = useState('')
  const [detail, setDetail] = useState('')
  const [seconds, setSeconds] = useState(0)
  const [levels, setLevels] = useState<number[]>([])
  const generation = useRef(0)
  const ticket = useRef<number | null>(null)
  const host = useRef({ append, notify })
  useEffect(() => {
    host.current = { append, notify }
  }, [append, notify])

  function cancel() {
    ++generation.current
    const id = ticket.current
    ticket.current = null
    if (id !== null) void call('voice_cancel', { id }).catch((error) => host.current.notify(String(error)))
  }
  useEffect(() => cancel, [])
  function close() {
    cancel()
    setPhase('closed')
  }

  async function open() {
    const stamp = ++generation.current
    setPhase('loading')
    setDetail('')
    try {
      const result = await call<Options>('voice_options')
      if (stamp !== generation.current) return
      ticket.current = result.id
      setOptions(result)
      setLanguage(result.language)
      setMic(result.microphone ?? '')
      setPhase('ready')
    } catch (error) {
      if (stamp === generation.current) {
        setDetail(String(error))
        setPhase('error')
      }
    }
  }

  async function record() {
    if (!options || phase !== 'ready') return
    const stamp = generation.current
    const project = device.get().project
    const names =
      project?.tracks
        .map((t) => t.name)
        .filter((name) => name && name.length <= 40)
        .slice(0, 12) ?? []
    const take = { id: options.id, language, microphone: microphone || null, daw: project?.daw, names }
    const updates = new Channel<Update>()
    setDetail('')
    setLevels([])
    setSeconds(0)
    setPhase('starting')
    updates.onmessage = (update) => {
      if (stamp !== generation.current) return
      if (update.phase === 'progress') {
        setDetail(update.text)
      } else if (update.phase === 'listening') {
        setPhase((previous) => (previous === 'starting' ? 'listening' : previous))
        setDetail('')
        setSeconds(update.seconds)
        setLevels((old) => [...old.slice(-31), update.level])
      } else {
        setPhase('writing')
        setDetail('')
      }
    }
    try {
      const words = await call<string | null>('voice_record', { take, updates })
      if (stamp !== generation.current) return
      ticket.current = null
      close()
      if (words) host.current.append(words)
    } catch (error) {
      if (stamp === generation.current) {
        cancel()
        setDetail(String(error))
        setPhase('error')
      }
    }
  }

  async function stop() {
    const id = ticket.current
    if (id === null || phase !== 'listening') return
    setPhase('stopping')
    try {
      await call('voice_stop', { id })
    } catch (error) {
      if (ticket.current === id) {
        close()
        host.current.notify(String(error))
      }
    }
  }

  const listening = phase === 'listening'
  const label = {
    loading: 'Looking for microphones…',
    ready: '',
    starting: 'Opening microphone…',
    listening: 'Listening',
    stopping: 'Stopping…',
    writing: 'Transcribing locally…',
    closed: '',
    error: '',
  }[phase]
  return (
    <>
      <button
        className="kv-mic"
        type="button"
        aria-label="Dictate a message"
        title="Dictate a message"
        aria-haspopup="dialog"
        onClick={open}
      >
        <Mic size={16} />
      </button>
      {phase !== 'closed' &&
        createPortal(
          <Modal title="Dictate a message" close={close}>
            <div className="kv" onKeyDown={(event) => event.stopPropagation()}>
              {phase === 'ready' && options && (
                <>
                  <label>
                    Microphone
                    <select value={microphone} onChange={(e) => setMic(e.target.value)}>
                      <option value="">System default</option>
                      {options.microphones.map((name) => (
                        <option key={name} value={name}>
                          {name}
                        </option>
                      ))}
                    </select>
                  </label>
                  <label>
                    Spoken language
                    <select value={language} onChange={(e) => setLanguage(e.target.value)}>
                      {[...new Set(['en', options.systemLanguage, options.language, 'auto'])].map((code) => (
                        <option key={code} value={code}>
                          {languageName(code)}
                        </option>
                      ))}
                    </select>
                  </label>
                  <p>
                    Kumi transcribes on this computer and adds the words to your draft. First use may download speech
                    tools and a model.
                  </p>
                </>
              )}
              {label && (
                <div className="kv-status">
                  <strong role="status">{label}</strong>
                  {listening && <time>{elapsed(seconds)} / 2:00</time>}
                </div>
              )}
              {listening && (
                <>
                  <div className="kv-levels" aria-hidden="true">
                    {levels.map((level, i) => (
                      <i key={i} style={{ height: Math.max(5, level * 100) + '%' }} />
                    ))}
                  </div>
                  <p>Stop when you’re done, or pause for three seconds. Recording ends after two minutes.</p>
                </>
              )}
              {detail && <p role={phase === 'error' ? 'alert' : undefined}>{detail}</p>}
              <div className="kv-actions">
                <button type="button" onClick={close}>
                  {phase === 'error' ? 'Close' : 'Cancel'}
                </button>
                {phase === 'ready' && (
                  <button type="button" className="kv-primary" onClick={record}>
                    <Mic size={15} /> Record
                  </button>
                )}
                {listening && (
                  <button type="button" className="kv-primary" onClick={stop}>
                    <Square size={13} fill="currentColor" /> Stop and insert
                  </button>
                )}
                {phase === 'error' && (
                  <button type="button" className="kv-primary" onClick={open}>
                    Try again
                  </button>
                )}
              </div>
            </div>
          </Modal>,
          document.body,
        )}
    </>
  )
}
