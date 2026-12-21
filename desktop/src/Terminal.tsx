import { invoke, isTauri } from '@tauri-apps/api/core'
import type { Terminal as XTerm } from '@xterm/xterm'
import { ArrowLeft, SquareTerminal } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import './terminal.css'

type Props = { daw: string; onExit: () => void }
type Phase = 'opening' | 'ready' | 'stopping' | 'failed'

export default function Terminal({ daw, onExit }: Props) {
  const host = useRef<HTMLDivElement>(null)
  const exit = useRef(onExit)
  const controls = useRef<{ focus(): void; stop(): void } | null>(null)
  const [phase, setPhase] = useState<Phase>('opening')
  const [error, setError] = useState('')
  const [confirming, setConfirming] = useState(false)

  useEffect(() => {
    exit.current = onExit
  }, [onExit])

  useEffect(() => {
    const element = host.current!
    let disposed = false
    let closing = false
    let id: number | undefined
    let emulator: XTerm | undefined
    let observer: ResizeObserver | undefined
    let frame = 0
    let queue = Promise.resolve()

    function send(command: 'terminal_input' | 'terminal_resize', args: Record<string, unknown>) {
      // Preserve the order of pastes and keystrokes across asynchronous invokes.
      queue = queue
        .then(async () => {
          if (!disposed && !closing && id !== undefined) await invoke(command, { id, ...args })
        })
        .catch((reason) => {
          if (!disposed && !closing) setError(String(reason))
        })
    }

    async function stop() {
      if (closing || disposed) return
      closing = true
      setPhase('stopping')
      try {
        if (id !== undefined) await invoke('terminal_stop', { id })
        id = undefined
        if (!disposed) exit.current()
      } catch (reason) {
        closing = false
        if (!disposed) {
          setPhase('failed')
          setError(String(reason))
        }
      }
    }

    async function open() {
      setPhase('opening')
      setConfirming(false)
      setError('')
      controls.current = { focus: () => emulator?.focus(), stop }
      if (!isTauri()) throw new Error('Open Kumi Desktop to run the terminal.')
      // Studio's first frame has no dependency on a terminal emulator.
      const [{ Terminal: Emulator }, { FitAddon }] = await Promise.all([
        import('@xterm/xterm'),
        import('@xterm/addon-fit'),
        import('@xterm/xterm/css/xterm.css'),
      ])
      if (disposed) return
      const term = new Emulator({
        fontFamily: 'ui-monospace, "SF Mono", Menlo, Consolas, monospace',
        fontSize: 14,
        lineHeight: 1.18,
        cursorBlink: true,
        cursorStyle: 'bar',
        logLevel: 'off',
        altClickMovesCursor: false,
        scrollback: 1200,
        theme: { background: '#101214', foreground: '#e4e8e6', cursor: '#86e3b5', selectionBackground: '#345448' },
      })
      emulator = term
      // Treat links and clipboard operations in process output as data.
      term.parser.registerOscHandler(8, () => true)
      term.parser.registerOscHandler(52, () => true)
      const fit = new FitAddon()
      term.loadAddon(fit)
      term.open(element)
      fit.fit()
      id = await invoke<number>('terminal_start', { daw, cols: term.cols, rows: term.rows })
      if (disposed) {
        await invoke('terminal_stop', { id })
        return
      }
      term.onData((data) => send('terminal_input', { data, binary: false }))
      term.onBinary((data) => send('terminal_input', { data, binary: true }))
      term.onResize(({ cols, rows }) => send('terminal_resize', { cols, rows }))
      observer = new ResizeObserver(() => {
        cancelAnimationFrame(frame)
        frame = requestAnimationFrame(() => {
          if (!disposed && element.clientWidth && element.clientHeight) fit.fit()
        })
      })
      observer.observe(element)
      term.focus()
      setPhase('ready')
      while (!disposed && !closing) {
        const chunk = new Uint8Array(await invoke<ArrayBuffer>('terminal_read', { id }))
        if (disposed || closing) return
        if (!chunk.byteLength) {
          id = undefined
          exit.current()
          return
        }
        // Let xterm consume each chunk before requesting more PTY data.
        await new Promise<void>((done) => term.write(chunk, done))
      }
    }

    void open().catch((reason) => {
      if (!disposed && !closing) {
        setPhase('failed')
        setError(String(reason))
      }
    })
    return () => {
      disposed = true
      controls.current = null
      observer?.disconnect()
      cancelAnimationFrame(frame)
      emulator?.dispose()
      if (id !== undefined && !closing) void invoke('terminal_stop', { id }).catch(() => {})
    }
  }, [daw])

  const resume = () => {
    setConfirming(false)
    controls.current?.focus()
  }
  return (
    <section
      className="kumi-tty"
      aria-label="Kumi terminal"
      onKeyDown={(event) => {
        event.stopPropagation()
        if (event.key === 'Escape' && confirming) resume()
      }}
    >
      <div className="kumi-tty-bar">
        <SquareTerminal size={17} aria-hidden="true" />
        <strong>Terminal</strong>
        {confirming && phase === 'ready' ? (
          <>
            <span role="alert">Ending now can interrupt work. Use /quit to finish normally.</span>
            <button onClick={resume} autoFocus>
              Keep working
            </button>
            <button className="kumi-tty-force" onClick={() => controls.current?.stop()}>
              End terminal
            </button>
          </>
        ) : (
          <>
            <span>
              {phase === 'opening'
                ? 'Opening Kumi…'
                : phase === 'stopping'
                  ? 'Closing…'
                  : phase === 'ready'
                    ? 'Type /quit or press Ctrl+D when idle to return.'
                    : 'Session unavailable'}
            </span>
            <button
              disabled={phase === 'opening' || phase === 'stopping'}
              onClick={() => (phase === 'ready' ? setConfirming(true) : controls.current?.stop())}
            >
              <ArrowLeft size={14} aria-hidden="true" /> Back to Studio
            </button>
          </>
        )}
      </div>
      {error && (
        <div className="kumi-tty-error" role="alert">
          {error}
        </div>
      )}
      <div className="kumi-tty-area">
        <div className="kumi-tty-host" ref={host} />
      </div>
    </section>
  )
}
