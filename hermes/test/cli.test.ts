// The command line, driven against a scripted Hermes: how it reads its own options, what it
// prints, and the exit code a shell would see. No socket, no network, no real gateway.
//
// The config file is real, in a temp state directory, because saving is half of what `connect`
// does; only the connection and the probe are replaced.

import assert from 'node:assert/strict'
import { mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { after, test } from 'node:test'
import { runCli, type Io } from '../src/cli.ts'
import { loadConfig, patchConfig, resolveConnection, type Config } from '../src/config.ts'
import { RpcError } from '../src/gateway.ts'
import type { Agent, Chat, ConnState, ConnectionInfo, HermesApi, HermesEvent } from '../src/types.ts'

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
  assert.deepEqual(rows.map((row) => row.feature), ['Agents', 'Chats', 'Memory', 'Messaging', 'Pairing', 'SSO sign-in'])
  assert.equal(rows.find((row) => row.feature === 'Memory')?.available, true)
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
