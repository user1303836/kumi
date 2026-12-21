import * as music from './extensions/chords/engine.ts'
import type { DeviceCall } from './bridge.ts'

export interface Track {
  id: string
  name: string
  reference: string
  modelRef?: string
  kind?: string
  midiInput?: { device?: string; channel?: number; armed?: boolean; monitoring?: string }
}
export interface Project {
  daw: string
  id: string
  name: string
  tracks: Track[]
  openId?: string
  saved?: boolean
  selectedTrackId?: string
  tempo?: number
  key?: string
  scale?: string
  meter?: string
  truncated?: boolean
}

type Take = { state: music.State; label: string }
interface Entry extends Take {
  revision: number
  actor: string
}
interface Document {
  state: music.State
  selected: string
  revision: number
  history: Entry[]
  undone: Take[]
  scenes: Take[]
  recovered: Take[]
  takes: Take[]
  comparing: number
  takeRevision: number
  project: Project | null
  dirty: boolean
}

export function makeDevice(storage?: Pick<Storage, 'getItem' | 'setItem'>) {
  const subs = new Set<() => void>()
  let serial = 0
  let key = ''
  let readOnly = false
  const unsaved = new Map<string, { doc: Document; readOnly: boolean }>()
  const keyFor = (p: Project | null) => 'kumi:chords:v1:' + JSON.stringify(p ? [p.daw, p.id] : ['local'])
  // Keep the most recently disconnected document for an interrupted first save.
  let suspended: { doc: Document; readOnly: boolean } | undefined
  const load = (project: Project | null): Document => {
    key = keyFor(project)
    const cached = unsaved.get(key)
    if (cached) {
      readOnly = cached.readOnly
      return { ...cached.doc, project, revision: ++serial, takes: [], takeRevision: 0, comparing: -1 }
    }
    let state = music.initial()
    const recovered: Take[] = []
    let scenes: Take[] = []
    readOnly = false
    try {
      const data = storage?.getItem(key)
      if (data) {
        const raw = JSON.parse(data)
        state = music.restore(raw.state)
        scenes = raw.scenes.slice(0, 12).map((s: Take) => ({ label: String(s.label), state: music.restore(s.state) }))
      } else if (project) {
        state = music.apply(state, contextSettings(project))
        if (project.key || project.scale) {
          state = music.apply(music.apply(state, { type: 'generate', seed: 1, sevenths: true }), { type: 'smooth' })
        }
      }
    } catch {
      readOnly = true
    }
    // A temporarily missing durable ID can return after a first save. In a
    // collision, keep the saved project intact and surface both sets of ideas.
    if (project?.saved && project.openId && project.openId !== project.id) {
      const source = keyFor({ ...project, id: project.openId })
      try {
        const other = unsaved.get(source)?.doc ?? JSON.parse(storage?.getItem(source) ?? 'null')
        if (other && JSON.stringify([other.state, other.scenes]) !== JSON.stringify([state, scenes])) {
          recovered.push({ label: 'Before save', state: music.restore(other.state) })
          for (const s of other.scenes.slice(0, 12))
            recovered.push({ label: String(s.label), state: music.restore(s.state) })
        }
      } catch {
        /* Invalid recovery data must not disable the current project. */
      }
    }
    return {
      state,
      selected: state.slots[0].id,
      history: [],
      undone: [],
      revision: ++serial,
      takes: [],
      takeRevision: 0,
      comparing: -1,
      scenes,
      recovered,
      project,
      dirty: readOnly || !storage,
    }
  }
  let doc = load(null)
  function publish(change: Partial<Document>, save = false) {
    doc = { ...doc, ...change }
    if (save && storage && !readOnly) {
      try {
        storage.setItem(key, JSON.stringify({ state: doc.state, scenes: doc.scenes }))
        doc.dirty = false
      } catch {
        doc.dirty = true
      }
    }
    if (doc.dirty) unsaved.set(key, { doc, readOnly })
    else unsaved.delete(key)
    for (const fn of subs) fn()
  }
  function commit(state: music.State, label: string, actor: string, selected = doc.selected) {
    if (JSON.stringify(state) === JSON.stringify(doc.state)) return
    const entry = { state: doc.state, label, actor, revision: serial + 1 }
    publish(
      {
        state,
        revision: ++serial,
        selected: state.slots.some((s) => s.id === selected) ? selected : state.slots[0].id,
        takes: [],
        takeRevision: 0,
        history: [entry, ...doc.history].slice(0, 64),
        undone: [],
        comparing: -1,
      },
      true,
    )
  }
  function edit(action: unknown, actor = 'You') {
    if (doc.comparing !== -1) throw Error('Keep the displayed take with useTake or return to Current before editing.')
    const state = music.apply(doc.state, action)
    const name = String((action as music.Action).type)
    const added = state.slots.find((s) => !doc.state.slots.some((x) => x.id === s.id))
    commit(state, name, actor, added?.id)
  }
  function undo(redo = false) {
    const change = (redo ? doc.undone : doc.history)[0]
    if (!change) throw Error('No more edits.')
    const revision = ++serial
    const opposite = { label: change.label, actor: 'You', state: doc.state, revision }
    publish(
      {
        revision,
        takes: [],
        takeRevision: 0,
        state: change.state,
        comparing: -1,
        selected: change.state.slots.some((s) => s.id === doc.selected) ? doc.selected : change.state.slots[0].id,
        history: redo ? [opposite, ...doc.history] : doc.history.slice(1),
        undone: redo ? doc.undone.slice(1) : [opposite, ...doc.undone],
      },
      true,
    )
  }
  function propose(seed: number, mode: 'harmony' | 'voicing', id?: string) {
    const takes: Take[] = []
    const seen = new Set([JSON.stringify(doc.state)])
    for (let i = 0; i < 24 && takes.length < 3; i++) {
      const next = music.apply(doc.state, { type: 'vary', seed: (seed + i) >>> 0, mode, id })
      if (seen.has(JSON.stringify(next))) continue
      seen.add(JSON.stringify(next))
      takes.push({ label: 'Take ' + (takes.length + 1), state: next })
    }
    if (!takes.length) throw Error('No distinct take possible. Unlock a chord or change the variation mode.')
    const revision = ++serial
    publish({ takes, revision, takeRevision: revision, comparing: 0 })
  }
  function accept(index: number, actor = 'You') {
    if (!doc.takeRevision) throw Error('You edited the progression. Generate new takes to keep those edits.')
    const t = doc.takes[index]
    if (!t) throw Error('Choose a take.')
    commit(t.state, 'use ' + t.label, actor)
    publish({ takes: [], comparing: -1 })
  }
  function connect(project: Project | null) {
    const same = (a: Project | null, b: Project | null) =>
      a?.daw === b?.daw && a?.id === b?.id && a?.openId === b?.openId
    if (same(doc.project, project)) {
      publish({ project })
      return
    }
    if (!project && doc.project) suspended = { doc, readOnly }
    const previous = doc.project ? { doc, readOnly } : suspended
    const old = previous?.doc.project
    const firstSave =
      old &&
      old.saved === false &&
      project?.saved &&
      old.daw === project.daw &&
      old.openId &&
      old.openId === project.openId
    let occupied = unsaved.has(keyFor(project))
    if (firstSave) {
      try {
        occupied ||= !!storage?.getItem(keyFor(project))
      } catch {
        occupied = true
      }
    }
    if (previous && project && old && ((firstSave && !occupied) || same(old, project))) {
      doc = previous.doc
      readOnly = previous.readOnly
      key = keyFor(project)
      suspended = undefined
      publish({ project, revision: ++serial, comparing: -1, takes: [], takeRevision: 0 }, !!firstSave)
    } else {
      if (project) suspended = undefined
      doc = load(project)
      publish({})
    }
  }
  function select(id: string) {
    if (!doc.state.slots.some((s) => s.id === id)) throw Error('Choose an existing chord.')
    if (doc.selected !== id) publish({ selected: id, revision: ++serial })
  }
  const viewed = () => doc.takes[doc.comparing]?.state ?? doc.state
  function read() {
    return {
      name: 'Chord Workshop',
      revision: doc.revision,
      selected: doc.selected,
      current: doc.state,
      keyName: music.keys[doc.state.key],
      takes: doc.takes.map((t, i) => ({
        number: i + 1,
        slots: t.state.slots.map((s) => ({ name: s.name, notes: s.notes })),
      })),
      takesFrom: doc.takeRevision || undefined,
      comparing: doc.comparing + 1,
      scenes: doc.scenes.map((t) => t.label),
      saved: !doc.dirty,
    }
  }
  function act({ action, args = {}, expectedRevision }: DeviceCall) {
    if (action === 'describe')
      return {
        name: 'Chord Workshop',
        instructions: music.describe.replace(
          'Use {type, ...fields}.',
          'Use action for the verb and args for its fields.',
        ),
        extra:
          'select {id}, propose {seed,mode:voicing|harmony,id?} returns up to 3 alternatives, useTake {number:1..3} commits, audition {id?} plays a chord or the displayed phrase once on the approved output, stop {}. Only the producer can release a lock.',
      }
    if (action === 'read') return read()
    if (expectedRevision !== doc.revision) throw Error('Revision changed. Read again and respect the latest edits.')
    if (action === 'lock' && args.locked === false) throw Error('Ask the producer to release the lock.')
    if (action === 'select') select(String(args.id))
    else if (action === 'propose') {
      if (!Number.isInteger(args.seed) || Number(args.seed) < 0 || Number(args.seed) > 4294967295)
        throw Error('Use an integer seed from 0 to 4294967295.')
      if (args.mode !== 'voicing' && args.mode !== 'harmony') throw Error('Choose voicing or harmony.')
      propose(Number(args.seed), args.mode, args.id as string | undefined)
    } else if (action === 'useTake') {
      if (!Number.isInteger(args.number)) throw Error('Choose a take number.')
      accept(Number(args.number) - 1, 'Kumi')
    } else edit({ ...args, type: action }, 'Kumi')
    return read()
  }
  return {
    subscribe: (notify: () => void) => {
      subs.add(notify)
      return () => {
        subs.delete(notify)
      }
    },
    get: () => doc,
    connect,
    edit,
    undo,
    propose,
    accept,
    act,
    select,
    viewed,
    compare: (comparing: number) => {
      if (comparing !== -1 && !doc.takes[comparing]) throw Error('Choose a take.')
      if (comparing !== doc.comparing) publish({ comparing, revision: ++serial })
    },
    replace: (state: music.State, label: string) => commit(music.restore(state), label, 'You'),
    keep: (label: string) => {
      if (doc.scenes.length >= 12) throw Error('There are 12 saved scenes. Remove one before saving another.')
      publish(
        {
          scenes: [
            ...doc.scenes,
            { label: label.trim().slice(0, 48) || 'Scene ' + (doc.scenes.length + 1), state: viewed() },
          ],
        },
        true,
      )
    },
    removeScene: (i: number) => publish({ scenes: doc.scenes.filter((_, j) => i !== j) }, true),
  }
}

export function contextSettings(project: Project): music.Action {
  const names = ['C', 'C#', 'D', 'D#', 'E', 'F', 'F#', 'G', 'G#', 'A', 'A#', 'B']
  const name = project.key?.replace('♯', '#').replace('b', '♭')
  const key = Math.max(names.indexOf(name ?? ''), music.keys.indexOf(name ?? ''))
  const scale = music.scales.find((s) => s.toLowerCase() === project.scale?.toLowerCase())
  const tempo = project.tempo ?? 0
  return {
    type: 'settings',
    key: key < 0 ? undefined : key,
    scale,
    bpm: tempo >= 30 && tempo <= 300 ? tempo : undefined,
  }
}

function local() {
  try {
    return typeof window === 'undefined' ? undefined : window.localStorage
  } catch {
    return undefined
  }
}
export const device = makeDevice(local())
