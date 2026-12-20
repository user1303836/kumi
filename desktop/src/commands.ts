import { op, save } from './bridge'

type Command = {
  hint: string
  run: (input: string, reply: (s: string) => void, snapshot: any) => Promise<void>
}
type Conversation = { id: string; current: boolean; first: string; name?: string }
type Match = { row?: Conversation; rows?: Conversation[] }
type Change = { title: string; state: string; note?: string }
type Span = { at: number; changes: Change[] }
type Undo = { requests: number; undone: Change[]; words?: string; failed?: Change }
type Recipe = { name: string; params: { name: string; about: string }[] }

function idle(snapshot: any) {
  if (snapshot?.status?.state !== 'idle') throw Error('Wait for Kumi to finish or use /cancel first.')
}

// The session recognizes control words in any case with trailing punctuation.
function control(command: 'goal' | 'loop'): Command['run'] {
  return async (input, reply, snapshot) => {
    const text = input.trim()
    const word = text
      .toLowerCase()
      .replace(/[!-/:-@[-\x60{-~]+$/, '')
      .trim()
    const running = snapshot?.status?.state === 'running'
    const goal = command === 'goal'
    if (word === 'pause' || (goal && word === 'hold')) {
      if (running) await op('cancel')
      else reply('No ' + command + ' is running.')
      return
    }
    if (['stop', 'end', 'cancel'].includes(word) || (goal && ['clear', 'done'].includes(word))) {
      const stopped = await op<boolean>(goal ? 'stop-goal' : 'stop-loop')
      if (!stopped && !goal && running) await op('cancel')
      else if (!stopped) reply('There is no ' + command + ' to stop.')
      return
    }
    idle(snapshot)
    if (goal) await op('goal', { text: text || null })
    else await op('submit', { input: ('/loop ' + text).trim(), references: [], attachments: [] })
  }
}

// Keep the /recipe syntax used by the terminal, including quoted spaces and typed switches.
function recipeWords(input: string) {
  const words: { text: string; quoted: boolean }[] = []
  let word: { text: string; quoted: boolean } | undefined
  let quoted = false
  for (let i = 0; i < input.length; i++) {
    const c = input[i]
    if (!quoted && /\s/.test(c)) {
      if (word) words.push(word)
      word = undefined
      continue
    }
    word ??= { text: '', quoted: false }
    if (c === '"') {
      word.quoted = true
      quoted = !quoted
    } else if (quoted && c === '\\') word.text += input[++i] ?? ''
    else word.text += c
  }
  if (word) words.push(word)
  const name = words.shift()?.text
  if (!name || quoted) throw Error('Use /recipe "recipe name" field=value. Quote values containing spaces.')
  const params = Object.fromEntries(
    words.map(({ text, quoted }) => {
      const at = text.indexOf('=')
      if (at < 1) throw Error('Enter each recipe parameter as field=value.')
      const value = text.slice(at + 1)
      if (!quoted) {
        try {
          const parsed = JSON.parse(value)
          if (Number.isFinite(parsed) || typeof parsed === 'boolean') return [text.slice(0, at), parsed]
        } catch {
          /* Literal text */
        }
      }
      return [text.slice(0, at), value]
    }),
  )
  return { name, params }
}

export const extras: Record<string, Command> = {
  goal: {
    hint: 'Set a goal, check progress, edit, pause, resume or clear',
    run: control('goal'),
  },
  loop: {
    hint: 'Listen and adjust in rounds, pause, resume or stop',
    run: control('loop'),
  },
  stop: {
    hint: 'Stop DAW playback, clips and recording',
    async run(_, reply, snapshot) {
      if (snapshot?.status?.connection !== 'connected') return reply('Connect a DAW first.')
      if (snapshot.status.state === 'running') await op('cancel')
      const stopped = await op<boolean>('stop-daw')
      reply(stopped ? 'Transport stopped.' : 'Check the DAW. Kumi could not confirm it stopped.')
    },
  },
  resume: {
    hint: 'Continue a saved conversation by ID or name',
    async run(input, reply, snapshot) {
      idle(snapshot)
      const word = input.trim()
      if (!word) return reply('Open /conversations to choose a saved conversation.')
      const found = await op<Match>('find-conversation', { word })
      if (found.rows)
        return reply(
          'Choose an ID with /resume\n' +
            found.rows
              .slice(0, 16)
              .map((row) => row.id + ' · ' + (row.name || row.first).slice(0, 80))
              .join('\n'),
        )
      if (!found.row) return reply('No matching conversation.')
      if (found.row.current) return reply('You are already in that conversation.')
      if (!(await op<boolean>('resume-conversation', { id: found.row.id })))
        reply('This conversation is no longer available.')
    },
  },
  rename: {
    hint: 'Name this conversation or use /rename <id> <name>',
    async run(input, reply) {
      const text = input.trim()
      if (!text) {
        const now = await op<{ title: string } | null>('conversation-now')
        return reply(
          now
            ? 'Current name · ' + now.title + '\nUse /rename followed by the new name.'
            : 'This session does not keep conversations.',
        )
      }
      const parts = /^([a-z0-9]{6,24})\s+(.+)$/s.exec(text)
      // A leading word can be part of the name. Only a whole ID targets another conversation.
      const row = parts && (await op<Conversation[]>('all-conversations')).find((r) => r.id === parts[1])
      const name = parts && row ? parts[2] : text
      const changed = await op<boolean>('rename-conversation', { id: row?.id, name })
      reply(changed ? 'Named “' + name + '”.' : 'This conversation is unavailable.')
    },
  },
  fork: {
    hint: 'Continue in a copy with an optional name',
    async run(input, reply, snapshot) {
      idle(snapshot)
      const copy = await op<string | null>('fork-conversation', { name: input.trim() || null })
      reply(copy ? 'Continuing in a copy · ' + copy : 'Nothing to copy yet.')
    },
  },
  takeback: {
    hint: 'Take back the last request or /takeback 3 for three',
    async run(input, reply, snapshot) {
      idle(snapshot)
      const words = input.trim() || '1'
      const count = Number(words)
      if (!/^\d+$/.test(words) || !Number.isSafeInteger(count) || count < 1)
        return reply('Enter a positive request count.')
      const spans = await op<Span[]>('take-back-plan')
      const to = spans[Math.min(count, spans.length) - 1]?.at
      if (to == null) return reply('No requests to take back yet.')
      const taken = await op<Undo>('take-back', { to })
      const left = spans
        .slice(0, taken.requests)
        .flatMap((r) => r.changes)
        .filter((c) => !['applied', 'undone', 'heard'].includes(c.state))
      reply(
        [
          taken.requests + ' requests removed · ' + taken.undone.length + ' changes undone',
          taken.failed && 'Stopped at ' + taken.failed.title + '. ' + (taken.failed.note || ''),
          ...left.map((c) => 'Left in place · ' + c.title + ' (' + c.state + ')'),
          taken.words && 'Request to reuse\n' + taken.words,
        ]
          .filter(Boolean)
          .join('\n'),
      )
    },
  },
  share: {
    hint: 'Save this conversation as a redacted HTML file',
    async run(_, reply, snapshot) {
      idle(snapshot)
      const page = await op<{ name: string; text: string }>('conversation-to-export', { format: 'html' })
      const path = await save(page.name, new TextEncoder().encode(page.text))
      if (path) reply('Saved ' + path + '. Review the conversation before sharing it.')
    },
  },
  model: {
    hint: 'Choose a model by provider/model ID',
    async run(input, reply, snapshot) {
      const current = snapshot?.models?.current
      if (!input.trim()) return reply(current?.model || 'Choose a model in /models.')
      const message = await op<string | null>('choose-model', { model: input.trim() })
      reply(
        (message || 'Using ' + input.trim() + ' from the next message.') +
          (current?.pinned ? ' KUMI_MODEL is set, so this choice lasts for the session.' : ''),
      )
    },
  },
  effort: {
    hint: 'Show reasoning levels or set one for the current model',
    async run(input, reply, snapshot) {
      const current = snapshot?.models?.current
      const levels: string[] = (current?.efforts ?? []).map((e: { effort: string }) => e.effort)
      const effort = input.trim().toLowerCase()
      if (!effort || (effort !== 'default' && !levels.includes(effort))) {
        const now = current?.effort || current?.defaultEffort || 'default'
        return reply('Reasoning effort · ' + now + '\nAvailable · ' + ['default', ...levels].join(', '))
      }
      await op('set-effort', { effort: effort === 'default' ? null : effort })
      reply('Reasoning effort set to ' + effort + '.')
    },
  },
  fast: {
    hint: 'Toggle faster processing where available',
    async run(input, reply, snapshot) {
      const mode = input.trim().toLowerCase()
      if (mode && !['on', 'off'].includes(mode)) return reply('Use /fast, /fast on or /fast off.')
      const on = mode ? mode === 'on' : !snapshot?.models?.fast
      const tier = await op<{ name: string; description?: string } | null>('set-fast', { on })
      reply(
        !on
          ? 'Back to standard speed.'
          : tier
            ? tier.name + ' enabled. ' + (tier.description || '')
            : 'This model has no faster tier.',
      )
    },
  },
  logout: {
    hint: 'Sign out of a named provider',
    async run(input, reply) {
      const accounts =
        await op<{ name: string; id: string; signedIn: boolean; via?: string; keyEnv?: string }[]>('providers')
      const connected = accounts.filter((p) => p.signedIn)
      const provider = connected.find((p) =>
        [p.id, p.name].some((name) => name.toLowerCase() === input.trim().toLowerCase()),
      )
      if (!provider)
        return reply(
          connected.length
            ? 'Use /logout with one of ' + connected.map((p) => p.id).join(', ')
            : 'No signed-in providers.',
        )
      if (provider.via === 'environment')
        return reply('Remove ' + provider.keyEnv + ' from the environment and restart Kumi.')
      const removed = await op<boolean>('sign-out', { provider: provider.id })
      reply(removed ? 'Signed out of ' + provider.name + '.' : 'Already signed out.')
    },
  },
  note: {
    hint: 'Replace a saved note with /note <id> <new text>',
    async run(input, reply) {
      const args = /^([ps]\d{1,4})\s+(.+)$/s.exec(input.trim())
      if (!args) return reply('Use /note p3 Short reverbs on drums. See /memory for IDs.')
      const changed = await op<{ id: string } | null>('change-note', { id: args[1], change: { text: args[2] } })
      reply(changed ? 'Updated ' + args[1] + '.' : 'No such note. See /memory for IDs.')
    },
  },
  recipe: {
    hint: 'Run a recipe with named values, e.g. /recipe groove bpm=124',
    async run(input, reply, snapshot) {
      idle(snapshot)
      const { name, params } = recipeWords(input)
      const recipes = await op<Recipe[]>('recipes')
      const recipe =
        recipes.find((r) => r.name === name) || recipes.find((r) => r.name.toLowerCase() === name.toLowerCase())
      if (!recipe) return reply('No such recipe. Choose one in /recipes.')
      const unknown = Object.keys(params).filter((key) => !recipe.params.some((p) => p.name === key))
      if (unknown.length) return reply('Unknown recipe fields · ' + unknown.join(', '))
      const empty = recipe.params.filter((p) => !Object.hasOwn(params, p.name) || !String(params[p.name]).trim())
      if (empty.length) return reply('Required fields · ' + empty.map((p) => p.name).join(', '))
      const outcome = await op<{ text: string; isError: boolean }>('run-recipe', { name: recipe.name, with: params })
      reply((outcome.isError ? 'Recipe stopped. ' : '') + outcome.text)
    },
  },
  changelog: {
    hint: 'Read release notes for this version of Kumi',
    async run(_, reply) {
      const news = await op<{ title: string; items: string[]; link: string }>('changelog')
      reply([news.title, ...news.items.map((item) => '• ' + item), news.link].join('\n'))
    },
  },
}
