// Starting a pairing, following it while it waits, and the two ways it ends: the account saved,
// or a reason to start again. The gateway holds the pairing; nothing here is remembered.

import assert from 'node:assert/strict'
import { mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { after, test } from 'node:test'
import { cancel, poll, start } from '../src/pairing.ts'
import type { HermesApi } from '../src/types.ts'

// Nothing here touches disk, but the state directory must never be the real home.
const state = mkdtempSync(join(tmpdir(), 'vouy-hermes-pairing-'))
process.env.VOUY_HERMES_STATE = state
after(() => rmSync(state, { recursive: true, force: true }))

type Call = { method: string; path: string; body?: unknown }

type Fake = {
  api: HermesApi
  calls: Call[]
  /** Script one answer for a route; calling twice scripts a sequence, the last one sticking. */
  answer(method: string, path: string, payload: unknown): void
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
    throw new Error(`pairing should not need rpc (${method})`)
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

test('start hands back the link, and what to draw as a code', async () => {
  const fake = fakeGateway()
  fake.answer('POST', '/api/messaging/telegram/onboarding/start', {
    pairing_id: 'p-1',
    deep_link: 'https://t.me/vouy_bot?start=abc123',
    qr_payload: 'https://t.me/vouy_bot?start=abc123',
    suggested_username: 'vouy_bot',
    expires_at: '2026-12-22T20:15:00+00:00',
  })

  const step = await start(fake.api, 'telegram', { name: 'Vouy' })

  assert.equal(fake.calls[0].body && (fake.calls[0].body as Record<string, unknown>).bot_name, 'Vouy')
  assert.equal(step.platform, 'telegram')
  assert.equal(step.handle, 'p-1')
  assert.equal(step.kind, 'link')
  assert.equal(step.link, 'https://t.me/vouy_bot?start=abc123')
  assert.equal(step.qr, 'https://t.me/vouy_bot?start=abc123')
  assert.equal(step.expiresAt, Date.parse('2026-12-22T20:15:00+00:00'))
})

test('start uses a plain bot name when the caller has none', async () => {
  const fake = fakeGateway()
  fake.answer('POST', '/api/messaging/telegram/onboarding/start', { pairing_id: 'p-2', deep_link: 'https://t.me/x' })

  await start(fake.api, 'telegram')
  assert.deepEqual(fake.calls[0].body, { bot_name: 'Hermes Agent' })
})

test('a platform that pairs with a QR hands back the code to scan', async () => {
  const fake = fakeGateway()
  fake.answer('POST', '/api/messaging/whatsapp/onboarding/start', {
    pairing_id: 'w-1',
    status: 'starting',
    qr_payload: '2@AbCdEf==',
  })

  const step = await start(fake.api, 'whatsapp')

  assert.equal(step.kind, 'qr')
  assert.equal(step.qr, '2@AbCdEf==')
  assert.equal(step.link, undefined)
  assert.equal(fake.calls[0].path, '/api/messaging/whatsapp/onboarding/start')
})

test('a platform with no pairing flow is refused in words', async () => {
  const fake = fakeGateway()

  await assert.rejects(() => start(fake.api, 'matrix'), /does not pair through Hermes's API/)
  assert.equal(fake.calls.length, 0)
})

test('start says so when Hermes hands back no pairing to follow', async () => {
  const fake = fakeGateway()
  fake.answer('POST', '/api/messaging/telegram/onboarding/start', { ok: true })

  await assert.rejects(() => start(fake.api, 'telegram'), /nothing was started/)
})

test('poll reports a pairing still waiting without blocking', async () => {
  const fake = fakeGateway()
  fake.answer('GET', '/api/messaging/telegram/onboarding/p-1', {
    status: 'waiting',
    expires_at: '2026-12-22T20:15:00+00:00',
  })

  const status = await poll(fake.api, 'telegram', 'p-1')

  assert.equal(status.state, 'waiting')
  assert.equal(status.step?.kind, 'waiting')
  assert.equal(status.step?.expiresAt, Date.parse('2026-12-22T20:15:00+00:00'))
  assert.equal(fake.calls.length, 1)
})

test('a finished Telegram pairing is saved for the person who paired', async () => {
  const fake = fakeGateway()
  fake.answer('GET', '/api/messaging/telegram/onboarding/p-1', {
    status: 'ready',
    bot_username: 'vouy_bot',
    owner_user_id: '4242',
  })
  fake.answer('POST', '/api/messaging/telegram/onboarding/p-1/apply', {
    ok: true,
    bot_username: 'vouy_bot',
    restart_started: true,
    needs_restart: false,
  })

  const status = await poll(fake.api, 'telegram', 'p-1')

  assert.equal(status.state, 'connected')
  assert.equal(status.saved, true)
  assert.deepEqual(status.account, { id: '4242', username: 'vouy_bot' })
  assert.equal(status.message, undefined)

  const applied = fake.calls.find((call) => call.method === 'POST')
  assert.deepEqual(applied?.body, { allowed_user_ids: ['4242'] })
})

test('a saved bot with no restart yet is reported as saved, not as answering', async () => {
  const fake = fakeGateway()
  fake.answer('GET', '/api/messaging/telegram/onboarding/p-1', {
    status: 'ready',
    bot_username: 'vouy_bot',
    owner_user_id: '4242',
  })
  fake.answer('POST', '/api/messaging/telegram/onboarding/p-1/apply', {
    ok: true,
    restart_started: false,
    needs_restart: true,
  })

  const status = await poll(fake.api, 'telegram', 'p-1')

  assert.equal(status.state, 'connected')
  assert.equal(status.saved, true)
  assert.match(status.message ?? '', /still has to restart/)
})

test('a pairing that says who paired but not their id is not saved blind', async () => {
  const fake = fakeGateway()
  fake.answer('GET', '/api/messaging/telegram/onboarding/p-1', { status: 'ready', bot_username: 'vouy_bot' })

  const status = await poll(fake.api, 'telegram', 'p-1')

  assert.equal(status.state, 'failed')
  assert.match(status.message ?? '', /did not say who paired/)
  assert.equal(fake.calls.filter((call) => call.method === 'POST').length, 0)
})

test('an expired pairing asks for a fresh start', async () => {
  const fake = fakeGateway()
  fake.fail('GET', '/api/messaging/telegram/onboarding/p-1', 410)

  const status = await poll(fake.api, 'telegram', 'p-1')
  assert.equal(status.state, 'expired')
  assert.match(status.message ?? '', /run out of time/)
})

test('a pairing Hermes no longer knows is a failure, with the reason', async () => {
  const fake = fakeGateway()
  fake.fail('GET', '/api/messaging/telegram/onboarding/p-1', 404)

  const status = await poll(fake.api, 'telegram', 'p-1')
  assert.equal(status.state, 'failed')
  assert.match(status.message ?? '', /Start again/)
})

test('a WhatsApp pairing keeps showing the code until the phone scans it', async () => {
  const fake = fakeGateway()
  fake.answer('GET', '/api/messaging/whatsapp/onboarding/w-1', {
    status: 'waiting',
    qr_payload: '2@NewCode==',
    expires_at: 1_700_000_060,
  })

  const status = await poll(fake.api, 'whatsapp', 'w-1')

  assert.equal(status.state, 'waiting')
  assert.equal(status.step?.kind, 'qr')
  assert.equal(status.step?.qr, '2@NewCode==')
})

test('a connected WhatsApp device is saved with the phone that scanned it', async () => {
  const fake = fakeGateway()
  fake.answer('GET', '/api/messaging/whatsapp/onboarding/w-1', {
    status: 'connected',
    account_id: '15551234567@s.whatsapp.net',
    account_phone: '15551234567',
    account_name: 'Ada',
  })
  fake.answer('POST', '/api/messaging/whatsapp/onboarding/w-1/apply', {
    ok: true,
    restart_started: true,
    needs_restart: false,
  })

  const status = await poll(fake.api, 'whatsapp', 'w-1')

  assert.equal(status.state, 'connected')
  assert.deepEqual(status.account, { id: '15551234567@s.whatsapp.net', name: 'Ada' })
  const applied = fake.calls.find((call) => call.method === 'POST')
  assert.equal((applied?.body as Record<string, unknown>).mode, 'bot')
  assert.equal((applied?.body as Record<string, unknown>).allowed_users, '15551234567')
})

test('a WhatsApp pairing that ended in an error carries Hermes reason', async () => {
  const fake = fakeGateway()
  fake.answer('GET', '/api/messaging/whatsapp/onboarding/w-1', {
    status: 'error',
    error: 'The code was scanned too many times',
  })

  const status = await poll(fake.api, 'whatsapp', 'w-1')
  assert.equal(status.state, 'failed')
  assert.equal(status.message, 'The code was scanned too many times')
})

test('a cancelled WhatsApp pairing is reported as run out of time', async () => {
  const fake = fakeGateway()
  fake.answer('GET', '/api/messaging/whatsapp/onboarding/w-1', { status: 'cancelled' })

  const status = await poll(fake.api, 'whatsapp', 'w-1')
  assert.equal(status.state, 'expired')
})

test('cancel drops the pairing at the gateway', async () => {
  const fake = fakeGateway()
  fake.answer('DELETE', '/api/messaging/telegram/onboarding/p-1', { ok: true })

  await cancel(fake.api, 'telegram', 'p-1')

  assert.equal(fake.calls[0].method, 'DELETE')
  assert.equal(fake.calls[0].path, '/api/messaging/telegram/onboarding/p-1')
})

test('a profile is carried through every call', async () => {
  const fake = fakeGateway()
  fake.answer('GET', '/api/messaging/telegram/onboarding/p-1', { status: 'waiting' })

  await poll(fake.api, 'telegram', 'p-1', { profile: 'work' })
  assert.equal(fake.calls[0].path, '/api/messaging/telegram/onboarding/p-1?profile=work')
})

test('a bot token handed to a poll never comes back out of it', async () => {
  const fake = fakeGateway()
  fake.answer('GET', '/api/messaging/telegram/onboarding/p-1', {
    status: 'waiting',
    bot_token: 'BOT-TOKEN-SECRET',
    expires_at: '2026-12-22T20:15:00+00:00',
  })

  const status = await poll(fake.api, 'telegram', 'p-1')
  assert.doesNotMatch(JSON.stringify(status), /BOT-TOKEN-SECRET/)
})
