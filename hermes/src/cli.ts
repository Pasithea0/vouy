// `vouy-hermes <command>`: point Vouy at a Hermes, see what it has, and fix what is broken.
//
// One command per run and no daemon: a command opens the connection it needs, prints what it
// found, and leaves. Output is lines for a person, or exactly one JSON document with `--json`, so
// a script never has to parse prose. A credential is never printed: the config file is the only
// place one is written, and here it is only ever reported as set or not set.

import { configPath, loadConfig, normalizeUrl, patchConfig, resolveConnection, type Auth, type Config } from './config.ts'
import { connect as openConnection, localMinter, probe, type ProbeReport } from './connect.ts'
import { ConnectError, effectivePricePerMtok, isMissingMethod } from './gateway.ts'
import { defaultIndexRoot, fetchChats, mirror } from './index-mirror.ts'
import {
  authWord,
  discover as discoverServers,
  list as listServers,
  probeTarget,
  remove as removeSavedServer,
  save as saveServer,
  use as useSavedServer,
  type AuthWord,
  type Candidate,
  type DiscoverOptions,
  type ServerAuth,
  type Store,
  type Target,
} from './servers.ts'
import { list as listAgents, priceLabel } from './profiles.ts'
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
import {
  approveTeam,
  continueTeam,
  createTeam,
  disbandTeam,
  listTeams,
  renameTeam,
  sendToTeam,
  setTeamMembers,
  stopTeam,
  teamContext,
  teamLog,
  TeamError,
  type Team,
} from './teams.ts'
import type { Minter } from './tickets.ts'
import type { Chat, GroupsApi, HermesApi, ModelSpendRow, SessionOperation, SessionSearchRow } from './types.ts'

const USAGE = `Usage: vouy-hermes <command> [options]

Commands
  acp                        Speak Agent Client Protocol on stdin/stdout (what Vouy runs)
  connect [<url>]            Test that Hermes and save it as the one Vouy uses;
                             no address means this machine
  status                     What Vouy is pointed at, and which features work
  discover                   Who answers on this machine and its network
  probe <address>            Ask one address what it is, without signing in
  servers [<verb>]           Saved servers: list, add, use, remove
  agents                     The agents (Hermes profiles) on that Hermes
  chats                      Recent chats, newest first
  search <query>             Find what was said in any chat
  sessions [<verb>]          List chats, or rename, pin, archive, mark unread, delete one
  teams [<verb>]             Rooms as teams: list, read, write, seat, stop, disband
  usage                      Tokens and cost, per day and per chat that is running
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

discover
  --timeout <ms>             How long the whole scan may take (3000)
  --host <host[:port]>       Another address to ask; repeat it for more

servers
  list                       The saved servers, and which one Vouy starts on (plain
                             \`servers\`)
  add --name <name> --url <address> [--token <t> | --user <u> --password <p> | --key <k>]
                             Save a server; no credential means this machine's ticket
  use --name <name>          Start on that server from now on
  remove --name <name>       Forget it
  --verify                   Test the address before saving: a failure saves nothing

chats
  --agent <name>             One agent's chats; the default agent otherwise
  --limit <n>                How many to list (20)

search
  --agent <name>             One agent's chats; every agent otherwise
  --limit <n>                How many chats to show (10)

sessions
  list                       The saved chats, newest first (the same as plain \`sessions\`)
  rename <id> <title>        Give one chat another name
  pin|unpin <id>             Keep it at the top of the list, or stop
  archive|unarchive <id>     Put it out of the way, or bring it back
  unread <id>                Mark it unread again, as if a message had just arrived
  delete <id> --yes          Remove it and its transcript, for good
  --stored                   The saved chats, which is what this lists by default
  --agent <name>             One agent's chats; the default agent otherwise
  --limit <n>                How many to list (20)
  --yes                      Confirm a delete; without it nothing is deleted

teams
  list                       The rooms, their seats and how far each log has got (plain
                             \`teams\`)
  log <room>                 What was said and what happened there
  send <room> "text"         Say one thing in a room
  create "Name" --with a,b   Make a room and seat 2 to 6 profiles
  rename <room> "Name"       Give a room another name
  members <room> --with a,b  Replace a room's roster
  stop <room>                Ask the room to stop what it is doing
  continue <room>            Carry on a discussion that stopped at its cap
  approve <room> <id> once|deny
                             Answer one waiting approval
  disband <room> --yes       Break a room and its log, for good
  context <room>             What the room is for, and who leads it
  --since <seq>              Read the log after a sequence number (0 reads it all)
  --limit <n>                How many rooms to list (20), or log lines to read
  --with <profiles>          Comma-separated profiles to seat
  --yes                      Confirm a disband; without it nothing is deleted

usage
  --agent <name>             One agent's day totals and chats
  --days <n>                 How many days back to count (7)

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

Exit codes: 0 ok, 1 connection or runtime failure, 2 usage (and an add --verify that
never answered).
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
  /** Options that may be repeated, such as `--host`, in the order they were typed. */
  lists: Map<string, string[]>
  json: boolean
  help: boolean
}

/** `repeat` marks a valued option that may appear more than once; anything else keeps the last. */
type Spec = { switches?: string[]; values?: string[]; repeat?: string[] }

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
  discover: { spec: { values: ['--timeout', '--host'], repeat: ['--host'] }, run: commandDiscover },
  probe: { spec: {}, run: commandProbe },
  servers: {
    spec: {
      switches: ['--verify'],
      values: ['--name', '--url', '--token', '--user', '--password', '--key'],
    },
    run: commandServers,
  },
  agents: { spec: {}, run: commandAgents },
  chats: { spec: { values: ['--agent', '--limit'] }, run: commandChats },
  search: { spec: { values: ['--agent', '--limit'] }, run: commandSearch },
  sessions: { spec: { switches: ['--stored', '--yes'], values: ['--agent', '--limit'] }, run: commandSessions },
  teams: { spec: { switches: ['--yes'], values: ['--since', '--limit', '--with'] }, run: commandTeams },
  usage: { spec: { values: ['--agent', '--days'] }, run: commandUsage },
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
  /** The scan behind `discover`: the local ticket, saved servers, this machine and its network. */
  discover: (options: DiscoverOptions) => Promise<Candidate[]>
  /** One address described without signing in, for `probe`. */
  target: (url: string) => Promise<Target>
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
  discover: (options) => discoverServers(options),
  target: (url) => probeTarget(url),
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
    throw new UsageError(
      'say which command to run: connect, status, discover, probe, servers, agents, chats, search, sessions, teams, usage, index, memory, messaging or settings.',
    )
  }
  const entry = COMMANDS[command]
  if (!entry) throw new UsageError(`"${command}" is not a command.`)

  const switches = new Set(['--json', '--help', '-h', ...(entry.spec.switches ?? [])])
  const valued = new Set(entry.spec.values ?? [])
  const repeated = new Set(entry.spec.repeat ?? [])
  const flags = new Map<string, string | true>()
  const lists = new Map<string, string[]>()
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
      if (repeated.has(name)) lists.set(name, [...(lists.get(name) ?? []), next])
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
    lists,
    json: flags.has('--json'),
    help: flags.has('--help') || flags.has('-h'),
  }
}

function value(args: Args, name: string): string | undefined {
  const raw = args.flags.get(name)
  return typeof raw === 'string' ? raw : undefined
}

/** Every value of an option that may be repeated, in the order it was typed. */
function many(args: Args, name: string): string[] {
  return args.lists.get(name) ?? []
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
      // The same keys as an answer, so a window reads one shape and asks `connected` whether to
      // show a session or the server page. `error` is a string here and null when it worked.
      io.out(
        `${JSON.stringify({
          ok: false,
          error: message,
          data: {
            connected: false,
            url: effective.url ?? null,
            version: null,
            auth: auth.mode,
            features: [],
            error: message,
          },
        })}\n`,
      )
      return 1
    }
    io.out(`Address  ${effective.url ?? "this machine's gateway"}\n`)
    io.out(`Sign-in  ${describeAuth(effective.auth)}\n`)
    io.out(`Failed   ${message}\n`)
    return 1
  }

  try {
    const rows = await capabilities(api, saved.agent)
    const inbox = await inboxLine(api, saved.agent)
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
            // The four lines a window reads first, from the same data the text output prints.
            connected: true,
            url: api.connection.url,
            version: api.connection.version ?? null,
            auth: auth.mode,
            features: rows.filter((row) => row.available).map((row) => row.feature),
            error: null,
            address: effective.url ?? null,
            savedAddress: saved.url ?? null,
            username: auth.mode === 'password' ? auth.username : null,
            tokenSaved: auth.mode === 'token',
            passwordSaved: auth.mode === 'password',
            socket,
            capabilities: rows,
            inbox: inbox ?? null,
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
    // An older gateway has no inbox at all, and then this line is simply absent.
    if (inbox) io.out(`\nInbox: ${inbox.unread} unread of ${inbox.total}\n`)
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

  // Search and spend are dashboard routes, so they need the sign-in memory and messaging need.
  rows.push(await askRoute(api, 'Search', (probe) => probe.searchSessions('hermes', { limit: 1 })))
  rows.push(await askRoute(api, 'Usage', (probe) => probe.spend(1)))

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

/** A feature the typed client owns rather than a bare route, asked the way the command asks it. */
async function askRoute(
  api: HermesApi,
  feature: string,
  ask: (probe: HermesApi) => Promise<unknown>,
): Promise<Capability> {
  try {
    await ask(api)
    return { feature, available: true }
  } catch (error) {
    return { feature, available: false, reason: restRefusal(error, api.connection.auth) }
  }
}

/** The inbox count for status. An older gateway has no inbox, and then there is nothing to say. */
async function inboxLine(api: HermesApi, agent?: string): Promise<{ unread: number; total: number } | undefined> {
  try {
    const inbox = await api.inbox(agent ? { profile: agent } : {})
    return { unread: inbox.unreadCount, total: inbox.items.length }
  } catch {
    return undefined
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

// ── discover, probe and servers ──────────────────────────────────────────────

/** A scan's default budget; the module holds the same number for a caller that passes none. */
const SCAN_MS = 3_000

async function commandDiscover(args: Args, io: Io): Promise<number> {
  const raw = value(args, '--timeout')
  const options: DiscoverOptions = {}
  if (raw !== undefined) options.timeout = count(args, '--timeout', SCAN_MS)
  const hosts = many(args, '--host')
    .map((host) => host.trim())
    .filter((host) => host !== '')
  if (hosts.length) options.hosts = hosts

  const candidates = await io.discover(options)
  if (args.json) {
    io.out(`${JSON.stringify({ ok: true, data: { candidates } })}\n`)
    return 0
  }
  if (!candidates.length) {
    io.out('Nothing answered on this machine or its network.\n')
    io.out('Give an address instead: vouy-hermes probe http://umbrel.local:9120\n')
    return 0
  }
  io.out(`${table(['FOUND', 'ADDRESS', 'WHAT IT NEEDS'], candidates.map((row) => [row.label, row.url, row.needs]))}\n`)
  io.out('\nSave one: vouy-hermes servers add --name <name> --url <address> [--token <token>]\n')
  return 0
}

async function commandProbe(args: Args, io: Io): Promise<number> {
  const address = args.positionals[0]
  if (!address) throw new UsageError('say which address to ask: vouy-hermes probe http://umbrel.local:9120.')
  if (args.positionals.length > 1) throw new UsageError('`probe` asks one address at a time: give it one.')

  const found = await io.target(address)
  if (args.json) {
    // Silence is an answer about the address, not a failure of the command: `reachable` says which.
    io.out(`${JSON.stringify({ ok: found.reachable, error: found.error, data: found })}\n`)
    return found.reachable ? 0 : 1
  }
  if (!found.reachable) {
    io.out(`${found.url} did not answer.\n`)
    if (found.error) io.out(`${found.error}\n`)
    return 1
  }
  io.out(`${describeTarget(found)}\n`)
  return 0
}

/** What answered, and what getting in would take — the one sentence `probe` exists for. */
function describeTarget(found: Target): string {
  if (found.kind === 'murmur') {
    return `${found.url} answers as Murmur, a dashboard in front of a Hermes: it needs that dashboard's password.`
  }
  if (found.kind !== 'hermes') return `${found.url} answers, but not as Hermes.`
  const signIn: Record<string, string> = {
    none: 'no sign-in at all',
    token: 'a session token',
    password: 'a dashboard account',
    key: 'its key',
    ticket: "this machine's ticket",
  }
  return `${found.url} answers as Hermes ${found.version ?? '(version not reported)'}, and needs ${signIn[found.auth] ?? 'no sign-in'}.`
}

/** What `servers` does with no verb, and the only four it has. */
const SERVER_VERBS = ['list', 'add', 'use', 'remove']

async function commandServers(args: Args, io: Io): Promise<number> {
  const [verb = 'list', ...words] = args.positionals
  if (!SERVER_VERBS.includes(verb)) {
    throw new UsageError(`"${verb}" is not something servers do: list, add, use or remove.`)
  }
  if (verb === 'add') return addServer(args, io, words)
  if (verb === 'list') {
    if (words.length) throw new UsageError('`servers list` takes no words; --name belongs to add, use and remove.')
    return listServersVerb(args, io)
  }
  if (words.length > 1) throw new UsageError(`\`servers ${verb}\` names one server: vouy-hermes servers ${verb} --name <name>.`)
  const name = value(args, '--name')?.trim() || words[0]
  if (!name) throw new UsageError(`say which server: vouy-hermes servers ${verb} --name <name>.`)
  return verb === 'use' ? useServerVerb(args, io, name) : removeServerVerb(args, io, name)
}

function listServersVerb(args: Args, io: Io): number {
  const saved = listServers()
  if (args.json) {
    // Four keys a row: the page shows a name, an address and a way in, and never a credential.
    const rows = saved.servers.map((row) => ({ name: row.name, url: row.url, auth: row.auth, current: row.current }))
    io.out(`${JSON.stringify({ ok: true, data: { servers: rows, current: saved.current } })}\n`)
    return 0
  }
  if (!saved.servers.length) {
    io.out('No servers saved yet. Run `vouy-hermes discover` to see who answers, then\n')
    io.out('`vouy-hermes servers add --name <name> --url <address> --token <token>`.\n')
    return 0
  }
  const rows = saved.servers.map((row) => [
    row.current ? `${row.name} *` : row.name,
    row.url,
    signInWord(row.auth, row.username),
  ])
  io.out(`${table(['NAME', 'ADDRESS', 'SIGN-IN'], rows)}\n`)
  io.out('\n* the one Vouy starts on. A credential is written with its server and never printed.\n')
  return 0
}

/** The way in as a person reads it. A dashboard account is named; its password never is. */
function signInWord(auth: AuthWord, username?: string): string {
  if (auth === 'password') return username ? `password (${username})` : 'password'
  if (auth === 'ticket') return "this machine's ticket"
  if (auth === 'key') return 'key'
  return 'token'
}

/** The same, for a line that starts with the address rather than a table cell. */
function signInOf(auth: ServerAuth): string {
  if (auth.mode === 'local') return "no credential (a ticket from this machine's gateway)"
  if (auth.mode === 'token') return 'a session token'
  if (auth.mode === 'key') return 'a key'
  return `the dashboard account '${auth.username}'`
}

async function addServer(args: Args, io: Io, words: string[]): Promise<number> {
  if (words.length > 1) throw new UsageError('`servers add` takes one name; write it after --name.')
  const name = value(args, '--name')?.trim() || words[0]?.trim()
  const address = value(args, '--url')?.trim()
  if (!name) throw new UsageError('say what to call it: servers add --name <name> --url <address>.')
  if (!address) throw new UsageError('say where it answers: servers add --name <name> --url <address>.')

  const token = value(args, '--token')
  const username = value(args, '--user')
  const password = value(args, '--password')
  const key = value(args, '--key')
  if (token && key) throw new UsageError('a server has one way in: --token or --key, not both.')
  if ((username || password) && (token || key)) {
    throw new UsageError('use --user and --password, or --token, or --key: one way in, not two.')
  }
  if (Boolean(username) !== Boolean(password)) throw new UsageError('a dashboard sign-in needs both --user and --password.')

  const auth: ServerAuth = token
    ? { mode: 'token', token }
    : username && password
      ? { mode: 'password', username, password }
      : key
        ? { mode: 'key', key }
        : // No credential is the local case: a server here is reached with this machine's ticket.
          { mode: 'local' }

  let url: string
  try {
    url = normalizeUrl(address)
  } catch {
    throw new UsageError(`"${address}" is not an address. Give one such as http://umbrel.local:9120.`)
  }

  let verified = false
  let report: ProbeReport | undefined
  let error: string | null = null
  if (has(args, '--verify')) {
    try {
      report = await io.probe(url)
      verified = true
    } catch (failure) {
      error = plain(failure)
    }
  }

  const current = listServers().current
  if (error) {
    // A test that failed saves nothing: a list of addresses that do not answer is not a list.
    if (args.json) {
      io.out(
        `${JSON.stringify({
          ok: false,
          error,
          data: { name, url, auth: authWord(auth), current, verified: false, error },
        })}\n`,
      )
      return 2
    }
    io.err(`[vouy-hermes] ${error}\n`)
    io.err('[vouy-hermes] Nothing was saved; the list and the server in use are as they were.\n')
    return 2
  }

  const store = saveServer({ name, url, auth })
  if (args.json) {
    io.out(
      `${JSON.stringify({
        ok: true,
        data: { name, url, auth: authWord(auth), current: store.current, verified, error: null },
      })}\n`,
    )
    return 0
  }
  io.out(`Saved ${name}: ${url}, with ${signInOf(auth)}.\n`)
  if (verified) io.out(`It answered as Hermes ${report?.version ?? '(version not reported)'}.\n`)
  io.out(`Start on it with: vouy-hermes servers use --name ${name}\n`)
  return 0
}

function useServerVerb(args: Args, io: Io, name: string): number {
  let store: Store
  try {
    store = useSavedServer(name)
  } catch (failure) {
    return serverRefusal(args, io, plain(failure))
  }
  if (args.json) {
    io.out(`${JSON.stringify({ ok: true, data: { ok: true, error: null, current: store.current } })}\n`)
    return 0
  }
  const chosen = store.servers.find((server) => server.name === name)
  io.out(`Now using ${name}${chosen ? ` at ${chosen.url}` : ''}.\n`)
  io.out('Vouy starts on it from here: run `vouy-hermes status` to see what it can do.\n')
  return 0
}

function removeServerVerb(args: Args, io: Io, name: string): number {
  const wasCurrent = listServers().current === name
  let store: Store
  try {
    store = removeSavedServer(name)
  } catch (failure) {
    return serverRefusal(args, io, plain(failure))
  }
  if (args.json) {
    io.out(`${JSON.stringify({ ok: true, data: { ok: true, error: null, current: store.current } })}\n`)
    return 0
  }
  io.out(`Removed ${name}.\n`)
  if (wasCurrent) io.out('Vouy no longer starts on it. Pick another with `vouy-hermes servers use`.\n')
  return 0
}

/** A server verb that could not do its one thing: the same keys as a success, with the reason. */
function serverRefusal(args: Args, io: Io, message: string): number {
  if (args.json) {
    const current = listServers().current
    io.out(`${JSON.stringify({ ok: false, error: message, data: { ok: false, error: message, current } })}\n`)
    return 1
  }
  io.err(`[vouy-hermes] ${message}\n`)
  return 1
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

// ── search ───────────────────────────────────────────────────────────────────

const SEARCH_LIMIT = 10

async function commandSearch(args: Args, io: Io): Promise<number> {
  const query = args.positionals.join(' ').trim()
  if (!query) throw new UsageError('say what to search for: vouy-hermes search "words from the chat".')
  const agent = value(args, '--agent')
  const limit = count(args, '--limit', SEARCH_LIMIT)
  const api = await openConnectionFor(io)
  try {
    let hits: SessionSearchRow[]
    try {
      hits = await api.searchSessions(query, { ...(agent ? { profile: agent } : {}), limit })
    } catch (error) {
      // A gateway older than the search route is a plain sentence, not a stack trace.
      throw new Error(searchRefusal(error, api.connection.auth))
    }
    if (args.json) {
      io.out(`${JSON.stringify({ ok: true, data: { query, agent: agent ?? null, results: hits } })}\n`)
      return 0
    }
    if (!hits.length) {
      io.out(`nothing found for "${query}".\n`)
      return 0
    }
    const lines = [`${hits.length} ${hits.length === 1 ? 'chat' : 'chats'} with "${query}":`, '']
    hits.forEach((hit, at) => {
      if (at) lines.push('')
      lines.push(`${clip(hit.title || '(untitled)', 72)}${hit.archived ? '  (archived)' : ''}`)
      lines.push(`  ${hit.profile ?? 'agent not reported'} · ${hit.messageCount} msg${hit.messageCount === 1 ? '' : 's'} · ${when(hit.lastActive || hit.startedAt)}`)
      lines.push(`  ${clip(marked(hit.snippet), 300)}`)
      lines.push(`  id ${hit.sessionId}`)
    })
    lines.push('', '* marks the words that matched.')
    io.out(`${lines.join('\n')}\n`)
    return 0
  } finally {
    api.close()
  }
}

/** Hermes wraps each hit in `>>>like this<<<`; a terminal reads `*like this*` as emphasis. */
function marked(snippet: string): string {
  return snippet.replace(/>>>([\s\S]*?)<<</g, '*$1*')
}

function searchRefusal(error: unknown, auth: string): string {
  const message = plain(error)
  // Search is its own dashboard route, so a gateway without it is simply too old; say that first.
  if (/answered 404/.test(message)) {
    return 'this Hermes cannot search its chats: it has no /api/sessions/search route, so it is older than this feature'
  }
  return `this Hermes would not search: ${restRefusal(error, auth)}`
}

// ── sessions ─────────────────────────────────────────────────────────────────

const SESSIONS_LIMIT = 20

/** The sidebar flags, which Hermes takes as one `sidebar` mutation with the field set. */
const SIDEBAR_FLAGS: Record<string, { field: 'pinned' | 'archived' | 'unread'; on: boolean; done: string }> = {
  pin: { field: 'pinned', on: true, done: 'Pinned' },
  unpin: { field: 'pinned', on: false, done: 'Unpinned' },
  archive: { field: 'archived', on: true, done: 'Archived' },
  unarchive: { field: 'archived', on: false, done: 'Unarchived' },
  unread: { field: 'unread', on: true, done: 'Marked unread:' },
}

type Marks = { unread: boolean; pinned: boolean; archived: boolean }

async function commandSessions(args: Args, io: Io): Promise<number> {
  const [verb = 'list', ...words] = args.positionals
  if (verb === 'list') return listSessions(args, io)
  if (!(verb in SIDEBAR_FLAGS) && verb !== 'rename' && verb !== 'delete') {
    throw new UsageError(
      `"${verb}" is not something sessions do: list, rename, pin, unpin, archive, unarchive, unread or delete.`,
    )
  }
  const id = words[0]
  if (!id) throw new UsageError(`say which chat: vouy-hermes sessions ${verb} <id>.`)
  const title = words.slice(1).join(' ').trim()
  if (verb === 'rename' && !title) {
    throw new UsageError('say the new name after the id: vouy-hermes sessions rename <id> "new name".')
  }
  if (verb !== 'rename' && words.length > 1) {
    throw new UsageError(`\`sessions ${verb}\` changes one chat and takes no other words.`)
  }

  const agent = value(args, '--agent')
  const api = await openConnectionFor(io)
  try {
    // A delete names what it would remove before it removes it, and only from an explicit --yes.
    if (verb === 'delete') {
      const found = await findSession(api, id, agent)
      const name = found?.title || '(untitled)'
      if (!has(args, '--yes')) {
        if (args.json) {
          io.out(`${JSON.stringify({ ok: false, refused: 'delete needs --yes', session: { id, title: name } })}\n`)
          return 1
        }
        io.out(`Would delete ${id} "${name}", and its transcript, for good.\n`)
        io.out('Run the same command with --yes if that is the chat you mean.\n')
        return 1
      }
      await change(api, id, 'delete', {}, agent, verb)
      if (args.json) io.out(`${JSON.stringify({ ok: true, data: { id, verb, title: name } })}\n`)
      else io.out(`Deleted ${id} "${name}".\n`)
      return 0
    }

    const payload = verb === 'rename' ? { title } : { [SIDEBAR_FLAGS[verb].field]: SIDEBAR_FLAGS[verb].on }
    await change(api, id, 'sidebar', payload, agent, verb)
    const done = verb === 'rename' ? `Renamed ${id} to "${title}".` : `${SIDEBAR_FLAGS[verb].done} ${id}.`
    if (args.json) io.out(`${JSON.stringify({ ok: true, data: { id, verb, title: verb === 'rename' ? title : undefined } })}\n`)
    else io.out(`${done}\n`)
    return 0
  } finally {
    api.close()
  }
}

/**
 * One stored-chat change. Hermes re-reads the revision and retries once; a second loss means a
 * browser changed the same chat, and saying so beats a refusal with no way back.
 */
async function change(
  api: HermesApi,
  id: string,
  operation: SessionOperation,
  payload: Record<string, unknown>,
  agent: string | undefined,
  verb: string,
): Promise<void> {
  try {
    await api.mutateSession(id, operation, payload, agent ? { profile: agent } : {})
  } catch (error) {
    if (error instanceof ConnectError && error.code === 'conflict') {
      throw new Error(
        `that chat changed elsewhere, so nothing was changed. Run \`vouy-hermes sessions ${verb} ${id}\` again.`,
      )
    }
    throw error
  }
}

/** A chat's title, from the dashboard's row or, failing that, the list Vouy already reads. */
async function findSession(api: HermesApi, id: string, agent?: string): Promise<{ id: string; title: string } | undefined> {
  const suffix = agent ? `?profile=${encodeURIComponent(agent)}` : ''
  try {
    const row = record(await api.rest('GET', `/api/sessions/${encodeURIComponent(id)}${suffix}`))
    if (row) return { id, title: str(row.title) ?? '' }
  } catch {
    // No dashboard sign-in: the chat list still knows the title.
  }
  const chats = await api.chats(agent, 200).catch(() => [] as Chat[])
  const found = chats.find((chat) => chat.id === id || chat.resolvedId === id)
  return found ? { id: found.id, title: found.title } : undefined
}

async function listSessions(args: Args, io: Io): Promise<number> {
  const agent = value(args, '--agent')
  const limit = count(args, '--limit', SESSIONS_LIMIT)
  const api = await openConnectionFor(io)
  try {
    // Stored chats are what a plain listing means, which is also what `--stored` asks for.
    const chats = await api.chats(agent, limit)
    const { marks, problem } = await marksOf(api, agent, Math.max(limit, 50))
    if (args.json) {
      io.out(
        `${JSON.stringify({
          ok: true,
          data: {
            agent: agent ?? null,
            stored: true,
            marksKnown: marks !== undefined,
            ...(problem ? { marksProblem: problem } : {}),
            sessions: chats.map((chat) => ({ ...chat, marks: marks?.get(chat.id) ?? null })),
          },
        })}\n`,
      )
      return 0
    }
    if (!chats.length) {
      io.out(`${agent ? `No chats for '${agent}'` : 'No chats'} yet.\n`)
      return 0
    }
    const rows = chats.map((chat) => [
      markCell(marks, chat.id),
      when(chat.startedAt),
      chat.profile,
      clip(chat.title || '(untitled)', 44),
      String(chat.messageCount),
      chat.id,
    ])
    io.out(`${table(['MARKS', 'WHEN', 'AGENT', 'TITLE', 'MSGS', 'ID'], rows)}\n`)
    io.out(
      marks
        ? '\nMARKS: u unread, p pinned, a archived.\n'
        : `\nMARKS: unknown, because the dashboard would not say: ${problem ?? 'no answer'}.\n`,
    )
    return 0
  } finally {
    api.close()
  }
}

/**
 * The sidebar flags per chat. The socket's session rows carry none of them on this gateway, so they
 * come from the dashboard's own route; without an answer the column says unknown rather than empty,
 * and says why: a ticket that has just been minted is occasionally refused once.
 */
async function marksOf(
  api: HermesApi,
  agent: string | undefined,
  limit: number,
): Promise<{ marks?: Map<string, Marks>; problem?: string }> {
  const query = new URLSearchParams({ limit: String(limit) })
  if (agent) query.set('profile', agent)
  let last = ''
  for (let attempt = 0; attempt < 2; attempt += 1) {
    try {
      const out = record(await api.rest('GET', `/api/sessions?${query.toString()}`))
      const rows = out && Array.isArray(out.sessions) ? out.sessions.filter(record) : []
      const marks = new Map<string, Marks>()
      for (const row of rows) {
        const id = str(row.id) ?? str(row.session_id)
        if (!id) continue
        marks.set(id, { unread: row.unread === true, pinned: row.pinned === true, archived: row.archived === true })
      }
      return { marks }
    } catch (error) {
      last = plain(error)
    }
  }
  return { problem: last }
}

function markCell(marks: Map<string, Marks> | undefined, id: string): string {
  if (!marks) return '?'
  const found = marks.get(id)
  if (!found) return ''
  return `${found.unread ? 'u' : ''}${found.pinned ? 'p' : ''}${found.archived ? 'a' : ''}`
}

// ── teams ────────────────────────────────────────────────────────────────────

/** Every verb `teams` answers to, in the order a person is likely to reach for them. */
const TEAM_VERBS = ['list', 'log', 'send', 'create', 'rename', 'members', 'stop', 'continue', 'approve', 'disband', 'context']

const TEAM_LIST_LIMIT = 20
const TEAM_LOG_LIMIT = 20

/**
 * `teams`: Hermes's hosted rooms, as the window's Crew. Every write prints what changed: a person
 * reading the terminal should never have to re-list to find out whether it took.
 */
async function commandTeams(args: Args, io: Io): Promise<number> {
  const [verb = 'list', ...words] = args.positionals
  if (!TEAM_VERBS.includes(verb)) {
    throw new UsageError(`"${verb}" is not something teams do: ${TEAM_VERBS.join(', ')}.`)
  }
  const agent = io.loadConfig().agent
  const options = agent ? { profile: agent } : {}
  const api = await openConnectionFor(io)
  try {
    const groups = api.groups
    switch (verb) {
      case 'list':
        return await listTeamsFor(groups, args, io, options)
      case 'log':
        return await logTeam(groups, args, io, words, options)
      case 'send': {
        const roomId = words[0]
        const said = words.slice(1).join(' ').trim()
        if (!roomId) throw new UsageError('say which team: vouy-hermes teams send <room> "text".')
        if (!said) throw new UsageError('say what to send: vouy-hermes teams send <room> "text".')
        const sent = await sendToTeam(groups, roomId, said, options)
        if (args.json) return emit(io, { roomId, ...sent })
        io.out(`Sent to ${roomId} at seq ${sent.seq}.`)
        io.out(sent.driverStarted ? ' The room is answering.\n' : ' Nothing is running, so nobody will answer until it is.\n')
        return 0
      }
      case 'create': {
        const name = words.join(' ').trim()
        if (!name) throw new UsageError('name the team: vouy-hermes teams create "Name" --with profile1,profile2.')
        const profiles = profilesFrom(args)
        if (!profiles.length) {
          throw new UsageError('say who is seated: vouy-hermes teams create "Name" --with profile1,profile2.')
        }
        const team = await createTeam(groups, name, profiles, options)
        if (args.json) return emit(io, { team })
        io.out(`Created "${team.name}" (${team.roomId}) with ${team.seats} seats: ${names(team)}.\n`)
        return 0
      }
      case 'rename': {
        const roomId = words[0]
        const name = words.slice(1).join(' ').trim()
        if (!roomId) throw new UsageError('say which team: vouy-hermes teams rename <room> "new name".')
        if (!name) throw new UsageError('say the new name: vouy-hermes teams rename <room> "new name".')
        const before = await teamNamed(groups, roomId, options)
        const team = await renameTeam(groups, roomId, name, options)
        if (args.json) return emit(io, { team })
        io.out(`Renamed "${before.name}" (${roomId}) to "${team.name}".\n`)
        return 0
      }
      case 'members': {
        const roomId = words[0]
        if (!roomId) throw new UsageError('say which team: vouy-hermes teams members <room> --with a,b.')
        const profiles = profilesFrom(args)
        if (!profiles.length) throw new UsageError('say who is seated: vouy-hermes teams members <room> --with a,b.')
        const before = await teamNamed(groups, roomId, options)
        const team = await setTeamMembers(groups, roomId, profiles, options)
        if (args.json) return emit(io, { team })
        io.out(`"${before.name}" (${roomId}) now seats ${team.seats}: ${names(team)}.\n`)
        return 0
      }
      case 'stop': {
        const roomId = words[0]
        if (!roomId) throw new UsageError('say which team: vouy-hermes teams stop <room>.')
        const before = await teamNamed(groups, roomId, options)
        const stopped = await stopTeam(groups, roomId, options)
        if (args.json) return emit(io, { roomId, ...stopped })
        io.out(`Asked "${before.name}" to stop: ${stopped.cancelled} ${stopped.cancelled === 1 ? 'turn' : 'turns'} cancelled.\n`)
        return 0
      }
      case 'continue': {
        const roomId = words[0]
        if (!roomId) throw new UsageError('say which team: vouy-hermes teams continue <room>.')
        const before = await teamNamed(groups, roomId, options)
        const carried = await continueTeam(groups, roomId, options)
        if (args.json) return emit(io, { roomId, ...carried })
        io.out(`Continued "${before.name}" from the point it paused at (${when(carried.at)}).\n`)
        return 0
      }
      case 'approve': {
        const [roomId, actionId, choice] = words
        if (!roomId || !actionId || !choice) {
          throw new UsageError('say which team, which action and how to answer it: vouy-hermes teams approve <room> <actionId> once|deny.')
        }
        const before = await teamNamed(groups, roomId, options)
        const answered = await approveTeam(groups, roomId, actionId, choice, options)
        if (args.json) return emit(io, { roomId, ...answered })
        io.out(
          answered.choice === 'deny'
            ? `Denied "${answered.action.summary}" in "${before.name}".\n`
            : `Allowed "${answered.action.summary}" once in "${before.name}".\n`,
        )
        return 0
      }
      case 'disband': {
        const roomId = words[0]
        if (!roomId) throw new UsageError('say which team: vouy-hermes teams disband <room> --yes.')
        const before = await teamNamed(groups, roomId, options)
        if (!has(args, '--yes')) {
          if (args.json) {
            io.out(`${JSON.stringify({ ok: false, refused: 'disband needs --yes', team: before })}\n`)
            return 1
          }
          io.out(`Would disband "${before.name}" (${roomId}): its log of ${before.latestSeq} events, its ${before.seats} seats and its name, for good.\n`)
          io.out('Run the same command with --yes if that is the team you mean.\n')
          return 1
        }
        const gone = await disbandTeam(groups, roomId, options)
        if (args.json) return emit(io, { team: before, ...gone })
        io.out(`Disbanded "${before.name}" (${roomId}). It is gone from the room list, with its log and its seats.\n`)
        return 0
      }
      case 'context': {
        const roomId = words[0]
        if (!roomId) throw new UsageError('say which team: vouy-hermes teams context <room>.')
        const context = await teamContext(groups, roomId, options)
        if (args.json) return emit(io, { roomId, context })
        io.out(`Purpose  ${context.purpose || '(none set)'}\n`)
        io.out(`Notes    ${context.notes || '(none)'}\n`)
        io.out(`Routing  ${context.routing}${context.lead ? ` (${context.lead})` : ''}\n`)
        return 0
      }
      default:
        return 2
    }
  } catch (error) {
    // A gateway older than group chats says so in one sentence, not in a JSON-RPC code.
    if (isMissingMethod(error)) throw new Error('this Hermes has no hosted rooms, so it is older than teams in Vouy')
    throw error
  } finally {
    api.close()
  }
}

async function listTeamsFor(groups: GroupsApi, args: Args, io: Io, options: { profile?: string }): Promise<number> {
  const limit = has(args, '--limit') ? count(args, '--limit', TEAM_LIST_LIMIT) : undefined
  const teams = await listTeams(groups, { ...options, limit })
  if (args.json) return emit(io, { teams })
  if (!teams.length) {
    io.out(`No teams on this Hermes yet${options.profile ? ` for '${options.profile}'` : ''}.\n`)
    return 0
  }
  const rows = teams.map((team) => [
    team.roomId,
    clip(team.name, 28),
    String(team.seats),
    clip(team.members.length ? names(team) : '(nobody seated)', 40),
    String(team.latestSeq),
    `${team.run}${team.pending ? `, ${team.pending} waiting` : ''}`,
  ])
  io.out(`${table(['ROOM', 'NAME', 'SEATS', 'MEMBERS', 'LATEST', 'STATE'], rows)}\n`)
  return 0
}

async function logTeam(
  groups: GroupsApi,
  args: Args,
  io: Io,
  words: string[],
  options: { profile?: string },
): Promise<number> {
  const roomId = words[0]
  if (!roomId) throw new UsageError('say which team: vouy-hermes teams log <room> [--since <seq>] [--limit n].')
  const sinceSeq = has(args, '--since') ? sequence(args, '--since') : undefined
  const limit = has(args, '--limit') ? count(args, '--limit', TEAM_LOG_LIMIT) : undefined
  const log = await teamLog(groups, roomId, { ...options, sinceSeq, limit })
  if (args.json) return emit(io, { roomId, ...log })
  if (!log.messages.length) {
    io.out(`Nothing has happened in ${roomId} yet.\n`)
    return 0
  }
  const rows = log.messages.map((said) => [
    String(said.seq),
    when(said.at),
    clip(said.from, 20),
    said.kind,
    clip(said.text, 64),
  ])
  io.out(`${table(['SEQ', 'WHEN', 'WHO', 'KIND', 'SAID'], rows)}\n`)
  if (log.hasMore) io.out(`\nMore after ${log.cursor}: vouy-hermes teams log ${roomId} --since ${log.cursor}\n`)
  return 0
}

/** A sequence number, which unlike a count may be zero: the start of the log. */
function sequence(args: Args, name: string): number {
  const parsed = Number(value(args, name))
  if (!Number.isInteger(parsed) || parsed < 0) throw new UsageError(`${name} needs a whole number, zero or more.`)
  return parsed
}

function profilesFrom(args: Args): string[] {
  const raw = value(args, '--with') ?? ''
  return raw.split(',').map((profile) => profile.trim()).filter((profile) => profile !== '')
}

function names(team: Team): string {
  return team.members.map((member) => member.name).join(', ')
}

/** One room as it is now: what a write is about to change has to be named first. */
async function teamNamed(groups: GroupsApi, roomId: string, options: { profile?: string }): Promise<Team> {
  const found = (await listTeams(groups, options)).find((team) => team.roomId === roomId)
  if (!found) throw new TeamError(`No team "${roomId}" on this Hermes.`)
  return found
}

/** One JSON document for a write that landed. */
function emit(io: Io, data: Record<string, unknown>): number {
  io.out(`${JSON.stringify({ ok: true, data })}\n`)
  return 0
}

// ── usage ────────────────────────────────────────────────────────────────────

const USAGE_DAYS = 7
const USAGE_CHATS = 8

type ChatUsage = {
  id: string
  title: string
  model?: string
  tokensIn: number
  tokensOut: number
  cacheRead: number
  context?: number
  contextMax?: number
  /** False when Hermes answered nothing for this chat, which is not the same as counting zero. */
  measured: boolean
}

async function commandUsage(args: Args, io: Io): Promise<number> {
  const agent = value(args, '--agent')
  const days = count(args, '--days', USAGE_DAYS)
  const api = await openConnectionFor(io)
  try {
    let spend: Record<string, unknown>
    try {
      spend = await api.spend(days, agent)
    } catch (error) {
      throw new Error(`this Hermes would not report spend: ${restRefusal(error, api.connection.auth)}.`)
    }
    const daily = rowsOf(spend.daily).map(dayOf)
    const totals = record(spend.totals) ?? {}
    const models = await perModelSpend(api, days, agent)
    const running = await liveUsage(api, agent)
    // A stored chat answers zeros from `stats`, so only the live page is worth asking.
    const storedNames = running.known
      ? (await api.chats(agent, USAGE_CHATS).catch(() => [] as Chat[]))
          .filter((chat) => !running.chats.some((row) => row.id === chat.id))
          .map((chat) => chat.title || chat.id)
      : []

    if (args.json) {
      io.out(
        `${JSON.stringify({
          ok: true,
          data: {
            agent: agent ?? null,
            days,
            period: whole(spend.period_days) ?? days,
            daily,
            totals: {
              tokensIn: whole(totals.total_input) ?? 0,
              tokensOut: whole(totals.total_output) ?? 0,
              cacheRead: whole(totals.total_cache_read) ?? 0,
              reasoning: whole(totals.total_reasoning) ?? 0,
              estimatedCost: whole(totals.total_estimated_cost) ?? 0,
              actualCost: whole(totals.total_actual_cost) ?? 0,
              sessions: whole(totals.total_sessions) ?? 0,
              apiCalls: whole(totals.total_api_calls) ?? 0,
            },
            chatsKnown: running.known,
            chats: running.chats,
            byModel: models.map((row) => {
              const measured = effectivePricePerMtok(row)
              return {
                model: row.model,
                provider: row.provider ?? null,
                tokensIn: row.inputTokens,
                tokensOut: row.outputTokens,
                cacheRead: row.cacheReadTokens,
                reasoning: row.reasoningTokens,
                cost: row.costUsd,
                billed: row.billed,
                chats: row.sessions,
                measuredPerMtok: measured,
                price: priceLabel({ measuredPerMtok: measured }),
              }
            }),
            notRunning: storedNames,
          },
        })}\n`,
      )
      return 0
    }

    io.out(`Spend over ${days} ${days === 1 ? 'day' : 'days'}, from Hermes's own analytics:\n`)
    if (!daily.length) {
      io.out('No usage is recorded for that period.\n')
    } else {
      const rows = daily.map((day) => [
        day.day,
        spaced(day.tokensIn),
        spaced(day.tokensOut),
        spaced(day.cacheRead),
        spaced(day.reasoning),
        money(day.estimatedCost),
      ])
      rows.push([
        'TOTAL',
        spaced(whole(totals.total_input) ?? 0),
        spaced(whole(totals.total_output) ?? 0),
        spaced(whole(totals.total_cache_read) ?? 0),
        spaced(whole(totals.total_reasoning) ?? 0),
        money(whole(totals.total_estimated_cost) ?? 0),
      ])
      io.out(`${table(['DAY', 'INPUT', 'OUTPUT', 'CACHE READ', 'REASONING', 'EST. COST'], rows)}\n`)
      io.out("\nCost is Hermes's estimate from published prices, not a bill.\n")
    }

    if (models.length) {
      io.out(`\nPer model, from the same route:\n\n${modelTable(models)}\n`)
      const priced = models.some((row) => priceLabel({ measuredPerMtok: effectivePricePerMtok(row) }) !== '')
      io.out(
        priced
          ? '\n≈ is this spend divided by every token it moved, cached reads included — not a provider price.\n'
          : '\nHermes reports no cost for these tokens, so no rate is shown.\n',
      )
    }

    io.out('')
    if (!running.known) {
      io.out('This Hermes did not say which chats are running, so there are no per-chat figures.\n')
    } else if (!running.chats.length) {
      io.out('No chat is running right now, so there are no per-chat figures; Hermes answers zeros for a stored chat.\n')
    } else {
      const counted = running.chats.filter((chat) => chat.measured)
      const blank = running.chats.filter((chat) => !chat.measured)
      if (!counted.length) {
        io.out('Running chats are listed, but Hermes has counted no tokens for any of them yet.\n')
      } else {
        io.out("Running chats, from Hermes's own counters:\n")
        const rows = counted.map((chat) => [
          clip(chat.title, 32),
          clip(chat.model ?? '—', 40),
          spaced(chat.tokensIn),
          spaced(chat.tokensOut),
          spaced(chat.cacheRead),
          chat.context === undefined
            ? 'not known'
            : chat.contextMax
              ? `${spaced(chat.context)} of ${spaced(chat.contextMax)}`
              : spaced(chat.context),
        ])
        io.out(`${table(['CHAT', 'MODEL', 'INPUT', 'OUTPUT', 'CACHE READ', 'CONTEXT'], rows)}\n`)
      }
      if (blank.length) {
        io.out(
          `\nRunning, but Hermes has counted nothing for them yet: ${blank
            .map((chat) => clip(chat.title, 40))
            .join(', ')}.\n`,
        )
      }
    }
    if (storedNames.length) {
      io.out(`\nNot running, so Hermes has no figures for them: ${storedNames.map((name) => clip(name, 40)).join(', ')}.\n`)
    }
    return 0
  } finally {
    api.close()
  }
}

/** Per-chat counters for the chats the gateway holds open, which are the only ones it counts. */
async function liveUsage(api: HermesApi, agent?: string): Promise<{ chats: ChatUsage[]; known: boolean }> {
  let chats: Chat[]
  try {
    const page = await api.chatPage({ ...(agent ? { profile: agent } : {}), scope: 'live', limit: USAGE_CHATS })
    chats = page.chats.slice(0, USAGE_CHATS)
  } catch {
    // No live page on an older gateway: say the counters are unknown instead of showing zeroes.
    return { chats: [], known: false }
  }
  const rows: ChatUsage[] = []
  for (const chat of chats) {
    const stats = record(await api.stats(chat.id).catch(() => undefined)) ?? {}
    const row: ChatUsage = {
      id: chat.id,
      title: chat.title || '(untitled)',
      tokensIn: whole(stats.input_tokens) ?? 0,
      tokensOut: whole(stats.output_tokens) ?? 0,
      cacheRead: whole(stats.cache_read_tokens) ?? 0,
    }
    const model = str(stats.model)
    if (model) row.model = model
    const context = whole(stats.context_tokens)
    const contextMax = whole(stats.context_length)
    if (context !== undefined) row.context = context
    if (contextMax !== undefined) row.contextMax = contextMax
    // A live chat Hermes has counted nothing for answers no model and no numbers: that is an
    // answer of "not measured", so it is named apart from the chats that do have figures.
    row.measured =
      Boolean(model) || row.tokensIn > 0 || row.tokensOut > 0 || row.cacheRead > 0 || (context ?? 0) > 0
    rows.push(row)
  }
  return { chats: rows, known: true }
}

function dayOf(row: Record<string, unknown>): {
  day: string
  tokensIn: number
  tokensOut: number
  cacheRead: number
  reasoning: number
  estimatedCost: number
  actualCost: number
  sessions: number
  apiCalls: number
} {
  return {
    day: str(row.day) ?? '',
    tokensIn: whole(row.input_tokens) ?? 0,
    tokensOut: whole(row.output_tokens) ?? 0,
    cacheRead: whole(row.cache_read_tokens) ?? 0,
    reasoning: whole(row.reasoning_tokens) ?? 0,
    estimatedCost: whole(row.estimated_cost) ?? 0,
    actualCost: whole(row.actual_cost) ?? 0,
    sessions: whole(row.sessions) ?? 0,
    apiCalls: whole(row.api_calls) ?? 0,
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
    // groups by.
    const chats = await fetchChats(api, { profile: agent, limit })
    const result = mirror(chats, { root })
    if (args.json) {
      io.out(`${JSON.stringify({ ok: true, data: { root, chats: chats.length, ...result } })}\n`)
      return 0
    }
    io.out(`index: ${result.added} added, ${result.updated} updated\n`)
    if (result.added + result.updated === 0 && result.skipped > 0) {
      io.out(`${result.skipped} chat${result.skipped === 1 ? '' : 's'} left out: no name yet.\n`)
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

/**
 * Per-model spend, from the route that reports it. A gateway without that route, or one that
 * refuses the call, has no measured money to add: the totals already printed still stand.
 */
async function perModelSpend(api: HermesApi, days: number, agent: string): Promise<ModelSpendRow[]> {
  if (typeof api.analyticsModels !== 'function') return []
  try {
    return await api.analyticsModels(days, agent)
  } catch {
    return []
  }
}

/** The per-model block: tokens and cost per model, and the measured rate when there is one. */
function modelTable(models: ModelSpendRow[]): string {
  const rates = models.map((row) => priceLabel({ measuredPerMtok: effectivePricePerMtok(row) }))
  // No rate anywhere means no RATE column: an empty column is a price claim with no basis.
  const priced = rates.some((rate) => rate !== '')
  const head = ['MODEL', 'INPUT', 'OUTPUT', 'CACHE READ', 'COST']
  if (priced) head.push('RATE')
  const rows = models.map((row, index) => {
    const line = [
      clip(row.model, 40),
      spaced(row.inputTokens),
      spaced(row.outputTokens),
      spaced(row.cacheReadTokens),
      money(row.costUsd),
    ]
    if (priced) line.push(rates[index] || '—')
    return line
  })
  return table(head, rows)
}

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

function record(value: unknown): Record<string, unknown> | undefined {
  return typeof value === 'object' && value !== null && !Array.isArray(value) ? (value as Record<string, unknown>) : undefined
}

function str(value: unknown): string | undefined {
  return typeof value === 'string' && value !== '' ? value : undefined
}

/** A count from a gateway answer. A missing one stays undefined, so it can be told from zero. */
function whole(value: unknown): number | undefined {
  return typeof value === 'number' && Number.isFinite(value) ? value : undefined
}

function rowsOf(value: unknown): Record<string, unknown>[] {
  return Array.isArray(value) ? value.reduce<Record<string, unknown>[]>((rows, row) => {
    const found = record(row)
    if (found) rows.push(found)
    return rows
  }, []) : []
}

/** Thousands separated, because a token count is read by its digits. */
function spaced(value: number): string {
  return String(Math.round(value)).replace(/\B(?=(\d{3})+(?!\d))/g, ',')
}

/** Dollars, with enough places to show a small day's cost as something other than zero. */
function money(value: number): string {
  if (!Number.isFinite(value) || value <= 0) return '—'
  return value >= 0.01 ? `$${value.toFixed(2)}` : `$${value.toFixed(4)}`
}

/** Spread only the overrides a test actually named, so a key it left out keeps its default. */
function defined(overrides: Partial<Io>): Partial<Io> {
  const out: Partial<Io> = {}
  for (const [key, value] of Object.entries(overrides)) {
    if (value !== undefined) (out as Record<string, unknown>)[key] = value
  }
  return out
}
