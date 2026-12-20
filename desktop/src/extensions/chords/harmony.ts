// A slot's notes are authoritative. The chord symbol is a reading of those
// pitches, with a root hint to distinguish e.g. C6 and Am7/C across edits.
export interface Slot {
  id: string
  root: number
  quality: string
  name: string
  notes: number[]
  beats: number
  locked: boolean
}

type Tonality = { key: number; scale: string }
export const keys = ['C', 'D♭', 'D', 'E♭', 'E', 'F', 'G♭', 'G', 'A♭', 'A', 'B♭', 'B']
const steps: Record<string, number[]> = {
  Major: [0, 2, 4, 5, 7, 9, 11],
  Minor: [0, 2, 3, 5, 7, 8, 10],
  Dorian: [0, 2, 3, 5, 7, 9, 10],
  Mixolydian: [0, 2, 4, 5, 7, 9, 10],
  Lydian: [0, 2, 4, 6, 7, 9, 11],
  Phrygian: [0, 1, 3, 5, 7, 8, 10],
  Locrian: [0, 1, 3, 5, 6, 8, 10],
  'Harmonic minor': [0, 2, 3, 5, 7, 8, 11],
  'Melodic minor': [0, 2, 3, 5, 7, 9, 11],
  'Major pentatonic': [0, 2, 4, 7, 9],
  'Minor pentatonic': [0, 3, 5, 7, 10],
  Blues: [0, 3, 5, 6, 7, 10],
  'Whole tone': [0, 2, 4, 6, 8, 10],
}
export const scales = Object.keys(steps)

// Order breaks ties in ambiguous chords, after preferring a known root or the bass.
const forms: Record<string, [string, number[]]> = {
  maj: ['Major', [0, 4, 7]],
  min: ['Minor', [0, 3, 7]],
  dim: ['Diminished', [0, 3, 6]],
  aug: ['Augmented', [0, 4, 8]],
  sus2: ['Suspended 2nd', [0, 2, 7]],
  sus4: ['Suspended 4th', [0, 5, 7]],
  '5': ['Power chord', [0, 7]],
  quartal: ['Stacked fourths', [0, 5, 10]],
  'maj7(no5)': ['Major 7th, no 5th', [0, 4, 11]],
  '6': ['Major 6th', [0, 4, 7, 9]],
  m6: ['Minor 6th', [0, 3, 7, 9]],
  '7': ['Dominant 7th', [0, 4, 7, 10]],
  maj7: ['Major 7th', [0, 4, 7, 11]],
  m7: ['Minor 7th', [0, 3, 7, 10]],
  dim7: ['Diminished 7th', [0, 3, 6, 9]],
  m7b5: ['Half diminished', [0, 3, 6, 10]],
  mMaj7: ['Minor major 7th', [0, 3, 7, 11]],
  augMaj7: ['Augmented major 7th', [0, 4, 8, 11]],
  '7sus4': ['Suspended 7th', [0, 5, 7, 10]],
  '7b5': ['Dominant flat 5', [0, 4, 6, 10]],
  '7#5': ['Dominant sharp 5', [0, 4, 8, 10]],
  add9: ['Added 9th', [0, 4, 7, 14]],
  madd9: ['Minor added 9th', [0, 3, 7, 14]],
  '9': ['Dominant 9th', [0, 4, 7, 10, 14]],
  maj9: ['Major 9th', [0, 4, 7, 11, 14]],
  m9: ['Minor 9th', [0, 3, 7, 10, 14]],
  '6/9': ['Major 6/9', [0, 4, 7, 9, 14]],
  'm6/9': ['Minor 6/9', [0, 3, 7, 9, 14]],
  '7b9': ['Dominant flat 9', [0, 4, 7, 10, 13]],
  '7#9': ['Dominant sharp 9', [0, 4, 7, 10, 15]],
  '11': ['Dominant 11th', [0, 4, 7, 10, 14, 17]],
  maj11: ['Major 11th', [0, 4, 7, 11, 14, 17]],
  m11: ['Minor 11th', [0, 3, 7, 10, 14, 17]],
  '7#11': ['Dominant sharp 11', [0, 4, 7, 10, 18]],
  'maj7#11': ['Major 7 sharp 11', [0, 4, 7, 11, 18]],
  '13': ['Dominant 13th', [0, 4, 7, 10, 14, 21]],
  maj13: ['Major 13th', [0, 4, 7, 11, 14, 21]],
  m13: ['Minor 13th', [0, 3, 7, 10, 14, 21]],
}
// Numeric suffixes enumerate first in JS objects. Present the usual triads first.
export const qualities = ['maj', 'min', 'maj7', 'm7', '7', 'dim', 'aug', 'sus2', 'sus4']
qualities.push(...Object.keys(forms).filter((q) => !qualities.includes(q)))
export const qualityNames: Record<string, string> = Object.fromEntries(qualities.map((q) => [q, forms[q]![0]]))

export function pc(n: number): number {
  return ((n % 12) + 12) % 12
}

export function noteName(midi: number): string {
  return keys[pc(midi)]! + (Math.floor(midi / 12) - 1)
}

export function scaleNotes({ key, scale }: Tonality): number[] {
  if (!scales.includes(scale)) throw Error('Choose a listed scale.')
  return steps[scale]!.map((offset) => pc(offset + key))
}

function mask(notes: number[], root = 0): number {
  return notes.reduce((set, note) => set | (1 << pc(note - root)), 0)
}
const signatures = new Map(qualities.map((q) => [mask(forms[q]![1]), q]))

function symbol(root: number, quality: string, bass: number): string {
  const suffix = quality === 'maj' ? '' : quality === 'min' ? 'm' : quality
  return keys[root]! + suffix + (root === bass ? '' : '/' + keys[bass])
}

export function sortNotes(notes: number[]): number[] {
  if (
    notes.length === 0 ||
    notes.length > 12 ||
    new Set(notes).size !== notes.length ||
    notes.some((n) => !Number.isInteger(n) || n < 0 || n > 127)
  ) {
    throw Error('Choose 1–12 distinct MIDI notes between 0 and 127.')
  }
  return [...notes].sort((a, b) => a - b)
}

export function identify(
  notes: number[],
  hint?: number,
  qualityHint?: string,
): Pick<Slot, 'root' | 'quality' | 'name'> {
  const bass = pc(notes[0]!)
  const classes = new Set(notes.map(pc))
  // Keep explicit slash chords such as C/D, even when the bass is a
  // non-chord tone. The same pitches could also spell a larger extension.
  if (hint !== undefined && qualityHint && qualities.includes(qualityHint)) {
    const withBass = [...forms[qualityHint]![1], bass - hint]
    if (mask(notes, hint) === mask(withBass)) {
      return { root: hint, quality: qualityHint, name: symbol(hint, qualityHint, bass) }
    }
  }
  const roots = hint !== undefined && classes.has(hint) ? [hint, ...classes] : classes
  for (const root of roots) {
    const quality = signatures.get(mask(notes, root))
    if (quality) return { root, quality, name: symbol(root, quality, bass) }
  }
  return { root: bass, quality: 'custom', name: [...classes].map((n) => keys[n]).join('·') }
}

export function detect(notes: number[]): string {
  return notes.length ? identify(sortNotes(notes)).name : ''
}

export function chord(root: number, quality: string): Slot {
  if (!Number.isInteger(root) || root < 0 || root > 11 || !qualities.includes(quality)) {
    throw Error('Choose a root from 0 to 11 and a listed chord quality.')
  }
  const notes = forms[quality]![1].map((offset) => 48 + root + offset)
  return {
    id: `pitch-${root}-${qualities.indexOf(quality)}`,
    name: symbol(root, quality, root),
    root,
    quality,
    notes,
    beats: 4,
    locked: false,
  }
}

function pitch(text: string): number {
  const natural = [9, 11, 0, 2, 4, 5, 7][text.toUpperCase().charCodeAt(0) - 65]!
  return pc(natural + (text[1] === '#' ? 1 : text[1] === 'b' ? -1 : 0))
}

export function parseChord(text: string): Slot {
  const normalized = text.trim().replaceAll('♯', '#').replaceAll('♭', 'b').replace('Δ', 'maj')
  const match = /^([a-gA-G][#b]?)(.*?)(?:\/([a-gA-G][#b]?))?$/.exec(normalized)
  if (!match) throw Error('Enter a chord such as Fm9, Dbmaj7 or Ab/C.')
  const aliases = new Map([
    ['', 'maj'],
    ['m', 'min'],
    ['M', 'maj'],
    ['-', 'min'],
    ['sus', 'sus4'],
    ['+', 'aug'],
    ['°', 'dim'],
    ['°7', 'dim7'],
    ['ø', 'm7b5'],
    ['ø7', 'm7b5'],
  ])
  const suffix = match[2]!
  const quality = aliases.get(suffix) ?? suffix.replace(/^M(?=\d)/, 'maj').replace(/^(min|-)(?=\d)/, 'm')
  const result = chord(pitch(match[1]!), quality)
  if (match[3]) {
    const bass = pitch(match[3])
    if (bass !== result.root) {
      result.notes = result.notes.filter((midi) => pc(midi) !== bass)
      result.notes.unshift(48 + result.root - pc(result.root - bass))
      result.name = symbol(result.root, quality, bass)
    }
  }
  return result
}

// Return the exact stacked thirds in seven-note scales. For pentatonic
// and symmetric scales prefer playable shapes entirely within the scale.
export function diatonic(state: Tonality, sevenths = false): Slot[] {
  const scale = scaleNotes(state)
  return scale.map((root, i) => {
    if (scale.length === 7) {
      const notes = [0, 2, 4, 6].slice(0, sevenths ? 4 : 3).map((x) => scale[(i + x) % 7]!)
      const quality = signatures.get(mask(notes, root))
      if (quality) return chord(root, quality)
    }
    const shapes = sevenths ? ['maj7', 'm7', '7', 'm7b5', 'dim7', '7sus4', '7#5', '6', 'm6'] : []
    const quality = [...shapes, 'maj', 'min', 'aug', 'dim', 'sus2', 'sus4', 'quartal', 'maj7(no5)', '5'].find((q) =>
      forms[q]![1].every((n) => scale.includes(pc(n + root))),
    )
    return chord(root, quality!)
  })
}

// The bass, final note and frequency of a tonic are evidence when
// several modes contain all the same notes. Scores are relative fit, 0–1.
export function detectKeys(notes: number[]): (Tonality & { score: number })[] {
  if (!notes.length) return []
  const counts: number[] = Array(12).fill(0)
  for (const note of notes) counts[pc(note)]!++
  return scales
    .flatMap((scale) =>
      keys.map((_, key) => {
        const pcs = scaleNotes({ key, scale })
        const coverage = pcs.reduce((n, pitch) => n + counts[pitch]!, 0) / notes.length
        const anchor = (pc(notes[0]!) === key ? 0.08 : 0) + (pc(notes[notes.length - 1]!) === key ? 0.04 : 0)
        const score =
          0.7 * coverage +
          (0.16 * counts[key]!) / notes.length +
          anchor +
          (scale === 'Major' || scale === 'Minor' ? 0.02 : 0)
        return { key, scale, score }
      }),
    )
    .sort((a, b) => b.score - a.score)
}

export function suggest(state: Tonality & { slots: Slot[] }, afterIndex: number): Slot[] {
  const previous = state.slots[afterIndex]
  const choices = diatonic(state, previous !== undefined && previous.notes.length >= 4)
  if (!previous) return choices.slice(0, 4)
  const common = new Set(previous.notes.map(pc))
  const rank = (slot: Slot) => {
    const motion = pc(slot.root - previous.root)
    const pull = motion === 5 ? 4 : motion === 7 ? 3 : motion === 2 || motion === 10 ? 2 : 0
    return pull + (slot.root === state.key ? 1 : 0) + slot.notes.filter((n) => common.has(pc(n))).length
  }
  return choices
    .filter((s) => s.root !== previous.root)
    .sort((a, b) => rank(b) - rank(a))
    .slice(0, 4)
}
