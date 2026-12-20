// One set of editable controls for both the chord surface and Kumi's actions.
// Playback, history and revision conflicts belong to the host.
import {
  chord,
  detectKeys,
  diatonic,
  identify,
  parseChord,
  pc,
  qualities,
  scaleNotes,
  scales,
  sortNotes,
  type Slot,
} from './harmony.ts'
import { patterns, readMidi, type Pattern } from './midi.ts'

export {
  chord,
  detect,
  detectKeys,
  diatonic,
  keys,
  noteName,
  parseChord,
  qualities,
  qualityNames,
  scaleNotes,
  scales,
  suggest,
  type Slot,
} from './harmony.ts'
export { events, midi, patterns, patternNames, type NoteEvent, type Pattern } from './midi.ts'

export interface State {
  key: number
  scale: string
  bpm: number
  slots: Slot[]
  pattern: Pattern
  velocity: number
  gate: number
  swing: number
}

export const slotLimit = 32
const settings = { bpm: 124, pattern: 'block' as const, velocity: 90, gate: 0.92, swing: 0 }

function slot(id: string, notes: number[], beats = 4): Slot {
  return { id, ...identify(notes), notes, beats, locked: false }
}

export function initial(): State {
  return {
    ...settings,
    key: 5,
    scale: 'Minor',
    slots: [
      slot('slot-1', [41, 56, 60, 63, 67]),
      slot('slot-2', [49, 56, 60, 65]),
      slot('slot-3', [48, 56, 60, 63]),
      slot('slot-4', [51, 55, 58, 60, 63]),
    ],
  }
}

export function importMidi(bytes: Uint8Array): State {
  const { bpm, chords } = readMidi(bytes, slotLimit)
  const slots = chords.map((item, i) => slot(`slot-${i + 1}`, item.notes, item.beats))
  const { key, scale } = detectKeys(slots.flatMap((s) => s.notes))[0]!
  return { ...settings, key, scale, bpm, slots }
}

// Derive the public Action type, model instructions and runtime validator
// from the same definitions. Missing, mistyped or extra fields fail closed.
type Rule<T> = { label: string; accepts: (v: unknown) => v is T }
type Shape = Record<string, Rule<unknown>>
type Value<R> = R extends Rule<infer T> ? T : never
type Fields<S extends Shape> = {
  [K in keyof S as undefined extends Value<S[K]> ? never : K]: Value<S[K]>
} & {
  [K in keyof S as undefined extends Value<S[K]> ? K : never]?: Exclude<Value<S[K]>, undefined>
}

function rule<T>(label: string, accepts: (v: unknown) => boolean): Rule<T> {
  return { label, accepts: (v): v is T => accepts(v) }
}

function optional<T>(field: Rule<T>): Rule<T | undefined> {
  return rule(field.label + '?', (v) => v === undefined || field.accepts(v))
}

const integer = (low: number, high: number) =>
  rule<number>(`${low}..${high}`, (v) => typeof v === 'number' && Number.isInteger(v) && v >= low && v <= high)
const choice = <const T extends string>(options: readonly T[]) =>
  rule<T>(options.join('|'), (v) => options.some((option) => v === option))
const bounded = <T>(x: unknown, max: number, check: Rule<T>): x is T[] =>
  Array.isArray(x) && x.length >= 1 && x.length <= max && Array.from(x).every(check.accepts)
const flag = rule<boolean>('boolean', (v) => typeof v === 'boolean')
const id = rule<string>('slot ID', (v) => typeof v === 'string' && /^[a-zA-Z0-9_-]{1,64}$/.test(v))
const beats = rule<number>(
  '0.25..16 by 0.25',
  (v) => typeof v === 'number' && v >= 0.25 && v <= 16 && Number.isInteger(4 * v),
)
const direction = rule<1 | -1>('1|-1', (v) => v === 1 || v === -1)
const seed = integer(0, 4294967295)
const midiNote = integer(0, 127)
const notes = rule<number[]>('MIDI[1..12]', (v) => bounded(v, 12, midiNote))
const root = integer(0, 11)
const shape = { root, quality: choice(qualities), notes: optional(notes) }
const symbol = rule<string>('chord', (v) => typeof v === 'string' && v.length <= 32)
const sevenths = optional(flag)
const controls = {
  key: root,
  scale: choice(scales),
  bpm: rule<number>('30..300', (v) => typeof v === 'number' && v >= 30 && v <= 300),
  pattern: choice(patterns),
  velocity: integer(1, 127),
  gate: rule<number>('0.1..1', (v) => typeof v === 'number' && v >= 0.1 && v <= 1),
  swing: rule<number>('0..1', (v) => typeof v === 'number' && v >= 0 && v <= 1),
}
const paths = ['pivot', 'dominant', 'tritone'] as const
type Path = (typeof paths)[number]
const actions = {
  settings: {
    key: optional(root),
    scale: optional(controls.scale),
    bpm: optional(controls.bpm),
    pattern: optional(controls.pattern),
    velocity: optional(controls.velocity),
    gate: optional(controls.gate),
    swing: optional(controls.swing),
  },
  transpose: { semitones: integer(-24, 24) },
  modulate: { after: id, key: root, scale: controls.scale, via: choice(paths), beats: optional(beats) },
  add: { ...shape, beats: optional(beats), after: optional(id) },
  replace: { id, ...shape },
  notes: { id, notes },
  lock: { id, locked: flag },
  duration: { id, beats },
  invert: { id, direction },
  octave: { id, direction },
  voice: { id, mode: choice(['close', 'open', 'drop2']) },
  duplicate: { id },
  remove: { id },
  move: { id, to: integer(0, slotLimit - 1) },
  vary: { seed, id: optional(id), mode: optional(choice(['voicing', 'harmony'])) },
  generate: { seed, count: optional(integer(1, slotLimit)), sevenths },
  smooth: {},
  harmonize: { melody: rule<number[]>(`MIDI[1..${slotLimit}]`, (v) => bounded(v, slotLimit, midiNote)), sevenths },
  progression: { chords: rule<string[]>(`chord symbols[1..${slotLimit}]`, (v) => bounded(v, slotLimit, symbol)) },
}
type Verb = keyof typeof actions
export type Action = { [K in Verb]: { type: K } & Fields<(typeof actions)[K]> }[Verb]

export const describe = [
  'Use {type, ...fields}. ? is optional. Pitch classes C=0 through B=11. Durations in quarter notes. Slot locks protect pitch, duration and position. Settings change scale context only. Transpose changes key and unlocked notes. Vary defaults to voicing, preserving bass. Harmonize puts each melody pitch on top. Move uses a zero-based destination. Progression example ["Fm9","Dbmaj7","Ab/C","Eb6"].',
  'Modulate inserts a cadence after a slot and changes the key and scale. Each step defaults to 2 beats. Pivot needs a shared triad. Dominant and tritone use a seventh chord to approach the new tonic.',
  ...Object.entries(actions).map(
    ([type, fields]) =>
      type +
      ' ' +
      Object.entries(fields as Shape)
        .map(([key, field]) => key + ':' + field.label)
        .join(' '),
  ),
].join('\n')

function record(value: unknown): Record<string, unknown> {
  if (!value || typeof value !== 'object' || Array.isArray(value)) throw Error('Expected a chord device object.')
  return Object.fromEntries(Object.entries(value))
}

function validate<S extends Shape>(value: unknown, fields: S): Fields<S> {
  const data = record(value)
  for (const key of Object.keys(data)) {
    if (!Object.hasOwn(fields, key)) throw Error(`Unknown field “${key}”.`)
    if (data[key] === undefined) delete data[key]
  }
  for (const [key, field] of Object.entries(fields)) {
    if (!field.accepts(data[key])) throw Error(`Invalid ${key}. Expected ${field.label}.`)
  }
  return data as Fields<S>
}

function actionOf(value: unknown): Action {
  const { type, ...data } = record(value)
  if (typeof type !== 'string' || !Object.hasOwn(actions, type)) throw Error('Unknown chord action.')
  const fields = actions[type as Verb]
  return { type, ...validate(data, fields) } as Action
}

const slotFields = {
  id,
  notes,
  beats,
  locked: flag,
  name: rule<string>('chord name', (v) => typeof v === 'string'),
  root,
  quality: choice([...qualities, 'custom']),
}

export function restore(value: unknown): State {
  const { slots, ...rest } = record(value)
  if (!Array.isArray(slots) || slots.length < 1 || slots.length > slotLimit) throw Error(`Use 1–${slotLimit} chords.`)
  const ids = new Set<string>()
  return {
    ...validate(rest, controls),
    slots: Array.from(slots, (item) => {
      const s = validate(item, slotFields)
      if (ids.has(s.id)) throw Error('Duplicate chord ID.')
      ids.add(s.id)
      const sorted = sortNotes(s.notes)
      const reading = identify(sorted, s.root, s.quality)
      if (s.name !== reading.name || s.quality !== reading.quality || s.root !== reading.root) {
        throw Error('The chord name does not match its notes.')
      }
      return { ...s, notes: sorted }
    }),
  }
}

function setNotes(s: Slot, values: number[], root = s.root): Slot {
  const notes = sortNotes(values)
  return { ...s, notes, ...identify(notes, root, s.quality) }
}

function invert(notes: number[], direction: number): number[] {
  const result = [...notes]
  if (direction === 1) {
    let first = result.shift()! + 12
    while (first <= result[result.length - 1]!) first += 12
    result.push(first)
  } else {
    let last = result.pop()! - 12
    while (last >= result[0]!) last -= 12
    result.unshift(last)
  }
  return result
}

function voice(notes: number[], mode: 'open' | 'close' | 'drop2'): number[] {
  const bass = notes[0]!
  const result = [...notes]
  if (mode === 'drop2') {
    if (notes.length < 3) throw Error('Drop 2 needs at least three voices.')
    result[notes.length - 2]! -= 12
    return result
  }
  const occupied = new Set<number>()
  for (const [i, n] of notes.entries()) {
    let pitch = bass + pc(n - bass)
    while (occupied.has(pitch)) pitch += 12
    occupied.add(pitch)
    result[i] = pitch
  }
  result.sort((a, b) => a - b)
  if (mode === 'open') {
    for (let i = 1; i < result.length; i += 2) {
      let pitch = result[i]! + 12
      while (result.includes(pitch)) pitch += 12
      result[i] = pitch
    }
  }
  return result
}

// A progression seed picks a contour. Each subsequent random choice uses
// the local generator only, so comparing another take cannot change this one.
function generator(seed: number) {
  let state = (seed ^ 0x9e3779b9) >>> 0
  return (size: number) => {
    state = (Math.imul(state, 1664525) + 1013904223) >>> 0
    return Math.floor((state / 4294967296) * size)
  }
}

// Keep the chord identity and the bass. Shift one upper voice by an
// octave at a time. Candidates need to be playable, distinct and in range.
function revoice(s: Slot, seed: number): Slot {
  const choices: number[][] = []
  for (let i = 1; i < s.notes.length; i++) {
    for (const shift of [12, -12]) {
      const n = s.notes[i]! + shift
      if (n <= s.notes[0]! || n > Math.min(127, s.notes[0]! + 36) || s.notes.includes(n)) continue
      const notes = [...s.notes]
      notes[i] = n
      choices.push(notes)
    }
  }
  return choices.length ? setNotes(s, choices[seed % choices.length]!) : s
}

// Minimize voice movement between neighbors, comparing their outer voices
// and the intermediate voices at corresponding positions in both chords.
function smooth(previous: Slot, current: Slot): Slot {
  const length = Math.max(previous.notes.length, current.notes.length, 2)
  const at = (notes: number[], i: number) => notes[Math.round((i * (notes.length - 1)) / (length - 1))]!
  const distance = (notes: number[]) => {
    let cost = 0
    for (let i = 0; i < length; i++) cost += Math.abs(at(previous.notes, i) - at(notes, i))
    return cost
  }
  let best = current.notes
  let cost = distance(best)
  let candidate = current.notes
  for (let i = 0; i < current.notes.length; i++) {
    for (const shift of [-24, -12, 0, 12, 24]) {
      const notes = candidate.map((n) => n + shift)
      if (notes[0]! < 0 || notes[notes.length - 1]! > 127) continue
      const score = distance(notes)
      if (score < cost) {
        best = notes
        cost = score
      }
    }
    candidate = invert(candidate, 1)
  }
  return cost < distance(current.notes) ? setNotes(current, best) : current
}

// Each path ends in the same destination. The pivot belongs to both
// scales, whereas the dominant and its tritone substitute may add color.
export function modulations(state: State, anchor: Slot, key: number, scale: string, beats = 2) {
  const source = scaleNotes(state)
  const target = diatonic({ key, scale })
  const dominant = chord(pc(key + 7), '7')
  const substitute = chord(pc(key + 1), '7')
  const prior = new Set(anchor.notes.map(pc))
  const score = (s: Slot) => {
    // Favor ii and IV leading into V, then the notes already sounding.
    const degree = pc(s.root - key)
    return (degree === 2 ? 3 : degree === 5 ? 2 : 0) + s.notes.filter((n) => prior.has(pc(n))).length
  }
  const pivot = target
    .filter(
      (s) =>
        s.root !== key &&
        s.root !== dominant.root &&
        s.root !== anchor.root &&
        s.notes.length === 3 &&
        s.notes.every((n) => source.includes(pc(n))),
    )
    .sort((a, b) => score(b) - score(a))[0]
  const options: { via: Path; slots: Slot[] }[] = []
  const path = (via: Path, approach: Slot[]) => {
    let bass = anchor.notes[0]!
    const slots = [...approach, target[0]!].map((s) => {
      // Keep the root in the bass for a clear resolution. Pick the
      // nearest octave in a playable register for each step.
      const pitch = [48 + s.root, 36 + s.root, 60 + s.root]
        .filter((n) => n <= 64)
        .reduce((a, b) => (Math.abs(a - bass) <= Math.abs(b - bass) ? a : b))
      bass = pitch
      return { ...s, beats, notes: s.notes.map((n) => n + pitch - s.notes[0]!) }
    })
    options.push({ via, slots })
  }
  if (pivot) path('pivot', [pivot, dominant])
  path('dominant', [dominant])
  path('tritone', [substitute])
  return options
}

function harmonize(state: State, melody: number[], sevenths = false): Slot[] {
  const choices = diatonic(state, sevenths)
  return melody.map((note, i) => {
    if (state.slots[i]?.locked) return state.slots[i]!
    const matches = choices.filter((s) => s.notes.some((n) => pc(n) === pc(note)))
    if (!matches.length) throw Error(`Melody note ${i + 1} is outside this scale.`)
    const choice = matches[i % matches.length]!
    return setNotes(
      choice,
      choice.notes.map((n) => note - pc(note - n)),
    )
  })
}

export function apply(state: State, input: unknown): State {
  const action = actionOf(input)
  const previous = state.slots
  let slots = [...previous]
  const next = { ...state }
  const index = (id: string) => {
    const i = previous.findIndex((s) => s.id === id)
    if (i < 0) throw Error('That chord is missing. Read the current progression first.')
    return i
  }
  const ids = new Set(previous.map((s) => s.id))
  const fresh = () => {
    let i = 1
    while (ids.has('slot-' + i)) i++
    const id = 'slot-' + i
    ids.add(id)
    return id
  }
  const fill = (chords: Slot[]) =>
    chords.map((s, i) => {
      const old = previous[i]
      if (old?.locked) return old
      return { ...s, id: old?.id ?? fresh(), beats: old?.beats ?? s.beats }
    })
  const i = 'id' in action && action.id ? index(action.id) : -1
  const s = previous[i]!
  if (s?.locked && action.type !== 'lock') throw Error(`${s.name} is locked. Unlock it before editing.`)
  switch (action.type) {
    case 'settings': {
      const { type: _, ...values } = action
      return { ...state, ...values }
    }
    case 'add':
    case 'replace': {
      let value = chord(action.root, action.quality)
      if (action.notes) value = setNotes(value, action.notes)
      if (action.type === 'add') {
        const at = action.after ? index(action.after) + 1 : slots.length
        slots.splice(at, 0, { ...value, id: fresh(), beats: action.beats ?? value.beats })
      } else {
        slots[i] = { ...value, id: s.id, beats: s.beats }
      }
      break
    }
    case 'notes':
      slots[i] = setNotes(s, action.notes)
      break
    case 'lock':
      slots[i] = { ...s, locked: action.locked }
      break
    case 'duration':
      slots[i] = { ...s, beats: action.beats }
      break
    case 'invert':
      slots[i] = setNotes(s, invert(s.notes, action.direction))
      break
    case 'octave':
      slots[i] = setNotes(
        s,
        s.notes.map((n) => n + 12 * action.direction),
      )
      break
    case 'voice':
      slots[i] = setNotes(s, voice(s.notes, action.mode))
      break
    case 'duplicate':
      slots.splice(i + 1, 0, { ...s, id: fresh() })
      break
    case 'remove':
      slots.splice(i, 1)
      break
    case 'move':
      if (action.to >= slots.length) throw Error('Choose an existing destination.')
      slots.splice(i, 1)
      slots.splice(action.to, 0, s)
      break
    case 'modulate': {
      const at = index(action.after)
      const options = modulations(state, previous[at]!, action.key, action.scale, action.beats)
      const path = options.find((p) => p.via === action.via)
      if (!path) throw Error('No shared triad here. Try a dominant or tritone approach.')
      slots.splice(at + 1, 0, ...path.slots.map((s) => ({ ...s, id: fresh() })))
      next.key = action.key
      next.scale = action.scale
      break
    }
    case 'transpose': {
      const offset = action.semitones
      next.key = pc(next.key + offset)
      slots = slots.map((value) =>
        value.locked
          ? value
          : setNotes(
              value,
              value.notes.map((n) => n + offset),
              pc(value.root + offset),
            ),
      )
      break
    }
    case 'vary': {
      const choices = diatonic(state, true)
      slots = slots.map((value, j) => {
        if (value.locked || (i !== -1 && j !== i)) return value
        const draw = action.seed + j * 7
        if (action.mode !== 'harmony') return revoice(value, draw)
        const alternatives = choices.filter((c) => c.root !== value.root)
        const pick = alternatives[draw % alternatives.length]!
        return { ...pick, id: value.id, beats: value.beats }
      })
      break
    }
    case 'generate': {
      const choices = diatonic(state, action.sevenths)
      const contours = [
        [0, 4, 5, 3],
        [0, 5, 2, 6],
        [1, 4, 0, 5],
        [0, 3, 6, 2],
        [5, 3, 0, 4],
      ]
      const draw = generator(action.seed)
      const length = action.count ?? previous.length
      let contour = contours[action.seed % contours.length]!
      slots = fill(
        Array.from({ length }, (_, j) => {
          if (j && j % 4 === 0) contour = contours[draw(contours.length)]!
          return choices[contour[j % 4]! % choices.length]!
        }),
      )
      break
    }
    case 'progression':
      slots = fill(action.chords.map(parseChord))
      break
    case 'harmonize':
      slots = fill(harmonize(state, action.melody, action.sevenths))
      break
    case 'smooth':
      for (let j = 1; j < slots.length; j++) {
        if (!slots[j]!.locked) slots[j] = smooth(slots[j - 1]!, slots[j]!)
      }
      break
  }

  if (slots.length < 1 || slots.length > slotLimit) throw Error(`Keep between 1 and ${slotLimit} chords.`)
  if (action.type !== 'lock' && previous.some((s, j) => s.locked && slots[j] !== s)) {
    throw Error('This would move a locked chord. Unlock it before changing its position.')
  }
  return { ...next, slots }
}
