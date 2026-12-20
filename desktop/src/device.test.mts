import { test } from 'node:test'
import assert from 'node:assert/strict'
import { makeDevice } from './device.ts'

test('agent writes and producer writes share history and invalidate stale requests', () => {
  const host = makeDevice()
  const { revision, selected: id, state } = host.get()
  host.edit({ type: 'lock', id, locked: true })
  assert.throws(() => host.act({ action: 'remove', args: { id }, expectedRevision: revision }), /Revision/)
  const req = { action: 'lock', args: { id, locked: false }, expectedRevision: host.get().revision }
  assert.throws(() => host.act(req), /producer/)
  host.act({ ...req, action: 'settings', args: { bpm: 90 } })
  assert.equal(host.get().history[0].actor, 'Kumi')
  assert.equal(host.get().state.bpm, 90)
  host.undo()
  assert.equal(host.get().state.bpm, state.bpm)
  assert.throws(() => host.act(req), /Revision/)
  host.undo(true)
  assert.equal(host.get().state.bpm, 90)
})

test('scene and autosave belong to a particular DAW and project', () => {
  const map = new Map<string, string>()
  const host = makeDevice({
    getItem: (k) => map.get(k) ?? null,
    setItem: (k, v) => {
      map.set(k, v)
    },
  })
  const project = { id: '42', daw: 'reaper', tracks: [], name: 'Loop', key: 'G', scale: 'Major', tempo: 132 }
  host.connect(project)
  assert.equal(host.get().state.bpm, 132)
  assert.equal(host.get().state.key, 7)
  host.keep('First idea')
  host.edit({ type: 'settings', bpm: 111 })
  host.connect({ ...project, daw: 'live' })
  assert.equal(host.get().scenes.length, 0)
  host.connect(project)
  assert.equal(host.get().scenes[0].label, 'First idea')
  assert.equal(host.get().state.bpm, 111)
  host.connect(null)
  assert.equal(host.get().state.bpm, 124)
})

test('comparing takes is reversible and a concurrent edit invalidates the set', () => {
  const host = makeDevice()
  const initial = host.get().state
  host.propose(8, 'voicing')
  assert.notEqual(host.viewed(), initial)
  assert.equal(host.get().state, initial)
  host.compare(-1)
  assert.equal(host.viewed(), initial)
  host.edit({ type: 'smooth' })
  host.edit({ type: 'settings', bpm: 107 })
  assert.throws(() => host.accept(0))
  assert.equal(host.get().takes.length, 0)
  assert.equal(host.viewed().bpm, 107)
})

test('saving the same live project after reconnect preserves its device and rejects old actions', () => {
  const map = new Map<string, string>()
  const storage = {
    getItem: (k: string) => map.get(k) ?? null,
    setItem: (k: string, v: string) => {
      map.set(k, v)
    },
  }
  const project = { id: 'temp', daw: 'renoise', openId: 'open-tab', saved: false, name: 'New', tracks: [] }
  const host = makeDevice(storage)
  host.connect(project)
  host.edit({ type: 'settings', bpm: 82 })
  host.keep('Draft')
  const revision = host.get().revision
  host.connect(null)
  const song = { ...project, saved: true, id: 'song', name: 'Track one' }
  host.connect(song)
  assert.equal(host.get().history.length, 1)
  assert.throws(() => host.act({ action: 'generate', args: { seed: 1 }, expectedRevision: revision }), /Revision/)
  const next = makeDevice(storage)
  next.connect({ ...song, openId: 'different-tab' })
  assert.equal(next.get().state.bpm, 82)
  assert.equal(next.get().scenes[0].label, 'Draft')
})

test('a fresh set of takes cannot be accepted from an older read', () => {
  const host = makeDevice()
  host.propose(42, 'voicing')
  const expectedRevision = host.get().revision
  host.propose(43, 'voicing')
  assert.throws(() => host.act({ action: 'useTake', args: { number: 1 }, expectedRevision }), /Revision/)
  host.act({ action: 'useTake', args: { number: 1 }, expectedRevision: host.get().revision })
  assert.equal(host.get().history[0].actor, 'Kumi')
})
