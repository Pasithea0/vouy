// The connection layer against an in-process Hermes: probing, all three ways in, the socket's
// request/event split, ordered fan-out, and re-minting a credential on a redial.

import assert from 'node:assert/strict'
import { mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { after, test } from 'node:test'
import { attachViaCli, authModeNeeded, connect, ConnectError, probe } from '../src/connect.ts'
import { isMissingMethod, RpcError } from '../src/gateway.ts'
import type { HermesEvent, ConnState } from '../src/types.ts'
import { startFakeGateway, type FakeGateway, type FakeOptions } from './fake-gateway.ts'

// No test may read the real home or pick up a real Hermes from the shell.
const state = mkdtempSync(join(tmpdir(), 'vouy-hermes-test-'))
process.env.VOUY_HERMES_STATE = state
for (const name of ['VOUY_HERMES_URL', 'VOUY_HERMES_TOKEN', 'VOUY_HERMES_USERNAME', 'VOUY_HERMES_PASSWORD', 'VOUY_HOME']) {
  delete process.env[name]
}
after(() => rmSync(state, { recursive: true, force: true }))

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

function errorCode(error: unknown): string | undefined {
  return error instanceof ConnectError ? error.code : undefined
}

test('probe reports the dashboard, its sign-in and component health without authenticating', async () => {
  await withFake(
    {
      version: '1.0.8',
      authRequired: true,
      authProviders: ['session-token', 'password'],
      components: undefined,
    },
    async (fake) => {
      const report = await probe(fake.url)
      assert.equal(report.version, '1.0.8')
      assert.equal(report.authRequired, true)
      assert.deepEqual(report.authProviders, ['session-token', 'password'])
      assert.equal(report.gatewayRunning, true)
      assert.equal(report.needed, 'password')
      assert.equal(authModeNeeded(report), 'password')
      assert.equal(report.healthy, true)
      assert.equal(report.url, fake.url)

      // Only the public status was asked for, and no credential rode along.
      assert.deepEqual(
        fake.requests.map((request) => request.path),
        ['/api/status'],
      )
    },
  )
})

test('probe fails in one line when nothing answers', async () => {
  const fake = await startFakeGateway({})
  const url = fake.url
  await fake.close()
  await assert.rejects(probe(url), (error: unknown) => {
    assert.equal(errorCode(error), 'unreachable')
    assert.match((error as Error).message, /Could not reach/)
    return true
  })
})

test('token mode authenticates REST with the header and the socket with the query', async () => {
  await withFake(
    {
      token: 'session-secret',
      sessions: [{ id: 's-1', title: 'First chat', started_at: 1_700_000_000, message_count: 2, source: 'local' }],
    },
    async (fake) => {
      const api = await connect({ url: fake.url, auth: { mode: 'token', token: 'session-secret' } })
      try {
        assert.equal(api.connection.auth, 'token')
        assert.equal(api.connection.version, '1.0.8')
        assert.equal(api.connection.sameMachine, false)

        const agents = await api.agents()
        assert.deepEqual(
          agents.map((agent) => agent.name),
          ['default', 'work'],
        )
        assert.equal(agents[0].isDefault, true)
        assert.equal(agents[0].lastChat, undefined)

        const chats = await api.chats()
        assert.equal(chats.length, 1)
        assert.equal(chats[0].id, 's-1')
        assert.equal(chats[0].profile, 'default')
        assert.equal(chats[0].messageCount, 2)

        const health = await api.rest('GET', '/api/health')
        assert.deepEqual(health, { ok: true, version: '1.0.8' })

        const call = fake.requests.find((request) => request.path === '/api/health')
        assert.equal(call?.headers['x-hermes-session-token'], 'session-secret')

        const upgrade = fake.requests.find((request) => request.method === 'UPGRADE')
        assert.equal(upgrade?.path, '/api/ws')
        assert.match(String(upgrade?.headers['sec-websocket-protocol']), /hermes-gateway-v1/)
      } finally {
        api.close()
      }
    },
  )
})

test('token mode refuses a wrong token without leaking it', async () => {
  await withFake({ token: 'right-secret' }, async (fake) => {
    await assert.rejects(connect({ url: fake.url, auth: { mode: 'token', token: 'wrong-secret' } }), (error: unknown) => {
      assert.equal(errorCode(error), 'bad-credentials')
      assert.match((error as Error).message, /refused the socket|did not accept/)
      assert.ok(!(error as Error).message.includes('wrong-secret'))
      return true
    })
  })
})

test('password mode signs in, and mints a fresh single-use ticket on every redial', async () => {
  await withFake({ username: 'ada', password: 'hunter2' }, async (fake) => {
    const states: ConnState[] = []
    const api = await connect({ url: fake.url, auth: { mode: 'password', username: 'ada', password: 'hunter2' } })
    try {
      api.onStatus((state) => states.push(state))
      assert.equal(fake.logins(), 1)
      assert.equal(fake.tickets(), 1)

      const health = await api.rest('GET', '/api/health')
      assert.deepEqual(health, { ok: true, version: '1.0.8' })
      const call = fake.requests.find((request) => request.path === '/api/health')
      assert.match(String(call?.headers.authorization), /^Bearer at-/)

      // The first ticket is spent; a redial must mint another, or the fake refuses the upgrade.
      fake.dropSockets()
      await waitFor(() => states.includes('reconnecting'), 'the reconnect notice')
      const settled = () => states.slice(states.indexOf('reconnecting')).includes('ready')
      await waitFor(settled, 'a ready after the drop')
      await waitFor(() => fake.tickets() >= 2, 'a second ws-ticket')

      const agents = await api.agents()
      assert.equal(agents.length, 2)
    } finally {
      api.close()
    }
    assert.equal(states.at(-1), 'closed')
  })
})

test('password mode reports a refused sign-in', async () => {
  await withFake({ username: 'ada', password: 'hunter2' }, async (fake) => {
    await assert.rejects(
      connect({ url: fake.url, auth: { mode: 'password', username: 'ada', password: 'nope' } }),
      (error: unknown) => {
        assert.equal(errorCode(error), 'bad-credentials')
        assert.match((error as Error).message, /username or password/)
        return true
      },
    )
  })
})

test('local mode asks the minter for both a socket ticket and a REST ticket', async () => {
  await withFake({ ticketAuth: true }, async (fake) => {
    // What `hermes gateway tickets --serve` gives: one ticket per purpose, each spent by its call.
    const asked: string[] = []
    let restCount = 0
    const minter = {
      origin: fake.url,
      profileId: null,
      mint: async (purpose: string = 'native-http') => {
        asked.push(purpose)
        if (purpose === 'interactive') return `socket-${asked.length}`
        restCount += 1
        return `rest-${restCount}`
      },
      close: () => {},
    }

    const api = await connect({ minter: async () => minter })
    try {
      assert.equal(api.connection.url, fake.url)
      assert.equal(api.connection.auth, 'local')
      assert.deepEqual(asked, ['interactive'])

      await api.rest('GET', '/api/status')
      // A ticket authorises one call, so every call mints its own.
      await api.rest('GET', '/api/status')
      assert.deepEqual(asked, ['interactive', 'native-http', 'native-http'])

      const upgrade = fake.requests.find((request) => request.method === 'UPGRADE')
      assert.equal(upgrade?.headers['sec-websocket-protocol'], 'hermes-gateway-v1, hermes-gateway-ticket.socket-1')
      // The probe during connect asks /api/status too; it is not a dashboard call.
      const calls = fake.requests.filter((request) => request.headers['x-hermes-gateway-ticket'] !== undefined)
      assert.deepEqual(
        calls.map((call) => call.headers['x-hermes-gateway-ticket']),
        ['rest-1', 'rest-2'],
      )
    } finally {
      api.close()
    }
  })
})

test('local mode mints through hermes gateway attach and re-mints after a drop', async () => {
  await withFake({ ticketAuth: true }, async (fake) => {
    const attachUrl = fake.url.replace(/^http/, 'ws') + '/api/ws'
    const minted: string[] = []
    const attach = async () => {
      const ticket = `local-${minted.length + 1}`
      minted.push(ticket)
      return { url: attachUrl, ticket }
    }

    const states: ConnState[] = []
    const api = await connect({ attach })
    try {
      api.onStatus((state) => states.push(state))
      assert.equal(api.connection.sameMachine, true)
      assert.equal(api.connection.auth, 'local')
      assert.equal(api.connection.url, fake.url)
      assert.equal(minted.length, 1)

      const agents = await api.agents()
      assert.equal(agents.length, 2)

      fake.dropSockets()
      const settled = () => states.includes('reconnecting') && states.slice(states.indexOf('reconnecting')).includes('ready')
      await waitFor(settled, 'a ready after the drop')
      await waitFor(() => minted.length >= 2, 'a second attach')
    } finally {
      api.close()
    }
  })
})

test('local mode without the hermes command says what to set instead', async () => {
  const path = process.env.PATH
  process.env.PATH = '/nonexistent-vouy-test-bin'
  try {
    await assert.rejects(attachViaCli(), (error: unknown) => {
      assert.equal(errorCode(error), 'no-local-hermes')
      assert.match((error as Error).message, /VOUY_HERMES_URL/)
      assert.match((error as Error).message, /VOUY_HERMES_TOKEN/)
      return true
    })
  } finally {
    process.env.PATH = path
  }
})

test('a socket point that does not match the dashboard is refused before dialling', async () => {
  await withFake({ ticketAuth: true }, async (fake) => {
    await assert.rejects(
      connect({
        url: fake.url,
        auth: { mode: 'local' },
        attach: async () => ({ url: 'ws://127.0.0.1:59999/api/ws', ticket: 'other' }),
      }),
      (error: unknown) => {
        assert.equal(errorCode(error), 'needs-auth')
        assert.match((error as Error).message, /offered/)
        return true
      },
    )
  })
})

test('calls, events and gateway-initiated requests stay apart', async () => {
  await withFake({ token: 'secret' }, async (fake) => {
    const api = await connect({ url: fake.url, auth: { mode: 'token', token: 'secret' } })
    const events: HermesEvent[] = []
    api.on((event) => events.push(event))
    try {
      // An answer to an id we never sent, then a request from Hermes that is not a call result.
      fake.sendRaw(JSON.stringify({ jsonrpc: '2.0', id: 4242, result: { nope: true } }))
      fake.sendRaw(
        JSON.stringify({
          jsonrpc: '2.0',
          id: 'srv-1',
          method: 'approval',
          params: { session_id: 's1', request_id: 'r1', command: 'ls', choices: ['once', 'deny'] },
        }),
      )

      const agents = await api.agents()
      assert.equal(agents.length, 2)

      await waitFor(() => events.some((event) => event.method === 'approval.request'), 'the server request event')
      const asked = events.find((event) => event.method === 'approval.request')
      assert.equal(asked?.params.session_id, 's1')
      assert.equal(asked?.params.legacy, true)

      await assert.rejects(api.rpc('agents.list'), (error: unknown) => {
        assert.ok(error instanceof RpcError)
        assert.equal(error.code, -32601)
        assert.equal(isMissingMethod(error), true)
        return true
      })

      // The socket is still usable after all of that.
      assert.equal((await api.agents()).length, 2)
    } finally {
      api.close()
    }
  })
})

test('events fan out in arrival order, and not at all when nobody listens', async () => {
  await withFake({ token: 'secret' }, async (fake) => {
    const api = await connect({ url: fake.url, auth: { mode: 'token', token: 'secret' } })
    try {
      // Nobody subscribed: nothing is buffered, nothing throws.
      fake.emit('message.delta', { text: 'early' }, 's1')
      await new Promise((resolve) => setTimeout(resolve, 50))

      const seen: string[] = []
      const off = api.on((event) => seen.push(`${event.method}:${String((event.params as { text?: string }).text ?? '')}`))
      fake.emit('message.start', {}, 's1')
      fake.emit('message.delta', { text: 'one' }, 's1')
      fake.emit('message.delta', { text: 'two' }, 's1')
      await waitFor(() => seen.length === 3, 'three events')
      assert.deepEqual(seen, ['message.start:', 'message.delta:one', 'message.delta:two'])

      off()
      fake.emit('message.complete', {}, 's1')
      await new Promise((resolve) => setTimeout(resolve, 50))
      assert.equal(seen.length, 3)
    } finally {
      api.close()
    }
  })
})

test('submitting resumes the chat first, and approvals are mapped and answered', async () => {
  await withFake(
    {
      token: 'secret',
      approvals: [
        { request_id: 'r1', kind: 'command', command: 'rm -rf build', description: 'delete build', choices: ['once', 'deny'] },
        { prompt_id: 'p9', execution_generation: 3, kind: 'access', path: '/tmp', choices: ['once'] },
      ],
    },
    async (fake) => {
      const api = await connect({ url: fake.url, auth: { mode: 'token', token: 'secret' } })
      try {
        const chat = await api.newChat({ profile: 'default' })
        assert.equal(chat.id, 's-1')
        assert.equal(chat.source, 'gui')
        assert.equal(chat.profile, 'default')

        const result = await api.submit({ sessionId: 's-7', text: 'hello' })
        assert.deepEqual(result, { status: 'streaming' })
        const methods = fake.calls.map((call) => call.method)
        const resumeAt = methods.indexOf('session.resume')
        const submitAt = methods.indexOf('prompt.submit')
        assert.ok(resumeAt >= 0 && submitAt > resumeAt, `resume before submit, got ${methods.join(', ')}`)
        const submitted = fake.calls[submitAt].params
        assert.equal(submitted.text, 'hello')
        assert.equal(submitted.session_id, 's-7')
        assert.match(String(submitted.submission_id), /^[0-9a-f-]{36}$/)

        await api.interrupt('s-7')
        assert.equal(fake.calls.at(-1)?.method, 'session.interrupt')

        const approvals = await api.pendingApprovals('s-7')
        assert.equal(approvals.length, 2)
        assert.deepEqual(approvals[0].choices, [
          { id: 'once', label: 'once' },
          { id: 'deny', label: 'deny' },
        ])
        assert.equal(approvals[1].requestId, 'p9')

        await api.answer({ sessionId: 's-7', requestId: 'r1', choice: 'once' })
        const first = fake.calls.at(-1)
        assert.equal(first?.method, 'approval.respond')
        assert.equal(first?.params.choice, 'once')
        assert.equal(first?.params.request_id, 'r1')

        // A 1.0 gateway fences on the prompt id it named.
        await api.answer({ sessionId: 's-7', requestId: 'p9', choice: 'once' })
        const second = fake.calls.at(-1)
        assert.equal(second?.params.prompt_id, 'p9')
        assert.equal(second?.params.execution_generation, 3)

        const history = await api.history('s-7')
        assert.deepEqual(history.messages, [])
      } finally {
        api.close()
      }
    },
  )
})
