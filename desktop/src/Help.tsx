import { useState } from 'react'
import { firstFrame, pages, views, type Open } from './views'

export default function Help({ open }: { open: Open }) {
  const [result, setResult] = useState('')
  function measure() {
    setResult('Measuring…')
    const times: number[] = []
    let prev = performance.now()
    const tick = (t: number) => {
      if (t > prev) times.push(t - prev)
      prev = t
      if (times.length < 120) {
        requestAnimationFrame(tick)
        return
      }
      times.shift()
      times.sort((a, b) => a - b)
      setResult(
        `Median ${times[59].toFixed(2)} ms · p95 ${times[113].toFixed(2)} ms · ${Math.round(1000 / times[59])} Hz${document.hidden ? ' · window hidden' : ''}`,
      )
    }
    requestAnimationFrame(tick)
  }
  return (
    <div className="help">
      <h2>Getting started</h2>
      <p>
        Play the sketch with Space. Click a chord to select it, then audition choices with the little play buttons.
        Choose a replacement, add a chord after it or type a whole progression. Lock any chord you want to keep.
      </p>
      <p>
        Open Models to sign in. Type / for commands or @ for tracks and sounds. Ask Kumi to vary a voicing and compare
        the takes while the loop plays. Changes made by either of you share the device’s undo history. DAW changes have
        their own History.
      </p>
      <p>
        Choose your DAW in the top bar and refresh to read its current project. Use the output menu in Chord Workshop to
        choose a track, port and channel. Make sure the track is monitoring the same input. Export the phrase as MIDI
        when it’s ready.
      </p>
      <p>
        Opening the full terminal ends this connection and starts Kumi’s terminal interface. Return to Studio to
        reconnect. Finish any turn first.
      </p>
      <button className="secondary" onClick={() => open('terminal')}>
        Open terminal
      </button>
      <h3>Shortcuts</h3>
      <p>
        ⌘ or Ctrl + K opens Go to. B toggles chat, J toggles the workspace, L focuses chat, N starts a conversation. Z
        undoes a chord edit, Shift Z redoes it. Escape stops playback or cancels a turn.
      </p>
      <div className="links">
        {pages.map((p, i) => (
          <button key={p} onClick={() => open(p)}>
            {i < 9 ? '⌘' + (i + 1) + '  ' : ''}
            {views[p][0]}
          </button>
        ))}
      </div>
      <h3>Performance</h3>
      <p>
        From native entry to the shell’s first animation callback and IPC receipt ·{' '}
        {firstFrame.ms ? firstFrame.ms.toFixed(1) + ' ms' : 'unavailable'}. The project and model connect separately.
      </p>
      <button className="secondary" onClick={measure}>
        Sample display cadence
      </button>
      <p>{result}</p>
    </div>
  )
}
