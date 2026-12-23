// The minter is a child process speaking one line in, one line out. These tests drive it with a fake
// child so the protocol (hello, ids, purposes, single-use) is pinned without a Hermes on the machine.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { EventEmitter } from 'node:events'
import { PassThrough } from 'node:stream'
import { openTicketMinter } from '../src/tickets.ts'

class FakeChild extends EventEmitter {
  stdin = new PassThrough()
  stdout = new PassThrough()
  stderr = new PassThrough()
  killed = false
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
    this.killed = true
  }
  say(frame: unknown) {
    this.stdout.write(`${JSON.stringify(frame)}\n`)
  }
}

function withChild() {
  const child = new FakeChild()
  const spawn = () => child as never
  return { child, spawn }
}

const hello = {
  type: 'hello',
  protocol: 1,
  endpoint: { api_origin: 'http://127.0.0.1:9120', profile_id: '/opt/data' },
}

test('reads the gateway address out of the hello line', async () => {
  const { child, spawn } = withChild()
  const pending = openTicketMinter({ spawn })
  child.say(hello)
  const minter = await pending
  assert.equal(minter.origin, 'http://127.0.0.1:9120')
  assert.equal(minter.profileId, '/opt/data')
})

test('mints a ticket per call, with the purpose the caller asked for', async () => {
  const { child, spawn } = withChild()
  const pending = openTicketMinter({ spawn })
  child.say(hello)
  const minter = await pending

  const rest = minter.mint('native-http')
  const socket = minter.mint('interactive')
  assert.deepEqual(
    child.written.map((line) => JSON.parse(line)),
    [
      { id: 1, purpose: 'native-http' },
      { id: 2, purpose: 'interactive' },
    ],
  )
  // Out of order on purpose: replies are matched by id, not by arrival.
  child.say({ id: 2, ok: true, ticket: 'socket-ticket', expires_in: 30 })
  child.say({ id: 1, ok: true, ticket: 'rest-ticket', expires_in: 30 })
  assert.equal(await rest, 'rest-ticket')
  assert.equal(await socket, 'socket-ticket')
})

test('a refusal carries the reason back to the caller', async () => {
  const { child, spawn } = withChild()
  const pending = openTicketMinter({ spawn })
  child.say(hello)
  const minter = await pending
  const minted = minter.mint()
  child.say({ id: 1, ok: false, error: 'profile not allowed' })
  await assert.rejects(minted, /profile not allowed/)
})

test('no gateway is reported in one line, not as a crash', async () => {
  const { child, spawn } = withChild()
  const pending = openTicketMinter({ spawn })
  child.stderr.write('hermes: the gateway is not running for profile default\n')
  child.emit('exit', 1)
  await assert.rejects(pending, /the gateway is not running for profile default/)
})

test('a hello without an address is refused', async () => {
  const { child, spawn } = withChild()
  const pending = openTicketMinter({ spawn })
  child.say({ type: 'hello', protocol: 1, endpoint: {} })
  await assert.rejects(pending, /no gateway address/)
})

test('closing stops the child and fails anything still waiting', async () => {
  const { child, spawn } = withChild()
  const pending = openTicketMinter({ spawn })
  child.say(hello)
  const minter = await pending
  const minted = minter.mint()
  minter.close()
  assert.equal(child.killed, true)
  await assert.rejects(minted, /closed/)
  await assert.rejects(minter.mint(), /closed/)
})
