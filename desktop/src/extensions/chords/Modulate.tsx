import { useState, useSyncExternalStore } from 'react'
import { Play, Plus } from 'lucide-react'
import { player } from '../../playback'
import { keys, modulations, scales, slotLimit, type Action, type Slot, type State } from './engine'
import './modulate.css'

interface Props {
  state: State
  slot: Slot
  edit: (action: Action) => void
  notify: (message: string) => void
  disabled: boolean
}

const names = { pivot: 'Shared chord', dominant: 'Dominant 7th', tritone: 'Tritone sub' }

export default function Modulate(props: Props) {
  return <Routes key={props.state.key + props.state.scale} {...props} />
}

function Routes({ state, slot, edit, notify, disabled }: Props) {
  const minor = state.scale === 'Minor'
  const relative = minor || state.scale === 'Major'
  const [key, setKey] = useState((state.key + (minor ? 3 : relative ? 9 : 7)) % 12)
  const [scale, setScale] = useState(minor ? 'Major' : relative ? 'Minor' : state.scale)
  const [beats, setBeats] = useState(2)
  const play = useSyncExternalStore(player.subscribe, player.get)
  const options = modulations(state, slot, key, scale, beats)
  const at = state.slots.findIndex((s) => s.id === slot.id)
  const blocked = state.slots.slice(at + 1).some((s) => s.locked)
  const capacity = slotLimit - state.slots.length
  const warning = disabled
    ? 'Return to Current or keep this take to edit.'
    : blocked
      ? 'Insert after the last locked chord to keep its position.'
      : capacity < 2
        ? 'Free up at least two slots for a transition.'
        : capacity === 2 && options.length === 3
          ? 'The shared chord needs three free slots.'
          : ''

  function preview(slots: Slot[]) {
    const phrase = { ...state, slots: [slot, ...slots] }
    void player.play(phrase, false).catch((e) => notify(String(e)))
  }

  return (
    <div className="km">
      <div className="km-controls">
        <span>To</span>
        <select aria-label="Destination key" value={key} onChange={(e) => setKey(Number(e.target.value))}>
          {keys.map((name, i) => (
            <option key={i} value={i}>
              {name}
            </option>
          ))}
        </select>
        <select aria-label="Destination scale" value={scale} onChange={(e) => setScale(e.target.value)}>
          {scales.map((s) => (
            <option key={s}>{s}</option>
          ))}
        </select>
        <select aria-label="Beats per new chord" value={beats} onChange={(e) => setBeats(Number(e.target.value))}>
          {[0.5, 1, 2, 3, 4, 6, 8].map((b) => (
            <option value={b} key={b}>
              {b} {b === 1 ? 'beat' : 'beats'} each
            </option>
          ))}
        </select>
      </div>
      {options.map(({ via, slots }) => (
        <div className="km-option" key={via}>
          <span>{names[via]}</span>
          <strong>{slots.map((s) => s.name).join('  →  ')}</strong>
          <button
            aria-label={`Preview ${names[via]}`}
            title={play.playing && play.repeat ? 'Stop the loop to preview' : `Listen from ${slot.name}`}
            disabled={play.playing && play.repeat}
            onClick={() => preview(slots)}
          >
            <Play />
          </button>
          <button
            aria-label={`Add ${names[via]}`}
            disabled={disabled || blocked || slots.length > capacity}
            onClick={() => edit({ type: 'modulate', after: slot.id, key, scale, via, beats })}
          >
            <Plus />
            Add
          </button>
        </div>
      ))}
      <p>{warning || `Insert after ${slot.name} and set the key to ${keys[key]} ${scale}.`}</p>
    </div>
  )
}
