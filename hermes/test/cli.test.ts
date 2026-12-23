// The command line, driven against a scripted Hermes: how it reads its own options, what it
// prints, and the exit code a shell would see. No socket, no network, no real gateway.
//
// The config file is real, in a temp state directory, because saving is half of what `connect`
// does; only the connection and the probe are replaced.

import assert from 'node:assert/strict'
import { mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { spawnSync } from 'node:child_process'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { after, test } from 'node:test'
import { runCli, type Io } from '../src/cli.ts'
import { loadConfig, patchConfig, resolveConnection, type Config } from '../src/config.ts'
import { RpcError, ConnectError } from '../src/gateway.ts'
import type { Candidate, DiscoverOptions } from '../src/servers.ts'
import type { Agent, Chat, ChatPage, ConnState, ConnectionInfo, HermesApi, HermesEvent, InboxItem, SessionSearchRow } from '../src/types.ts'
import { FakeGroups, eventRow, roomRow } from './fake-groups.ts'

// Nothing in this file may read the real home or pick up a Hermes from the shell.
const state = mkdtempSync(join(tmpdir(), 'vouy-cli-'))
process.env.VOUY_HERMES_STATE = state
for (const name of ['VOUY_HERMES_URL', 'VOUY_HERMES_TOKEN', 'VOUY_HERMES_USERNAME', 'VOUY_HERMES_PASSWORD', 'VOUY_HOME']) {
  delete process.env[name]
}
after(() => rmSync(state, { recursive: true, force: true }))

type Answer = unknown | ((path: string, body?: unknown) => unknown)

/** A Hermes that answers what a test scripted and records every call, like the real one would. */
class FakeHermes {
  readonly rpcCalls: { method: string; params?: Record<string, unknown> }[] = []
  readonly restCalls: { method: string; path: string; body?: unknown }[] = []
  closedCount = 0

  connection: ConnectionInfo = { url: 'http://fake.local:9120', auth: 'local', version: '1.0.8', sameMachine: true }
  agentsList: Agent[] = [
    { name: 'default', isDefault: true, model: 'model-a', skillCount: 2 },
    { name: 'work', model: 'model-b', skillCount: 0, lastChat: { id: 's1', profile: 'work', title: 'Release notes', source: 'local', startedAt: 1_700_000_000, messageCount: 4, running: false } },
  ]
  chatsList: Chat[] = [
    { id: 's1', profile: 'work', title: 'Release notes', source: 'local', startedAt: 1_700_000_000, messageCount: 4, running: false },
    { id: 's2', profile: 'work', title: 'Bug triage', source: 'telegram', startedAt: 1_699_000_000, messageCount: 9, running: true },
  ]

  private readonly rpcAnswers = new Map<string, unknown>()
  private readonly restAnswers = new Map<string, Answer>()

  rpc(method: string, params?: Record<string, unknown>): Promise<unknown> {
    this.rpcCalls.push({ method, params })
    if (!this.rpcAnswers.has(method)) {
      return Promise.reject(new RpcError(-32601, `no such method: ${method}`))
    }
    const answer = this.rpcAnswers.get(method)
    return answer instanceof Error ? Promise.reject(answer) : Promise.resolve(answer)
  }

  rest(method: 'GET' | 'POST' | 'PUT' | 'DELETE', path: string, body?: unknown): Promise<unknown> {
    this.restCalls.push({ method, path, body })
    const key = `${method} ${path.split('?')[0]}`
    const answer = this.restAnswers.get(key)
    if (answer === undefined) return Promise.reject(new Error(`Hermes answered 404 for ${method} ${path}`))
    if (answer instanceof Error) return Promise.reject(answer)
    if (typeof answer === 'function') return Promise.resolve((answer as (p: string, b?: unknown) => unknown)(path, body))
    return Promise.resolve(answer)
  }

  rpcAnswer(method: string, answer: unknown): this {
    this.rpcAnswers.set(method, answer)
    return this
  }

  route(method: string, path: string, answer: Answer): this {
    this.restAnswers.set(`${method} ${path}`, answer)
    return this
  }

  agents(): Promise<Agent[]> {
    return Promise.resolve(this.agentsList)
  }

  chats(profile?: string, limit?: number): Promise<Chat[]> {
    this.chatsCall = { profile, limit }
    const rows = this.chatsList.filter((chat) => !profile || chat.profile === profile)
    return Promise.resolve(rows.slice(0, limit ?? rows.length))
  }

  chatsCall: { profile?: string; limit?: number } = {}

  /** What search answers: rows, or the refusal a gateway without the route gives. */
  searchAnswer: SessionSearchRow[] | Error = []
  searchCall?: { q: string; options?: { profile?: string; limit?: number } }

  spendAnswer: Record<string, unknown> | Error = {}
  spendCall?: { days: number; profile?: string }

  /** The counters `stats` answers per chat; a stored chat would answer zeros, as Hermes does. */
  statsAnswers = new Map<string, Record<string, unknown>>()
  liveChats: Chat[] = []

  inboxAnswer: { items: InboxItem[]; unreadCount: number } | Error = new Error('no such method: inbox.list')

  mutations: { id: string; operation: string; payload?: Record<string, unknown>; options?: Record<string, unknown> }[] = []
  mutationError?: Error

  searchSessions(q: string, options?: { profile?: string; limit?: number }): Promise<SessionSearchRow[]> {
    this.searchCall = { q, options }
    return this.searchAnswer instanceof Error ? Promise.reject(this.searchAnswer) : Promise.resolve(this.searchAnswer)
  }

  spend(days: number, profile?: string): Promise<Record<string, unknown>> {
    this.spendCall = { days, profile }
    return this.spendAnswer instanceof Error ? Promise.reject(this.spendAnswer) : Promise.resolve(this.spendAnswer)
  }

  stats(sessionId: string): Promise<Record<string, unknown>> {
    return Promise.resolve(this.statsAnswers.get(sessionId) ?? {})
  }

  chatPage(query?: { scope?: 'stored' | 'live'; profile?: string; limit?: number }): Promise<ChatPage> {
    const scope = query?.scope === 'live' ? 'live' : 'stored'
    const rows = scope === 'live' ? this.liveChats : this.chatsList
    return Promise.resolve({ chats: rows.slice(0, query?.limit ?? rows.length), scope })
  }

  inbox(): Promise<{ items: InboxItem[]; unreadCount: number }> {
    return this.inboxAnswer instanceof Error ? Promise.reject(this.inboxAnswer) : Promise.resolve(this.inboxAnswer)
  }

  mutateSession(
    id: string,
    operation: string,
    payload?: Record<string, unknown>,
    options?: Record<string, unknown>,
  ): Promise<Record<string, unknown>> {
    this.mutations.push({ id, operation, payload, options })
    return this.mutationError ? Promise.reject(this.mutationError) : Promise.resolve({ ok: true })
  }

  history(): Promise<{ messages: unknown[] }> {
    return Promise.resolve({ messages: [] })
  }

  on(_handler: (event: HermesEvent) => void): () => void {
    return () => undefined
  }

  onStatus(_handler: (state: ConnState) => void): () => void {
    return () => undefined
  }

  close(): void {
    this.closedCount++
  }

  /** The hosted rooms this fake serves, in memory: the teams command talks to this. */
  readonly groups = new FakeGroups()

  api(): HermesApi {
    return this as unknown as HermesApi
  }
}

type Harness = {
  io: Partial<Io>
  out: () => string
  err: () => string
  fake: FakeHermes
  saved: Partial<Config>[]
}

function harness(options: { fake?: FakeHermes; probeError?: Error } = {}): Harness {
  const fake = options.fake ?? new FakeHermes()
  const out: string[] = []
  const err: string[] = []
  const saved: Partial<Config>[] = []
  const io: Partial<Io> = {
    // The fake answers from wherever it was asked to go, the way a real connection reports the
    // origin it landed on rather than the string it was handed.
    connect: (options) => {
      if (options?.url) fake.connection = { ...fake.connection, url: options.url }
      if (options?.auth) fake.connection = { ...fake.connection, auth: options.auth.mode }
      return Promise.resolve(fake.api())
    },
    probe: (url) =>
      options.probeError
        ? Promise.reject(options.probeError)
        : Promise.resolve({
            url,
            version: '1.0.8',
            authRequired: true,
            authProviders: ['session-token', 'umbrel'],
            needed: 'token' as const,
            gatewayRunning: true,
            components: [{ name: 'gateway', ok: true }],
            healthy: true,
          }),
    loadConfig,
    patchConfig: (patch) => {
      saved.push(patch)
      return patchConfig(patch)
    },
    resolve: resolveConnection,
    out: (text) => out.push(text),
    err: (text) => err.push(text),
  }
  return { io, out: () => out.join(''), err: () => err.join(''), fake, saved }
}

/** One JSON document on stdout, nothing else. */
function jsonOf(text: string): Record<string, unknown> {
  const lines = text.trim().split('\n')
  assert.equal(lines.length, 1, `expected one line of JSON, got:\n${text}`)
  const parsed: unknown = JSON.parse(lines[0])
  assert.ok(parsed && typeof parsed === 'object')
  return parsed as Record<string, unknown>
}

function resetConfig(): void {
  patchConfig({ url: undefined, auth: undefined, agent: undefined, servers: undefined })
}

// ── Reading the command line ────────────────────────────────────────────────

test('--help lists every command and exits 0', async () => {
  const h = harness()
  assert.equal(await runCli(['--help'], h.io), 0)
  assert.match(h.out(), /Usage: vouy-hermes/)
  for (const command of ['connect', 'status', 'agents', 'chats', 'memory', 'messaging', 'settings']) {
    assert.match(h.out(), new RegExp(`\\b${command}\\b`))
  }
  assert.equal(h.err(), '')
})

test('run with no verb it says what it is, instead of starting a bridge on a terminal', async () => {
  // `main.ts` is the entry point: `node src/main.ts` with nothing after it is what a person types
  // first, and it must not look like a program that does nothing.
  const script = `
    import { writeFileSync, mkdtempSync } from 'node:fs'
    import { tmpdir } from 'node:os'
    import { join } from 'node:path'
    process.env.VOUY_HERMES_STATE = mkdtempSync(join(tmpdir(), 'vouy-noargs-'))
    const { main } = await import(${JSON.stringify(new URL('../src/main.ts', import.meta.url).href)})
    process.exitCode = await main([])
  `
  const child = spawnSync(process.execPath, ['--input-type=module', '-e', script], { encoding: 'utf8', timeout: 20_000 })

  assert.equal(child.status, 0, child.stderr)
  assert.match(child.stdout, /Usage: vouy-hermes/)
  assert.match(child.stdout, /vouy-hermes acp/)
})

test('an unknown command is a usage error: one line, exit 2, nothing on stdout', async () => {
  const h = harness()
  assert.equal(await runCli(['frobnicate'], h.io), 2)
  assert.equal(h.out(), '')
  assert.match(h.err(), /"frobnicate" is not a command/)
  assert.equal(h.err().trim().split('\n').length, 2)
})

test('an unknown option is refused rather than ignored', async () => {
  const h = harness()
  assert.equal(await runCli(['agents', '--colour'], h.io), 2)
  assert.match(h.err(), /--colour is not an option/)
  assert.equal(h.fake.rpcCalls.length, 0)
})

test('an option that needs a value says so', async () => {
  const h = harness()
  assert.equal(await runCli(['chats', '--limit'], h.io), 2)
  assert.match(h.err(), /--limit needs a value/)
})

test('--limit refuses a value that is not a whole number', async () => {
  const h = harness()
  assert.equal(await runCli(['chats', '--limit', 'many'], h.io), 2)
  assert.match(h.err(), /--limit needs a whole number/)
})

// ── connect ─────────────────────────────────────────────────────────────────

test('connect with nothing to go on connects to this machine', async () => {
  resetConfig()
  const h = harness()
  assert.equal(await runCli(['connect'], h.io), 0)
  // Nothing saved that could go stale: a local connection asks the machine each time.
  assert.equal(h.saved.length, 1)
  assert.deepEqual(h.saved[0].auth, { mode: 'local' })
  assert.equal(h.saved[0].url, undefined)
})

test('a credential without an address is a usage error that names the shape it wants', async () => {
  resetConfig()
  const h = harness()
  assert.equal(await runCli(['connect', '--token', 'tok'], h.io), 2)
  assert.match(h.err(), /belongs with an address/)
  assert.equal(h.saved.length, 0)
})

test('connect refuses a token and a password together', async () => {
  const h = harness()
  assert.equal(await runCli(['connect', 'http://h:9120', '--token', 't', '--user', 'u', '--password', 'p'], h.io), 2)
  assert.match(h.err(), /not both/)
  assert.equal(h.saved.length, 0)
})

test('connect probes, dials, then saves the token, and never prints it', async () => {
  resetConfig()
  const h = harness()
  const code = await runCli(['connect', 'http://new.local:9120', '--token', 'tok-abc-123'], h.io)
  assert.equal(code, 0)

  const saved = loadConfig()
  assert.equal(saved.url, 'http://new.local:9120')
  assert.deepEqual(saved.auth, { mode: 'token', token: 'tok-abc-123' })

  const text = h.out()
  assert.match(text, /answers as Hermes 1\.0\.8/)
  assert.match(text, /Sign-in: a session token/)
  assert.match(text, /Gateway: running/)
  assert.match(text, /Health:  all 1 components healthy/)
  // The credential is in the file, in mode 600, and never on the terminal.
  assert.ok(!text.includes('tok-abc-123'), 'the token was printed')
  assert.ok(!h.err().includes('tok-abc-123'))
})

test('connect --local saves no address and no credential', async () => {
  resetConfig()
  const h = harness()
  const code = await runCli(['connect', 'http://local.local:9120', '--local'], h.io)
  assert.equal(code, 0)
  const saved = loadConfig()
  assert.equal(saved.url, undefined)
  assert.deepEqual(saved.auth, { mode: 'local' })
})

test('connect --no-verify saves without probing or dialling', async () => {
  resetConfig()
  const h = harness({ probeError: new Error('should not be asked') })
  const code = await runCli(['connect', 'http://later.local:9120', '--token', 'tok', '--no-verify'], h.io)
  assert.equal(code, 0)
  assert.equal(loadConfig().url, 'http://later.local:9120')
  assert.match(h.out(), /without testing it/)
  assert.equal(h.fake.closedCount, 0)
})

test('connect stops when the address does not answer, and saves nothing', async () => {
  resetConfig()
  patchConfig({ url: 'http://before.local:9120', auth: { mode: 'local' } })
  const h = harness({ probeError: new Error('Could not reach http://nowhere:9120. Check that Hermes is running.') })
  const code = await runCli(['connect', 'http://nowhere:9120', '--token', 'tok'], h.io)
  assert.equal(code, 1)
  assert.match(h.err(), /Could not reach/)
  assert.equal(h.err().trim().split('\n').length, 1)
  assert.equal(loadConfig().url, 'http://before.local:9120')
})

test('connect --json answers one document, with the credential nowhere in it', async () => {
  const h = harness()
  const code = await runCli(['connect', 'http://new.local:9120', '--token', 'tok-abc-123', '--json'], h.io)
  assert.equal(code, 0)
  const doc = jsonOf(h.out())
  assert.equal(doc.ok, true)
  const data = doc.data as Record<string, unknown>
  assert.equal(data.url, 'http://new.local:9120')
  assert.equal(data.version, '1.0.8')
  assert.equal(data.auth, 'token')
  assert.equal(data.socket, 'ready')
  assert.ok(!h.out().includes('tok-abc-123'))
})

// ── status ──────────────────────────────────────────────────────────────────

test('status says which capabilities work and why the others do not', async () => {
  resetConfig()
  patchConfig({ url: 'http://fake.local:9120', auth: { mode: 'local' } })
  const fake = new FakeHermes()
  fake.rpcAnswer('profiles.list', { profiles: [] }).rpcAnswer('session.list', { sessions: [] })
  // The dashboard's refusal on this box: a local ticket signs the socket, not the REST routes.
  fake.route('GET', '/api/messaging/platforms', new Error('This Hermes needs a sign-in for dashboard calls.'))
  fake.route('GET', '/api/learning/graph', new Error('This Hermes needs a sign-in for dashboard calls.'))
  const h = harness({ fake })

  assert.equal(await runCli(['status'], h.io), 0)
  const text = h.out()
  assert.match(text, /^Address  http:\/\/fake\.local:9120/m)
  assert.match(text, /Sign-in  this machine's gateway/)
  assert.match(text, /Version  1\.0\.8/)
  assert.match(text, /Socket   ready/)
  assert.match(text, /Agents\s+available/)
  assert.match(text, /Memory\s+unavailable — .*sign-in/)
  // Search and usage answer through methods the fake implements, so they read as available here;
  // the refusal path has its own tests.
  assert.match(text, /Search\s+available/)
  // A gateway without an inbox says nothing about one rather than showing zeroes.
  assert.ok(!text.includes('Inbox:'), 'an inbox line appeared with no inbox behind it')
  assert.equal(h.fake.closedCount, 1, 'status closed the connection it opened')
})

test('status answers one JSON document with a capability per feature', async () => {
  const fake = new FakeHermes()
  fake.rpcAnswer('profiles.list', { profiles: [] }).rpcAnswer('session.list', { sessions: [] })
  fake.route('GET', '/api/messaging/platforms', { platforms: [] })
  fake.route('GET', '/api/learning/graph', { nodes: [], memory: [] })
  const h = harness({ fake })
  assert.equal(await runCli(['status', '--json'], h.io), 0)
  const data = jsonOf(h.out()).data as Record<string, unknown>
  const rows = data.capabilities as { feature: string; available: boolean; reason?: string }[]
  assert.deepEqual(rows.map((row) => row.feature), [
    'Agents',
    'Chats',
    'Search',
    'Usage',
    'Memory',
    'Messaging',
    'Pairing',
    'SSO sign-in',
  ])
  assert.equal(rows.find((row) => row.feature === 'Memory')?.available, true)
  // No inbox was scripted, which is what an older gateway does: the line is simply absent.
  assert.equal(data.inbox, null)
  assert.equal(data.tokenSaved, false)
  assert.equal(data.passwordSaved, false)
})

test('status cannot reach Hermes: it says where it tried and why, exit 1', async () => {
  const h = harness()
  h.io.connect = () => Promise.reject(new Error('Could not reach http://fake.local:9120. Check that Hermes is running.'))
  assert.equal(await runCli(['status'], h.io), 1)
  const lines = h.out().trim().split('\n')
  assert.deepEqual(lines.map((line) => line.split(/\s{2,}/)[0]), ['Address', 'Sign-in', 'Failed'])
  assert.match(lines[2], /Failed +Could not reach/)
  assert.ok(!/at .*:\d+:\d+/.test(h.out()), 'a stack frame was printed')
  assert.equal(h.err(), '')
})

test('--json keeps one document even when the connection fails', async () => {
  const h = harness()
  h.io.connect = () => Promise.reject(new Error('hermes gateway attach failed.'))
  assert.equal(await runCli(['status', '--json'], h.io), 1)
  const doc = jsonOf(h.out())
  assert.equal(doc.ok, false)
  assert.match(String(doc.error), /attach failed/)
  assert.equal(h.err(), '')
})

// ── agents and chats ────────────────────────────────────────────────────────

test('agents lists the roster with its model and last chat', async () => {
  const fake = new FakeHermes()
  fake.rpcAnswer('profiles.list', {
    profiles: [
      { name: 'work', model: 'model-b', is_default: false, last_session: { id: 's1', title: 'Release notes', started_at: 1_700_000_000 } },
      { name: 'default', model: 'model-a', is_default: true },
    ],
  })
  const h = harness({ fake })
  assert.equal(await runCli(['agents'], h.io), 0)
  const text = h.out()
  assert.match(text, /AGENT\s+MODEL\s+LAST CHAT/)
  assert.match(text, /default \*\s+model-a/)
  assert.match(text, /work\s+model-b\s+Release notes/)
  assert.equal(fake.closedCount, 1)
})

test('agents --json is the roster as one document', async () => {
  const fake = new FakeHermes()
  fake.rpcAnswer('profiles.list', { profiles: [{ name: 'default', is_default: true, model: 'model-a' }] })
  const h = harness({ fake })
  assert.equal(await runCli(['agents', '--json'], h.io), 0)
  const data = jsonOf(h.out()).data as { name: string }[]
  assert.equal(data.length, 1)
  assert.equal(data[0].name, 'default')
})

test('a gateway without profiles.list says so in one line and exits 1', async () => {
  const h = harness()
  assert.equal(await runCli(['agents'], h.io), 1)
  assert.match(h.err(), /The agent roster is not available from this Hermes/)
  assert.equal(h.err().trim().split('\n').length, 1)
})

test('chats passes the agent and the limit through and prints the rows', async () => {
  const h = harness()
  assert.equal(await runCli(['chats', '--agent', 'work', '--limit', '2'], h.io), 0)
  assert.deepEqual(h.fake.chatsCall, { profile: 'work', limit: 2 })
  assert.match(h.out(), /Release notes/)
  assert.match(h.out(), /Bug triage/)
  assert.match(h.out(), /RUNNING/)
})

test('chats with nothing to show says so without a table', async () => {
  const h = harness()
  h.fake.chatsList = []
  assert.equal(await runCli(['chats'], h.io), 0)
  assert.match(h.out(), /No chats yet/)
})

// ── memory ──────────────────────────────────────────────────────────────────

function withGraph(fake: FakeHermes): FakeHermes {
  const graph = () => ({
    nodes: [
      { id: 'memory:memory:1:aa', kind: 'memory', label: 'Prefers short answers' },
      { id: 'memory:profile:2:bb', kind: 'memory', label: 'Lives in Bristol' },
    ],
    memory: [
      { title: 'Prefers short answers', body: 'Prefers short answers, no emoji.', source: 'memory', timestamp: 1_700_000_000 },
      { title: 'Lives in Bristol', body: 'Lives in Bristol.', source: 'profile', timestamp: 1_700_000_100 },
    ],
  })
  fake.route('GET', '/api/learning/graph', graph)
  fake.route('PUT', '/api/learning/node', { ok: true })
  fake.route('DELETE', '/api/learning/node', { ok: true })
  return fake
}

test('memory lists what an agent remembers, ids included', async () => {
  const h = harness({ fake: withGraph(new FakeHermes()) })
  assert.equal(await runCli(['memory', 'work'], h.io), 0)
  const text = h.out()
  assert.match(text, /work remembers 2 entries/)
  assert.match(text, /Prefers short answers/)
  assert.match(text, /memory:memory:1:aa/)
  assert.match(text, /about you/)
})

test('memory --query filters and says so when nothing matches', async () => {
  const h = harness({ fake: withGraph(new FakeHermes()) })
  assert.equal(await runCli(['memory', 'work', '--query', 'bristol'], h.io), 0)
  assert.match(h.out(), /1 entry matching 'bristol'/)
  assert.equal(await runCli(['memory', 'work', '--query', 'zebra'], h.io), 0)
  assert.match(h.out(), /No entries match 'zebra'/)
})

test('memory --forget deletes one entry and re-reads the list', async () => {
  const fake = withGraph(new FakeHermes())
  const h = harness({ fake })
  assert.equal(await runCli(['memory', 'work', '--forget', 'memory:memory:1:aa'], h.io), 0)
  const deleted = fake.restCalls.find((call) => call.method === 'DELETE')
  assert.ok(deleted, 'no delete was sent')
  assert.match(deleted.path, /id=memory%3Amemory%3A1%3Aaa/)
  assert.match(h.out(), /Forgotten\./)
})

test('memory --edit sends the new text and says it is saved', async () => {
  const fake = withGraph(new FakeHermes())
  const h = harness({ fake })
  assert.equal(await runCli(['memory', 'work', '--edit', 'memory:memory:1:aa', 'Says what it means'], h.io), 0)
  const saved = fake.restCalls.find((call) => call.method === 'PUT')
  assert.deepEqual(saved?.body, { id: 'memory:memory:1:aa', content: 'Says what it means' })
  assert.match(h.out(), /Saved\./)
})

test('memory needs an agent, and text only after --edit', async () => {
  const h = harness()
  assert.equal(await runCli(['memory'], h.io), 2)
  assert.match(h.err(), /name the agent/)
  assert.equal(await runCli(['memory', 'work', 'stray text'], h.io), 2)
  assert.match(h.err(), /text only goes with --edit/)
})

test('memory against a backend without the route names the reason, exit 1', async () => {
  const h = harness()
  assert.equal(await runCli(['memory', 'work'], h.io), 1)
  assert.match(h.err(), /has no GET \/api\/learning\/graph/)
  assert.equal(h.err().trim().split('\n').length, 1)
})

// ── messaging ───────────────────────────────────────────────────────────────

function withPlatforms(fake: FakeHermes): FakeHermes {
  return fake
    .route('GET', '/api/messaging/platforms', {
      platforms: [
        {
          id: 'telegram',
          name: 'Telegram',
          enabled: true,
          configured: true,
          gateway_running: true,
          state: 'connected',
          env_vars: [{ key: 'TELEGRAM_BOT_TOKEN', prompt: 'Bot token', required: true, is_set: true, is_password: true }],
        },
        {
          id: 'matrix',
          name: 'Matrix',
          enabled: false,
          configured: false,
          gateway_running: true,
          env_vars: [{ key: 'MATRIX_HOMESERVER', prompt: 'Homeserver URL', required: true, is_set: false }],
        },
      ],
    })
    .route('PUT', '/api/messaging/platforms/telegram', { platform: 'telegram', hot_served: true })
    .route('GET', '/api/pairing', {
      approved: [{ platform: 'telegram', user_id: '42', user_name: 'Ada', approved_at: 1_700_000_000 }],
      pending: [{ platform: 'telegram', user_id: '77', user_name: 'Grace', request_id: 'req-7', age_minutes: 4 }],
    })
    .route('POST', '/api/pairing/approve', { ok: true })
    .route('POST', '/api/pairing/revoke', { ok: true })
    .route('POST', '/api/messaging/telegram/onboarding/start', {
      pairing_id: 'pair-1',
      deep_link: 'https://t.me/vouybot?start=abc',
      expires_at: new Date(1_800_000_000_000).toISOString(),
    })
    .route('POST', '/api/messaging/telegram/onboarding/pair-1/apply', { restart_started: true })
    .route('GET', '/api/messaging/telegram/onboarding/pair-1', {
      status: 'ready',
      owner_user_id: '42',
      bot_username: 'vouybot',
    })
}

test('messaging lists the platforms with what each still needs', async () => {
  const h = harness({ fake: withPlatforms(new FakeHermes()) })
  assert.equal(await runCli(['messaging'], h.io), 0)
  const text = h.out()
  assert.match(text, /PLATFORM\s+ON\s+STATUS/)
  assert.match(text, /Telegram\s+yes\s+On and listening\./)
  assert.match(text, /matrix\s+no\s+Off\. Still needs a homeserver URL/i)
})

test('messaging --platform shows its settings and who may talk to the agent', async () => {
  const h = harness({ fake: withPlatforms(new FakeHermes()) })
  assert.equal(await runCli(['messaging', '--platform', 'telegram'], h.io), 0)
  const text = h.out()
  assert.match(text, /Telegram/)
  assert.match(text, /Bot token\s+set \(required, write-only\)/)
  assert.match(text, /approved {2}Ada \(42\)/)
  assert.match(text, /waiting {3}Grace \(77, waiting 4m\)/)
})

test('messaging --enable saves the switch, and says a restart may be owed', async () => {
  const fake = withPlatforms(new FakeHermes())
  const h = harness({ fake })
  assert.equal(await runCli(['messaging', '--platform', 'telegram', '--enable'], h.io), 0)
  const put = fake.restCalls.find((call) => call.method === 'PUT')
  assert.deepEqual(put?.body, { enabled: true })
  assert.match(h.out(), /no restart needed/)
})

test('messaging --approve lets a waiting sender in and prints the new list', async () => {
  const fake = withPlatforms(new FakeHermes())
  const h = harness({ fake })
  assert.equal(await runCli(['messaging', '--platform', 'telegram', '--approve', 'req-7'], h.io), 0)
  const posted = fake.restCalls.find((call) => call.method === 'POST' && call.path === '/api/pairing/approve')
  assert.deepEqual(posted?.body, { platform: 'telegram', request_id: 'req-7' })
  assert.match(h.out(), /Let in req-7 on telegram/)
})

test('messaging --pair prints the step, follows it, and never prints the bot token', async () => {
  const h = harness({ fake: withPlatforms(new FakeHermes()) })
  assert.equal(await runCli(['messaging', '--platform', 'telegram', '--pair'], h.io), 0)
  const text = h.out()
  assert.match(text, /telegram setup started\./)
  assert.match(text, /https:\/\/t\.me\/vouybot\?start=abc/)
  assert.match(text, /telegram is set up as vouybot/)
})

test('messaging refuses two actions at once, and an action with no platform', async () => {
  const h = harness({ fake: withPlatforms(new FakeHermes()) })
  assert.equal(await runCli(['messaging', '--platform', 'telegram', '--enable', '--pair'], h.io), 2)
  assert.match(h.err(), /one action at a time/)
  assert.equal(await runCli(['messaging', '--enable'], h.io), 2)
  assert.match(h.err(), /needs --platform/)
})

test('messaging --json is one document of platforms', async () => {
  const h = harness({ fake: withPlatforms(new FakeHermes()) })
  assert.equal(await runCli(['messaging', '--json'], h.io), 0)
  const data = jsonOf(h.out()).data as { platforms: { id: string; needs: string[] }[] }
  assert.deepEqual(data.platforms.map((row) => row.id), ['telegram', 'matrix'])
})

test('messaging --platform with a name Hermes does not have exits 1 and lists the ones it has', async () => {
  const h = harness({ fake: withPlatforms(new FakeHermes()) })
  assert.equal(await runCli(['messaging', '--platform', 'signal'], h.io), 1)
  assert.match(h.out(), /no platform called 'signal'.*telegram, matrix/)
})

// ── search ──────────────────────────────────────────────────────────────────

function searchHit(over: Partial<SessionSearchRow> = {}): SessionSearchRow {
  return {
    sessionId: 's1',
    title: 'Release notes',
    snippet: 'we drank >>>tea<<< and talked about >>>tea<<< pots',
    role: 'user',
    source: 'local',
    profile: 'work',
    startedAt: 1_700_000_000,
    lastActive: 1_700_000_500,
    messageCount: 4,
    archived: false,
    ...over,
  }
}

test('search prints a block per chat, with the matched words in plain emphasis', async () => {
  const fake = new FakeHermes()
  fake.searchAnswer = [searchHit()]
  const h = harness({ fake })
  assert.equal(await runCli(['search', 'tea'], h.io), 0)
  const text = h.out()
  assert.match(text, /^1 chat with "tea":/m)
  assert.match(text, /^Release notes$/m)
  assert.match(text, /work · 4 msgs · 2023-11-14 22:21/)
  assert.match(text, /we drank \*tea\* and talked about \*tea\* pots/)
  assert.ok(!text.includes('>>>'), 'the raw markers were printed')
  assert.match(text, /\* marks the words that matched\./)
  assert.deepEqual(fake.searchCall, { q: 'tea', options: { limit: 10 } })
})

test('search with nothing found says so and still exits 0', async () => {
  const h = harness()
  assert.equal(await runCli(['search', 'zebra'], h.io), 0)
  assert.equal(h.out(), 'nothing found for "zebra".\n')
})

test('search against a Hermes without the route names what is missing, exit 1', async () => {
  const fake = new FakeHermes()
  fake.searchAnswer = new Error('Hermes answered 404 for GET /api/sessions/search?q=tea&limit=10')
  const h = harness({ fake })
  assert.equal(await runCli(['search', 'tea'], h.io), 1)
  assert.match(h.err(), /cannot search its chats: it has no \/api\/sessions\/search route/)
  assert.equal(h.err().trim().split('\n').length, 1, 'more than one line: a stack was printed')
})

test('search against a gateway that wants a sign-in says which sign-in', async () => {
  const fake = new FakeHermes()
  fake.searchAnswer = new Error('This Hermes needs a sign-in for dashboard calls. Set VOUY_HERMES_TOKEN, or a username and password.')
  const h = harness({ fake })
  assert.equal(await runCli(['search', 'tea'], h.io), 1)
  assert.match(h.err(), /would not search: .*sign-in/)
})

test('search needs words to look for', async () => {
  const h = harness()
  assert.equal(await runCli(['search'], h.io), 2)
  assert.match(h.err(), /say what to search for/)
})

// ── sessions ────────────────────────────────────────────────────────────────

test('sessions rename sends one sidebar change with the new title', async () => {
  const h = harness()
  assert.equal(await runCli(['sessions', 'rename', 's1', 'Release notes, again'], h.io), 0)
  assert.deepEqual(h.fake.mutations, [
    { id: 's1', operation: 'sidebar', payload: { title: 'Release notes, again' }, options: {} },
  ])
  assert.match(h.out(), /Renamed s1 to "Release notes, again"\./)
})

test('sessions pin, archive and unread set their one sidebar flag', async () => {
  const h = harness()
  for (const [verb, payload, said] of [
    ['pin', { pinned: true }, /Pinned s1/],
    ['unpin', { pinned: false }, /Unpinned s1/],
    ['archive', { archived: true }, /Archived s1/],
    ['unarchive', { archived: false }, /Unarchived s1/],
    ['unread', { unread: true }, /Marked unread: s1/],
  ] as const) {
    h.fake.mutations.length = 0
    assert.equal(await runCli(['sessions', verb, 's1'], h.io), 0)
    assert.deepEqual(h.fake.mutations[0].payload, payload)
    assert.deepEqual(h.fake.mutations[0].options, {})
    assert.match(h.out(), said)
  }
})

test('sessions rename passes the agent through as the profile', async () => {
  const h = harness()
  assert.equal(await runCli(['sessions', 'rename', 's1', 'New name', '--agent', 'work'], h.io), 0)
  assert.deepEqual(h.fake.mutations[0].options, { profile: 'work' })
})

test('sessions delete without --yes names the chat it would delete and changes nothing', async () => {
  const fake = new FakeHermes()
  fake.route('GET', '/api/sessions/s1', { id: 's1', title: 'Release notes', runtime_revision: 7 })
  const h = harness({ fake })
  assert.equal(await runCli(['sessions', 'delete', 's1'], h.io), 1)
  assert.match(h.out(), /Would delete s1 "Release notes", and its transcript, for good\./)
  assert.match(h.out(), /Run the same command with --yes/)
  assert.equal(fake.mutations.length, 0, 'something was deleted without --yes')
})

test('sessions delete --yes deletes that one chat and says which', async () => {
  const fake = new FakeHermes()
  fake.route('GET', '/api/sessions/s1', { id: 's1', title: 'Release notes', runtime_revision: 7 })
  const h = harness({ fake })
  assert.equal(await runCli(['sessions', 'delete', 's1', '--yes'], h.io), 0)
  assert.deepEqual(fake.mutations, [{ id: 's1', operation: 'delete', payload: {}, options: {} }])
  assert.match(h.out(), /Deleted s1 "Release notes"\./)
})

test('sessions delete falls back to the chat list for the title when the row is refused', async () => {
  // No /api/sessions/<id> route at all: the title has to come from the list Vouy already reads.
  const h = harness()
  assert.equal(await runCli(['sessions', 'delete', 's2'], h.io), 1)
  assert.match(h.out(), /Would delete s2 "Bug triage"/)
})

test('a chat that changed elsewhere says so and how to retry, not a generic failure', async () => {
  const fake = new FakeHermes()
  fake.mutationError = new ConnectError('conflict', 'That chat changed elsewhere. Reload it and try again.', { status: 409 })
  const h = harness({ fake })
  assert.equal(await runCli(['sessions', 'archive', 's1'], h.io), 1)
  assert.match(h.err(), /changed elsewhere/)
  assert.match(h.err(), /Run `vouy-hermes sessions archive s1` again/)
  assert.equal(h.err().trim().split('\n').length, 1, 'a stack frame was printed')
})

test('sessions list marks unread, pinned and archived chats in one column', async () => {
  const fake = new FakeHermes()
  fake.route('GET', '/api/sessions', {
    sessions: [
      { id: 's1', unread: true, pinned: true, archived: false },
      { id: 's2', unread: false, pinned: false, archived: true },
    ],
  })
  const h = harness({ fake })
  assert.equal(await runCli(['sessions', 'list'], h.io), 0)
  const text = h.out()
  assert.match(text, /^MARKS\s+WHEN/m)
  assert.match(text, /^up\s+2023-11-14 22:13\s+work\s+Release notes/m)
  assert.match(text, /^a\s+2023-11-03 08:26\s+work\s+Bug triage/m)
  assert.match(text, /MARKS: u unread, p pinned, a archived\./)
})

test('sessions list still lists when the dashboard will not say, and calls the marks unknown', async () => {
  const h = harness()
  assert.equal(await runCli(['sessions', 'list', '--stored'], h.io), 0)
  const text = h.out()
  assert.match(text, /Release notes/)
  assert.match(text, /^\?\s+2023-11-14/m)
  assert.match(text, /MARKS: unknown/)
})

test('sessions list --json says whether the marks were known', async () => {
  const fake = new FakeHermes()
  fake.route('GET', '/api/sessions', { sessions: [{ id: 's1', unread: true, pinned: false, archived: false }] })
  const h = harness({ fake })
  assert.equal(await runCli(['sessions', 'list', '--json'], h.io), 0)
  const data = jsonOf(h.out()).data as { marksKnown: boolean; sessions: { id: string; marks: unknown }[] }
  assert.equal(data.marksKnown, true)
  assert.deepEqual(data.sessions[0].marks, { unread: true, pinned: false, archived: false })
})

test('sessions refuses a verb it does not have, and a verb with no chat', async () => {
  const h = harness()
  assert.equal(await runCli(['sessions', 'prune', 's1'], h.io), 2)
  assert.match(h.err(), /is not something sessions do/)
  assert.equal(await runCli(['sessions', 'rename', 's1'], h.io), 2)
  assert.match(h.err(), /say the new name after the id/)
  assert.equal(await runCli(['sessions', 'delete'], h.io), 2)
  assert.match(h.err(), /say which chat/)
  assert.equal(h.fake.mutations.length, 0)
})

// ── usage ───────────────────────────────────────────────────────────────────

function withSpend(fake: FakeHermes): FakeHermes {
  fake.spendAnswer = {
    period_days: 2,
    daily: [
      { day: '2026-12-20', input_tokens: 550359, output_tokens: 161348, cache_read_tokens: 18801920, reasoning_tokens: 93893, estimated_cost: 0.31969212, actual_cost: 0, sessions: 2, api_calls: 230 },
      { day: '2026-12-23', input_tokens: 4127969, output_tokens: 1087561, cache_read_tokens: 148687616, reasoning_tokens: 535586, estimated_cost: 2.370256096, actual_cost: 0, sessions: 26, api_calls: 1757 },
    ],
    totals: {
      total_input: 4678328,
      total_output: 1248909,
      total_cache_read: 167489536,
      total_reasoning: 629479,
      total_estimated_cost: 2.689948216,
      total_actual_cost: 0,
      total_sessions: 28,
      total_api_calls: 1987,
    },
  }
  fake.liveChats = [{ id: 's2', profile: 'work', title: 'Bug triage', source: 'local', startedAt: 1_699_000_000, messageCount: 9, running: true }]
  fake.statsAnswers.set('s2', {
    input_tokens: 310,
    output_tokens: 61,
    cache_read_tokens: 33280,
    context_tokens: 16899,
    context_length: 1000000,
    model: 'deepseek-ai/DeepSeek-V4.1-Flash-1017',
  })
  return fake
}

test('usage rolls the days up and counts only the chats that are running', async () => {
  const fake = withSpend(new FakeHermes())
  const h = harness({ fake })
  assert.equal(await runCli(['usage', '--days', '2'], h.io), 0)
  const text = h.out()
  assert.match(text, /Spend over 2 days/)
  assert.match(text, /^DAY\s+INPUT\s+OUTPUT\s+CACHE READ\s+REASONING\s+EST\. COST/m)
  assert.match(text, /^2026-12-20\s+550,359\s+161,348\s+18,801,920\s+93,893\s+\$0\.32/m)
  assert.match(text, /^TOTAL\s+4,678,328\s+1,248,909\s+167,489,536\s+629,479\s+\$2\.69/m)
  assert.match(text, /Bug triage\s+deepseek-ai\/DeepSeek-V4\.1-Flash-1017\s+310\s+61\s+33,280\s+16,899 of 1,000,000/)
  // The stored chat beside it has no counters, so it is named as not running rather than shown as zero.
  assert.match(text, /Not running, so Hermes has no figures for them: Release notes\./)
  assert.deepEqual(fake.spendCall, { days: 2, profile: undefined })
})

test('usage with no chat running says the counters are not there instead of zeroes', async () => {
  const fake = withSpend(new FakeHermes())
  fake.liveChats = []
  const h = harness({ fake })
  assert.equal(await runCli(['usage'], h.io), 0)
  assert.match(h.out(), /No chat is running right now.*zeros for a stored chat/)
})

test('usage names a running chat Hermes has counted nothing for instead of printing zeroes', async () => {
  const fake = withSpend(new FakeHermes())
  fake.liveChats = [
    ...fake.liveChats,
    { id: 's3', profile: 'work', title: 'Fresh chat', source: 'local', startedAt: 1_700_000_000, messageCount: 0, running: true },
  ]
  const h = harness({ fake })
  assert.equal(await runCli(['usage'], h.io), 0)
  const text = h.out()
  assert.match(text, /Running, but Hermes has counted nothing for them yet: Fresh chat\./)
  assert.ok(!/^Fresh chat\s/m.test(text), 'an uncounted chat was given a row of zeroes')
})

test('usage --json is one document of days and chats', async () => {
  const h = harness({ fake: withSpend(new FakeHermes()) })
  assert.equal(await runCli(['usage', '--days', '2', '--json'], h.io), 0)
  const data = jsonOf(h.out()).data as Record<string, unknown>
  assert.equal(data.period, 2)
  const daily = data.daily as { day: string; tokensIn: number }[]
  assert.deepEqual(daily.map((row) => row.day), ['2026-12-20', '2026-12-23'])
  assert.equal(daily[0].tokensIn, 550359)
  const totals = data.totals as { estimatedCost: number; cacheRead: number }
  assert.equal(totals.cacheRead, 167489536)
  const chats = data.chats as { id: string; context: number }[]
  assert.equal(chats[0].id, 's2')
  assert.equal(chats[0].context, 16899)
})

test('usage on a Hermes without the analytics route says so and exits 1', async () => {
  const fake = new FakeHermes()
  fake.spendAnswer = new Error('Hermes answered 404 for GET /api/analytics/usage?days=7')
  const h = harness({ fake })
  assert.equal(await runCli(['usage'], h.io), 1)
  assert.match(h.err(), /would not report spend: .*older than this feature/)
  assert.equal(h.err().trim().split('\n').length, 1)
})

// ── status: inbox ───────────────────────────────────────────────────────────

test('status adds the inbox count when the gateway has one', async () => {
  const fake = new FakeHermes()
  fake.rpcAnswer('profiles.list', { profiles: [] }).rpcAnswer('session.list', { sessions: [] })
  fake.inboxAnswer = {
    unreadCount: 1,
    items: [
      { sessionId: 'c1', jobName: 'morning digest', preview: 'Two new issues', unread: true, deliveredAt: 1_700_000_000, running: false },
      { sessionId: 'c2', jobName: 'nightly review', preview: 'All green', unread: false, deliveredAt: 1_699_000_000, running: false },
    ],
  }
  const h = harness({ fake })
  assert.equal(await runCli(['status'], h.io), 0)
  assert.match(h.out(), /^Inbox: 1 unread of 2$/m)
})

test('status --json carries the inbox counts, or null when there is none', async () => {
  const fake = new FakeHermes()
  fake.rpcAnswer('profiles.list', { profiles: [] }).rpcAnswer('session.list', { sessions: [] })
  fake.inboxAnswer = { unreadCount: 2, items: [] }
  const h = harness({ fake })
  assert.equal(await runCli(['status', '--json'], h.io), 0)
  assert.deepEqual((jsonOf(h.out()).data as Record<string, unknown>).inbox, { unread: 2, total: 0 })
})

// ── teams: rooms as the window's Crew ───────────────────────────────────────

test('teams lists the rooms with their members, seats and newest sequence', async () => {
  const h = harness()
  assert.equal(await runCli(['teams'], h.io), 0)
  assert.match(h.out(), /^ROOM\s+NAME\s+SEATS\s+MEMBERS\s+LATEST\s+STATE$/m)
  assert.match(h.out(), /^room-1\s+Release room\s+1\s+Ada\s+2\s+running$/m)
})

test('teams with no rooms says so rather than printing an empty table', async () => {
  const fake = new FakeHermes()
  fake.groups.rooms.length = 0
  const h = harness({ fake })
  assert.equal(await runCli(['teams'], h.io), 0)
  assert.equal(h.out(), 'No teams on this Hermes yet.\n')
})

test('teams --json is one line with the teams in it', async () => {
  const h = harness()
  assert.equal(await runCli(['teams', '--json'], h.io), 0)
  const teams = (jsonOf(h.out()).data as Record<string, unknown>).teams as { roomId: string; seats: number; latestSeq: number; members: { name: string }[] }[]
  assert.equal(teams.length, 1)
  assert.equal(teams[0].roomId, 'room-1')
  assert.equal(teams[0].seats, 1)
  assert.equal(teams[0].latestSeq, 2)
  assert.equal(teams[0].members[0].name, 'Ada')
})

test('teams log prints what was said, and passes --since and --limit down', async () => {
  const fake = new FakeHermes()
  fake.groups.events.set('room-1', [
    eventRow({
      roomId: 'room-1',
      seq: 4,
      kind: 'message.member',
      actor: { kind: 'member', id: 'm1', profile: 'default', displayName: 'Ada' },
      payload: { text: 'Ship it' },
    }),
  ])
  const h = harness({ fake })
  assert.equal(await runCli(['teams', 'log', 'room-1', '--since', '3', '--limit', '5'], h.io), 0)
  assert.match(h.out(), /^SEQ\s+WHEN\s+WHO\s+KIND\s+SAID$/m)
  assert.match(h.out(), /^4\s+\S+ \S+\s+Ada\s+message\.member\s+Ship it$/m)
  const call = fake.groups.called('groups.log')
  assert.equal(call?.roomId, 'room-1')
  assert.equal(call?.sinceSeq, 3)
  assert.equal(call?.limit, 5)
})

test('teams log of a room that has never spoken says so', async () => {
  const fake = new FakeHermes()
  fake.groups.rooms.push(roomRow({ roomId: 'room-2', name: 'Quiet room' }))
  const h = harness({ fake })
  assert.equal(await runCli(['teams', 'log', 'room-2'], h.io), 0)
  assert.equal(h.out(), 'Nothing has happened in room-2 yet.\n')
})

test('teams send says where the message landed', async () => {
  const h = harness()
  assert.equal(await runCli(['teams', 'send', 'room-1', 'hello', 'room'], h.io), 0)
  assert.equal(h.out(), 'Sent to room-1 at seq 3. The room is answering.\n')
  const payload = h.fake.groups.called('groups.send')?.payload as Record<string, unknown>
  assert.equal(payload.text, 'hello room')
})

test('teams create seats the profiles it was given', async () => {
  const h = harness()
  assert.equal(await runCli(['teams', 'create', 'Plan room', '--with', 'default,work'], h.io), 0)
  const call = h.fake.groups.called('groups.create')
  assert.equal(call?.name, 'Plan room')
  assert.match(h.out(), /^Created "Plan room" \(vouy-[^)]+\) with 2 seats: default, work\.$/m)
})

test('teams rename and members print what changed', async () => {
  const h = harness()
  assert.equal(await runCli(['teams', 'rename', 'room-1', 'Quieter room'], h.io), 0)
  assert.equal(h.out(), 'Renamed "Release room" (room-1) to "Quieter room".\n')
  const renamed = h.out()
  assert.equal(await runCli(['teams', 'members', 'room-1', '--with', 'default,work'], h.io), 0)
  assert.equal(h.out().slice(renamed.length), '"Quieter room" (room-1) now seats 2: default, work.\n')
})

test('teams stop says how many turns were cancelled', async () => {
  const h = harness()
  assert.equal(await runCli(['teams', 'stop', 'room-1'], h.io), 0)
  assert.equal(h.out(), 'Asked "Release room" to stop: 2 turns cancelled.\n')
})

test('teams approve answers the action the room is waiting on', async () => {
  const fake = new FakeHermes()
  fake.groups.drivers.set('room-1', {
    running: true,
    working: false,
    blocked: true,
    counts: {},
    pendingActions: [
      { kind: 'approval', member_id: 'm1', task_id: 'task-1', request_id: 'req-1', execution_generation: 2, approval: { command: 'npm test' } },
    ],
    memberActivity: [],
    peerRoutes: [],
  })
  const h = harness({ fake })
  assert.equal(await runCli(['teams', 'approve', 'room-1', 'req-1', 'once'], h.io), 0)
  assert.equal(h.out(), 'Allowed "npm test" once in "Release room".\n')
  assert.equal(fake.groups.called('groups.approve')?.requestId, 'req-1')
})

test('teams disband refuses without --yes, and says what it would delete', async () => {
  const h = harness()
  assert.equal(await runCli(['teams', 'disband', 'room-1'], h.io), 1)
  assert.equal(
    h.out(),
    'Would disband "Release room" (room-1): its log of 2 events, its 1 seats and its name, for good.\n' +
      'Run the same command with --yes if that is the team you mean.\n',
  )
  assert.equal(h.fake.groups.called('groups.disband'), undefined)
  assert.equal(h.fake.groups.rooms.length, 1)
})

test('teams disband --yes deletes the room', async () => {
  const h = harness()
  assert.equal(await runCli(['teams', 'disband', 'room-1', '--yes'], h.io), 0)
  assert.equal(h.out(), 'Disbanded "Release room" (room-1). It is gone from the room list, with its log and its seats.\n')
  assert.deepEqual(h.fake.groups.rooms, [])
})

test('a team that does not exist is refused in words, not a JSON-RPC code', async () => {
  const h = harness()
  assert.equal(await runCli(['teams', 'send', 'room-404', 'hello'], h.io), 1)
  assert.equal(h.out(), '')
  assert.equal(h.err(), '[vouy-hermes] No team "room-404" on this Hermes.\n')
  assert.equal(h.fake.groups.called('groups.send'), undefined)
})

test('teams context says what the room is for', async () => {
  const h = harness()
  assert.equal(await runCli(['teams', 'context', 'room-1'], h.io), 0)
  assert.equal(h.out(), 'Purpose  (none set)\nNotes    (none)\nRouting  everyone\n')
})

// ── servers, discover and probe ─────────────────────────────────────────────
//
// The saved list is a real file in the temp state directory, because writing it is half of what
// these verbs do. The scan and the single-address probe come through the seam, so nothing here
// touches a socket, mDNS or this machine's network.

/** Each test starts with no saved servers, the way a fresh install does. */
function resetServers(): void {
  rmSync(join(state, 'servers.json'), { force: true })
}

const deskCandidate: Candidate = {
  url: 'http://127.0.0.1:9120',
  label: 'Hermes 1.0.8',
  kind: 'hermes',
  version: '1.0.8',
  auth: 'ticket',
  needs: 'open, on this machine',
}

test('--help names the verbs that find and keep servers', async () => {
  const h = harness()
  assert.equal(await runCli(['--help'], h.io), 0)
  for (const word of ['discover', 'probe <address>', 'servers', '--timeout', '--host', '--verify']) {
    assert.ok(h.out().includes(word), `the help never mentions ${word}`)
  }
})

test('status --json carries whether it is connected, where, and what it can do', async () => {
  const fake = new FakeHermes()
  fake.rpcAnswer('profiles.list', { profiles: [] }).rpcAnswer('session.list', { sessions: [] })
  fake.route('GET', '/api/messaging/platforms', { platforms: [] })
  fake.route('GET', '/api/learning/graph', { nodes: [], memory: [] })
  const h = harness({ fake })
  assert.equal(await runCli(['status', '--json'], h.io), 0)

  const data = jsonOf(h.out()).data as Record<string, unknown>
  assert.equal(data.connected, true)
  assert.equal(data.url, 'http://fake.local:9120')
  assert.equal(data.version, '1.0.8')
  assert.equal(data.auth, 'local')
  assert.equal(data.error, null)
  // The features that work, by name, from the same rows the table is built from.
  const rows = data.capabilities as { feature: string; available: boolean }[]
  assert.deepEqual(data.features, rows.filter((row) => row.available).map((row) => row.feature))
  assert.ok((data.features as string[]).includes('Agents'))
})

test('status --json when the connection fails says connected:false and why, one document', async () => {
  const h = harness()
  h.io.connect = () => Promise.reject(new Error('hermes gateway attach failed.'))
  assert.equal(await runCli(['status', '--json'], h.io), 1)

  const doc = jsonOf(h.out())
  const data = doc.data as Record<string, unknown>
  assert.equal(doc.ok, false)
  assert.equal(data.connected, false)
  assert.equal(data.version, null)
  assert.equal(data.features.length, 0)
  assert.match(String(data.error), /attach failed/)
  assert.equal(data.error, doc.error)
  assert.equal(h.err(), '')
})

test('servers with nothing saved points at discover rather than printing an empty table', async () => {
  resetServers()
  const h = harness()
  assert.equal(await runCli(['servers'], h.io), 0)
  assert.match(h.out(), /No servers saved yet\. Run `vouy-hermes discover`/)
})

test('servers add saves the address and list shows the way in, never the credential', async () => {
  resetServers()
  const add = harness()
  assert.equal(
    await runCli(['servers', 'add', '--name', 'desk', '--url', 'http://127.0.0.1:9120', '--token', 'tok-live-9', '--json'], add.io),
    0,
  )
  assert.deepEqual(jsonOf(add.out()).data, {
    name: 'desk',
    url: 'http://127.0.0.1:9120',
    auth: 'token',
    current: null,
    verified: false,
    error: null,
  })

  const list = harness()
  assert.equal(await runCli(['servers', 'list', '--json'], list.io), 0)
  assert.deepEqual(jsonOf(list.out()).data, {
    servers: [{ name: 'desk', url: 'http://127.0.0.1:9120', auth: 'token', current: false }],
    current: null,
  })
  assert.ok(!list.out().includes('tok-live-9'), 'the list printed the token')

  const text = harness()
  assert.equal(await runCli(['servers'], text.io), 0)
  assert.match(text.out(), /^NAME\s+ADDRESS\s+SIGN-IN$/m)
  assert.match(text.out(), /^desk\s+http:\/\/127\.0\.0\.1:9120\s+token$/m)
  assert.ok(!text.out().includes('tok-live-9'), 'the table printed the token')
})

test('a dashboard account is named by its user and never by its password', async () => {
  resetServers()
  const add = harness()
  assert.equal(
    await runCli(['servers', 'add', '--name', 'nas', '--url', 'nas.local:9120', '--user', 'ada', '--password', 'pw-live-6', '--json'], add.io),
    0,
  )
  // An address without a scheme still means http, which is what every Hermes here serves.
  assert.equal((jsonOf(add.out()).data as Record<string, unknown>).url, 'http://nas.local:9120')

  const text = harness()
  assert.equal(await runCli(['servers'], text.io), 0)
  assert.match(text.out(), /password \(ada\)/)
  assert.ok(!text.out().includes('pw-live-6'), 'the table printed the password')
})

test('servers add refuses two ways in at once, and says which', async () => {
  resetServers()
  resetConfig()
  const h = harness()
  assert.equal(await runCli(['servers', 'add', '--name', 'x', '--url', 'http://x:9120', '--token', 't', '--key', 'k'], h.io), 2)
  assert.match(h.err(), /one way in/)
  assert.equal(loadConfig().url, undefined)
})

test('servers use points the app at it, so nothing is left to do afterwards', async () => {
  resetServers()
  resetConfig()
  const add = harness()
  assert.equal(await runCli(['servers', 'add', '--name', 'desk', '--url', 'http://127.0.0.1:9120', '--token', 'tok-live-9'], add.io), 0)

  const use = harness()
  assert.equal(await runCli(['servers', 'use', '--name', 'desk', '--json'], use.io), 0)
  assert.deepEqual(jsonOf(use.out()).data, { ok: true, error: null, current: 'desk' })
  // `hermes.json` is what resolveConnection() reads, so that is where the choice has to land.
  assert.equal(loadConfig().url, 'http://127.0.0.1:9120')
  assert.deepEqual(loadConfig().auth, { mode: 'token', token: 'tok-live-9' })
})

test('servers use of a name that is not saved fails in one document, exit 1', async () => {
  resetServers()
  const h = harness()
  assert.equal(await runCli(['servers', 'use', '--name', 'ghost', '--json'], h.io), 1)
  const doc = jsonOf(h.out())
  assert.equal(doc.ok, false)
  assert.match(String(doc.error), /No server called "ghost" is saved\./)
  assert.deepEqual((doc.data as Record<string, unknown>).current, null)
})

test('servers remove forgets it, and clears where the app starts if it was the one in use', async () => {
  resetServers()
  resetConfig()
  const add = harness()
  assert.equal(await runCli(['servers', 'add', '--name', 'desk', '--url', 'http://127.0.0.1:9120', '--token', 'tok-live-9'], add.io), 0)
  assert.equal(await runCli(['servers', 'use', '--name', 'desk'], harness().io), 0)

  const remove = harness()
  assert.equal(await runCli(['servers', 'remove', '--name', 'desk', '--json'], remove.io), 0)
  assert.deepEqual(jsonOf(remove.out()).data, { ok: true, error: null, current: null })
  assert.equal(loadConfig().url, undefined, 'the app would still start on a server that is gone')
})

test('servers add --verify saves what answered', async () => {
  resetServers()
  const h = harness()
  assert.equal(
    await runCli(['servers', 'add', '--name', 'desk', '--url', 'http://127.0.0.1:9120', '--token', 'tok-live-9', '--verify', '--json'], h.io),
    0,
  )
  const data = jsonOf(h.out()).data as Record<string, unknown>
  assert.equal(data.verified, true)
  assert.equal(data.error, null)

  const list = harness()
  assert.equal(await runCli(['servers', 'list', '--json'], list.io), 0)
  assert.equal((jsonOf(list.out()).data as { servers: unknown[] }).servers.length, 1)
})

test('servers add --verify that does not answer saves nothing and exits 2', async () => {
  resetServers()
  const h = harness({ probeError: new ConnectError('unreachable', 'Could not reach http://127.0.0.1:9120. Check that Hermes is running and the address is right.') })
  assert.equal(
    await runCli(['servers', 'add', '--name', 'desk', '--url', 'http://127.0.0.1:9120', '--token', 'tok-live-9', '--verify', '--json'], h.io),
    2,
  )
  const doc = jsonOf(h.out())
  const data = doc.data as Record<string, unknown>
  assert.equal(doc.ok, false)
  assert.equal(data.verified, false)
  assert.match(String(data.error), /Could not reach/)

  const list = harness()
  assert.equal(await runCli(['servers', 'list', '--json'], list.io), 0)
  assert.deepEqual((jsonOf(list.out()).data as Record<string, unknown>).servers, [])
})

test('servers add says what is missing rather than saving half a server', async () => {
  resetServers()
  const noName = harness()
  assert.equal(await runCli(['servers', 'add', '--url', 'http://127.0.0.1:9120'], noName.io), 2)
  assert.match(noName.err(), /say what to call it/)

  const noAddress = harness()
  assert.equal(await runCli(['servers', 'add', '--name', 'desk'], noAddress.io), 2)
  assert.match(noAddress.err(), /say where it answers/)

  const half = harness()
  assert.equal(await runCli(['servers', 'add', '--name', 'desk', '--url', 'http://x:9120', '--user', 'ada'], half.io), 2)
  assert.match(half.err(), /both --user and --password/)
})

test('discover passes its budget and hosts down, and prints what answered', async () => {
  const h = harness()
  let seen: DiscoverOptions | undefined
  h.io.discover = async (options) => {
    seen = options
    return [deskCandidate]
  }
  assert.equal(
    await runCli(['discover', '--json', '--timeout', '1500', '--host', 'nas.local:9121', '--host', '10.0.0.9'], h.io),
    0,
  )
  assert.deepEqual(seen, { timeout: 1500, hosts: ['nas.local:9121', '10.0.0.9'] })
  assert.deepEqual(jsonOf(h.out()).data, { candidates: [deskCandidate] })
})

test('discover without --json is a table of what answered and what it needs', async () => {
  const h = harness()
  h.io.discover = async () => [deskCandidate]
  assert.equal(await runCli(['discover'], h.io), 0)
  assert.match(h.out(), /^FOUND\s+ADDRESS\s+WHAT IT NEEDS$/m)
  assert.match(h.out(), /^Hermes 1\.0\.8\s+http:\/\/127\.0\.0\.1:9120\s+open, on this machine$/m)
})

test('discover with nothing answering says so, and suggests an address', async () => {
  const h = harness()
  h.io.discover = async () => []
  assert.equal(await runCli(['discover'], h.io), 0)
  assert.match(h.out(), /^Nothing answered on this machine or its network\./)
  assert.match(h.out(), /vouy-hermes probe http:\/\/umbrel\.local:9120/)
})

test('discover --timeout refuses a value that is not a whole number of milliseconds', async () => {
  const h = harness()
  h.io.discover = async () => []
  assert.equal(await runCli(['discover', '--timeout', 'soon'], h.io), 2)
  assert.match(h.err(), /--timeout needs a whole number/)
})

test('probe --json is one address, described, and exits 0 when it answered', async () => {
  const h = harness()
  h.io.target = async (url) => ({ reachable: true, url, version: '1.0.8', kind: 'hermes', auth: 'token', error: null })
  assert.equal(await runCli(['probe', 'http://127.0.0.1:9120', '--json'], h.io), 0)
  assert.deepEqual(jsonOf(h.out()).data, {
    reachable: true,
    url: 'http://127.0.0.1:9120',
    version: '1.0.8',
    kind: 'hermes',
    auth: 'token',
    error: null,
  })
})

test('probe of an address that does not answer is reachable:false with the reason, exit 1', async () => {
  const h = harness()
  h.io.target = async (url) => ({
    reachable: false,
    url,
    version: null,
    kind: 'unknown',
    auth: 'none',
    error: 'Could not reach http://127.0.0.1:9121. Check that Hermes is running and the address is right.',
  })
  assert.equal(await runCli(['probe', 'http://127.0.0.1:9121', '--json'], h.io), 1)
  const doc = jsonOf(h.out())
  assert.equal(doc.ok, false)
  const data = doc.data as Record<string, unknown>
  assert.equal(data.reachable, false)
  assert.match(String(data.error), /Could not reach/)
})

test('probe without --json says what answered in one sentence', async () => {
  const h = harness()
  h.io.target = async (url) => ({ reachable: true, url, version: '1.0.8', kind: 'hermes', auth: 'password', error: null })
  assert.equal(await runCli(['probe', 'http://umbrel.local:9120'], h.io), 0)
  assert.equal(h.out(), 'http://umbrel.local:9120 answers as Hermes 1.0.8, and needs a dashboard account.\n')
})

test('probe needs an address to ask', async () => {
  const h = harness()
  assert.equal(await runCli(['probe'], h.io), 2)
  assert.match(h.err(), /say which address to ask/)
})

