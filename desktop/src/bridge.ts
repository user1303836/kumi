import { Channel, invoke, isTauri } from '@tauri-apps/api/core'

export const native = isTauri()
type Fields = Record<string, unknown>
export function call<T = void>(cmd: string, args: Fields = {}): Promise<T> {
  if (!native) return Promise.reject(Error('Open Kumi Desktop to use native audio, files and DAW services.'))
  return invoke<T>(cmd, args)
}

const listeners = new Set<(e: any) => void>()
export function onEvent(callback: (event: any) => void) {
  listeners.add(callback)
  return () => {
    listeners.delete(callback)
  }
}
let generation = Date.now()
// Stop queued view commands before the next asynchronous route teardown begins.
export function invalidateConnection() {
  ++generation
}
export async function sessionCall<T = void>(command: string, args: Fields = {}): Promise<T> {
  const stamp = generation
  const response = await call<T>(command, { ...args, generation: stamp })
  if (stamp !== generation) throw Error('Project connection changed.')
  return response
}
export async function op<T = void>(type: string, args: Fields = {}): Promise<T> {
  const response = await sessionCall<T>('session_op', { request: { ...args, type } })
  if (type === 'map' && typeof response === 'string') return JSON.parse(response)
  return response
}

export type DeviceCall = { action: string; args?: Fields; expectedRevision?: number }
export function connection(
  daw: string,
  onUpdate: (update: any) => void,
  device: (request: DeviceCall) => Promise<unknown>,
) {
  const stamp = ++generation
  if (!native) return Promise.resolve()
  if (daw === 'terminal') return call('disconnect')
  const updates = new Channel<any>()
  updates.onmessage = (message) => {
    if (stamp !== generation) return
    if (message.kind === 'event') for (const fn of listeners) fn(message.event)
    if (message.kind !== 'device') {
      onUpdate(message)
      return
    }
    const id: number = message.id
    void call('device_claim', { id })
      .then(async () => {
        if (stamp !== generation) throw Error('Connection changed.')
        const value = await device(message.request)
        return call('device_reply', { id, value })
      })
      .catch((error) => call('device_reply', { id, error: String(error) }).catch(() => {}))
  }
  return call('connect', { daw, generation, updates })
}

export function save(name: string, data: Uint8Array) {
  if (native) return call<string | null>('save_file', { name, bytes: Array.from(data) })
  const a = document.createElement('a')
  a.href = URL.createObjectURL(new Blob([new Uint8Array(data)]))
  a.download = name
  a.click()
  setTimeout(() => URL.revokeObjectURL(a.href), 15_000)
  return Promise.resolve(name)
}
