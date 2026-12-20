import { useSyncExternalStore } from 'react'
import { connection, invalidateConnection, native, op } from './bridge'
import { observe, perform } from './studio'
import { device } from './device'
import { player } from './playback'

export const daws = { chat: 'Standalone', live: 'Ableton Live', reaper: 'REAPER', renoise: 'Renoise' }
export type Daw = keyof typeof daws
type Role = 'user' | 'assistant' | 'tool' | 'notice' | 'error' | 'aside'
export type Line = { role: Role; text: string; id?: string; done?: boolean }
type Chat = {
  lines: Line[]
  busy: boolean
  working: string
  ready: boolean
  error: string
  generation: number
  composer: number
  daw: Daw
  terminal: boolean
  events: any[]
  snapshot: any
  job: any
  progress: any
  draft: string
  pinned: any
  files: any[]
  references: any[]
}
let epoch = 0
const freshComposer = () => ({ composer: ++epoch, files: [], references: [], pinned: null })
const blank = (daw: Daw, generation: number): Chat => ({
  lines: [],
  busy: false,
  working: '',
  ready: false,
  error: '',
  generation,
  daw,
  terminal: false,
  events: [],
  snapshot: null,
  job: null,
  progress: null,
  draft: '',
  ...freshComposer(),
})
function preferred(): Daw {
  try {
    return (localStorage.getItem('kumi:daw') as Daw) || 'chat'
  } catch {
    return 'chat'
  }
}
let chat = blank(preferred(), 0)
if (!Object.hasOwn(daws, chat.daw)) chat.daw = 'chat'
const listeners = new Set<() => void>()
const subscribe = (fn: () => void) => {
  listeners.add(fn)
  return () => {
    listeners.delete(fn)
  }
}
let scheduled = 0
const emit = () => {
  scheduled = 0
  for (const fn of listeners) fn()
}
export function patch(change: Partial<Chat>, batch = false) {
  chat = { ...chat, ...change }
  if (batch) {
    if (!scheduled) scheduled = requestAnimationFrame(emit)
  } else emit()
}
export const current = () => chat
export const useChat = () => useSyncExternalStore(subscribe, current)
export const useSession = () => useSyncExternalStore(subscribe, () => chat.snapshot)
export const useGeneration = () => useSyncExternalStore(subscribe, () => chat.generation)
const focus = () => chat.events.filter((e) => e.type === 'focus' || e.type === 'transport')
export const clear = () => patch({ lines: [], events: focus(), ...freshComposer(), working: '' })

function append(role: Role, text: string, id?: string, stream = false) {
  const last = chat.lines.at(-1)
  if (stream && last?.role === role && last.id === id && !last.done) {
    patch({ lines: [...chat.lines.slice(0, -1), { ...last, text: last.text + text }] }, true)
  } else patch({ lines: [...chat.lines.slice(-499), { role, text, id }] }, stream)
}
export const reply = (text: string) => append('notice', text)
function pushEvent(event: any) {
  const { type } = event
  switch (type) {
    case 'text':
      return append('assistant', event.text, undefined, true)
    case 'aside':
      return append('aside', event.text, String(event.id), true)
    case 'tool-start':
      append('tool', event.name, event.id)
      break
    case 'tool-end':
      patch({
        lines: chat.lines.map((line) =>
          line.role === 'tool' && line.id === event.id
            ? {
                ...line,
                done: true,
                text: event.name + (event.isError ? ' · failed' : ' · ' + event.elapsedMs + ' ms'),
              }
            : line,
        ),
      })
      break
    case 'tool-input':
      return patch({ working: event.name }, true)
    case 'reasoning':
      return patch({ working: (chat.working + event.text).slice(-165).split('\n').filter(Boolean).at(-1) ?? '' }, true)
    case 'doing':
      return patch({ working: event.text }, true)
    case 'pointed':
      patch({ pinned: event.pin })
      break
    case 'resend':
      if (chat.draft && chat.draft !== event.text) reply('Unsent message\n' + event.text)
      else patch({ draft: event.text })
      break
    case 'resumed':
    case 'forked':
    case 'taken-back': {
      const lines: Line[] = (event.lines ?? event.replay?.earlier ?? []).map(({ role, text }: Line) => ({ role, text }))
      if (!event.lines)
        for (const row of event.replay?.lines ?? []) {
          if (row.kind === 'request') lines.push({ role: 'user', text: row.text })
          if (row.event?.type === 'text') {
            const last = lines.at(-1)
            if (last?.role === 'assistant') last.text += row.event.text
            else lines.push({ role: 'assistant', text: row.event.text })
          }
        }
      patch({ lines: lines.slice(-500), events: focus(), ...freshComposer() })
      break
    }
    case 'state':
      patch({ busy: ['running', 'cancelling'].includes(event.state), working: '' })
      break
    case 'connection':
      break // DeviceHost sends the matching revocation in order with project updates.
    case 'turn-complete':
      patch({ working: '' })
      break
    case 'error':
      append('error', event.message)
      break
    case 'notice':
      reply(event.message)
      break
    case 'retry':
      reply(event.reason)
      break
    case 'sign-in':
    case 'slots-progress':
      return patch({ progress: event })
    case 'steer':
      append('user', event.text)
      break
    case 'focus':
    case 'transport':
      return patch({ events: [event, ...chat.events.filter((e) => e.type !== type).slice(0, 249)] }, true)
    case 'carry-on':
      reply(event.title)
      break
    case 'objective':
    case 'goal':
    case 'loop': {
      const status =
        type === 'loop'
          ? `${event.request} · ${event.rounds} rounds · ${event.kept} kept`
          : type === 'goal'
            ? `${event.goal} · ${event.rendered} rendered`
            : `${event.objective} · ${event.turns}/${event.turnBudget} turns`
      const line = [status, event.state, event.reason, event.next].filter(Boolean).join(' · ')
      if (!chat.busy || event.state !== 'running') reply(line)
      else patch({ working: line })
      break
    }
  }
  patch({ events: [event, ...chat.events.slice(0, 249)] }, true)
}
let lastProject: string | undefined
function update(message: any) {
  switch (message.kind) {
    case 'project': {
      const before = device.get().project
      const project = message.project
      if (before?.daw !== project?.daw || (before?.openId ?? before?.id) !== (project?.openId ?? project?.id)) {
        const id = project?.openId ?? project?.id
        const switched = !!id && !!lastProject && id !== lastProject
        if (id) lastProject = id
        patch({
          ...freshComposer(),
          events: switched ? [] : chat.events.filter((e) => !['transport', 'focus'].includes(e.type)),
          lines: switched ? [] : chat.lines,
        })
      }
      return observe(project)
    }
    case 'ready':
      return patch({ ready: !message.error, error: message.error || '' })
    case 'event':
      return pushEvent(message.event)
    case 'job':
      return patch({ job: message.job })
    case 'snapshot':
    case 'hello':
      return patch({
        snapshot: message.snapshot,
        busy: ['running', 'cancelling'].includes(message.snapshot?.status?.state),
      })
    case 'ended':
    case 'fatal':
      observe(null)
      patch({
        error:
          message.message ||
          (message.drained === false
            ? 'The previous session did not finish saving.'
            : 'Session ended. Reconnect to continue.'),
        ready: false,
        busy: false,
      })
  }
}

let switching = Promise.resolve()
export function start(daw: Daw, terminal = false) {
  invalidateConnection()
  lastProject = undefined
  const generation = chat.generation + 1
  const draft = chat.draft
  patch({ ...blank(daw, generation), draft })
  try {
    localStorage.setItem('kumi:daw', daw)
  } catch {
    /* Preference storage must never interrupt teardown. */
  }
  observe(null)
  switching = switching
    .then(async () => {
      await player.stop().catch(() => {})
      await player.setRoute(null).catch(() => {})
      if (chat.generation !== generation) return
      await connection(
        terminal ? 'terminal' : daw,
        (message) => {
          if (generation === chat.generation) update(message)
        },
        (request) => {
          if (generation !== chat.generation) throw Error('The session changed.')
          return perform(request)
        },
      )
      if (terminal && generation === chat.generation) patch({ terminal: true })
    })
    .catch((e) => {
      if (generation === chat.generation) patch({ error: String(e) })
    })
  return switching
}

export async function submit(text: string) {
  if (!native || !chat.ready) throw Error('Connect Kumi Desktop before sending a message.')
  const { generation, busy, files, references, pinned } = chat
  if (busy) {
    if (files.length || references.length || pinned)
      throw Error('Wait for the answer to finish before sending attachments.')
    if (!(await op<boolean>('steer', { text }))) throw Error('Kumi just finished. Send this as a new message.')
    return
  }
  append('user', text)
  const next = freshComposer()
  patch({ busy: true, ...next })
  try {
    await op('submit', { input: text, attachments: files, references: references.map((c) => c.reference), pinned })
  } catch (error) {
    if (next.composer === chat.composer) patch({ files, references, pinned })
    throw error
  } finally {
    if (generation === chat.generation) patch({ busy: false, working: '' })
  }
}
