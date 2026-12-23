// The settings page over a real HTTP server on a free port, with a scripted Hermes behind it.
//
// Nothing here binds anything but 127.0.0.1, and nothing here talks to a real gateway: the page's
// own endpoints are the subject, plus the document it renders for a browser.

import assert from 'node:assert/strict'
import { mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { after, test } from 'node:test'
import { loadConfig, patchConfig } from '../src/config.ts'
import { RpcError } from '../src/gateway.ts'
import { startSettings } from '../src/settings-page.ts'
import type { Agent, Chat, ConnState, ConnectionInfo, HermesApi, HermesEvent } from '../src/types.ts'

// A state directory of this test's own: saving the connection is one of the things being checked.
const state = mkdtempSync(join(tmpdir(), 'vouy-page-'))
process.env.VOUY_HERMES_STATE = state
for (const name of ['VOUY_HERMES_URL', 'VOUY_HERMES_TOKEN', 'VOUY_HERMES_USERNAME', 'VOUY_HERMES_PASSWORD', 'VOUY_HOME']) {
  delete process.env[name]
}
after(() => rmSync(state, { recursive: true, force: true }))

const TOKEN = 'secret-token-value'

type Answer = unknown | ((path: string, body?: unknown) => unknown)

class FakePage {
  readonly restCalls: { method: string; path: string; body?: unknown }[] = []
  readonly rpcCalls: string[] = []
  closedCount = 0

  connection: ConnectionInfo = { url: 'http://fake.local:9120', auth: 'token', version: '1.0.8', sameMachine: false }
  agentRows: Agent[] = [
    { name: 'default', isDefault: true, model: 'model-a', skillCount: 2 },
    {
      name: '<img src=x onerror=alert(1)>',
      model: 'model-b',
      lastChat: { id: 's1', profile: 'default', title: 'Release notes', source: 'local', startedAt: 1_700_000_000, messageCount: 4, running: false },
    },
  ]
  chatRows: Chat[] = [
    { id: 's1', profile: 'default', title: 'Release notes', source: 'local', startedAt: 1_700_000_000, messageCount: 2, running: false },
  ]
  messages = [
    { role: 'user', content: 'What changed in the last release?' },
    { role: 'assistant', content: [{ type: 'text', text: 'Three things, none of them on time.' }] },
  ]

  private readonly rpcAnswers = new Map<string, unknown>()
  private readonly restAnswers = new Map<string, Answer>()

  rpc(method: string): Promise<unknown> {
    this.rpcCalls.push(method)
    if (!this.rpcAnswers.has(method)) return Promise.reject(new RpcError(-32601, `no such method: ${method}`))
    return Promise.resolve(this.rpcAnswers.get(method))
  }

  rest(method: string, path: string, body?: unknown): Promise<unknown> {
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
    return Promise.resolve(this.agentRows)
  }

  chats(profile?: string, limit?: number): Promise<Chat[]> {
    return Promise.resolve(this.chatRows.filter((chat) => !profile || chat.profile === profile).slice(0, limit ?? 20))
  }

  history(): Promise<{ messages: unknown[] }> {
    return Promise.resolve({ messages: this.messages })
  }

  on(_handler: (event: HermesEvent) => void): () => void {
    return () => undefined
  }

  onStatus(handler: (state: ConnState) => void): () => void {
    handler('ready')
    return () => undefined
  }

  close(): void {
    this.closedCount++
  }

  api(): HermesApi {
    return this as unknown as HermesApi
  }
}

/** A page and a Hermes with the routes memory, messaging and pairing use, scripted. */
function wired(fake = new FakePage()): FakePage {
  return fake
    .route('GET', '/api/learning/graph', {
      nodes: [
        { id: 'memory:memory:1:aa', kind: 'memory', label: 'Prefers short answers' },
        { id: 'memory:profile:2:bb', kind: 'memory', label: 'Lives in Bristol' },
      ],
      memory: [
        { title: 'Prefers short answers', body: 'Prefers short answers, no emoji.', source: 'memory', timestamp: 1_700_000_000 },
        { title: 'Lives in Bristol', body: '<script>alert("x")</script>', source: 'profile', timestamp: 1_700_000_100 },
      ],
    })
    .route('PUT', '/api/learning/node', { ok: true })
    .route('DELETE', '/api/learning/node', { ok: true })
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
        { id: 'matrix', name: 'Matrix', enabled: false, configured: false, gateway_running: true, env_vars: [] },
      ],
    })
    .route('PUT', '/api/messaging/platforms/telegram', { platform: 'telegram', hot_served: true })
    .route('GET', '/api/pairing', {
      approved: [{ platform: 'telegram', user_id: '42', user_name: 'Ada', approved_at: 1_700_000_000 }],
      pending: [{ platform: 'telegram', user_id: '77', user_name: 'Grace', request_id: 'req-7', age_minutes: 4 }],
    })
    .route('POST', '/api/pairing/approve', { ok: true })
    .route('POST', '/api/pairing/revoke', { ok: true })
    .route('POST', '/api/messaging/telegram/onboarding/start', { pairing_id: 'pair-1', deep_link: 'https://t.me/vouybot?start=abc' })
    .route('GET', '/api/messaging/telegram/onboarding/pair-1', { status: 'ready', owner_user_id: '42', bot_username: 'vouybot' })
    .route('DELETE', '/api/messaging/telegram/onboarding/pair-1', { ok: true })
    .route('POST', '/api/messaging/telegram/onboarding/pair-1/apply', { restart_started: true })
}

const REPORT = {
  url: 'http://fake.local:9120',
  version: '1.0.8',
  authRequired: true,
  authProviders: ['session-token'],
  needed: 'token' as const,
  gatewayRunning: true,
  components: [{ name: 'gateway', ok: true }],
  healthy: true,
}

type Ctx = { url: string; fake: FakePage }

async function withPage(run: (ctx: Ctx) => Promise<void>, options: { fake?: FakePage; connectError?: Error } = {}): Promise<void> {
  const fake = options.fake ?? wired()
  const server = await startSettings({
    port: 0,
    connect: () => (options.connectError ? Promise.reject(options.connectError) : Promise.resolve(fake.api())),
    probe: () => Promise.resolve(REPORT),
    loadConfig,
    patchConfig,
  })
  try {
    await run({ url: server.url, fake })
  } finally {
    await server.close()
  }
}

async function get(url: string): Promise<{ status: number; type: string | null; text: string }> {
  const response = await fetch(url)
  return { status: response.status, type: response.headers.get('content-type'), text: await response.text() }
}

async function json(url: string): Promise<Record<string, unknown>> {
  const answer = await get(url)
  assert.equal(answer.status, 200, answer.text)
  const parsed: unknown = JSON.parse(answer.text)
  assert.ok(parsed && typeof parsed === 'object')
  return parsed as Record<string, unknown>
}

async function post(url: string, body: unknown, type = 'application/json'): Promise<{ status: number; doc: Record<string, unknown> }> {
  const response = await fetch(url, {
    method: 'POST',
    headers: { 'content-type': type },
    body: typeof body === 'string' ? body : JSON.stringify(body),
  })
  const text = await response.text()
  return { status: response.status, doc: JSON.parse(text) as Record<string, unknown> }
}

function configured(): void {
  patchConfig({ url: 'http://fake.local:9120', auth: { mode: 'token', token: TOKEN }, agent: 'default' })
}

// ── The document ────────────────────────────────────────────────────────────

test('the page shows the connection, the agents and the memory, and never the token', async () => {
  configured()
  await withPage(async ({ url }) => {
    const page = await get(url)
    assert.equal(page.status, 200)
    assert.match(String(page.type), /text\/html/)
    const html = page.text

    // The four sections the page is for, with the data from Hermes inside them.
    for (const heading of ['Connection', 'Agents', 'Chats', 'Memory', 'Messaging']) {
      assert.ok(html.includes(`<h2>${heading}</h2>`), `no ${heading} section`)
    }
    assert.ok(html.includes('http://fake.local:9120'), 'the address is missing')
    assert.ok(html.includes('model-a'), 'the agent model is missing')
    assert.ok(html.includes('Prefers short answers'), 'the memory entry is missing')
    assert.ok(html.includes('Release notes'), 'the chats are missing')
    assert.ok(html.includes('Three things, none of them on time.'), 'the transcript is missing')
    assert.ok(html.includes('local tool for this machine'), 'the page does not say what it is')
    assert.ok(html.includes('a token is saved'), 'the token should be reported as saved')

    // The credential is in the config file and nowhere in the document.
    assert.ok(!html.includes(TOKEN), 'the token was rendered into the page')
  })
})

test('the page escapes everything that came from Hermes', async () => {
  configured()
  await withPage(async ({ url }) => {
    const html = (await get(url)).text
    assert.ok(html.includes('&lt;img src=x onerror=alert(1)&gt;'), 'the agent name was not escaped')
    assert.ok(!html.includes('<img src=x'), 'a raw tag from an agent name reached the page')
    assert.ok(!html.includes('<script>alert("x")</script>'), 'a raw tag from memory reached the page')
  })
})

test('the page still renders, with the reason, when the connection fails', async () => {
  configured()
  await withPage(
    async ({ url }) => {
      const page = await get(url)
      assert.equal(page.status, 200)
      assert.ok(page.text.includes('Connection'))
      assert.ok(page.text.includes('Could not reach http://fake.local:9120'), 'the reason is missing')
      assert.ok(page.text.includes('Memory'), 'the memory section disappeared with the connection')
    },
    { connectError: new Error('Could not reach http://fake.local:9120. Check that Hermes is running.') },
  )
})

// ── The endpoints ───────────────────────────────────────────────────────────

test('GET /api/connection reports the saved way in without the credential', async () => {
  configured()
  await withPage(async ({ url }) => {
    const answer = await json(`${url}api/connection`)
    assert.equal(answer.ok, true)
    const data = answer.data as Record<string, unknown>
    assert.equal(data.address, 'http://fake.local:9120')
    assert.equal(data.auth, 'token')
    assert.equal((data.saved as Record<string, unknown>).tokenSaved, true)
    assert.ok(!JSON.stringify(answer).includes(TOKEN))
  })
})

test('the roster, the chats and one transcript come back as JSON', async () => {
  configured()
  await withPage(async ({ url }) => {
    const agents = await json(`${url}api/agents`)
    assert.equal((agents.data as { agents: unknown[] }).agents.length, 2)

    const chats = await json(`${url}api/chats?agent=default`)
    assert.equal((chats.data as { chats: unknown[] }).chats.length, 1)

    const chat = await json(`${url}api/chat?agent=default&id=s1`)
    const messages = (chat.data as { messages: { role: string; text: string }[] }).messages
    assert.deepEqual(messages.map((message) => message.role), ['user', 'assistant'])
    assert.match(messages[1].text, /none of them on time/)
  })
})

test('memory can be read, edited and forgotten through the page', async () => {
  configured()
  await withPage(async ({ url, fake }) => {
    const listed = await json(`${url}api/memory?agent=default`)
    const entries = (listed.data as { entries: { id: string }[] }).entries
    assert.equal(entries.length, 2)

    const edited = await post(`${url}api/memory/edit`, { agent: 'default', id: entries[0].id, text: 'Says what it means' })
    assert.equal(edited.doc.ok, true)
    const put = fake.restCalls.find((call) => call.method === 'PUT')
    assert.deepEqual(put?.body, { id: entries[0].id, content: 'Says what it means' })

    const forgotten = await post(`${url}api/memory/forget`, { agent: 'default', id: entries[1].id })
    assert.equal(forgotten.doc.ok, true)
    assert.ok(fake.restCalls.some((call) => call.method === 'DELETE'))
  })
})

test('memory without an agent is a readable refusal, not a crash', async () => {
  configured()
  await withPage(async ({ url }) => {
    const answer = await get(`${url}api/memory`)
    assert.equal(answer.status, 400)
    const doc = JSON.parse(answer.text) as { ok: boolean; error: string }
    assert.equal(doc.ok, false)
    assert.match(doc.error, /Name the agent/)
  })
})

test('messaging lists platforms and who may talk, and takes an enable and an approval', async () => {
  configured()
  await withPage(async ({ url, fake }) => {
    const listed = await json(`${url}api/messaging?platform=telegram`)
    const data = listed.data as Record<string, unknown>
    assert.equal((data.platforms as unknown[]).length, 2)
    const senders = (data.selected as { senders: { approved: unknown[]; pending: unknown[] } }).senders
    assert.equal(senders.approved.length, 1)
    assert.equal(senders.pending.length, 1)

    const enabled = await post(`${url}api/messaging/enable`, { platform: 'telegram', enabled: 'true' })
    assert.equal(enabled.doc.ok, true)
    assert.deepEqual(fake.restCalls.find((call) => call.method === 'PUT')?.body, { enabled: true })

    const allowed = await post(`${url}api/messaging/sender`, { platform: 'telegram', action: 'allow', id: '77', requestId: 'req-7' })
    assert.equal(allowed.doc.ok, true)
    assert.ok(fake.restCalls.some((call) => call.method === 'POST' && call.path === '/api/pairing/approve'))
  })
})

test('a pairing starts on the page, is followed, and can be stopped', async () => {
  configured()
  await withPage(async ({ url }) => {
    const started = await post(`${url}api/messaging/pair`, { platform: 'telegram' })
    assert.equal(started.doc.ok, true, JSON.stringify(started.doc))
    const pairing = (started.doc.data as { pairing: Record<string, unknown> }).pairing
    assert.equal(pairing.handle, 'pair-1')
    assert.match(String((pairing.step as { link: string }).link), /t\.me/)

    const followed = await json(`${url}api/messaging/pairing?platform=telegram`)
    const status = ((followed.data as { pairing: Record<string, unknown> }).pairing.status) as Record<string, unknown>
    assert.equal(status.state, 'connected')

    const stopped = await post(`${url}api/messaging/cancel`, { platform: 'telegram' })
    assert.equal(stopped.doc.ok, true)
    const after = await json(`${url}api/messaging/pairing?platform=telegram`)
    assert.equal((after.data as { pairing: unknown }).pairing, null)
  })
})

test('the connection form tests before it saves, and never echoes the secret', async () => {
  patchConfig({ url: undefined, auth: undefined, agent: 'default' })
  await withPage(async ({ url }) => {
    const tested = await post(`${url}api/connection/test`, { url: 'http://fake.local:9120', token: TOKEN })
    assert.equal(tested.doc.ok, true)
    const data = tested.doc.data as Record<string, unknown>
    assert.equal(data.reachable, true)
    assert.match(String(data.summary), /answers as Hermes 1\.0\.8/)
    assert.ok(!JSON.stringify(tested.doc).includes(TOKEN))

    const saved = await post(`${url}api/connection`, { url: 'http://fake.local:9120', token: TOKEN })
    assert.equal(saved.doc.ok, true)
    assert.ok(!JSON.stringify(saved.doc).includes(TOKEN))

    const config = loadConfig()
    assert.equal(config.url, 'http://fake.local:9120')
    assert.deepEqual(config.auth, { mode: 'token', token: TOKEN })
  })
})

test('saving a local connection keeps no credential and no address', async () => {
  patchConfig({ url: 'http://old.local:9120', auth: { mode: 'token', token: TOKEN }, agent: 'default' })
  await withPage(async ({ url }) => {
    const saved = await post(`${url}api/connection`, { url: 'http://local.local:9120', local: 'true' })
    assert.equal(saved.doc.ok, true)
    const config = loadConfig()
    assert.equal(config.url, undefined)
    assert.deepEqual(config.auth, { mode: 'local' })
  })
})

// ── How it behaves when it is asked something odd ───────────────────────────

test('a request without JSON is refused, so another site cannot drive the page', async () => {
  configured()
  await withPage(async ({ url }) => {
    const answer = await post(`${url}api/messaging/enable`, 'platform=telegram&enabled=true', 'text/plain')
    assert.equal(answer.status, 400)
    assert.equal(answer.doc.ok, false)
  })
})

test('an unknown path is 404 and a wrong method is 405, both as JSON', async () => {
  configured()
  await withPage(async ({ url }) => {
    const missing = await get(`${url}api/nonsense`)
    assert.equal(missing.status, 404)
    assert.equal((JSON.parse(missing.text) as { ok: boolean }).ok, false)

    const wrong = await post(`${url}api/agents`, {})
    assert.equal(wrong.status, 405)
    assert.equal(wrong.doc.ok, false)
  })
})

test('the page answers on loopback only and says where it is', async () => {
  configured()
  const server = await startSettings({ port: 0, connect: () => Promise.resolve(wired().api()) })
  try {
    assert.match(server.url, /^http:\/\/127\.0\.0\.1:\d+\/$/)
    assert.ok(server.port > 0)
    assert.equal((await get(server.url)).status, 200)
  } finally {
    await server.close()
  }
})
