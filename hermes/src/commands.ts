/**
 * Hermes's slash catalogue, and what this bridge can honestly do with each entry.
 *
 * The gateway publishes more than a list of names: which argument a command takes, whether the
 * shared gateway will run it at all (`slash_exec: false` means only a client-local handler can),
 * which surface normally owns it (`desktop`), its aliases, and the notices for retired names. The
 * window has no terminal to fall back on, so the difference matters: a command we cannot run must
 * say so instead of being sent on and coming back as a failure the person cannot act on.
 */

import type { Command } from './types.ts'

/** One catalogue entry, as the gateway describes it. */
export type CommandMeta = {
  /** Name with its leading slash, exactly as the gateway spells it. */
  name: string
  description: string
  /** 'text' takes free text, 'options' takes one of `choices`, 'mixed' both; null takes nothing. */
  argumentMode: 'text' | 'options' | 'mixed' | null
  /** False: the shared gateway refuses it for a local session, only a client handler can run it. */
  slashExec: boolean
  /** Which surface normally owns it: 'messaging', 'terminal', 'advanced', 'hidden', … or ''. */
  desktop: string
  /** Subcommands, e.g. /backup has snapshot, export, import. */
  choices: string[]
  /** The shape the gateway itself suggests for the argument, when it offers one. */
  hint?: string
  category: string
}

export type Catalog = {
  /** Keyed by name with its leading slash, lowercased. */
  entries: Map<string, CommandMeta>
  /** Alias (lowercase, with slash) -> canonical name. */
  canon: Map<string, string>
  /** Retired name (lowercase, with slash) -> the notice that replaced it. */
  retired: Map<string, string>
  /** Commands the gateway lets a client run while a turn is in flight. */
  busy: Set<string>
  /** Category names, in the gateway's own order. */
  categories: string[]
}

/** A command the bridge itself can execute, because Hermes has a method for what it does. */
export type LocalPlan =
  | { call: 'session.interrupt' }
  | { call: 'session.undo'; intent: 'undo' | 'retry' }
  | { call: 'session.save' }
  | { call: 'session.history' }
  | { call: 'none'; notice: string }

export type Resolution =
  /** The gateway runs it: dispatch under this name with these arguments. */
  | { kind: 'dispatch'; name: string; args: string; meta: CommandMeta }
  /** This bridge can do what it means, through a gateway method of its own. */
  | { kind: 'local'; name: string; args: string; meta: CommandMeta; plan: LocalPlan }
  /** An old name: answer with the rename notice rather than sending it anywhere. */
  | { kind: 'retired'; notice: string }
  | { kind: 'unknown'; name: string }

const FALLBACK_HINT = {
  text: '<text>',
  options: '<option>',
  mixed: '<text or option>'
} as const

function record(value: unknown): Record<string, unknown> {
  return value && typeof value === 'object' && !Array.isArray(value) ? (value as Record<string, unknown>) : {}
}

function text(value: unknown): string {
  return typeof value === 'string' ? value : ''
}

/** Names arrive with a leading slash in some fields and without it in others. */
function keyed(name: string): string {
  const bare = name.trim().replace(/^\/+/, '').toLowerCase()
  return bare ? `/${bare}` : ''
}

/**
 * Read `commands.catalog`. A malformed or partial payload yields whatever could be read: the
 * catalogue is a convenience, and a bridge that refuses to start over it would be worse than one
 * that merely knows fewer names.
 */
export function parseCatalog(raw: unknown): Catalog {
  const payload = record(raw)
  const commands = record(payload.commands)
  const canon = new Map<string, string>()
  const retired = new Map<string, string>()
  const entries = new Map<string, CommandMeta>()
  const byEntryName = new Map<string, string>()

  // Categories carry the human grouping and, in `sub`, the subcommand lists.
  const shortNames = new Map<string, string>()
  for (const pair of Array.isArray(payload.pairs) ? payload.pairs : []) {
    const row = Array.isArray(pair) ? pair : []
    const name = keyed(text(row[0]))
    const description = text(row[1])
    if (!name) continue
    shortNames.set(name, description)
    byEntryName.set(name.replace(/^\//, ''), name)
  }
  for (const [from, to] of Object.entries(record(payload.canon))) {
    const alias = keyed(from)
    const target = keyed(text(to))
    if (alias && target) canon.set(alias, target)
  }
  for (const [from, notice] of Object.entries(record(payload.retired))) {
    const alias = keyed(from)
    if (alias) retired.set(alias, text(notice))
  }
  const sub = record(payload.sub)

  for (const [rawName, rawMeta] of Object.entries(commands)) {
    const name = keyed(rawName) || keyed(text(record(rawMeta).name))
    if (!name) continue
    const meta = record(rawMeta)
    const mode = text(meta.argument_mode)
    const choices = (Array.isArray(sub[name]) ? sub[name] : []).map((choice) => text(choice)).filter(Boolean)
    entries.set(name, {
      name,
      description: shortNames.get(name) ?? '',
      argumentMode: mode === 'text' || mode === 'options' || mode === 'mixed' ? mode : null,
      // Absent means the gateway did not say: treating it as runnable matches what dispatch does.
      slashExec: meta.slash_exec !== false,
      desktop: text(meta.desktop),
      choices,
      ...(text(meta.hint) ? { hint: text(meta.hint) } : {}),
      category: ''
    })
  }

  return { entries, canon, retired, busy: new Set([...((payload.plugin_busy_commands as string[]) ?? [])].map(keyed).filter(Boolean)), categories: categoryNames(payload) }
}

function categoryNames(payload: Record<string, unknown>): string[] {
  const names: string[] = []
  for (const row of Array.isArray(payload.categories) ? payload.categories : []) {
    const name = text(record(row).name)
    if (name) names.push(name)
  }
  return names
}

/** The catalogue shape the ACP palette wants: bare names, descriptions and an input hint. */
export function palette(entries: Iterable<CommandMeta>): Command[] {
  return [...entries]
    .filter(entry => entry.name !== '')
    .map(entry => ({
      name: entry.name.replace(/^\//, ''),
      description: entry.description,
      ...(hintFor(entry) ? { hint: hintFor(entry) } : {})
    }))
}

/** What to show after a command name: its own choices when it has them, else its argument kind. */
export function hintFor(meta: CommandMeta): string {
  if (meta.choices.length) return meta.choices.join('|')
  if (meta.hint) return meta.hint
  return meta.argumentMode ? FALLBACK_HINT[meta.argumentMode] : ''
}

/**
 * Resolve a typed line to what should happen. Order is Hermes's own: a live name wins over an
 * alias, an alias wins over a retired name, and a name nobody knows is left unknown rather than
 * guessed at (a typo sent as a command is a turn Hermes pays for and the person did not want).
 */
export function resolveCommand(catalog: Catalog, input: string): Resolution {
  const typed = input.trim()
  if (!typed.startsWith('/')) return { kind: 'unknown', name: '' }
  const at = typed.search(/\s/)
  const head = keyed(at < 0 ? typed : typed.slice(0, at))
  const args = at < 0 ? '' : typed.slice(at).trim()
  if (!head) return { kind: 'unknown', name: '' }

  const meta = catalog.entries.get(head) ?? catalog.entries.get(catalog.canon.get(head) ?? '')
  if (meta) {
    if (!meta.slashExec) {
      const plan = localPlan(head, args, meta)
      if (plan) return { kind: 'local', name: meta.name, args, meta, plan }
    }
    return { kind: 'dispatch', name: meta.name, args, meta }
  }
  const notice = catalog.retired.get(head)
  if (notice) return { kind: 'retired', notice }
  return { kind: 'unknown', name: head.replace(/^\//, '') }
}

/**
 * The client-local commands Hermes will not run for a shared session. Where Hermes has a gateway
 * method for the same effect, the bridge calls it; where the effect belongs to the window or to a
 * terminal, the answer says which, in words the person can act on.
 */
function localPlan(name: string, args: string, meta: CommandMeta): LocalPlan | null {
  const bare = name.replace(/^\//, '')
  switch (bare) {
    case 'stop':
      return { call: 'session.interrupt' }
    case 'undo':
      return { call: 'session.undo', intent: 'undo' }
    case 'retry':
      return { call: 'session.undo', intent: 'retry' }
    case 'save':
      return { call: 'session.save' }
    case 'history':
      return { call: 'session.history' }
    case 'undo-all':
      return { call: 'session.undo', intent: 'undo' }
    default:
      break
  }
  // A command whose effect only exists inside Hermes's own terminal or messaging surfaces. Saying
  // which one is the difference between a dead end and a next step.
  const surface = meta.desktop === 'messaging' ? 'Hermes messaging' : 'the Hermes terminal'
  if (bare === 'new' || bare === 'reset') {
    return { call: 'none', notice: 'Start a new chat from the sidebar — that is the window’s own action, not a command.' }
  }
  if (bare === 'clear' || bare === 'redraw') {
    return { call: 'none', notice: 'Clearing the screen is a window action; the transcript is already stored in Hermes either way.' }
  }
  if (!args && (bare === 'help' || bare === 'commands')) {
    return { call: 'none', notice: '' }
  }
  return {
    call: 'none',
    notice: `/${bare} runs in ${surface} only; this window has no version of it.`
  }
}

/** Commands worth letting through while a turn is running (the gateway's busy list, and /stop). */
export function runsWhileBusy(catalog: Catalog, name: string): boolean {
  const head = keyed(name)
  return head === '/stop' || catalog.busy.has(head)
}
