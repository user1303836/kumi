import { call } from './bridge.ts'
import { events, type NoteEvent, type State } from './extensions/chords/engine.ts'

export type Port = { id: string; name: string; virtualPort?: boolean }
export type Route = { port: Port; channel: number; trackId?: string }
type Snapshot = {
  route: Route | null
  playing: boolean
  repeat: boolean
  pending: boolean
  state: State | null
  beats: number
  error: string
}
type Status = {
  playing: boolean
  beat: number
  pending: boolean
  error: string | null
}
type Phrase = { state: State; events: NoteEvent[]; beats: number; bpm: number }

function phrase(state: State): Phrase {
  const beats = state.slots.reduce((sum, slot) => sum + slot.beats, 0)
  if (!(beats > 0) || !(state.bpm > 0)) throw Error('Choose a chord and tempo to play.')
  return { state, beats, bpm: state.bpm, events: events(state) }
}

const idle = { playing: false, repeat: false, pending: false, state: null, beats: 0, error: '' }
let snapshot: Snapshot = { ...idle, route: null }
const subscribers = new Set<() => void>()
function publish(change: Partial<Snapshot>) {
  snapshot = { ...snapshot, ...change }
  for (const fn of subscribers) fn()
}

// One command stream for both the agent and the transport. An old status
// response or a queued edit cannot revive a stopped or rerouted performance.
let tail = Promise.resolve()
function enqueue(work: () => Promise<void>) {
  const result = tail.then(work)
  tail = result.catch((error) => publish({ error: String(error) }))
  return result
}

let current: Phrase | null = null
let queued: Phrase | null = null
let attemptedMidi = false
let needsRelease = false
let timer = 0
let origin = 0
let edit = 0

function commit(next: Phrase) {
  current = next
  queued = null
  publish({ state: next.state, beats: next.beats, pending: false })
}

// Preview uses the audio clock. A short bell-like strike sits over a slower
// decaying fundamental. Harder strikes bring out more of the upper partials.
let audio: AudioContext | undefined
let suspend = 0
type Pass = { phrase: Phrase; start: number; index: number }
type Preview = {
  ctx: AudioContext
  bus: GainNode
  voices: Map<OscillatorNode, number>
  pass: Pass
  next?: Pass
}
let local: Preview | undefined

// WebKit may need the first click to resume. Construct a suspended context during
// idle time so that the first chord doesn't have to wait for driver discovery.
function prepare() {
  if (audio || snapshot.route || typeof AudioContext === 'undefined') return
  try {
    audio = new AudioContext({ latencyHint: 'interactive' })
    if (audio.state === 'running') void audio.suspend().catch(() => {})
  } catch {
    /* The first user gesture can retry. */
  }
}

async function unlock() {
  clearTimeout(suspend)
  const ctx = (audio ??= new AudioContext({ latencyHint: 'interactive' }))
  if (ctx.state !== 'running') {
    // Autoplay restrictions can leave resume() pending indefinitely when
    // an agent auditions a chord before the first user gesture.
    let timeout = 0
    try {
      await Promise.race([
        ctx.resume(),
        new Promise<never>((_, reject) => {
          timeout = window.setTimeout(() => reject(Error('Click Play to enable piano preview.')), 1200)
        }),
      ])
    } finally {
      clearTimeout(timeout)
    }
  }
  return ctx
}

function strike(preview: Preview, event: NoteEvent, start: number, end: number) {
  const { ctx, bus, voices } = preview
  const frequency = 440 * 2 ** ((event.note - 69) / 12)
  const velocity = event.velocity / 127
  const peak = start + Math.min(0.005, (end - start) / 2)
  function partial(ratio: number, strength: number, decay: number) {
    if (frequency * ratio >= ctx.sampleRate / 2) return
    const osc = ctx.createOscillator()
    const amp = ctx.createGain()
    osc.frequency.value = frequency * ratio
    const level = 0.066 * velocity * strength
    amp.gain.setValueAtTime(0, start)
    amp.gain.linearRampToValueAtTime(level, peak)
    amp.gain.exponentialRampToValueAtTime(Math.max(1e-7, level * Math.exp(-(end - peak) / decay)), end)
    amp.gain.setTargetAtTime(0, end, 0.026)
    osc.connect(amp).connect(bus)
    voices.set(osc, start)
    osc.onended = () => {
      voices.delete(osc)
      osc.disconnect()
      amp.disconnect()
      if (!voices.size && local !== preview) bus.disconnect()
    }
    osc.start(start)
    osc.stop(end + 0.16)
  }
  partial(1, 1, 1.75)
  partial(2.003, 0.27 * velocity, 0.39)
  partial(6.98, 0.11 * velocity ** 2, 0.078)
}

function schedule(preview: Preview, pass: Pass, now: number, horizon: number) {
  const { events, bpm, beats } = pass.phrase
  const step = 60 / bpm
  while (pass.index < events.length) {
    const event = events[pass.index]
    const start = pass.start + event.start * step
    if (start > horizon) return start
    const end = start + event.duration * step
    if (end > now) strike(preview, event, Math.max(now, start), end)
    pass.index++
  }
  return pass.start + beats * step
}

function tick() {
  clearTimeout(timer)
  const preview = local
  if (!preview) return
  const now = preview.ctx.currentTime
  // Even a quarter-beat chord at 300 BPM lasts 50 ms. At most one
  // upcoming pass is scheduled, and it stays replaceable until it starts.
  const horizon = now + 0.04
  try {
    const { phrase, start } = preview.pass
    const end = start + (phrase.beats * 60) / phrase.bpm
    if (now >= end) {
      if (!snapshot.repeat) return finish()
      if (now - end > 0.25) throw Error('Piano preview was interrupted. Press Play to restart.')
      preview.pass = preview.next ?? { phrase: queued ?? phrase, start: end, index: 0 }
      preview.next = undefined
      const length = (preview.pass.phrase.beats * 60) / preview.pass.phrase.bpm
      // Skip missed full passes so a late wakeup cannot bunch the attacks.
      if (now - end >= length) {
        preview.pass.start += Math.floor((now - end) / length) * length
        preview.pass.index = 0
      }
      origin = preview.pass.start
      if (queued) commit(queued)
    }
    const upcoming = schedule(preview, preview.pass, now, horizon)
    const p = preview.pass.phrase
    const boundary = preview.pass.start + (p.beats * 60) / p.bpm
    if (snapshot.repeat && boundary <= horizon) {
      preview.next ??= { phrase: queued ?? p, start: boundary, index: 0 }
      schedule(preview, preview.next, now, horizon)
    }
    const delay = Math.min(boundary - now, Math.max(0.012, upcoming - now - 0.028))
    timer = window.setTimeout(tick, Math.max(4, delay * 1000))
  } catch (error) {
    finish(String(error))
  }
}

function finish(error = '', cut = false) {
  clearTimeout(timer)
  if (local) {
    const { ctx, bus, voices } = local
    const now = ctx.currentTime
    if (cut || error) {
      bus.gain.setValueAtTime(1, now)
      bus.gain.linearRampToValueAtTime(0, now + 0.006)
      for (const osc of voices.keys()) osc.stop(now + 0.008)
    }
    if (!voices.size) bus.disconnect()
    local = undefined
    suspend = window.setTimeout(() => void ctx.suspend().catch(() => {}), 350)
  }
  current = queued = null
  publish({ ...idle, error })
}

function send(route: Route, p: Phrase, repeat: boolean, update: boolean) {
  // A rejected first chord may still have reached the device in part.
  attemptedMidi = needsRelease = true
  return call('midi_play', {
    port: route.port.id,
    channel: route.channel,
    events: p.events,
    beats: p.beats,
    bpm: p.bpm,
    repeat,
    update,
  })
}

async function syncNative() {
  if (!current || !snapshot.route) return false
  try {
    const before = performance.now()
    const status = await call<Status>('midi_status')
    if (!status.playing) {
      needsRelease = Boolean(status.error)
      finish(status.error ?? '')
      return false
    }
    if (queued && !status.pending) commit(queued)
    origin = (before + performance.now()) / 2000 - (status.beat * 60) / current.bpm
    return true
  } catch (error) {
    let message = String(error)
    try {
      await release(false)
    } catch (cleanup) {
      message += ' Releasing notes also failed. ' + String(cleanup)
    }
    finish(message)
    return false
  }
}

function poll() {
  const id = window.setTimeout(
    () =>
      void enqueue(async () => {
        if (timer === id && (await syncNative())) poll()
      }),
    80,
  )
  timer = id
}

async function release(panic: boolean) {
  // Only an explicit Panic may silence every voice on the last MIDI channel.
  if (panic && attemptedMidi) await call('midi_panic')
  else if (needsRelease) await call('midi_stop')
  needsRelease = false
}

async function halt(panic = false) {
  clearTimeout(timer)
  try {
    await release(panic)
  } finally {
    finish('', true)
  }
}

function play(state: State, repeat: boolean) {
  ++edit
  return enqueue(async () => {
    const p = phrase(state)
    if (current) await halt()
    if (snapshot.route) {
      await send(snapshot.route, p, repeat, false)
      origin = performance.now() / 1000
    } else {
      const ctx = await unlock()
      origin = ctx.currentTime + 0.012
      const bus = ctx.createGain()
      bus.connect(ctx.destination)
      local = { ctx, bus, voices: new Map(), pass: { phrase: p, start: origin, index: 0 } }
    }
    current = p
    publish({ playing: true, repeat, state, beats: p.beats, pending: false, error: '' })
    if (local) tick()
    else poll()
  })
}

function update(state: State) {
  const version = ++edit
  void enqueue(async () => {
    if (edit !== version || !current || !snapshot.repeat || (queued ?? current).state === state) return
    const p = phrase(state)
    if (local) {
      tick()
      if (!local) return
      if (local.next) {
        for (const [osc, at] of local.voices) {
          if (at < local.next.start) continue
          osc.stop()
          local.voices.delete(osc)
        }
        local.next = undefined
      }
    } else if (snapshot.route) {
      // An earlier edit may have just become audible between status polls.
      if (queued && !(await syncNative())) return
      await send(snapshot.route, p, true, true)
    }
    queued = p
    publish({ pending: true, error: '' })
    if (local) tick()
  })
}

function setRoute(route: Route | null) {
  return enqueue(async () => {
    if (route && (!route.port.id || !Number.isInteger(route.channel) || route.channel < 1 || route.channel > 16)) {
      throw Error('Choose a MIDI output and channel 1–16.')
    }
    const old = snapshot.route
    if (route?.port.id === old?.port.id && route?.channel === old?.channel && route?.trackId === old?.trackId) return
    try {
      if (current || needsRelease) await halt()
    } catch (error) {
      // A disappearing track or device must revoke the previous approval.
      publish({ route: null })
      throw error
    }
    publish({ route, error: '' })
  })
}

function position() {
  if (!current) return 0
  const seconds = Math.max(0, (local ? local.ctx.currentTime : performance.now() / 1000) - origin)
  const beat = (seconds * current.bpm) / 60
  if (!snapshot.repeat) return Math.min(beat, current.beats)
  if (beat < current.beats || !queued) return beat % current.beats
  return (((beat - current.beats) * queued.bpm) / current.bpm) % queued.beats
}

export const player = {
  get: () => snapshot,
  subscribe(fn: () => void) {
    subscribers.add(fn)
    return () => {
      subscribers.delete(fn)
    }
  },
  play,
  update,
  position,
  setRoute,
  prepare,
  canPanic: () => attemptedMidi,
  stop(panic = false) {
    ++edit
    return enqueue(() => halt(panic))
  },
}
