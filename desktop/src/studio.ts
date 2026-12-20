import { useSyncExternalStore } from 'react'
import { device, type Project } from './device'
import { player } from './playback'
import type { DeviceCall } from './bridge'
import type { State, Slot } from './extensions/chords/engine'

export const useDevice = () => useSyncExternalStore(device.subscribe, device.get)
export const usePlayer = () => useSyncExternalStore(player.subscribe, player.get)
export const seed = () => crypto.getRandomValues(new Uint32Array(1))[0]
export const length = (state: State) => state.slots.reduce((sum, s) => sum + s.beats, 0)
export const preview = (slot: Slot) =>
  player.play({ ...device.viewed(), pattern: 'block', slots: [{ ...slot, beats: Math.min(slot.beats, 2) }] }, false)
export const toggle = (loop = true) => (player.get().playing ? player.stop() : player.play(device.viewed(), loop))

let last = device.viewed()
device.subscribe(() => {
  if (last === device.viewed()) return
  last = device.viewed()
  player.update(last)
})

export function observe(project: Project | null) {
  const previous = device.get().project
  const route = player.get().route
  const target = route?.trackId
  const track = project?.tracks.find((t) => t.id === target)
  const prior = previous?.tracks.find((t) => t.id === target)
  if (
    previous?.id !== project?.id ||
    previous?.daw !== project?.daw ||
    previous?.openId !== project?.openId ||
    (target && (!track || prior?.name !== track.name || prior.reference !== track.reference))
  ) {
    void player.stop().catch(() => {})
    void player.setRoute(null).catch(() => {})
  }
  device.connect(project)
}

export async function perform(request: DeviceCall) {
  const doc = device.get()
  const { action, args, expectedRevision } = request
  if (action === 'describe') return device.act(request)
  if (action === 'stop') {
    if (expectedRevision !== doc.revision) throw Error('Read the current device before stopping.')
    await player.stop()
  } else if (action === 'audition') {
    if (expectedRevision !== doc.revision) throw Error('Read the updated progression before auditioning.')
    const state = device.viewed()
    if (args?.id != null) {
      const slot = state.slots.find((s) => s.id === args.id)
      if (!slot) throw Error('Choose an existing chord.')
      await preview(slot)
    } else await player.play(state, false)
  } else device.act(request)
  const { project } = device.get()
  const { playing, route, pending } = player.get()
  const target = project?.tracks.find((t) => t.id === route?.trackId)
  const selected = project?.tracks.find((t) => t.id === project.selectedTrackId)
  return {
    ...device.act({ action: 'read' }),
    project: project && {
      daw: project.daw,
      name: project.name,
      tempo: project.tempo,
      meter: project.meter,
      key: project.key,
      scale: project.scale,
      selectedTrack: selected?.name,
    },
    playback: {
      playing,
      pending,
      output: route?.port.name ?? 'local piano',
      channel: route?.channel,
      target: target && { name: target.name, ref: target.modelRef, observedInput: target.midiInput },
      monitoringGuaranteed: false,
    },
  }
}
