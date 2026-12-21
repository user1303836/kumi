import {
  Piano,
  Map,
  Palette,
  Music,
  Clock3,
  MessagesSquare,
  AudioLines,
  Brain,
  ScrollText,
  Headphones,
  Activity,
  Crosshair,
  Bot,
  BookOpen,
} from 'lucide-react'

export const views = {
  chords: ['Chord Workshop', Piano],
  map: ['Sound map', Map],
  palette: ['Palette', Palette],
  music: ['My music', Music],
  focus: ['Focus', Crosshair],
  history: ['History', Clock3],
  conversations: ['Conversations', MessagesSquare],
  jobs: ['Background jobs', Activity],
  memory: ['Memory', Brain],
  recipes: ['Recipes', ScrollText],
  models: ['Models & sign-in', Bot],
  slots: ['Listening', Headphones],
  audio: ['Audio models', AudioLines],
  help: ['Help & shortcuts', BookOpen],
} as const
export type View = keyof typeof views
export const pages = Object.keys(views) as View[]
export type Open = (view: View | 'terminal') => void
export const firstFrame = { ms: 0 }
export const focusDraft = (text?: string) => {
  window.dispatchEvent(new CustomEvent('compose', { detail: text }))
}
