import { useEffect, useRef, memo } from 'react'
import { events, noteName, type State } from './extensions/chords/engine'
import { length, usePlayer } from './studio'
import { player } from './playback'

export const colors = ['#a0e2cf', '#c2b6f6', '#ffc184', '#a7c8ff', '#efadba', '#dae497']
export const color = (index: number) => colors[index % colors.length]

// Keep pointer movement independent of event rendering, chat and the audio clock.
function Cursor({ beats }: { beats: number }) {
  const { playing, state } = usePlayer()
  const moving = playing && !!state && state.slots.length > 1
  const handle = useRef<HTMLDivElement>(null)
  useEffect(() => {
    const el = handle.current
    if (!el || !moving) return
    let frame = 0
    const tick = () => {
      el.style.transform = `translate3d(${(player.position() * 100) / (player.get().beats || beats)}%,0,0)`
      frame = requestAnimationFrame(tick)
    }
    tick()
    return () => cancelAnimationFrame(frame)
  }, [beats, moving])
  return <div className="needle" hidden={!moving} ref={handle} />
}

export default memo(function Roll({
  state,
  selected,
  select,
}: {
  state: State
  selected: string
  select: (id: string) => void
}) {
  const beats = length(state)
  const plan = events(state)
  const notes = state.slots.flatMap((s) => s.notes)
  const low = Math.max(0, Math.min(...notes) - 2)
  const high = Math.min(127, Math.max(...notes) + 2)
  const rows = high - low + 1
  const offsets: number[] = []
  let beat = 0
  for (const s of state.slots) {
    offsets.push(beat)
    beat += s.beats
  }
  const y = (note: number) => (100 * (high - note)) / rows + '%'
  return (
    <div className="roll">
      <div className="rollkeys">
        {Array.from({ length: rows }, (_, i) => high - i).map(
          (n) =>
            n % 12 === 0 && (
              <span key={n} style={{ top: y(n) }}>
                {noteName(n)}
              </span>
            ),
        )}
      </div>
      <div className="lanes">
        {Array.from({ length: rows }, (_, i) => high - i).map((n) => (
          <i
            key={n}
            className={n % 12 === 0 ? 'oct' : undefined}
            style={{
              top: y(n),
              height: 100 / rows + '%',
              background: [1, 3, 6, 8, 10].includes(n % 12) ? '#0002' : '',
            }}
          />
        ))}
        {state.slots.map((s, i) => (
          <button
            key={s.id}
            title={`Select ${s.name}`}
            style={{
              left: (100 * offsets[i]) / beats + '%',
              width: (100 * s.beats) / beats + '%',
              backgroundSize: 100 / s.beats + '% 100%',
              backgroundColor: selected === s.id ? color(i) + '0b' : '',
            }}
            onClick={() => select(s.id)}
          />
        ))}
        {plan.map(({ note, start, duration, velocity }, i) => {
          let part = offsets.length - 1
          while (part > 0 && offsets[part] > start) part--
          return (
            <b
              key={i}
              style={{
                top: y(note),
                height: `max(2px,calc(${100 / rows}% - 1px))`,
                left: (100 * start) / beats + '%',
                width: `max(1px,calc(${(100 * duration) / beats}% - 1px))`,
                background: color(part),
                opacity: 0.61 + velocity / 330,
              }}
            />
          )
        })}
        <Cursor beats={beats} />
      </div>
    </div>
  )
})
