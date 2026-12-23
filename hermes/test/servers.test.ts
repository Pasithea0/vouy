// The saved-server store and discovery, driven without a network: the list is a real file in a temp
// state directory, and every address is answered from a table, so nothing here opens a socket to a
// gateway, browses mDNS or reads the real `~/.vouy`.
//
// What is under test is the part that can be wrong quietly: what is kept, what is mirrored into the
// one connection the app starts on, what is never printed, and how several answers become one list.

import assert from 'node:assert/strict'
import { mkdtempSync, rmSync, statSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { spawnSync } from 'node:child_process'
import { after, beforeEach, test } from 'node:test'
import { ConnectError } from '../src/gateway.ts'
import type { ProbeReport } from '../src/connect.ts'
import { loadConfig, configPath } from '../src/config.ts'
import {
  authWord,
  discover,
  list,
  loadStore,
  mdnsRows,
  probeTarget,
  readStore,
  remove,
  save,
  saveStore,
  storePath,
  use,
  withServer,
  withoutServer,
  type Server,
} from '../src/servers.ts'

// Nothing here may read the real home: the store and the config both live in this directory.
const state = mkdtempSync(join(tmpdir(), 'vouy-servers-'))
process.env.VOUY_HERMES_STATE = state
delete process.env.VOUY_HERMES_URL
delete process.env.VOUY_HERMES_TOKEN
delete process.env.VOUY_HERMES_USERNAME
delete process.env.VOUY_HERMES_PASSWORD
delete process.env.VOUY_HOME
after(() => rmSync(state, { recursive: true, force: true }))

beforeEach(() => {
  rmSync(storePath(), { force: true })
  rmSync(configPath(), { force: true })
})

const desk: Server = { name: 'desk', url: 'http://127.0.0.1:9120', auth: { mode: 'token', token: 'tok-desk-1' } }
const nas: Server = { name: 'nas', url: 'http://nas.local:9120', auth: { mode: 'password', username: 'ada', password: 'pw-nas-1' } }

/** A prober that answers from a table and records every address it was asked about. */
function table(answers: Record<string, Partial<ProbeReport>>) {
  const asked: string[] = []
  const probe = async (url: string): Promise<ProbeReport> => {
    asked.push(url)
    const row = answers[url]
    if (!row) throw new ConnectError('unreachable', `Could not reach ${url}. Check that Hermes is running and the address is right.`)
    return {
      url,
      version: '1.0.8',
      authRequired: true,
      authProviders: ['session-token'],
      needed: 'password',
      components: [],
      healthy: true,
      ...row,
    }
  }
  return { probe, asked }
}

const silence = async () => null

// ── The file ────────────────────────────────────────────────────────────────

test('the store round-trips, in the order servers were added, in a file only its owner can read', () => {
  save(desk)
  save(nas)

  const store = loadStore()
  assert.deepEqual(store.servers.map((row) => row.name), ['desk', 'nas'])
  assert.equal(store.servers[1].url, 'http://nas.local:9120')
  assert.equal(store.current, null)
  assert.equal(statSync(storePath()).mode & 0o777, 0o600)
})

test('saving the same name twice replaces it where it was, and keeps what was in use', () => {
  save(desk)
  save(nas)
  use('nas')
  save({ ...desk, auth: { mode: 'token', token: 'tok-desk-2' } })

  const store = loadStore()
  assert.deepEqual(store.servers.map((row) => row.name), ['desk', 'nas'])
  assert.deepEqual(store.servers[0].auth, { mode: 'token', token: 'tok-desk-2' })
  assert.equal(store.current, 'nas')
})

test('a row with no name, no address or no known way in is dropped rather than half-shown', () => {
  const store = readStore(
    JSON.stringify({
      servers: [
        { name: 'good', url: 'http://nas.local:9120', auth: { mode: 'local' } },
        { url: 'http://nameless.local:9120', auth: { mode: 'local' } },
        { name: 'nourl', auth: { mode: 'local' } },
        { name: 'nomode', url: 'http://nomode.local:9120', auth: { mode: 'telepathy' } },
        { name: 'empty', url: 'http://empty.local:9120', auth: { mode: 'token', token: '' } },
        { name: 'good', url: 'http://twice.local:9120', auth: { mode: 'local' } },
      ],
      current: 'gone',
    }),
  )
  assert.deepEqual(store.servers.map((row) => row.name), ['good'])
  assert.equal(store.current, null, 'a current that is not in the list is not current')
})

test('a file that is not JSON is an empty list, not a crash', () => {
  assert.deepEqual(readStore('{not json'), { servers: [], current: null })
  assert.deepEqual(readStore(null), { servers: [], current: null })
})

test('adding and removing are pure, so a caller can try a list before it writes one', () => {
  const before = withServer({ servers: [], current: null }, desk)
  const after = withoutServer(before, 'desk')
  assert.deepEqual(before.servers.map((row) => row.name), ['desk'])
  assert.deepEqual(after, { servers: [], current: null })
})

// ── Choosing one ────────────────────────────────────────────────────────────

test('use mirrors the server into hermes.json, which is the connection the app starts on', () => {
  save(desk)
  use('desk')

  assert.equal(loadConfig().url, 'http://127.0.0.1:9120')
  assert.deepEqual(loadConfig().auth, { mode: 'token', token: 'tok-desk-1' })
  assert.equal(loadStore().current, 'desk')
  assert.equal(statSync(configPath()).mode & 0o777, 0o600)
})

test('use of a local server saves no address, so a moving gateway port does not break it', () => {
  save({ name: 'here', url: 'http://127.0.0.1:9120', auth: { mode: 'local' } })
  use('here')

  assert.equal(loadConfig().url, undefined)
  assert.deepEqual(loadConfig().auth, { mode: 'local' })
  assert.equal(authWord({ mode: 'local' }), 'ticket')
})

test('a key is mirrored where this build presents a credential by itself', () => {
  save({ name: 'keyed', url: 'http://keyed.local:9120', auth: { mode: 'key', key: 'key-1' } })
  use('keyed')

  assert.equal(loadConfig().url, 'http://keyed.local:9120')
  assert.deepEqual(loadConfig().auth, { mode: 'token', token: 'key-1' })
})

test('using a name that is not saved changes nothing and says which name', () => {
  save(desk)
  use('desk')
  assert.throws(() => use('ghost'), /No server called "ghost" is saved\./)
  assert.equal(loadConfig().url, 'http://127.0.0.1:9120')
  assert.equal(loadStore().current, 'desk')
})

test('removing the server in use clears where Vouy starts; removing another leaves it alone', () => {
  save(desk)
  save(nas)
  use('desk')

  remove('nas')
  assert.equal(loadConfig().url, 'http://127.0.0.1:9120')

  remove('desk')
  assert.equal(loadStore().current, null)
  assert.equal(loadConfig().url, undefined)
  assert.equal(loadConfig().auth, undefined)
})

test('the list shows a way in by name and never the credential itself', () => {
  save(desk)
  save(nas)
  use('nas')

  const shown = list()
  assert.deepEqual(
    shown.servers.map((row) => ({ name: row.name, auth: row.auth, current: row.current })),
    [
      { name: 'desk', auth: 'token', current: false },
      { name: 'nas', auth: 'password', current: true },
    ],
  )
  assert.equal(shown.servers[1].username, 'ada', 'a dashboard account is named')

  const printed = JSON.stringify(shown)
  for (const secret of ['tok-desk-1', 'pw-nas-1']) {
    assert.ok(!printed.includes(secret), `the list must not carry ${secret}`)
  }
})

test('the store as written is the only place a credential is named, and only its owner can read it', () => {
  save(desk)
  saveStore(withServer(loadStore(), { ...nas, auth: { mode: 'password', username: 'ada', password: 'pw-nas-1' } }))
  assert.equal(loadStore().servers.length, 2)
  assert.equal(statSync(storePath()).mode & 0o600, 0o600)
})

// ── Discovery ───────────────────────────────────────────────────────────────

test("discovery puts this machine's own gateway first and asks each address once", async () => {
  const fake = table({ 'http://127.0.0.1:9120': { needed: 'password' } })
  const found = await discover({
    gateway: async () => 'http://127.0.0.1:9120',
    saved: () => [desk],
    probe: fake.probe,
    root: silence,
    avahi: async () => [],
    lan: () => null,
    timeout: 500,
  })

  assert.deepEqual(found.map((row) => row.url), ['http://127.0.0.1:9120'])
  assert.equal(found[0].auth, 'ticket', 'this machine needs no credential at all')
  assert.equal(found[0].needs, 'open, on this machine')
  assert.equal(found[0].label, 'Hermes 1.0.8')
  assert.deepEqual(
    fake.asked.filter((url) => url === 'http://127.0.0.1:9120').length,
    1,
    'the ticket and the sweep name the same gateway, and it is asked once',
  )
})

test('saved servers come before the sweep', async () => {
  const fake = table({
    'http://nas.local:9120': { needed: 'none' },
    'http://10.0.0.5:9120': { needed: 'none' },
  })
  const found = await discover({
    gateway: async () => null,
    saved: () => [nas],
    probe: fake.probe,
    root: silence,
    avahi: async () => [],
    lan: () => '10.0.0.5',
    timeout: 500,
  })

  assert.deepEqual(
    found.map((row) => row.url),
    ['http://nas.local:9120', 'http://10.0.0.5:9120'],
    'the saved one is first, then what the sweep found',
  )
  assert.equal(found[0].auth, 'none')
  assert.equal(found[0].needs, 'open, no sign-in needed')
})

test('a saved server on this machine is the same row the sweep would find, asked once', async () => {
  const fake = table({ 'http://10.0.0.5:9120': { needed: 'none' } })
  const found = await discover({
    gateway: async () => null,
    saved: () => [{ ...nas, name: 'this box', url: 'http://10.0.0.5:9120' }],
    probe: fake.probe,
    root: silence,
    avahi: async () => [],
    lan: () => '10.0.0.5',
    timeout: 500,
  })

  assert.deepEqual(found.map((row) => row.url), ['http://10.0.0.5:9120'])
  assert.equal(fake.asked.filter((url) => url === 'http://10.0.0.5:9120').length, 1)
})

test('an address that answers as Murmur is labelled Murmur, with the password it wants', async () => {
  const fake = table({})
  const found = await discover({
    gateway: async () => null,
    saved: () => [],
    probe: fake.probe,
    root: async (url: string) => (url === 'http://10.0.0.5:18789' ? '<!doctype html><title>Murmur</title>' : null),
    avahi: async () => [],
    lan: () => '10.0.0.5',
    timeout: 500,
  })

  assert.equal(found.length, 1)
  assert.deepEqual(found[0], {
    url: 'http://10.0.0.5:18789',
    label: 'Murmur',
    kind: 'murmur',
    version: null,
    auth: 'password',
    needs: 'needs the dashboard password',
  })
})

test('an address that answers with something else says so, named after the host', async () => {
  const found = await discover({
    gateway: async () => null,
    saved: () => [],
    probe: table({}).probe,
    root: async (url: string) => (url === 'http://umbrel.local:18789' ? '<html>a printer</html>' : null),
    avahi: async () => [],
    lan: () => null,
    timeout: 500,
  })

  assert.equal(found.length, 1)
  assert.equal(found[0].kind, 'unknown')
  assert.equal(found[0].label, 'umbrel.local:18789')
  assert.equal(found[0].needs, 'answers, but not as Hermes')
})

test('a saved server whose way in is a key is said to need that key', async () => {
  const found = await discover({
    gateway: async () => null,
    saved: () => [{ name: 'keyed', url: 'http://keyed.local:9120', auth: { mode: 'key', key: 'key-1' } }],
    probe: table({ 'http://keyed.local:9120': { needed: 'token' } }).probe,
    root: silence,
    avahi: async () => [],
    lan: () => null,
    timeout: 500,
  })

  assert.equal(found.length, 1)
  assert.equal(found[0].auth, 'key')
  assert.equal(found[0].needs, 'needs its key')
})

test('mDNS rows are asked too, and a service name that says Murmur is read as Murmur', async () => {
  const found = await discover({
    gateway: async () => null,
    saved: () => [],
    probe: table({}).probe,
    root: async (url: string) => (url === 'http://box.local:9121' ? '' : null),
    avahi: async () => [{ name: 'Murmur', host: 'box.local.', port: 9121 }],
    lan: () => null,
  })

  assert.equal(found.length, 1)
  assert.equal(found[0].url, 'http://box.local:9121')
  assert.equal(found[0].kind, 'murmur')
  assert.equal(found[0].label, 'Murmur')
})

test('avahi output is read for the four fields worth asking, and nothing else', () => {
  const rows = mdnsRows(
    [
      '+;eth0;IPv4;Printer;_http._tcp;local',
      '=;eth0;IPv4;Hermes;_http._tcp;local;hermes.local;10.0.0.5;9120;',
      '=;eth0;IPv4;Living\\032Room;_http._tcp;local;tv.local;10.0.0.9;8080;"a=1"',
      '=;bad;line',
    ].join('\n'),
  )

  assert.deepEqual(rows, [
    { name: 'Hermes', host: 'hermes.local', port: 9120 },
    { name: 'Living Room', host: 'tv.local', port: 8080 },
  ])
})

test('a scan stops at its budget even when an address never answers', async () => {
  const started = Date.now()
  const found = await discover({
    gateway: async () => null,
    saved: () => [],
    // A socket that neither answers nor refuses: the scan must not wait for it.
    probe: () => new Promise<never>(() => {}),
    root: silence,
    avahi: async () => [],
    lan: () => null,
    timeout: 150,
  })

  assert.deepEqual(found, [])
  assert.ok(Date.now() - started < 1_000, 'the budget is the whole run, not one address')
})

test('the budget is a real timer, not one node may drop: a quiet scan still answers in its own process', () => {
  // With the deadline timer unref'd and a probe that never settles, nothing holds the loop: node
  // exits with the promise pending and prints nothing, which is exactly how this failed on a Mac
  // (`Promise resolution is still pending but the event loop has already resolved`).
  const script = `
    import { discover } from ${JSON.stringify(new URL('../src/servers.ts', import.meta.url).href)}
    const found = await discover({
      gateway: async () => null, saved: () => [],
      probe: () => new Promise(() => {}), root: async () => null,
      avahi: async () => [], lan: () => null, timeout: 120
    })
    console.log('resolved', JSON.stringify(found))
  `
  const child = spawnSync(process.execPath, ['--input-type=module', '-e', script], { encoding: 'utf8', timeout: 20_000 })

  assert.equal(child.status, 0, child.stderr || child.stdout)
  assert.match(child.stdout, /^resolved \[\]$/m)
})

// ── probe ───────────────────────────────────────────────────────────────────

test('probe names what answered: a Hermes and what it takes', async () => {
  const found = await probeTarget('http://127.0.0.1:9120', {
    probe: table({ 'http://127.0.0.1:9120': { needed: 'token' } }).probe,
    root: silence,
  })

  assert.deepEqual(found, {
    reachable: true,
    url: 'http://127.0.0.1:9120',
    version: '1.0.8',
    kind: 'hermes',
    auth: 'token',
    error: null,
  })
})

test('probe of a Murmur is reachable, and is not called a Hermes', async () => {
  const found = await probeTarget('http://10.0.0.5:18789', {
    probe: table({}).probe,
    root: async () => '<title>Murmur</title>',
  })
  assert.equal(found.reachable, true)
  assert.equal(found.kind, 'murmur')
  assert.equal(found.auth, 'password')
  assert.equal(found.error, null)
})

test('a dead address is reachable:false with the reason, not an omission', async () => {
  const found = await probeTarget('http://127.0.0.1:9121', { probe: table({}).probe, root: silence })

  assert.equal(found.reachable, false)
  assert.equal(found.url, 'http://127.0.0.1:9121')
  assert.equal(found.kind, 'unknown')
  assert.equal(found.version, null)
  assert.match(found.error ?? '', /Could not reach http:\/\/127\.0\.0\.1:9121/)
})

test('probe of a word that is not an address says so, without asking anything', async () => {
  const fake = table({})
  const found = await probeTarget('http://', { probe: fake.probe, root: silence })

  assert.equal(found.reachable, false)
  assert.match(found.error ?? '', /not an address/)
  assert.deepEqual(fake.asked, [])
})
