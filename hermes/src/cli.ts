// `vouy-hermes <command>`: point Vouy at a Hermes, see what it has, and fix what is broken.
//
// One command per run and no daemon: a command opens the connection it needs, prints what it
// found, and leaves. Output is lines for a person, or exactly one JSON document with `--json`, so
// a script never has to parse prose. A credential is never printed: the config file is the only
// place one is written, and here it is only ever reported as set or not set.

import { configPath, loadConfig, patchConfig, resolveConnection, type Auth, type Config } from './config.ts'
import { connect as openConnection, localMinter, probe, type ProbeReport } from './connect.ts'
import { isMissingMethod } from './gateway.ts'
import { defaultIndexRoot, fetchChats, mirror } from './index-mirror.ts'
import { list as listAgents } from './profiles.ts'
import { edit as editMemory, entries as memoryEntries, forget as forgetMemory, type Entries } from './memory.ts'
import {
  approve as decideSender,
  enable as enablePlatform,
  platforms as platformList,
  senders as senderList,
  apply as applyMessaging,
  settle as settleRestart,
  type Change,
  type Platform,
  type Senders,
} from './messaging.ts'
import {
  cancel as cancelPairing,
  poll as pollPairing,
  start as startPairing,
  type PairingStatus,
  type PairingStep,
} from './pairing.ts'
import { startSettings, type SettingsServer } from './settings-page.ts'
import type { Minter } from './tickets.ts'
import type { HermesApi } from './types.ts'

const USAGE = `Usage: vouy-hermes <command> [options]

Commands
  acp                        Speak Agent Client Protocol on stdin/stdout (what Vouy runs)
  connect [<url>]            Test that Hermes and save it as the one Vouy uses;
                             no address means this machine
  status                     What Vouy is pointed at, and which features work
  agents                     The agents (Hermes profiles) on that Hermes
  chats                      Recent chats, newest first
  index                      Refresh the chat list Vouy's sidebar reads
  memory <agent>             What an agent remembers
  messaging                  Platforms, setup steps and who may talk to the agent
  settings                   A local page in a browser for all of the above

Options
  --json                     One JSON document on stdout, for scripts
  --help                     This list

connect
  --token <token>            Sign in with the dashboard's session token
  --user <name> --password <password>
                             Sign in with a dashboard account
  --local                    This machine's gateway, via \`hermes gateway attach\`
  --no-verify                Save the address without testing it

chats
  --agent <name>             One agent's chats; the default agent otherwise
  --limit <n>                How many to list (20)

index
  --agent <name>             One agent's chats; the default agent otherwise
  --limit <n>                How many to mirror (200)

memory
  --query <text>             Only entries whose heading or body matches
  --edit <id> <text>         Replace one entry's text
  --forget <id>              Delete one entry

messaging
  --platform <id>            One platform, in detail
  --enable | --disable       Switch it on or off
  --apply                    Restart the gateway so saved changes take effect
  --pair                     Start its setup and follow it
  --cancel <handle>          Stop waiting on a setup --pair started
  --approve <id>             Let a waiting sender in
  --revoke <id>              Take access away from an approved sender

settings
  --port <port>              Port on 127.0.0.1 (8787); 0 picks a free one

Exit codes: 0 ok, 1 connection or runtime failure, 2 usage.
`

/** How long `messaging --pair` keeps watching a setup before it hands the code back. */
const PAIR_WATCH_MS = 120_000

/** How many chats `index` mirrors in one run: a single `session.list` page's worth per call. */
const INDEX_LIMIT = 200

const PAIR_POLL_MS = 2_000

/** A problem with how the command was typed, which is worth the usage line and exit code 2. */
class UsageError extends Error {}

type Args = {
  command: string
  positionals: string[]
  flags: Map<string, string | true>
  json: boolean
  help: boolean
}

type Spec = { switches?: string[]; values?: string[] }

/**
 * What each command does, plus the options it takes. One table so a commander cannot accept a
 * flag that its handler never reads: a typo becomes an error rather than a silent no-op.
 */
const COMMANDS: Record<string, { spec: Spec; run: (args: Args, io: Io) => Promise<number> }> = {
  connect: {
    spec: { switches: ['--local', '--no-verify'], values: ['--token', '--user', '--password'] },
    run: commandConnect,
  },
  status: { spec: {}, run: commandStatus },
  agents: { spec: {}, run: commandAgents },
  chats: { spec: { values: ['--agent', '--limit'] }, run: commandChats },
  index: { spec: { values: ['--agent', '--limit'] }, run: commandIndex },
  memory: { spec: { values: ['--query', '--edit', '--forget'] }, run: commandMemory },
  messaging: {
    spec: {
      switches: ['--enable', '--disable', '--pair', '--apply'],
      values: ['--platform', '--cancel', '--approve', '--revoke'],
    },
    run: commandMessaging,
  },
  settings: { spec: { values: ['--port'] }, run: commandSettings },
}

// ── The seams a test needs ───────────────────────────────────────────────────

/**
 * Everything a command touches outside its own logic. Tests replace the connection, the probe and
 * the two writers, so a command can be checked without a gateway, a network or a real terminal.
 */
export type Io = {
  connect: (options: {
    url?: string
    auth?: Auth
    profile?: string
    minter?: () => Promise<Minter | null>
  }) => Promise<HermesApi>
  probe: (url: string) => Promise<ProbeReport>
  loadConfig: () => Config
  patchConfig: (patch: Partial<Config>) => Config
  /** Where the connection comes from: environment, then the saved file, as `acp` resolves it. */
  resolve: () => { url?: string; auth?: Auth }
  serve: (options: { port: number }) => Promise<SettingsServer>
  out: (text: string) => void
  err: (text: string) => void
  configPath: () => string
  now: () => number
  sleep: (ms: number) => Promise<void>
  /** The folder holding the app's `index.jsonl`; a test points it at a temp directory. */
  indexRoot: () => string
}

const DEFAULTS: Io = {
  // The minter is what lets a local connection reach the dashboard API, not just the socket.
  connect: (options) => openConnection({ ...options, minter: options.minter ?? localMinter }),
  probe,
  loadConfig,
  patchConfig,
  resolve: resolveConnection,
  serve: (options) => startSettings(options),
  out: (text) => process.stdout.write(text),
  err: (text) => process.stderr.write(text),
  configPath,
  now: () => Date.now(),
  sleep: (ms) => new Promise((resolve) => setTimeout(resolve, ms)),
  indexRoot: defaultIndexRoot,
}

/**
 * Run one command and answer with the code the shell should see. Never throws: a failure is one
 * line the person can act on (or one JSON document), not a stack trace.
 */
export async function runCli(argv: string[], overrides: Partial<Io> = {}): Promise<number> {
  const io: Io = { ...DEFAULTS, ...defined(overrides) }
  // Read from the raw argv: a broken option list must still produce JSON when JSON was asked for.
  const json = argv.includes('--json')
  try {
    // `vouy-hermes --help` is about the whole command line, so it never reaches a command's parser.
    if (argv[0] === '--help' || argv[0] === '-h' || argv[0] === 'help') {
      io.out(USAGE)
      return 0
    }
    const args = parse(argv)
    if (args.help) {
      io.out(USAGE)
      return 0
    }
    const command = COMMANDS[args.command]
    if (!command) throw new UsageError(`"${args.command}" is not a command.`)
    return await command.run(args, io)
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error)
    if (json) io.out(`${JSON.stringify({ ok: false, error: message })}\n`)
    else {
      io.err(`[vouy-hermes] ${message}\n`)
      if (error instanceof UsageError) io.err('[vouy-hermes] run `vouy-hermes --help` for how each command is written.\n')
    }
    return error instanceof UsageError ? 2 : 1
  }
}

// ── Reading the command line ─────────────────────────────────────────────────

function parse(argv: string[]): Args {
  const [command = '', ...tail] = argv
  if (!command) {
    throw new UsageError('say which command to run: connect, status, agents, chats, index, memory, messaging or settings.')
  }
  const entry = COMMANDS[command]
  if (!entry) throw new UsageError(`"${command}" is not a command.`)

  const switches = new Set(['--json', '--help', '-h', ...(entry.spec.switches ?? [])])
  const valued = new Set(entry.spec.values ?? [])
  const flags = new Map<string, string | true>()
  const positionals: string[] = []

  for (let at = 0; at < tail.length; at++) {
    const token = tail[at]
    if (!token.startsWith('-') || token === '-') {
      positionals.push(token)
      continue
    }
    const cut = token.indexOf('=')
    const name = cut > 0 ? token.slice(0, cut) : token
    const inline = cut > 0 ? token.slice(cut + 1) : undefined

    if (valued.has(name)) {
      const next = inline ?? tail[at + 1]
      // A value that starts with a dash is another option: the person forgot this one's value.
      if (next === undefined || (inline === undefined && next.startsWith('-'))) {
        throw new UsageError(`${name} needs a value.`)
      }
      if (inline === undefined) at++
      flags.set(name, next)
      continue
    }
    if (switches.has(name)) {
      if (inline !== undefined) throw new UsageError(`${name} takes no value.`)
      flags.set(name, true)
      continue
    }
    throw new UsageError(`${name} is not an option of "${command}".`)
  }

  return {
    command,
    positionals,
    flags,
    json: flags.has('--json'),
    help: flags.has('--help') || flags.has('-h'),
  }
}

function value(args: Args, name: string): string | undefined {
  const raw = args.flags.get(name)
  return typeof raw === 'string' ? raw : undefined
}

function has(args: Args, name: string): boolean {
  return args.flags.has(name)
}

function count(args: Args, name: string, fallback: number): number {
  const raw = value(args, name)
  if (raw === undefined) return fallback
  const parsed = Number(raw)
  if (!Number.isInteger(parsed) || parsed <= 0) throw new UsageError(`${name} needs a whole number above zero.`)
  return parsed
}

// ── connect ──────────────────────────────────────────────────────────────────

async function commandConnect(args: Args, io: Io): Promise<number> {
  const address = args.positionals[0]
  const local = has(args, '--local')
  const token = value(args, '--token')
  const username = value(args, '--user')
  const password = value(args, '--password')
  const verify = !has(args, '--no-verify')

  if (local && (token || username || password)) {
    throw new UsageError('--local mints its own ticket, so it takes no credential. Use one or the other.')
  }
  if (token && (username || password)) {
    throw new UsageError('use --token, or --user and --password, not both.')
  }
  if (Boolean(username) !== Boolean(password)) {
    throw new UsageError('a dashboard sign-in needs both --user and --password.')
  }
  // With nothing to go on, the answer is the Hermes on this machine: that is the whole setup step.
  const thisMachine = local || !address
  if (thisMachine && (token || username || password)) {
    throw new UsageError('a token or a sign-in belongs with an address, such as http://umbrel.local:9120.')
  }

  const auth: Auth = thisMachine
    ? { mode: 'local' }
    : token
      ? { mode: 'token', token }
      : username && password
        ? { mode: 'password', username, password }
        : // An address with no credential is the documented local case: the gateway's own ticket.
          { mode: 'local' }

  let report: ProbeReport | undefined
  let socket = 'not tested'
  let found: { url: string; version?: string } = { url: address ?? '' }

  if (verify) {
    // Probing proves the address answers as Hermes; dialling proves the credential and the socket.
    if (address) {
      report = await io.probe(address)
      found = { url: report.url, version: report.version }
    }
    const api = await io.connect({ url: address, auth })
    try {
      found = { url: api.connection.url, version: api.connection.version ?? found.version }
      socket = 'ready'
    } finally {
      api.close()
    }
  }

  // A local connection follows `hermes gateway attach`, whose port can move: pinning the address
  // now would make tomorrow's run fail against today's port.
  io.patchConfig({ url: auth.mode === 'local' ? undefined : found.url, auth })

  if (args.json) {
    io.out(
      `${JSON.stringify({
        ok: true,
        data: {
          saved: true,
          url: found.url || null,
          version: found.version ?? null,
          auth: auth.mode,
          verified: verify,
          socket,
          probe: report ? probeDoc(report) : null,
          config: io.configPath(),
        },
      })}\n`,
    )
    return 0
  }

  const where = found.url || 'this machine'
  if (!verify) {
    io.out(`Saved ${where} without testing it (--no-verify).\n`)
    io.out('Run `vouy-hermes status` to test it.\n')
    return 0
  }
  io.out(`${where} answers as Hermes ${found.version ?? '(version not reported)'}.\n`)
  if (report) {
    io.out(`Sign-in: ${signInLine(report)}\n`)
    io.out(`Gateway: ${gatewayLine(report)}\n`)
    io.out(`Health:  ${healthLine(report)}\n`)
  }
  io.out(`Socket:  ${socket}\n`)
  io.out(`Saved to ${io.configPath()}\n`)
  if (report && auth.mode === 'local' && report.needed !== 'none') {
    // The one sentence that saves an afternoon: a local ticket opens the socket, nothing more.
    io.out('\nA local ticket opens the socket but not the dashboard routes, so memory and\n')
    io.out('messaging stay unavailable. To use them, save a sign-in instead:\n')
    io.out(`  vouy-hermes connect ${found.url} --user <name> --password <password>\n`)
    io.out('  vouy-hermes connect ' + found.url + ' --token <token>   (from the dashboard)\n')
  }
  return 0
}

// ── status ───────────────────────────────────────────────────────────────────

/** One feature and whether this connection can use it. `reason` is the next step, not a code. */
export type Capability = { feature: string; available: boolean; reason?: string }

async function commandStatus(args: Args, io: Io): Promise<number> {
  const saved = io.loadConfig()
  const effective = io.resolve()
  const auth: Auth = effective.auth ?? { mode: 'local' }
  const override = overrideName(effective)

  let api: HermesApi
  try {
    api = await io.connect({ url: effective.url, auth, profile: saved.agent })
  } catch (error) {
    const message = plain(error)
    if (args.json) {
      io.out(`${JSON.stringify({ ok: false, error: message })}\n`)
      return 1
    }
    io.out(`Address  ${effective.url ?? "this machine's gateway"}\n`)
    io.out(`Sign-in  ${describeAuth(effective.auth)}\n`)
    io.out(`Failed   ${message}\n`)
    return 1
  }

  try {
    const rows = await capabilities(api, saved.agent)
    // The socket is up when a method answered. A missing method also means it answered, but that
    // case shows up as its own capability line, so there is nothing to hide here.
    const socket = rows.some((row) => row.available && (row.feature === 'Agents' || row.feature === 'Chats'))
      ? 'ready'
      : `no answer: ${rows[0].reason ?? 'the gateway did not answer'}`

    if (args.json) {
      io.out(
        `${JSON.stringify({
          ok: true,
          data: {
            address: effective.url ?? null,
            savedAddress: saved.url ?? null,
            auth: auth.mode,
            username: auth.mode === 'password' ? auth.username : null,
            tokenSaved: auth.mode === 'token',
            passwordSaved: auth.mode === 'password',
            version: api.connection.version ?? null,
            socket,
            capabilities: rows,
            override,
            config: io.configPath(),
          },
        })}\n`,
      )
      return 0
    }

    io.out(`Address  ${effective.url ?? "this machine's gateway (found with hermes gateway attach)"}\n`)
    io.out(`Sign-in  ${describeAuth(effective.auth)}\n`)
    if (override) io.out(`Override ${override} is set in the environment and takes precedence\n`)
    io.out(`Version  ${api.connection.version ?? 'not reported'}\n`)
    io.out(`Socket   ${socket}\n`)
    io.out('')
    const width = Math.max(...rows.map((row) => row.feature.length))
    for (const row of rows) {
      io.out(`${row.feature.padEnd(width)}  ${row.available ? 'available' : `unavailable — ${row.reason ?? 'no reason given'}`}\n`)
    }
    if (rows.some((row) => !row.available)) {
      io.out('\nRun `vouy-hermes connect <url> --user <name> --password <password>` to sign in to\n')
      io.out('the dashboard itself, or `vouy-hermes settings` for the same checks in a browser.\n')
    }
    return 0
  } finally {
    api.close()
  }
}

/**
 * What this connection can do, one line each. The socket methods are asked directly; the REST
 * routes are probed per family, so a refusal is reported against the feature it actually blocks
 * rather than guessed from one shared answer.
 */
export async function capabilities(api: HermesApi, agent?: string): Promise<Capability[]> {
  const rows: Capability[] = [
    await askSocket(api, 'Agents', 'profiles.list', {}),
    await askSocket(api, 'Chats', 'session.list', { limit: 1 }),
  ]

  rows.push(await askRest(api, 'Memory', `/api/learning/graph?profile=${encodeURIComponent(agent || 'default')}`))
  const messaging = await askRest(api, 'Messaging', '/api/messaging/platforms')
  rows.push(messaging)
  // Pairing is served from the same routes as messaging, so one refusal covers both.
  rows.push(
    messaging.available
      ? { feature: 'Pairing', available: true }
      : { feature: 'Pairing', available: false, reason: `needs what messaging needs: ${messaging.reason ?? 'no reason given'}` },
  )

  // Browser SSO is out of scope for this tree: it is reported, never attempted.
  rows.push({
    feature: 'SSO sign-in',
    available: false,
    reason: 'not supported by this build; sign in with a password or a session token',
  })
  return rows
}

async function askSocket(api: HermesApi, feature: string, method: string, params: Record<string, unknown>): Promise<Capability> {
  try {
    await api.rpc(method, params)
    return { feature, available: true }
  } catch (error) {
    return { feature, available: false, reason: socketReason(error, method) }
  }
}

async function askRest(api: HermesApi, feature: string, path: string): Promise<Capability> {
  try {
    await api.rest('GET', path)
    return { feature, available: true }
  } catch (error) {
    return { feature, available: false, reason: restRefusal(error, api.connection.auth) }
  }
}

function socketReason(error: unknown, method: string): string {
  if (isMissingMethod(error)) return `this Hermes has no ${method}, so it is older than this feature`
  return plain(error)
}

/** A refusal on a REST route is almost always the dashboard's sign-in, which the fix can name. */
function restRefusal(error: unknown, auth: string): string {
  const message = plain(error)
  const status = /answered (\d{3})/.exec(message)?.[1]
  const gated = status === '401' || status === '403' || /sign-?in|credential|unauthori[sz]/i.test(message)
  if (gated) {
    // A local ticket signs the socket and nothing else. That is the usual case on a machine whose
    // dashboard signs people in through a browser, and the footer below says what to do about it.
    return auth === 'local'
      ? 'the dashboard wants a sign-in, and a local ticket is not one; the fix is below'
      : 'the dashboard refused the saved sign-in; check it with `vouy-hermes connect`'
  }
  if (status === '404') return 'this Hermes has no such route, so it is older than this feature'
  return message
}

// ── agents ───────────────────────────────────────────────────────────────────

async function commandAgents(args: Args, io: Io): Promise<number> {
  const api = await openConnectionFor(io)
  try {
    const roster = await listAgents(api)
    if (args.json) {
      io.out(`${JSON.stringify({ ok: true, data: roster })}\n`)
      return 0
    }
    if (!roster.length) {
      io.out('This Hermes has no agents yet. Create one in Hermes, then run this again.\n')
      return 0
    }
    const rows = roster.map((agent) => [
      agent.isDefault ? `${agent.name} *` : agent.name,
      agent.model || '—',
      agent.lastChat ? clip(agent.lastChat.title || agent.lastChat.id, 36) : '—',
      agent.lastChat ? when(agent.lastChat.startedAt) : '—',
      agent.skillCount === undefined ? '—' : String(agent.skillCount),
    ])
    io.out(`${table(['AGENT', 'MODEL', 'LAST CHAT', 'WHEN', 'SKILLS'], rows)}\n`)
    io.out('\n* the default agent, which a new chat starts on.\n')
    return 0
  } finally {
    api.close()
  }
}

// ── chats ────────────────────────────────────────────────────────────────────

async function commandChats(args: Args, io: Io): Promise<number> {
  const agent = value(args, '--agent')
  const limit = count(args, '--limit', 20)
  const api = await openConnectionFor(io)
  try {
    const chats = await api.chats(agent, limit)
    // The app's sidebar reads its own index rather than ACP, so a listing is also the moment the
    // index is most stale: refresh it here, and never let that upkeep fail the listing itself.
    mirror(await fetchChats(api, { profile: agent, limit }).catch(() => []), { root: io.indexRoot() })
    if (args.json) {
      io.out(`${JSON.stringify({ ok: true, data: chats })}\n`)
      return 0
    }
    if (!chats.length) {
      io.out(`${agent ? `No chats for '${agent}'` : 'No chats'} yet.\n`)
      return 0
    }
    const rows = chats.map((chat) => [
      when(chat.startedAt),
      chat.profile,
      clip(chat.title || '(untitled)', 44),
      chat.source,
      String(chat.messageCount),
      chat.running ? 'yes' : '',
      chat.id,
    ])
    io.out(`${table(['WHEN', 'AGENT', 'TITLE', 'SOURCE', 'MSGS', 'RUNNING', 'ID'], rows)}\n`)
    return 0
  } finally {
    api.close()
  }
}

// ── index ────────────────────────────────────────────────────────────────────

/**
 * Make the app's `index.jsonl` describe the chats Hermes holds. The app never asks ACP for a list
 * (its sidebar, search and usage read that file), so this is what puts the user's real chats back
 * on screen; a click then loads one through `session/load`, which resumes it in Hermes.
 */
async function commandIndex(args: Args, io: Io): Promise<number> {
  const agent = value(args, '--agent')
  const limit = count(args, '--limit', INDEX_LIMIT)
  const root = io.indexRoot()
  const api = await openConnectionFor(io)
  try {
    // The stored feed, not this backend's `chats()`: only it carries the folder the sidebar
    // groups by, and a chat Hermes reports no folder for is skipped rather than guessed at.
    const chats = await fetchChats(api, { profile: agent, limit })
    const result = mirror(chats, { root })
    if (args.json) {
      io.out(`${JSON.stringify({ ok: true, data: { root, chats: chats.length, ...result } })}\n`)
      return 0
    }
    io.out(`index: ${result.added} added, ${result.updated} updated\n`)
    if (result.added + result.updated === 0 && result.skipped > 0) {
      io.out(`${result.skipped} chat${result.skipped === 1 ? '' : 's'} left out: no name yet, or no folder to group by.\n`)
    }
    return 0
  } finally {
    api.close()
  }
}

// ── memory ───────────────────────────────────────────────────────────────────

async function commandMemory(args: Args, io: Io): Promise<number> {
  const agent = args.positionals[0]?.trim()
  if (!agent) throw new UsageError('name the agent whose memory to show, such as `vouy-hermes memory default`.')
  const query = value(args, '--query')
  const editId = value(args, '--edit')
  const forgetId = value(args, '--forget')
  const text = args.positionals[1]

  if (editId && forgetId) throw new UsageError('--edit and --forget change one entry each: run them one at a time.')
  if (editId && !text) throw new UsageError('--edit needs the new text after the id: memory <agent> --edit <id> "new text".')
  if (text && !editId) throw new UsageError('text only goes with --edit <id>; nothing else takes it.')

  const api = await openConnectionFor(io)
  try {
    let result: Entries
    let note = ''
    if (editId && text) {
      result = await editMemory(api, { id: editId, text, agent })
      note = 'Saved.'
    } else if (forgetId) {
      result = await forgetMemory(api, { id: forgetId, agent })
      note = 'Forgotten.'
    } else {
      result = await memoryEntries(api, { agent, query })
    }

    if (args.json) {
      io.out(`${JSON.stringify({ ok: true, data: { agent, total: result.total, entries: result.entries } })}\n`)
      return 0
    }
    io.out(`${renderEntries(agent, query, result, note)}\n`)
    return 0
  } finally {
    api.close()
  }
}

function renderEntries(agent: string, query: string | undefined, result: Entries, note: string): string {
  const lines: string[] = []
  if (note) lines.push(note)
  if (!result.entries.length) {
    lines.push(query ? `No entries match '${query}'.` : `${agent} remembers nothing yet.`)
    return lines.join('\n')
  }
  const scope = query ? `${result.total} entr${result.total === 1 ? 'y' : 'ies'} matching '${query}'` : `${result.total} entr${result.total === 1 ? 'y' : 'ies'}`
  lines.push(`${agent} remembers ${scope}.`)
  lines.push('')
  result.entries.forEach((entry, index) => {
    const kind = entry.source === 'profile' ? 'about you' : 'memory'
    lines.push(`[${index + 1}] ${clip(entry.title.replace(/\s+/g, ' '), 72)}  (${kind})`)
    lines.push(`    ${clip(entry.text.replace(/\s+/g, ' '), 200)}`)
    // The id is printed whole because --edit and --forget take it back verbatim.
    lines.push(`    id ${entry.id}`)
  })
  if (result.hasMore) lines.push(`\nMore entries than fit here; narrow it with --query.`)
  return lines.join('\n')
}

// ── messaging ────────────────────────────────────────────────────────────────

async function commandMessaging(args: Args, io: Io): Promise<number> {
  const platform = value(args, '--platform')
  const enable = has(args, '--enable')
  const disable = has(args, '--disable')
  const pair = has(args, '--pair')
  const cancel = value(args, '--cancel')
  const approve = value(args, '--approve')
  const revoke = value(args, '--revoke')
  const apply = has(args, '--apply')

  if (enable && disable) throw new UsageError('--enable and --disable are opposites: pick one.')
  const actions = [enable || disable, pair, cancel !== undefined, approve !== undefined, revoke !== undefined, apply].filter(Boolean).length
  if (actions > 1) throw new UsageError('one action at a time: --enable, --disable, --apply, --pair, --cancel, --approve or --revoke.')
  const needsPlatform = enable || disable || pair || cancel !== undefined || approve !== undefined || revoke !== undefined
  if (needsPlatform && !platform) throw new UsageError('this action needs --platform <id>, such as `--platform telegram`.')

  const profile = io.loadConfig().agent
  const options = profile ? { profile } : {}
  const api = await openConnectionFor(io)

  try {
    if (apply) return await messagingApply(api, args, io)

    if ((enable || disable) && platform) {
      const change = await enablePlatform(api, platform, { enabled: enable }, options)
      if (args.json) {
        io.out(`${JSON.stringify({ ok: true, data: change })}\n`)
        return 0
      }
      io.out(`${changeLine(change)}\n`)
      return 0
    }

    if (pair && platform) return await messagingPair(api, platform, args, io, options)

    if (cancel !== undefined && platform) {
      await cancelPairing(api, platform, cancel, options)
      if (args.json) {
        io.out(`${JSON.stringify({ ok: true, data: { cancelled: true, platform } })}\n`)
        return 0
      }
      io.out(`Stopped waiting on ${platform} setup.\n`)
      return 0
    }

    if ((approve !== undefined || revoke !== undefined) && platform) {
      // Both ids are sent: whoever is typed may be a waiting request or somebody already through,
      // and the module matches whichever kind the row is rather than us guessing.
      const id = (approve ?? revoke) as string
      const senders = await decideSender(api, platform, { id, requestId: id }, approve !== undefined ? 'allow' : 'block', options)
      if (args.json) {
        io.out(`${JSON.stringify({ ok: true, data: senders })}\n`)
        return 0
      }
      io.out(`${approve !== undefined ? 'Let in' : 'Blocked'} ${id} on ${platform}.\n\n${renderSenders(senders)}\n`)
      return 0
    }

    // Plain `messaging`: the table, or one platform in full.
    const rows = await platformList(api, options)
    if (args.json) {
      const detail = platform ? await detailOf(api, rows, platform, options) : null
      io.out(`${JSON.stringify({ ok: true, data: { platforms: rows, selected: detail } })}\n`)
      return 0
    }
    if (!rows.length) {
      io.out('This Hermes reports no messaging platforms.\n')
      return 0
    }
    if (platform) {
      const detail = await detailOf(api, rows, platform, options)
      if (!detail) {
        io.out(`This Hermes has no platform called '${platform}'. It has: ${rows.map((row) => row.id).join(', ')}.\n`)
        return 1
      }
      io.out(`${renderPlatform(detail.platform, detail.senders)}\n`)
      return 0
    }
    io.out(`${table(['PLATFORM', 'ON', 'STATUS'], rows.map((row) => [row.label, row.enabled ? 'yes' : 'no', row.summary]))}\n`)
    io.out('\nAdd --platform <id> for its settings and who may talk to the agent.\n')
    return 0
  } finally {
    api.close()
  }
}

async function detailOf(
  api: HermesApi,
  rows: Platform[],
  id: string,
  options: { profile?: string },
): Promise<{ platform: Platform; senders: Senders } | null> {
  const platform = rows.find((row) => row.id === id || row.label.toLowerCase() === id.toLowerCase())
  if (!platform) return null
  return { platform, senders: await senderList(api, platform.id, options) }
}

async function messagingApply(api: HermesApi, args: Args, io: Io): Promise<number> {
  const restart = await applyMessaging(api)
  if (args.json) {
    // The restart runs in the gateway, so one document can only describe how it started.
    const progress = await settleRestart(api, restart)
    io.out(`${JSON.stringify({ ok: true, data: { restart: restart.id, state: progress.state, message: progress.message } })}\n`)
    return 0
  }
  io.out('Asking the gateway to restart. Live sessions on it will end.\n')
  const deadline = io.now() + 90_000
  let progress = await settleRestart(api, restart)
  while (!progress.done && io.now() < deadline) {
    await io.sleep(1_000)
    progress = await settleRestart(api, restart)
  }
  io.out(`${progress.message}\n`)
  return progress.state === 'failed' ? 1 : 0
}

async function messagingPair(
  api: HermesApi,
  platform: string,
  args: Args,
  io: Io,
  options: { profile?: string },
): Promise<number> {
  const step = await startPairing(api, platform, options)
  if (!args.json) io.out(`${renderStep(step)}\n`)

  // Follow it while the person finishes on their phone. The step is theirs to read; the bot token
  // stays inside Hermes and never passes through here.
  let status: PairingStatus | undefined
  let step0 = step
  const deadline = io.now() + PAIR_WATCH_MS
  while (true) {
    status = await pollPairing(api, platform, step.handle, options)
    if (status.step && status.step.kind !== 'waiting') step0 = status.step
    if (status.state !== 'waiting') break
    if (io.now() >= deadline) break
    await io.sleep(PAIR_POLL_MS)
  }

  if (args.json) {
    io.out(`${JSON.stringify({ ok: true, data: { step: step0, status: status ?? null } })}\n`)
    return status && status.state === 'failed' ? 1 : 0
  }
  if (!status) return 1
  if (status.state === 'connected') {
    const who = status.account?.username ?? status.account?.name ?? status.account?.id ?? 'the account'
    io.out(`\n${platform} is set up as ${who}.\n`)
    if (status.message) io.out(`${status.message}\n`)
    return 0
  }
  if (status.state === 'waiting') {
    io.out(`\nStill waiting. The step above stays valid until it expires.\n`)
    io.out(`Stop it with: vouy-hermes messaging --platform ${platform} --cancel ${step.handle}\n`)
    return 0
  }
  io.out(`\n${status.message ?? `${platform} setup did not finish.`}\n`)
  return 1
}

function renderStep(step: PairingStep): string {
  const lines = [`${step.platform} setup started.`]
  if (step.link) lines.push(`  Open    ${step.link}`)
  if (step.code) lines.push(`  Code    ${step.code}`)
  if (step.kind === 'qr' && step.qr) lines.push(`  Scan    ${clip(step.qr, 160)}`)
  if (step.expiresAt) lines.push(`  Expires ${when(Math.floor(step.expiresAt / 1000))}`)
  if (!step.link && !step.code && !step.qr) lines.push('  Waiting for the platform to hand out a step.')
  return lines.join('\n')
}

function renderPlatform(platform: Platform, senders: Senders): string {
  const lines = [`${platform.label}${platform.description ? ` — ${platform.description}` : ''}`]
  lines.push(`  switch   ${platform.enabled ? 'on' : 'off'}`)
  lines.push(`  state    ${platform.summary}`)
  lines.push(`  needs    ${platform.needs.length ? platform.needs.join(', ') : 'nothing'}`)
  if (platform.fields.length) {
    lines.push('  settings')
    const width = Math.max(...platform.fields.map((field) => field.label.length))
    for (const field of platform.fields) {
      const state = field.set ? 'set' : 'not set'
      const notes = [field.required ? 'required' : 'optional', field.secret ? 'write-only' : '', field.list ? 'a list' : '']
        .filter(Boolean)
        .join(', ')
      lines.push(`    ${field.label.padEnd(width)}  ${state} (${notes})`)
    }
  }
  lines.push(`  ${renderSenders(senders).split('\n').join('\n  ')}`)
  return lines.join('\n')
}

function renderSenders(senders: Senders): string {
  const lines = ['who may talk to the agent']
  if (!senders.approved.length && !senders.pending.length) {
    lines.push('  nobody yet: approve one with --approve <id>')
    return lines.join('\n')
  }
  for (const person of senders.approved) {
    lines.push(`  approved  ${person.name || '(no name)'} (${person.id})`)
  }
  for (const person of senders.pending) {
    const waited = person.waitingMinutes === undefined ? '' : `, waiting ${person.waitingMinutes}m`
    lines.push(`  waiting   ${person.name || '(no name)'} (${person.id}${waited})`)
  }
  return lines.join('\n')
}

function changeLine(change: Change): string {
  const name = change.platform
  if (change.live) return `${name} is saved and the gateway took it: no restart needed.`
  return `${name} is saved. The gateway needs a restart before this takes effect: vouy-hermes messaging --apply.`
}

// ── settings ─────────────────────────────────────────────────────────────────

async function commandSettings(args: Args, io: Io): Promise<number> {
  const port = value(args, '--port')
  const chosen = port === undefined ? 8787 : Number(port)
  if (!Number.isInteger(chosen) || chosen < 0 || chosen > 65535) throw new UsageError('--port needs a port number, or 0 for a free one.')

  const server = await io.serve({ port: chosen })
  if (args.json) io.out(`${JSON.stringify({ ok: true, data: { url: server.url, port: server.port } })}\n`)
  else {
    io.out(`Settings page: ${server.url}\n`)
    io.out('It listens on 127.0.0.1 only: a local tool for this machine, not a server for the network.\n')
    io.out('Close it with Ctrl-C.\n')
  }

  await new Promise<void>((resolve) => {
    process.once('SIGINT', resolve)
    process.once('SIGTERM', resolve)
  })
  await server.close()
  return 0
}

// ── Shared reading ───────────────────────────────────────────────────────────

/** Open the saved connection the way `acp` does, so the CLI and the app agree on what is saved. */
async function openConnectionFor(io: Io): Promise<HermesApi> {
  const { url, auth } = io.resolve()
  return io.connect({ url, auth, profile: io.loadConfig().agent })
}

function describeAuth(auth: Auth | undefined): string {
  if (!auth || auth.mode === 'local') return "this machine's gateway (a local ticket)"
  if (auth.mode === 'token') return 'a session token (saved)'
  return `the dashboard account '${auth.username}'`
}

/** The environment variable that changes where we go, when one does. Names only, never values. */
function overrideName(effective: { url?: string; auth?: Auth }): string | undefined {
  const env = process.env
  if (env.VOUY_HERMES_URL) return 'VOUY_HERMES_URL'
  if (effective.auth?.mode === 'token' && env.VOUY_HERMES_TOKEN) return 'VOUY_HERMES_TOKEN'
  if (effective.auth?.mode === 'password' && env.VOUY_HERMES_USERNAME) return 'VOUY_HERMES_USERNAME'
  return undefined
}

function probeDoc(report: ProbeReport): Record<string, unknown> {
  return {
    version: report.version,
    authRequired: report.authRequired,
    needed: report.needed,
    authProviders: report.authProviders,
    gatewayRunning: report.gatewayRunning ?? null,
    healthy: report.healthy,
    components: report.components,
  }
}

function signInLine(report: ProbeReport): string {
  switch (report.needed) {
    case 'none':
      return 'none needed'
    case 'token':
      return 'a session token'
    case 'password':
      return 'a dashboard account'
    case 'sso':
      return `browser SSO (${report.authProviders.join(', ')}), which this build does not do: use a password or a token`
    default:
      return `not recognised (${report.authProviders.join(', ') || 'no providers listed'})`
  }
}

function gatewayLine(report: ProbeReport): string {
  if (report.gatewayRunning === true) return 'running'
  if (report.gatewayRunning === false) return 'not running'
  return 'not reported'
}

function healthLine(report: ProbeReport): string {
  if (!report.components.length) return 'nothing reported'
  const bad = report.components.filter((component) => !component.ok)
  if (!bad.length) return `all ${report.components.length} components healthy`
  return bad.map((component) => `${component.name}: ${component.detail ?? 'not healthy'}`).join(', ')
}

// ── Small formatters ─────────────────────────────────────────────────────────

function table(head: string[], rows: string[][]): string {
  const widths = head.map((cell, at) => Math.max(cell.length, ...rows.map((row) => (row[at] ?? '').length)))
  const line = (row: string[]): string => row.map((cell, at) => (cell ?? '').padEnd(widths[at])).join('  ').trimEnd()
  return [line(head), widths.map((width) => '-'.repeat(width)).join('  '), ...rows.map(line)].join('\n')
}

/** Hermes reports seconds since the epoch; a person reads a date. UTC keeps output reproducible. */
function when(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds <= 0) return '—'
  const iso = new Date(seconds * 1000).toISOString()
  return `${iso.slice(0, 10)} ${iso.slice(11, 16)}`
}

function clip(text: string, width: number): string {
  const clean = text.replace(/\s+/g, ' ').trim()
  return clean.length > width ? `${clean.slice(0, width - 1)}…` : clean
}

function plain(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}

/** Spread only the overrides a test actually named, so a key it left out keeps its default. */
function defined(overrides: Partial<Io>): Partial<Io> {
  const out: Partial<Io> = {}
  for (const [key, value] of Object.entries(overrides)) {
    if (value !== undefined) (out as Record<string, unknown>)[key] = value
  }
  return out
}
