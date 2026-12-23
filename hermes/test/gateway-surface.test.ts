// The wider gateway surface: the stored chat list and its paging, the client announce, attachment
// and mutation wrappers, and the REST refusals that have to keep their reason instead of becoming
// a credential error. Everything runs against the in-process fake; no test touches a real gateway.

import assert from 'node:assert/strict'
import { EventEmitter } from 'node:events'
import { mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { PassThrough } from 'node:stream'
import { after, test } from 'node:test'
import { connect, ConnectError } from '../src/connect.ts'
import { effectivePricePerMtok } from '../src/gateway.ts'
import { priceLabel } from '../src/profiles.ts'
import { openTicketMinter } from '../src/tickets.ts'
import { startFakeGateway, type FakeGateway, type FakeOptions } from './fake-gateway.ts'

// No test may read the real home or pick up a real Hermes from the shell.
const state = mkdtempSync(join(tmpdir(), 'vouy-hermes-surface-'))
process.env.VOUY_HERMES_STATE = state
for (const name of ['VOUY_HERMES_URL', 'VOUY_HERMES_TOKEN', 'VOUY_HERMES_USERNAME', 'VOUY_HERMES_PASSWORD', 'VOUY_HOME']) {
  delete process.env[name]
}
after(() => rmSync(state, { recursive: true, force: true }))

const TOKEN = 'surface-secret'
const CURSOR_CAPABILITY = 'session-list-cursor-v1'

async function waitFor(check: () => boolean, what: string, ms = 5_000): Promise<void> {
  const deadline = Date.now() + ms
  while (Date.now() < deadline) {
    if (check()) return
    await new Promise((resolve) => setTimeout(resolve, 10))
  }
  throw new Error(`timed out waiting for ${what}`)
}

async function withFake(options: FakeOptions, run: (fake: FakeGateway) => Promise<void>): Promise<void> {
  const fake = await startFakeGateway(options)
  try {
    await run(fake)
  } finally {
    await fake.close()
  }
}

/** A token-mode client against the fake, closed on the way out. */
async function withApi(
  options: FakeOptions,
  run: (api: Awaited<ReturnType<typeof connect>>, fake: FakeGateway) => Promise<void>,
): Promise<void> {
  await withFake(options, async (fake) => {
    const api = await connect({ url: fake.url, auth: { mode: 'token', token: TOKEN } })
    try {
      await run(api, fake)
    } finally {
      api.close()
    }
  })
}

/** Seven stored chats, newest first, so a page boundary is visible. */
function storedChats(): Record<string, unknown>[] {
  return Array.from({ length: 7 }, (_, index) => ({
    id: `s-${index + 1}`,
    title: `Chat ${index + 1}`,
    started_at: 1_700_000_000 - index,
    last_active: 1_700_000_000 - index,
    message_count: 3,
    source: 'local',
    messages: [
      { role: 'user', content: `question ${index + 1}` },
      { role: 'assistant', content: `answer ${index + 1}` },
    ],
  }))
}

test('the chat list reads the store and pages through it', async () => {
  await withApi({ token: TOKEN, capabilities: [CURSOR_CAPABILITY], sessions: storedChats() }, async (api, fake) => {
    const first = await api.chatPage({ limit: 3 })
    assert.equal(first.scope, 'stored')
    assert.deepEqual(
      first.chats.map((chat) => chat.id),
      ['s-1', 's-2', 's-3'],
    )
    assert.equal(first.chats[0].messageCount, 3)
    assert.ok(first.nextCursor, 'a full page with rows behind it carries a cursor')

    const asked = fake.calls.filter((call) => call.method === 'session.list')
    assert.equal(asked[0].params.scope, 'stored')
    assert.equal(asked[0].params.cursor, undefined)

    const second = await api.chatPage({ limit: 3, cursor: first.nextCursor })
    assert.deepEqual(
      second.chats.map((chat) => chat.id),
      ['s-4', 's-5', 's-6'],
    )
    assert.ok(second.nextCursor)

    // No limit: every row the store has, and no cursor left over.
    const all = await api.chatPage()
    assert.equal(all.chats.length, 7)
    assert.equal(all.nextCursor, undefined)
    // Sorted newest first even though the store's order is its own business.
    assert.deepEqual(
      all.chats.map((chat) => chat.id),
      ['s-1', 's-2', 's-3', 's-4', 's-5', 's-6', 's-7'],
    )
    // `chats()` is the same list, so the old callers get stored chats too.
    assert.equal((await api.chats()).length, 7)
  })
})

test('a limit the gateway would refuse is trimmed before it is sent', async () => {
  await withApi({ token: TOKEN, capabilities: [CURSOR_CAPABILITY], sessions: storedChats() }, async (api, fake) => {
    // Hermes answers `limit` above 200 with invalid_params, so the client never asks for more.
    const page = await api.chatPage({ limit: 500 })
    assert.equal(fake.calls.find((call) => call.method === 'session.list')?.params.limit, 200)
    assert.equal(page.chats.length, 7)
  })
})

test('the capability check is asked once, and a stored row opens its transcript', async () => {
  await withApi({ token: TOKEN, capabilities: [CURSOR_CAPABILITY], sessions: storedChats() }, async (api, fake) => {
    const page = await api.chatPage({ limit: 2 })
    assert.equal(page.chats.length, 2)
    // A click on an old chat: the id came from the store, not from anything this process resumed.
    const history = await api.history(page.chats[0].id)
    assert.equal(history.messages?.length, 2)
    await api.chatPage({ limit: 2 })
    assert.equal(
      fake.calls.filter((call) => call.method === 'runtime.describe').length,
      1,
      'the capability list is memoised for the connection',
    )
  })
})

test('without the cursor capability the list falls back and sends no scope or cursor', async () => {
  // No `capabilities`: the pre-1.0.8 gateway, which answers an unknown parameter with 4001.
  await withApi({ token: TOKEN, sessions: storedChats() }, async (api, fake) => {
    const page = await api.chatPage({ limit: 2 })
    assert.equal(page.chats.length, 2)
    assert.equal(page.scope, 'live', 'the old call answers live sessions, and the answer says so')
    assert.equal(page.nextCursor, undefined)

    const asked = fake.calls.filter((call) => call.method === 'session.list')
    assert.ok(asked.length > 0)
    for (const call of asked) {
      assert.equal(call.params.scope, undefined)
      assert.equal(call.params.cursor, undefined)
      assert.equal(call.params.limit, 2)
    }
  })
})

test('a 403 profile mismatch keeps its reason and is not retried as a sign-in', async () => {
  await withApi(
    {
      token: TOKEN,
      faults: [{ path: '/api/sessions/search', status: 403, body: { detail: 'profile_scope_mismatch' } }],
    },
    async (api, fake) => {
      await assert.rejects(api.searchSessions('tea', { profile: 'work' }), (error: unknown) => {
        assert.ok(error instanceof ConnectError, 'the refusal is a ConnectError, not a bare Error')
        assert.equal(error.code, 'scope')
        assert.equal(error.status, 403)
        assert.equal(error.detail, 'profile_scope_mismatch')
        assert.match(error.message, /another profile/)
        return true
      })
      assert.equal(fake.requests.filter((request) => request.path === '/api/sessions/search').length, 1)
    },
  )
})

test('another 403 is a plain refusal, and a 409 stays distinguishable from both', async () => {
  await withApi(
    {
      token: TOKEN,
      faults: [
        { path: '/api/fs/read-data-url', status: 403, body: { detail: 'outside the read boundary' } },
        { path: '/api/analytics/usage', status: 409, body: { reason: 'stale_revision' } },
      ],
    },
    async (api) => {
      await assert.rejects(api.readDataUrl('/etc/shadow'), (error: unknown) => {
        assert.ok(error instanceof ConnectError)
        assert.equal(error.code, 'forbidden')
        assert.equal(error.detail, 'outside the read boundary')
        return true
      })
      await assert.rejects(api.spend(7), (error: unknown) => {
        assert.ok(error instanceof ConnectError)
        assert.equal(error.code, 'conflict')
        assert.equal(error.detail, 'stale_revision')
        return true
      })
    },
  )
})

test('a 401 is retried once with a fresh sign-in, then answers', async () => {
  await withFake(
    {
      username: 'owner',
      password: 'let-me-in',
      faults: [{ path: '/api/analytics/usage', status: 401, body: { detail: 'token expired' } }],
    },
    async (fake) => {
      const api = await connect({ url: fake.url, auth: { mode: 'password', username: 'owner', password: 'let-me-in' } })
      try {
        const usage = await api.spend(7)
        assert.equal(usage.days, 7)
        // Once at the dial, once more after the 401: the retry signs in again rather than giving up.
        assert.equal(fake.logins(), 2)
        assert.equal(fake.requests.filter((request) => request.path === '/api/analytics/usage').length, 2)
      } finally {
        api.close()
      }
    },
  )
})

test('an image is attached over the socket, and the prompt goes after it', async () => {
  await withApi({ token: TOKEN }, async (api, fake) => {
    const chat = await api.newChat({})
    const attached = await api.attachImage(chat.id, {
      dataBase64: 'aGVsbG8=',
      mime: 'image/png',
      filename: 'shot.png',
    })
    assert.equal(attached.attached, true)
    assert.equal(attached.path, '/tmp/hermes/uploads/shot.png')
    assert.equal(attached.count, 1)

    const call = fake.calls.find((candidate) => candidate.method === 'image.attach_bytes')
    assert.deepEqual(call?.params, {
      session_id: chat.id,
      content_base64: 'aGVsbG8=',
      ext: 'png',
      filename: 'shot.png',
    })

    await api.submit({ sessionId: chat.id, text: 'what is this?' })
    const order = fake.calls.map((candidate) => candidate.method)
    assert.ok(
      order.indexOf('image.attach_bytes') < order.indexOf('prompt.submit'),
      'the attachment is queued before the turn that carries it',
    )
  })
})

test('files, PDFs and media each go to their own gateway method', async () => {
  await withApi({ token: TOKEN }, async (api, fake) => {
    await api.attachFile('s-1', { path: '/tmp/hermes/notes.md', name: 'notes.md' })
    await api.attachPdf('s-1', { dataBase64: 'JVBERi0=', filename: 'paper.pdf' })
    await api.attachMedia('s-1', { dataBase64: 'AAAA', mime: 'audio/mpeg' })

    assert.deepEqual(fake.calls.find((call) => call.method === 'file.attach')?.params, {
      session_id: 's-1',
      path: '/tmp/hermes/notes.md',
      name: 'notes.md',
    })
    assert.deepEqual(fake.calls.find((call) => call.method === 'pdf.attach')?.params, {
      session_id: 's-1',
      content_base64: 'JVBERi0=',
      filename: 'paper.pdf',
    })
    assert.deepEqual(fake.calls.find((call) => call.method === 'media.attach_bytes')?.params, {
      session_id: 's-1',
      content_base64: 'AAAA',
      ext: 'mpeg',
    })
  })
})

test('a rename is fenced on the stored revision and retried once after a lost race', async () => {
  await withApi(
    { token: TOKEN, sessions: storedChats().slice(0, 1) },
    async (api, fake) => {
      // The revision the caller saw is stale: the first attempt loses, the re-read wins.
      const result = await api.mutateSession('s-1', 'rename', { title: 'Renamed' }, { expectedRevision: 99 })
      assert.equal(result.ok, true)
      assert.equal(result.revision, 2)
      const sent = fake.calls.filter((call) => call.method === 'session.mutate')
      assert.equal(sent.length, 2)
      assert.equal(sent[0].params.expected_revision, 99)
      assert.equal(sent[1].params.expected_revision, 1, 'the retry uses the revision REST just reported')
      assert.equal(sent[1].params.operation, 'rename')
      assert.deepEqual(sent[1].params.payload, { title: 'Renamed' })
      assert.equal(typeof sent[1].params.request_id, 'string')
    },
  )
})

test('two lost races in a row fail as one clear line, not a raw 4001', async () => {
  await withApi({ token: TOKEN, sessions: storedChats().slice(0, 1), mutateConflicts: 2 }, async (api, fake) => {
    await assert.rejects(api.mutateSession('s-1', 'rename', { title: 'Again' }), (error: unknown) => {
      assert.ok(error instanceof ConnectError)
      assert.equal(error.code, 'conflict')
      assert.match(error.message, /changed elsewhere/)
      return true
    })
    assert.equal(fake.calls.filter((call) => call.method === 'session.mutate').length, 2)
    // One read before the first attempt, one after the conflict: no third read, no third try.
    assert.equal(fake.requests.filter((request) => request.path === '/api/sessions/s-1').length, 2)
  })
})

test('pruning is refused before it reaches the gateway', async () => {
  await withApi({ token: TOKEN, sessions: storedChats().slice(0, 1) }, async (api, fake) => {
    await assert.rejects(
      api.mutateSession('s-1', 'prune' as never),
      (error: unknown) => {
        assert.ok(error instanceof ConnectError)
        assert.equal(error.code, 'unsupported')
        return true
      },
    )
    assert.equal(fake.calls.filter((call) => call.method === 'session.mutate').length, 0)
  })
})

test('search sends the query and the limit, and answers the rows', async () => {
  await withApi({ token: TOKEN, sessions: storedChats() }, async (api, fake) => {
    const rows = await api.searchSessions('chat', { limit: 2 })
    assert.equal(rows.length, 2)
    assert.deepEqual(
      rows.map((row) => row.sessionId),
      ['s-1', 's-2'],
    )
    assert.equal(rows[0].title, 'Chat 1')
    assert.equal(rows[0].messageCount, 3)
    assert.equal(rows[0].archived, false)

    const request = fake.requests.find((candidate) => candidate.path === '/api/sessions/search')
    const query = new URLSearchParams(request?.search ?? '')
    assert.equal(query.get('q'), 'chat')
    assert.equal(query.get('limit'), '2')
  })
})

test('stats, context and the rest answer what the gateway sends', async () => {
  await withApi({ token: TOKEN }, async (api) => {
    const stats = await api.stats('s-1')
    assert.equal(stats.total_tokens, 1_540)
    const breakdown = await api.contextBreakdown('s-1')
    assert.equal((breakdown.categories as unknown[]).length, 2)
    const info = await api.sessionInfo('s-1')
    assert.equal(info.model, 'hermes-4')
    assert.equal(info.context_length, 200_000)
    const exported = await api.exportSession('s-1')
    assert.equal(exported.filename, 'chat.md')
    const replayed = await api.eventsSince('s-1', 12)
    assert.equal(replayed.latest_seq, 0)
    const dataUrl = await api.readDataUrl('/tmp/hermes/shot.png')
    assert.match(dataUrl, /^data:application\/octet-stream;base64,/)
  })
})

test('the command list comes from the gateway, and the built-ins stand behind it', async () => {
  await withApi({ token: TOKEN }, async (api) => {
    const listed = await api.commands()
    assert.deepEqual(
      listed.map((command) => command.name),
      ['help', 'model'],
    )
    const sent = await api.dispatchCommand('s-1', '/model hermes-4')
    assert.equal(sent.name, 'model')
    assert.equal(sent.arg, 'hermes-4')
  })
  await withApi({ token: TOKEN, unknownMethods: ['commands.catalog'] }, async (api) => {
    const listed = await api.commands()
    const names = listed.map((command) => command.name)
    assert.ok(names.includes('help'))
    assert.ok(names.includes('status'))
    assert.equal(names.length, 14)
  })
})

test('the inbox is read as items, and marking read loops over the ids', async () => {
  await withApi(
    {
      token: TOKEN,
      inbox: [
        { session_id: 'cron-1', job_name: 'Morning digest', preview: 'Yesterday', unread: true, delivered_at: 1_700_000_000 },
        { session_id: 'cron-2', job_name: 'Weekly review', preview: 'Last week', unread: false, delivered_at: 1_699_000_000 },
      ],
    },
    async (api, fake) => {
      const inbox = await api.inbox()
      assert.equal(inbox.unreadCount, 1)
      assert.deepEqual(
        inbox.items.map((item) => item.jobName),
        ['Morning digest', 'Weekly review'],
      )
      assert.equal(inbox.items[0].unread, true)
      const marked = await api.inboxRead(['cron-1', 'cron-2'])
      assert.deepEqual(marked, { read: 2 })
      assert.equal(fake.calls.filter((call) => call.method === 'inbox.read').length, 2)
    },
  )
})

test('a method this gateway does not have becomes a ConnectError naming it', async () => {
  await withApi({ token: TOKEN, unknownMethods: ['session.info'] }, async (api) => {
    await assert.rejects(api.sessionInfo('s-1'), (error: unknown) => {
      assert.ok(error instanceof ConnectError)
      assert.equal(error.code, 'unsupported')
      assert.match(error.message, /session\.info/)
      return true
    })
  })
})

test('a ticket the host refuses for a profile becomes a scope error naming it', async () => {
  await withFake({ ticketAuth: true }, async (fake) => {
    const api = await connect({
      url: fake.url,
      // Local mode with a minter: the socket and REST both go through it.
      auth: { mode: 'local' },
      minter: async () => ({
        origin: fake.url,
        profileId: null,
        mint: async (_purpose?: string, profile?: string) => {
          if (profile) throw new Error('no such profile on this host (unknown_profile)')
          return 'home-ticket'
        },
        close: () => {},
      }),
    })
    try {
      await assert.rejects(api.searchSessions('tea', { profile: 'work' }), (error: unknown) => {
        assert.ok(error instanceof ConnectError)
        assert.equal(error.code, 'scope')
        assert.match(error.message, /profile work/)
        assert.match(error.message, /unknown_profile/)
        return true
      })
      // The call never left: the refusal happened while minting the ticket for it.
      assert.equal(fake.requests.filter((request) => request.path === '/api/sessions/search').length, 0)
    } finally {
      api.close()
    }
  })
})

test('the client announces itself after the socket opens', async () => {
  await withApi({ token: TOKEN }, async (_api, fake) => {
    await waitFor(() => fake.calls.some((call) => call.method === 'client.capabilities'), 'the announce')
    const announce = fake.calls.find((call) => call.method === 'client.capabilities')
    assert.deepEqual(announce?.params, {
      server_requests: true,
      desktop_local: true,
      client: { name: 'vouy-hermes', version: '0.1.0', kind: 'desktop' },
    })
  })
})

test('a gateway that has never heard of the announce still connects and answers', async () => {
  await withApi({ token: TOKEN, unknownMethods: ['client.capabilities'] }, async (api, fake) => {
    const agents = await api.agents()
    assert.equal(agents.length, 2)
    // The announce was attempted and refused; the connection is unaffected.
    await waitFor(() => fake.calls.some((call) => call.method === 'client.capabilities'), 'the announce')
    assert.equal((await api.chats()).length, 0)
  })
})

// ── The ticket carries its profile ──────────────────────────────────────────

class FakeChild extends EventEmitter {
  stdin = new PassThrough()
  stdout = new PassThrough()
  stderr = new PassThrough()
  written: string[] = []
  constructor() {
    super()
    this.stdin.setEncoding('utf8')
    this.stdin.on('data', (chunk: string) => {
      for (const line of chunk.split('\n').filter(Boolean)) this.written.push(line)
    })
  }
  unref() {}
  kill() {
    // The real child exits; the fake has nothing to stop.
  }
  say(frame: unknown) {
    this.stdout.write(`${JSON.stringify(frame)}\n`)
  }
}

test('a profile-scoped ticket carries the profile in the request line', async () => {
  const child = new FakeChild()
  const pending = openTicketMinter({ spawn: (() => child) as never })
  child.say({
    type: 'hello',
    protocol: 1,
    endpoint: { api_origin: 'http://127.0.0.1:9120', profile_id: '/opt/data' },
  })
  const minter = await pending
  const scoped = minter.mint('native-http', 'work')
  const plain = minter.mint('native-http')
  const lines = child.written.map((line) => JSON.parse(line))
  assert.deepEqual(lines, [
    { id: 1, purpose: 'native-http', profile: 'work' },
    // No profile means no field at all: a minter that did not ask for one must not be told `null`.
    { id: 2, purpose: 'native-http' },
  ])
  child.say({ id: 1, ok: true, ticket: 'scoped-ticket' })
  child.say({ id: 2, ok: true, ticket: 'home-ticket' })
  assert.equal(await scoped, 'scoped-ticket')
  assert.equal(await plain, 'home-ticket')
  minter.close()
})


// ── Money: measured spend, honest labels, live cost ─────────────────────────

test('analyticsModels reads the per-model route, and prices only what was measured', async () => {
  await withApi({ token: TOKEN }, async (api, fake) => {
    const rows = await api.analyticsModels(7, 'work')
    assert.equal(rows.length, 2)
    const [first, second] = rows
    assert.equal(first.model, 'hermes-4')
    assert.equal(first.provider, 'nous')
    assert.equal(first.inputTokens, 7_523_432)
    assert.equal(first.outputTokens, 1_989_124)
    assert.equal(first.cacheReadTokens, 242_028_160)
    assert.equal(first.costUsd, 4.15)
    assert.equal(first.billed, false, 'no provider bill was recorded, so this is an estimate')
    assert.equal(first.sessions, 12)
    assert.equal(first.toolCalls, 51)
    assert.equal(first.lastUsedAt, 1_766_000_000)

    // Cost over every token counted, which is the blend this spend actually got.
    const rate = effectivePricePerMtok(first)
    assert.equal(rate, (4.15 / 251_540_716) * 1_000_000)
    assert.ok(rate !== null && rate > 0)

    assert.equal(second.model, 'unpriced-model')
    assert.equal(effectivePricePerMtok(second), null, 'a row with no tokens has no rate to measure')

    const asked = fake.requests.find((request) => request.path === '/api/analytics/models')
    assert.equal(asked?.search, '?days=7&profile=work')
  })
})

test('a provider bill wins over the estimate, and a route without models answers an empty list', async () => {
  const modelSpend = [
    { model: 'billed-model', input_tokens: 1_000_000, output_tokens: 0, cache_read_tokens: 0, estimated_cost: 9, actual_cost: 2.5 },
    { provider: 'acme', input_tokens: 5, output_tokens: 5 },
  ]
  await withApi({ token: TOKEN, modelSpend }, async (api) => {
    const rows = await api.analyticsModels(1)
    assert.equal(rows[0].costUsd, 2.5)
    assert.equal(rows[0].billed, true)
    assert.equal(effectivePricePerMtok(rows[0]), 2.5)
    // A row with no model name is not a model: it is dropped rather than shown as an empty row.
    assert.deepEqual(
      rows.map((row) => row.model),
      ['billed-model'],
    )
  })

  await withApi({ token: TOKEN, modelSpend: [] }, async (api) => {
    assert.deepEqual(await api.analyticsModels(1), [])
  })

  await withApi({ token: TOKEN, faults: [{ path: '/api/analytics/models', status: 404 }] }, async (api) => {
    await assert.rejects(() => api.analyticsModels(7), /404/)
  })
})

test('a price label is a list price, or a measured rate, or nothing at all', () => {
  assert.equal(
    priceLabel({ list: { free: false, input: '$0.30', output: '$1.20' } }),
    '$0.30/Mtok in · $1.20/Mtok out',
  )
  assert.equal(priceLabel({ list: { free: true } }), 'free')
  assert.equal(priceLabel({ measuredPerMtok: 0.0165 }), '≈$0.02/Mtok blended')
  // A list price is Hermes's own number, so our arithmetic never replaces or outranks it.
  assert.equal(priceLabel({ list: { free: false, input: '$0.30' }, measuredPerMtok: 9 }), '$0.30/Mtok in')
  assert.equal(priceLabel({ measuredPerMtok: null }), '')
  assert.equal(priceLabel({}), '')
  assert.equal(priceLabel(), '')
  // The word unknown is gone: a model nobody has priced or measured says nothing about money.
  assert.ok(!priceLabel({}).includes('unknown'))
})

test('session.usage is kept per chat, as it arrived, for a pane with no REST call to make', async () => {
  await withApi({ token: TOKEN }, async (api, fake) => {
    assert.equal(api.lastUsage('s-1'), undefined, 'nothing is measured before a turn reports')
    const frame = {
      input_tokens: 1_200,
      output_tokens: 340,
      cache_read_tokens: 56_000,
      cache_write_tokens: 8,
      reasoning_tokens: 12,
      total_tokens: 57_552,
      api_calls: 3,
      model: 'hermes-4',
      provider: 'nous',
      context_tokens: 57_552,
      context_length: 200_000,
      usage: { model: 'hermes-4', input: 1_200, output: 340, total: 57_552, calls: 3, context_used: 57_552 },
    }
    await waitFor(() => fake.sockets() === 1, 'the socket')
    fake.emit('session.usage', frame, 's-1')
    await waitFor(() => api.lastUsage('s-1') !== undefined, 'the usage frame')

    const usage = api.lastUsage('s-1')
    assert.equal(usage?.sessionId, 's-1')
    assert.equal(usage?.inputTokens, 1_200)
    assert.equal(usage?.cacheReadTokens, 56_000)
    assert.equal(usage?.cacheWriteTokens, 8)
    assert.equal(usage?.reasoningTokens, 12)
    assert.equal(usage?.apiCalls, 3)
    assert.equal(usage?.model, 'hermes-4')
    assert.equal(usage?.contextUsed, 57_552)
    assert.equal(usage?.contextMax, 200_000)
    assert.deepEqual(usage?.raw, { ...frame, session_id: 's-1' })

    // A second chat's frame is its own, and the newest frame of a chat replaces the one before it.
    fake.emit('session.usage', { input_tokens: 5, output_tokens: 6, total_tokens: 11 }, 's-2')
    await waitFor(() => api.lastUsage('s-2') !== undefined, 'the second chat usage')
    assert.equal(api.lastUsage('s-2')?.inputTokens, 5)
    assert.equal(api.lastUsage('s-1')?.inputTokens, 1_200)
    fake.emit('session.usage', { input_tokens: 7, output_tokens: 8, total_tokens: 15 }, 's-1')
    await waitFor(() => api.lastUsage('s-1')?.inputTokens === 7, 'the newer frame')
    // The frame still reaches subscribers: this is a copy for panes, not a filter.
    const seen: string[] = []
    const off = api.on((event) => seen.push(event.method))
    fake.emit('session.usage', { input_tokens: 1 }, 's-1')
    await waitFor(() => seen.includes('session.usage'), 'the pass-through')
    off()
  })
})

// ── Groups: transport only, one method per gateway verb ─────────────────────

test('the groups wrappers send the contract parameters and map the results', async () => {
  await withApi({ token: TOKEN }, async (api, fake) => {
    const capabilities = await api.groups.capabilities('work')
    assert.equal(capabilities.protocolVersion, 1)
    assert.equal(capabilities.driver, true)
    assert.equal(capabilities.persistentProcess, false)
    assert.equal(capabilities.authorityGatewayId, 'gw-1')
    assert.equal(capabilities.roomLink?.enabled, false)
    assert.deepEqual(capabilities.features, ['groups.changed', 'groups.peer_relay'])
    assert.equal(capabilities.maxLogLimit, 500)
    assert.deepEqual(capabilities.seatableProfiles, ['default', 'work'])

    const list = await api.groups.list({ profile: 'work', limit: 5, includeDisbanded: true })
    assert.equal(list.rooms.length, 1)
    assert.equal(list.rooms[0].roomId, 'room-1')
    assert.equal(list.rooms[0].authorityEpoch, 1)
    assert.deepEqual(
      list.rooms[0].members.map((member) => member.memberId),
      ['m1'],
    )
    assert.equal(list.nextOffset, null)

    const all = await api.groups.listAll()
    assert.equal(all.rooms[0].profile, 'default')

    const created = await api.groups.create({
      roomId: 'room-2',
      name: 'Plan room',
      members: [{ memberId: 'm9', profile: 'work', handle: 'ada', displayName: 'Ada' }],
      profile: 'work',
    })
    assert.equal(created.roomId, 'room-2')
    assert.equal(created.name, 'Plan room')
    assert.equal(created.adopted, false)

    const state = await api.groups.state('room-1', { profile: 'default' })
    assert.equal(state.room.roomId, 'room-1')
    assert.equal(state.driverStatus?.running, true)
    assert.equal(state.driverStatus?.counts.member_turns, 4)
    assert.equal(state.driverStatus?.memberActivity[0]?.tool, 'search')
    assert.equal(state.driverStatus?.peerRoutes[0]?.status, 'connected')
    assert.equal(state.context?.routing, 'lead')
    assert.equal(state.context?.leadMemberId, 'm1')
    assert.equal(state.changeEvents, true)

    const sent = await api.groups.send('room-1', { text: 'hello' }, { eventId: 'evt-9', profile: 'work' })
    assert.equal(sent.accepted, true)
    assert.equal(sent.driverStarted, true)
    assert.equal(sent.clientEventId, 'evt-9')
    assert.equal(sent.event.payload.text, 'hello')
    assert.equal(sent.event.actor.displayName, 'Ada')

    const renamed = await api.groups.rename('room-1', 'New name', { eventId: 'evt-10' })
    assert.equal(renamed.name, 'New name')
    assert.equal(renamed.revision, 2)
    assert.equal(renamed.event?.kind, 'renamed')

    const roster = await api.groups.membersUpdate('room-1', {
      eventId: 'evt-11',
      expectedRevision: 1,
      members: [{ profile: 'work' }],
    })
    assert.equal(roster.revision, 2)

    const context = await api.groups.context('room-1', {
      eventId: 'evt-12',
      purpose: 'Ship it',
      notes: 'Ask first',
      routing: 'auto',
      leadMemberId: 'm1',
    })
    assert.equal(context.context.purpose, 'Ship it')
    assert.equal(context.context.routing, 'auto')
    assert.equal(context.event.kind, 'context')

    const log = await api.groups.log('room-1', { sinceSeq: 1, limit: 10 })
    assert.equal(log.events.length, 2)
    assert.equal(log.cursor, 3)
    assert.equal(log.latestSeq, 3)
    assert.equal(log.hasMore, false)
    assert.equal(log.authority?.gatewayId, 'gw-1')

    const tombstone = await api.groups.disband('room-1', { profile: 'work' })
    assert.equal(tombstone.roomId, 'room-1')
    assert.equal(tombstone.disbandedAt, 1_766_000_200)
    assert.equal(tombstone.historyExpired, false)

    assert.equal((await api.groups.stop('room-1')).cancelled, 2)
    const continued = await api.groups.continue('room-1', 'evt-1')
    assert.equal(continued.continued, true)
    assert.equal(continued.event.kind, 'discussion_continued')
    const approved = await api.groups.approve('room-1', {
      memberId: 'm1',
      taskId: 'task-1',
      executionGeneration: 2,
      choice: 'allow',
      requestId: 'req-1',
    })
    assert.equal(approved.approved, true)
    assert.deepEqual(approved.result, { choice: 'allow' })

    // What went on the wire: the contract's own parameter names, nothing camelCased.
    const sentTo = (method: string) => fake.calls.filter((call) => call.method === method).at(-1)?.params ?? {}
    assert.equal(sentTo('groups.capabilities').profile, 'work')
    assert.equal(sentTo('groups.list').limit, 5)
    assert.equal(sentTo('groups.list').include_disbanded, true)
    assert.equal(sentTo('groups.create').room_id, 'room-2')
    // A roster goes out as the validator reads it: snake_case, and only the keys a caller set.
    assert.deepEqual(sentTo('groups.create').members, [
      { member_id: 'm9', profile: 'work', handle: 'ada', display_name: 'Ada' },
    ])
    assert.equal(sentTo('groups.state').room_id, 'room-1')
    assert.equal(sentTo('groups.send').event_id, 'evt-9')
    assert.equal(sentTo('groups.rename').event_id, 'evt-10')
    assert.equal(sentTo('groups.members.update').expected_revision, 1)
    assert.equal(sentTo('groups.context').lead_member_id, 'm1')
    assert.equal(sentTo('groups.context').routing, 'auto')
    assert.equal(sentTo('groups.log').since_seq, 1)
    assert.equal(sentTo('groups.disband').room_id, 'room-1')
    assert.equal(sentTo('groups.continue').discussion_event_id, 'evt-1')
    assert.equal(sentTo('groups.approve').execution_generation, 2)
    assert.equal(sentTo('groups.approve').request_id, 'req-1')
  })
})

test('groups.changed reaches subscribers with its params untouched', async () => {
  await withApi({ token: TOKEN }, async (api, fake) => {
    const seen: { method: string; params: Record<string, unknown> }[] = []
    const off = api.on((event) => seen.push(event))
    await waitFor(() => fake.sockets() === 1, 'the socket')
    const params = { room_ids: ['room-1', 'room-2'], broadcast_id: 'b-7' }
    fake.emit('groups.changed', params)
    await waitFor(() => seen.some((event) => event.method === 'groups.changed'), 'the change frame')
    off()
    const event = seen.find((row) => row.method === 'groups.changed')
    // Not renamed, not remapped, not stripped: a room id list and a broadcast id, as sent.
    assert.deepEqual(event?.params, params)
  })
})
