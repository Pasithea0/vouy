// Messaging against a scripted gateway: the platform list as a person reads it, saving a change,
// a restart followed to its end, and the sender allow-list Hermes keeps.

import assert from 'node:assert/strict'
import { mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { after, test } from 'node:test'
import {
  apply,
  approve,
  configure,
  enable,
  platforms,
  senders,
  settle,
  type Restart,
} from '../src/messaging.ts'
import type { HermesApi } from '../src/types.ts'

// Nothing here touches disk, but the state directory must never be the real home.
const state = mkdtempSync(join(tmpdir(), 'vouy-hermes-messaging-'))
process.env.VOUY_HERMES_STATE = state
after(() => rmSync(state, { recursive: true, force: true }))

type Call = { method: string; path: string; body?: unknown }

type Fake = {
  api: HermesApi
  calls: Call[]
  /** Script one answer for a route; each call consumes one, so a test spells out a sequence. */
  answer(method: string, path: string, payload: unknown): void
  /** Make a route answer like a refusal, as `rest()` reports one. */
  fail(method: string, path: string, status: number): void
}

function fakeGateway(): Fake {
  const calls: Call[] = []
  const answers = new Map<string, unknown[]>()
  const failures = new Map<string, number>()
  const at = (method: string, path: string) => `${method} ${path.split('?')[0]}`

  const rest = async (method: 'GET' | 'POST' | 'PUT' | 'DELETE', path: string, body?: unknown) => {
    calls.push({ method, path, body })
    const key = at(method, path)
    const status = failures.get(key)
    if (status) throw new Error(`Hermes answered ${status} for ${method} ${path}.`)
    const queue = answers.get(key)
    if (!queue?.length) throw new Error(`Hermes answered 404 for ${method} ${path}.`)
    return queue.shift()
  }
  const rpc = async (method: string) => {
    throw new Error(`messaging should not need rpc (${method})`)
  }

  return {
    api: {
      connection: { url: 'http://fake:9120', auth: 'local', sameMachine: true },
      rest,
      rpc,
    } as unknown as HermesApi,
    calls,
    answer(method, path, payload) {
      const key = at(method, path)
      const queue = answers.get(key) ?? []
      queue.push(payload)
      answers.set(key, queue)
      failures.delete(key)
    },
    fail(method, path, status) {
      failures.set(at(method, path), status)
    },
  }
}

const platformRow = (over: Record<string, unknown> = {}) => ({
  id: 'telegram',
  name: 'Telegram',
  description: 'Talk to the agent from Telegram.',
  enabled: true,
  configured: false,
  gateway_running: true,
  state: 'not_configured',
  env_vars: [
    {
      key: 'TELEGRAM_BOT_TOKEN',
      required: true,
      is_set: false,
      redacted_value: '',
      value: null,
      prompt: 'Bot token',
      description: 'The token BotFather gives you',
      is_password: true,
      is_list: false,
    },
    {
      key: 'TELEGRAM_ALLOWED_USERS',
      required: false,
      is_set: true,
      redacted_value: '42',
      value: '42',
      prompt: 'Allowed Telegram users',
      description: 'Comma-separated Telegram user ids',
      is_password: false,
      is_list: true,
    },
  ],
  ...over,
})

test('platforms reads the gateway list into rows a window can render', async () => {
  const fake = fakeGateway()
  fake.answer('GET', '/api/messaging/platforms', {
    platforms: [
      platformRow(),
      platformRow({
        id: 'whatsapp',
        name: 'WhatsApp',
        enabled: true,
        configured: true,
        state: 'connected',
        env_vars: [],
      }),
    ],
  })

  const list = await platforms(fake.api)

  assert.equal(list.length, 2)
  const [telegram, whatsapp] = list
  assert.equal(telegram.id, 'telegram')
  assert.equal(telegram.label, 'Telegram')
  assert.equal(telegram.enabled, true)
  assert.equal(telegram.configured, false)
  assert.equal(telegram.phase, 'needs-setup')
  assert.deepEqual(telegram.needs, ['a bot token'])
  assert.match(telegram.summary, /Not set up yet: still needs a bot token\./)
  assert.equal(telegram.fields[0].secret, true)
  assert.equal(telegram.fields[1].list, true)
  assert.equal(telegram.fields[1].set, true)

  assert.equal(whatsapp.phase, 'running')
  assert.equal(whatsapp.summary, 'On and listening.')
  assert.deepEqual(whatsapp.needs, [])
})

test('a platform with no named field still says what it lacks', async () => {
  const fake = fakeGateway()
  fake.answer('GET', '/api/messaging/platforms', {
    platforms: [platformRow({ id: 'signal', name: 'Signal', configured: false, state: 'not_configured', env_vars: [] })],
  })

  const [signal] = await platforms(fake.api)
  assert.deepEqual(signal.needs, ['its account'])
  assert.match(signal.summary, /Not set up yet: still needs its account\./)
})

test('an off platform keeps its unset fields in view', async () => {
  const fake = fakeGateway()
  fake.answer('GET', '/api/messaging/platforms', {
    platforms: [platformRow({ enabled: false, state: 'disabled' })],
  })

  const [telegram] = await platforms(fake.api)
  assert.equal(telegram.phase, 'off')
  assert.match(telegram.summary, /^Off\. Still needs a bot token\.$/)
})

test('a saved but unapplied platform says a restart is what is owed', async () => {
  const fake = fakeGateway()
  fake.answer('GET', '/api/messaging/platforms', {
    platforms: [platformRow({ configured: true, state: 'pending_restart', env_vars: [] })],
  })

  const [telegram] = await platforms(fake.api)
  assert.equal(telegram.phase, 'pending-restart')
  assert.match(telegram.summary, /restart/)
})

test('a platform the gateway could not start names the reason it gave', async () => {
  const fake = fakeGateway()
  fake.answer('GET', '/api/messaging/platforms', {
    platforms: [
      platformRow({
        configured: true,
        state: 'startup_failed',
        error_message: 'Telegram rejected the bot token',
        env_vars: [],
      }),
    ],
  })

  const [telegram] = await platforms(fake.api)
  assert.equal(telegram.phase, 'failed')
  assert.equal(telegram.summary, 'Could not start: Telegram rejected the bot token')
})

test('the profile is passed through, and no call is cached', async () => {
  const fake = fakeGateway()
  fake.answer('GET', '/api/messaging/platforms', { platforms: [] })
  fake.answer('GET', '/api/messaging/platforms', { platforms: [] })

  await platforms(fake.api, { profile: 'work' })
  await platforms(fake.api, { profile: 'work' })

  assert.equal(fake.calls.length, 2)
  assert.equal(fake.calls[0].path, '/api/messaging/platforms?profile=work')
})

test('a credential never comes back out of the list', async () => {
  const fake = fakeGateway()
  const row = platformRow()
  row.env_vars[0] = { ...row.env_vars[0], is_set: true, redacted_value: '123:••••', value: 'BOT-TOKEN-SECRET' }
  fake.answer('GET', '/api/messaging/platforms', { platforms: [row] })

  const list = await platforms(fake.api)
  const written = JSON.stringify(list)
  assert.doesNotMatch(written, /BOT-TOKEN-SECRET/)
  assert.doesNotMatch(written, /••••/)
})

test('enable writes one switch and reports whether a restart is owed', async () => {
  const fake = fakeGateway()
  fake.answer('PUT', '/api/messaging/platforms/telegram', {
    ok: true,
    platform: 'telegram',
    hot_served: false,
    live: { applied: false, state: 'disabled' },
  })

  const change = await enable(fake.api, 'telegram', { enabled: false })

  assert.deepEqual(fake.calls[0].body, { enabled: false })
  assert.equal(change.platform, 'telegram')
  assert.equal(change.live, false)
  assert.equal(change.needsRestart, true)
})

test('a change the running gateway took needs no restart', async () => {
  const fake = fakeGateway()
  fake.answer('PUT', '/api/messaging/platforms/telegram', {
    ok: true,
    platform: 'telegram',
    hot_served: true,
    live: { applied: true, state: 'connected' },
  })

  const change = await enable(fake.api, 'telegram', { enabled: true })
  assert.equal(change.live, true)
  assert.equal(change.needsRestart, false)
})

test('configure sends values and clears the boxes left empty', async () => {
  const fake = fakeGateway()
  fake.answer('PUT', '/api/messaging/platforms/telegram', { ok: true, platform: 'telegram', hot_served: false })

  const change = await configure(fake.api, 'telegram', {
    TELEGRAM_BOT_TOKEN: '123:abc',
    TELEGRAM_GROUP_ID: '   ',
  })

  assert.deepEqual(fake.calls[0].body, {
    env: { TELEGRAM_BOT_TOKEN: '123:abc' },
    clear_env: ['TELEGRAM_GROUP_ID'],
  })
  assert.equal(change.needsRestart, true)
})

test('a refused value is explained in words rather than repeated', async () => {
  const fake = fakeGateway()
  fake.fail('PUT', '/api/messaging/platforms/telegram', 400)

  await assert.rejects(
    () => configure(fake.api, 'telegram', { TELEGRAM_BOT_TOKEN: '••••' }),
    /Hermes refused one of the values|masked/,
  )
})

test('apply starts a restart and settle follows it to the end', async () => {
  const fake = fakeGateway()
  fake.answer('POST', '/api/gateway/restart', { ok: true, pid: 4242, name: 'gateway-restart' })
  fake.answer('GET', '/api/actions/gateway-restart/status', { running: true })

  const restart = await apply(fake.api)
  assert.equal(fake.calls[0].path, '/api/gateway/restart')
  assert.equal(typeof restart.id, 'string')

  const during = await settle(fake.api, restart)
  assert.equal(during.state, 'restarting')
  assert.equal(during.done, false)

  fake.answer('GET', '/api/actions/gateway-restart/status', { running: false, exit_code: 0 })
  fake.answer('GET', '/api/status', { gateway_running: true, gateway_state: 'running' })

  const after = await settle(fake.api, restart)
  assert.equal(after.state, 'settled')
  assert.equal(after.done, true)
  assert.match(after.message, /back/)
})

test('a restart that stopped on an error is reported as failed', async () => {
  const fake = fakeGateway()
  fake.answer('GET', '/api/actions/gateway-restart/status', { running: false, exit_code: 1 })
  fake.answer('GET', '/api/status', { gateway_running: false, gateway_state: 'stopped' })

  const progress = await settle(fake.api, { id: 'r1', startedAt: Date.now() - 10_000 })
  assert.equal(progress.state, 'failed')
  assert.equal(progress.done, true)
  assert.match(progress.message, /code 1/)
})

test('a crashed restart is a failure even while the old gateway still answers', async () => {
  const fake = fakeGateway()
  fake.answer('GET', '/api/actions/gateway-restart/status', { running: false, exit_code: 2 })
  fake.answer('GET', '/api/status', { gateway_running: true, gateway_state: 'running' })

  const progress = await settle(fake.api, { id: 'r4', startedAt: Date.now() - 10_000 })
  assert.equal(progress.state, 'failed')
  assert.match(progress.message, /not in effect yet/)
})

test('without an action log the old status is not believed straight away', async () => {
  const fake = fakeGateway()
  fake.fail('GET', '/api/actions/gateway-restart/status', 404)
  fake.answer('GET', '/api/status', { gateway_running: true, gateway_state: 'running' })
  fake.answer('GET', '/api/status', { gateway_running: true, gateway_state: 'running' })

  const early = await settle(fake.api, { id: 'r2', startedAt: Date.now() })
  assert.equal(early.state, 'restarting')

  const later: Restart = { id: 'r2', startedAt: Date.now() - 6_000 }
  const settled = await settle(fake.api, later)
  assert.equal(settled.state, 'settled')
})

test('a gateway that never comes back is given up on', async () => {
  const fake = fakeGateway()
  fake.fail('GET', '/api/actions/gateway-restart/status', 404)
  fake.answer('GET', '/api/status', { gateway_running: false, gateway_state: 'stopped' })

  const progress = await settle(fake.api, { id: 'r3', startedAt: Date.now() - 120_000 })
  assert.equal(progress.state, 'failed')
  assert.match(progress.message, /not come back/)
})

test('senders lists only the platform asked about', async () => {
  const fake = fakeGateway()
  fake.answer('GET', '/api/pairing', {
    approved: [
      { platform: 'telegram', user_id: '42', user_name: 'Ada', approved_at: 1_700_000_000 },
      { platform: 'matrix', user_id: '@ada:example.org', user_name: 'Ada' },
    ],
    pending: [
      { platform: 'telegram', user_id: '77', user_name: 'Bob', request_id: 'a1b2c3d4e5f60718', age_minutes: 3 },
      { platform: 'matrix', user_id: '@bob:example.org', user_name: 'Bob', request_id: 'ffffffffffffffff', age_minutes: 1 },
    ],
  })

  const list = await senders(fake.api, 'telegram')

  assert.deepEqual(list.approved, [{ id: '42', name: 'Ada', approvedAt: 1_700_000_000 }])
  assert.deepEqual(list.pending, [
    { id: '77', name: 'Bob', requestId: 'a1b2c3d4e5f60718', waitingMinutes: 3 },
  ])
})

test('allowing a waiting sender approves their request by id', async () => {
  const fake = fakeGateway()
  fake.answer('GET', '/api/pairing', {
    approved: [],
    pending: [{ platform: 'telegram', user_id: '77', user_name: 'Bob', request_id: 'a1b2c3d4e5f60718', age_minutes: 2 }],
  })
  fake.answer('POST', '/api/pairing/approve', { ok: true, user: { user_id: '77', user_name: 'Bob' } })
  fake.answer('GET', '/api/pairing', {
    approved: [{ platform: 'telegram', user_id: '77', user_name: 'Bob', approved_at: 1_700_000_100 }],
    pending: [],
  })

  const after = await approve(fake.api, 'telegram', { id: '77', requestId: 'a1b2c3d4e5f60718' }, 'allow')

  const post = fake.calls.find((call) => call.method === 'POST')
  assert.deepEqual(post?.body, { platform: 'telegram', request_id: 'a1b2c3d4e5f60718' })
  assert.deepEqual(after.approved.map((row) => row.id), ['77'])
  assert.equal(after.pending.length, 0)
})

test('blocking an approved sender revokes by their id', async () => {
  const fake = fakeGateway()
  fake.answer('GET', '/api/pairing', {
    approved: [{ platform: 'telegram', user_id: '42', user_name: 'Ada' }],
    pending: [],
  })
  fake.answer('POST', '/api/pairing/revoke', { ok: true })
  fake.answer('GET', '/api/pairing', { approved: [], pending: [] })

  const after = await approve(fake.api, 'telegram', { id: '42' }, 'block')

  const post = fake.calls.find((call) => call.method === 'POST')
  assert.deepEqual(post?.body, { platform: 'telegram', user_id: '42' })
  assert.deepEqual(after.approved, [])
})

test('a waiting sender cannot be turned down, and says why', async () => {
  const fake = fakeGateway()
  fake.answer('GET', '/api/pairing', {
    approved: [],
    pending: [{ platform: 'telegram', user_id: '77', user_name: 'Bob', request_id: 'a1b2c3d4e5f60718' }],
  })

  await assert.rejects(
    () => approve(fake.api, 'telegram', { id: '77', requestId: 'a1b2c3d4e5f60718' }, 'block'),
    /lapses by itself/,
  )
  assert.equal(fake.calls.filter((call) => call.method === 'POST').length, 0)
})

test('a request Hermes has already let go is explained, not left hanging', async () => {
  const fake = fakeGateway()
  fake.answer('GET', '/api/pairing', {
    approved: [],
    pending: [{ platform: 'telegram', user_id: '77', user_name: 'Bob', request_id: 'a1b2c3d4e5f60718' }],
  })
  fake.fail('POST', '/api/pairing/approve', 404)

  await assert.rejects(
    () => approve(fake.api, 'telegram', { id: '77', requestId: 'a1b2c3d4e5f60718' }, 'allow'),
    /Ask them to message the agent again/,
  )
})

test('allowing somebody nobody is waiting for is refused, not guessed', async () => {
  const fake = fakeGateway()
  fake.answer('GET', '/api/pairing', { approved: [], pending: [] })

  await assert.rejects(() => approve(fake.api, 'telegram', { id: '99' }, 'allow'), /Ask them to message the agent again/)
})
