import type { State } from './engine.ts'
import { sortNotes } from './harmony.ts'

export const patternNames = {
  block: 'Chords',
  strum: 'Strum',
  pulse: 'Pulse',
  up: 'Arp ↑',
  down: 'Arp ↓',
  upDown: 'Arp ↕',
  broken: 'Broken',
}
export type Pattern = keyof typeof patternNames
export const patterns = Object.keys(patternNames) as Pattern[]

export interface NoteEvent {
  note: number
  start: number
  duration: number
  velocity: number
}

// Generate the same quarter-note plan for audition, live MIDI and file export.
export function events(state: State): NoteEvent[] {
  const { pattern, gate, velocity, swing } = state
  const result: NoteEvent[] = []
  let base = 0
  for (const { notes, beats } of state.slots) {
    const play = (note: number, start: number, span: number, accent = 1) => {
      result.push({
        note,
        start: base + start,
        duration: span * gate,
        velocity: Math.max(1, Math.round(velocity * accent)),
      })
    }
    if (pattern === 'block' || pattern === 'strum') {
      const spread = pattern === 'strum' ? Math.min(0.2, beats / 2, ((notes.length - 1) * state.bpm * 0.018) / 60) : 0
      notes.forEach((n, i) => {
        const start = (spread * i) / Math.max(1, notes.length - 1)
        play(n, start, beats - start)
      })
    } else {
      const descending = [...notes].reverse()
      const order =
        pattern === 'upDown'
          ? [...notes, ...descending.slice(1, -1)]
          : pattern === 'down'
            ? descending
            : pattern === 'broken'
              ? [notes[0]!, descending[0]!, notes[Math.floor(notes.length / 2)]!, descending[0]!]
              : notes
      const at = (step: number) => 0.5 * step + ((step % 2) * swing) / 6
      for (let step = 0; at(step) < beats; step++) {
        const t = at(step)
        const span = Math.min(at(step + 1), beats) - t
        const accent = step % 2 ? 0.79 : 1
        if (pattern === 'pulse') notes.forEach((n) => play(n, t, span, accent))
        else play(order[step % order.length]!, t, span, accent)
      }
    }
    base += beats
  }
  return result
}

const ppq = 480
const be32 = (v: number) => [v >>> 24, (v >>> 16) & 255, (v >>> 8) & 255, v & 255]

export function midi(state: State, channel = 1, meter?: string): Uint8Array {
  if (!Number.isInteger(channel) || channel < 1 || channel > 16) throw Error('Choose MIDI channel 1–16.')
  const data = [0, 255, 81, 3, ...be32(Math.round(60_000_000 / state.bpm)).slice(1)]
  // A MIDI time signature stores the denominator as an exponent of two.
  // Omit the event when the DAW has no meter or its meter can't be encoded.
  const signature = meter?.match(/^([1-9]\d{0,2})\s*\/\s*(1|2|4|8|16|32|64|128|256)$/)
  if (signature && Number(signature[1]) < 256) {
    data.push(0, 255, 88, 4, Number(signature[1]), Math.log2(Number(signature[2])), 24, 8)
  }
  const ticks = (beats: number) => Math.round(beats * ppq)
  const messages = events(state).flatMap((e) => [
    { tick: ticks(e.start), note: e.note, velocity: e.velocity },
    { tick: ticks(e.start + e.duration), note: e.note, velocity: 0 },
  ])
  // Release a held note before retriggering the same pitch on that tick.
  messages.sort((a, b) => a.tick - b.tick || Number(a.velocity > 0) - Number(b.velocity > 0) || a.note - b.note)
  let cursor = 0
  function delta(tick: number) {
    let n = tick - cursor
    const encoded = [n & 127]
    while ((n >>>= 7)) encoded.unshift(128 | (n & 127))
    data.push(...encoded)
    cursor = tick
  }
  for (const { tick, note, velocity } of messages) {
    delta(tick)
    data.push((velocity ? 144 : 128) + channel - 1, note, velocity)
  }
  delta(ticks(state.slots.reduce((sum, s) => sum + s.beats, 0)))
  data.push(255, 47, 0)
  return new Uint8Array([
    77,
    84,
    104,
    100,
    ...be32(6),
    0,
    0,
    0,
    1,
    ppq >> 8,
    ppq & 255,
    77,
    84,
    114,
    107,
    ...be32(data.length),
    ...data,
  ])
}

// Import a short chord phrase. Merge simultaneous onsets across tracks,
// including the workshop's mild strum. Snap chord lengths to sixteenths.
export function readMidi(bytes: Uint8Array, maxChords: number) {
  if (bytes.length > 2 ** 21) throw Error('Choose a MIDI clip under 2 MiB.')
  let pos = 0
  let end = bytes.length
  function read() {
    if (pos >= end) throw Error('This MIDI clip ends unexpectedly.')
    return bytes[pos++]!
  }
  const u16 = () => read() * 256 + read()
  const u32 = () => u16() * 65536 + u16()
  function variable() {
    let result = 0
    for (let i = 0; i < 4; i++) {
      const b = read()
      result = result * 128 + (b & 127)
      if (b < 128) return result
    }
    throw Error('Invalid event length in MIDI clip.')
  }
  function skip(n: number) {
    pos += n
    if (pos > end) throw Error('Truncated MIDI event.')
  }

  if (u32() !== 0x4d546864 || u32() !== 6 || u16() > 1) throw Error('Choose a type 0 or 1 MIDI file.')
  const tracks = u16()
  const unit = u16()
  if (tracks < 1 || tracks > 64 || !unit || unit > 32767) throw Error('Choose a beat-based clip with 1–64 tracks.')
  const onsets: { tick: number; note: number }[] = []
  let tempoAt = Infinity,
    bpm = 120,
    length = 0
  for (let t = 0; t < tracks; t++) {
    end = bytes.length
    if (u32() !== 0x4d54726b) throw Error('Missing MIDI track.')
    const size = u32()
    end = pos + size
    if (end > bytes.length) throw Error('Truncated MIDI track.')
    let tick = 0,
      status = 0
    while (pos < end) {
      tick += variable()
      const first = read()
      if (first === 255 || first === 240 || first === 247) {
        status = 0
        const kind = first === 255 ? read() : -1
        const count = variable()
        if (kind === 81 && count === 3 && tick < tempoAt) {
          const tempo = read() * 65536 + u16()
          bpm = Math.round(6_000_000_000 / tempo) / 100
          tempoAt = tick
        } else skip(count)
        if (kind === 47) {
          pos = end
          break
        }
        continue
      }
      if (first >= 128) status = first
      if (!status || status >= 240) throw Error('Invalid running status in MIDI track.')
      const kind = status >> 4
      const a = first < 128 ? first : read()
      const b = kind === 12 || kind === 13 ? 0 : read()
      if (a > 127 || b > 127) throw Error('Invalid MIDI channel data.')
      if (kind === 9 && b > 0) {
        if (onsets.length >= 4096) throw Error('Choose a shorter MIDI clip.')
        onsets.push({ tick, note: a })
      }
    }
    length = Math.max(length, tick)
  }
  if (!onsets.length) throw Error('This MIDI clip contains no notes.')
  if (bpm < 30 || bpm > 300) throw Error('Choose a clip between 30 and 300 BPM.')

  const groups: { tick: number; notes: number[] }[] = []
  for (const { tick, note } of onsets.sort((a, b) => a.tick - b.tick)) {
    const last = groups[groups.length - 1]
    if (last && tick - last.tick <= Math.round(0.2 * unit)) {
      if (!last.notes.includes(note)) last.notes.push(note)
    } else groups.push({ tick, notes: [note] })
    if (groups.length > maxChords) throw Error(`Choose a shorter clip with up to ${maxChords} chords.`)
  }
  const chords = groups.map(({ tick, notes }, i) => {
    const span = ((groups[i + 1]?.tick ?? length) - tick) / unit
    const beats = Math.max(0.25, Math.round(span * 4) / 4)
    if (beats > 16) throw Error('A chord lasts more than 16 beats. Choose a shorter clip.')
    return { notes: sortNotes(notes), beats }
  })
  return { chords, bpm }
}
