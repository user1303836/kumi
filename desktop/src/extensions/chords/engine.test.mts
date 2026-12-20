import test from 'node:test'
import assert from 'node:assert/strict'
import {
  apply,
  chord,
  detect,
  diatonic,
  events,
  importMidi,
  initial,
  midi,
  modulations,
  parseChord,
  patterns,
  qualities,
  restore,
  scales,
  scaleNotes,
} from './engine.ts'

test('locks survive generation, varied voicings keep each bass, and a gesture is atomic', () => {
  const state = apply(initial(), { type: 'lock', id: 'slot-2', locked: true })
  const before = structuredClone(state)
  const vary = { type: 'vary', seed: 7 }
  const alternate = apply(state, vary)
  assert.deepEqual(alternate, apply(state, vary))
  assert.notDeepEqual(alternate, apply(state, { ...vary, seed: 8 }))
  assert.deepEqual(
    alternate.slots.map((s) => s.notes[0]),
    state.slots.map((s) => s.notes[0]),
  )
  assert.deepEqual(alternate.slots[1], state.slots[1])
  assert.deepEqual(apply(state, { type: 'generate', seed: 14, count: 8 }).slots[1], state.slots[1])
  assert.throws(() => apply(state, { type: 'remove', id: 'slot-1' }))
  assert.throws(() => apply(state, { type: 'notes', id: 'slot-2', notes: [50, 53, 57] }))
  assert.throws(() => apply(state, { type: 'move', id: 'slot-1', to: 3 }))
  assert.deepEqual(state, before)
})

test('checked actions reject impossible pitches, unexpected fields and ambiguous saves', () => {
  const state = initial()
  for (const input of [
    { type: 'settings', bpm: NaN },
    { type: 'settings', key: 'F' },
    { type: 'settings', slots: [] },
    { type: 'vary' },
    { type: 'generate', seed: 12, count: 300 },
    { type: 'remove', id: 'absent' },
    { type: 'lock', id: 'slot-1', locked: 'true' },
    { type: '__proto__' },
    ...[[20, 128], [30, 30], [4.5], []].map((notes) => ({ type: 'notes', id: 'slot-1', notes })),
  ])
    assert.throws(() => apply(state, input))
  assert.throws(() => restore({ ...state, slots: [state.slots[0], state.slots[0]] }))
  const high = apply(state, { type: 'notes', id: 'slot-4', notes: [107, 122, 127] })
  assert.throws(() => apply(high, { type: 'transpose', semitones: 1 }))
  assert.equal(high.slots[3].notes.at(-1), 127)
})

test('scale chords stay in key, and chord symbols survive voicing and restoration', () => {
  for (const scale of scales) {
    for (const key of [0, 5, 11]) {
      const tonic = { key, scale }
      const pcs = scaleNotes(tonic)
      for (const s of [...diatonic(tonic), ...diatonic(tonic, true)]) {
        assert.ok(s.notes.every((n) => pcs.includes(n % 12)))
      }
    }
  }
  for (const q of qualities) {
    const s = chord(3, q)
    assert.deepEqual(parseChord(s.name).notes, s.notes)
    assert.deepEqual(restore({ ...initial(), slots: [s] }).slots, [s])
  }
  assert.equal(detect([64, 67, 72]), 'C/E')
  const song = apply(initial(), { type: 'progression', chords: ['Dm7', 'G7', 'C6/A', 'C/D'] })
  assert.equal(song.slots[3].name, 'C/D')
  assert.equal(song.slots[2].name, 'C6/A')
  assert.deepEqual(restore(JSON.parse(JSON.stringify(song))), song)
  const melody = [65, 68, 67, 60]
  const harmonized = apply(initial(), { type: 'harmonize', melody })
  assert.deepEqual(
    harmonized.slots.map((s) => s.notes.at(-1)),
    melody,
  )
})

test('key changes insert the auditioned cadence in one edit without displacing locked chords', () => {
  const state = apply(initial(), { type: 'lock', id: 'slot-2', locked: true })
  const anchor = state.slots[1]
  const action = { type: 'modulate', after: anchor.id, key: 8, scale: 'Major', beats: 1.5 }
  const options = modulations(state, anchor, action.key, action.scale, action.beats)
  assert.equal(options.length, 3)
  for (const { via, slots } of options) {
    const next = apply(state, { ...action, via })
    const inserted = next.slots.slice(2, -2)
    assert.deepEqual(
      inserted.map((s) => s.notes),
      slots.map((s) => s.notes),
    )
    assert.ok(inserted.every((s) => s.beats === 1.5))
    assert.equal(inserted.at(-1)?.name, 'A♭')
    assert.equal(next.scale, 'Major')
    assert.equal(next.key, 8)
    assert.deepEqual(
      next.slots.filter((s) => !inserted.includes(s)),
      state.slots,
    )
    assert.deepEqual(restore(next), next)
  }
  assert.throws(() => apply(state, { ...action, via: 'pivot', after: 'slot-1' }))
  assert.throws(() => apply(state, { ...action, via: 'pivot', scale: 'Whole tone' }))
})

test('playback plans and MIDI use quarter-note timing and release each note before retrigger', () => {
  const state = apply(initial(), { type: 'duration', id: 'slot-3', beats: 2.75 })
  for (const pattern of patterns) {
    const playing = apply(state, { type: 'settings', pattern, swing: 0.83, gate: 1 })
    const end = new Map()
    for (const note of events(playing)) {
      assert.ok((end.get(note.note) ?? 0) <= note.start + 1e-8)
      assert.ok(note.start + note.duration <= 14.75 + 1e-8)
      end.set(note.note, note.start + note.duration)
    }
    if (pattern === 'block' || pattern === 'strum') {
      const output = midi(playing, 16, '7/8')
      assert.deepEqual([...output.slice(29, 37)], [0, 255, 88, 4, 7, 3, 24, 8])
      const recovered = importMidi(output)
      assert.deepEqual(recovered.slots, state.slots)
      assert.equal(recovered.bpm, state.bpm)
      assert.equal(recovered.key, 5)
      assert.throws(() => importMidi(output.slice(0, -3)))
    }
  }
})
