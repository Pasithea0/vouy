// The index mirror, against temp directories: the bytes it writes are the app's own (it compares a
// crc32c over the line), so most of this file is about the exact line and about writing nothing
// twice. No gateway: `fetchChats` is driven through a stub that answers like `session.list` does.

import assert from 'node:assert/strict'
import { mkdtempSync, readFileSync, rmSync, statSync, writeFileSync, existsSync, mkdirSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { after, test } from 'node:test'
import {
  crc32c,
  fetchChats,
  formatEvent,
  isPlaceholderTitle,
  mirror,
  mirrorRowOf,
  putLine,
} from '../src/index-mirror.ts'

const homes: string[] = []

function home(): string {
  const root = mkdtempSync(join(tmpdir(), 'vouy-index-'))
  homes.push(root)
  return root
}

after(() => {
  for (const root of homes) rmSync(root, { recursive: true, force: true })
})

function lines(root: string): string[] {
  return readFileSync(join(root, 'index.jsonl'), 'utf8').split('\n').filter((line) => line !== '')
}

/**
 * crc32c as app/src/import.rs:112 computes it: one bit at a time, no table. Deliberately a second
 * implementation, so a table that is subtly wrong cannot agree with itself.
 */
function referenceCrc(body: string): string {
  let crc = 0xffffffff
  for (const byte of Buffer.from(body, 'utf8')) {
    crc = (crc ^ byte) >>> 0
    for (let bit = 0; bit < 8; bit++) crc = (crc & 1) !== 0 ? ((crc >>> 1) ^ 0x82f63b78) >>> 0 : crc >>> 1
  }
  return ((crc ^ 0xffffffff) >>> 0).toString(16).padStart(8, '0')
}

/** A stored-feed row: the shape Hermes actually answers, float seconds and snake_case included. */
function storedRow(overrides: Record<string, unknown> = {}): Record<string, unknown> {
  return {
    id: 'local-a',
    session_id: 'local-a',
    title: 'Fix Silo mounts',
    cwd: '/opt/data/dev',
    workspace: '/opt/data/dev',
    started_at: 1798007456.113737,
    last_active_at: 1798007520.5,
    message_count: 4,
    ...overrides,
  }
}

// ── The line itself ─────────────────────────────────────────────────────────

test('a put line is the app\'s own line, crc included', () => {
  const line = putLine({
    id: 'local-a',
    title: 'Fix Silo mounts',
    workspace: '/opt/data/dev',
    created: 1798007456114,
    updated: 1798007520500,
    turns: 4,
  })
  // Written out in full, in the app's field order (threads.rs:217): the crc covers these bytes, so
  // a different order would be a different line even though the app would parse it the same.
  const body =
    '{"op":"put","id":"local-a","role":"root","host":"app","title":"Fix Silo mounts",' +
    '"workspace":"/opt/data/dev","origin":"/opt/data/dev","created":1798007456114,' +
    '"updated":1798007520500,"turns":4,"opened":[0,0,0,0,0]'
  assert.equal(line, `${body},"crc":"${referenceCrc(body)}"}\n`)
})

test('crc32c answers the check value and the empty string', () => {
  // The published check value of crc32c: 123456789 in ASCII is 0xE3069283.
  assert.equal(crc32c('123456789'), 0xe3069283)
  assert.equal(crc32c(''), 0)
  assert.equal(formatEvent('{"op":"put","id":"x"'), `{"op":"put","id":"x","crc":"${referenceCrc('{"op":"put","id":"x"')}"}\n`)
})

test('a chat with a named agent carries it, and the default profile does not', () => {
  assert.equal(mirrorRowOf({ id: 's1', title: 'T', cwd: '/w', profile: 'work' })?.agent, 'work')
  assert.equal(mirrorRowOf({ id: 's1', title: 'T', cwd: '/w', profile: 'default' })?.agent, undefined)
})

test('both shapes normalise: api.chats() in seconds and the stored feed in float seconds', () => {
  const fromChats = mirrorRowOf({ id: 's1', title: 'T', startedAt: 1_700_000_000, messageCount: 2 })
  assert.deepEqual(fromChats, { id: 's1', title: 'T', workspace: '', agent: undefined, created: 1_700_000_000_000, updated: 1_700_000_000_000, turns: 2 })
  const fromFeed = mirrorRowOf(storedRow())
  assert.equal(fromFeed?.created, 1798007456114)
  assert.equal(fromFeed?.updated, 1798007520500)
  assert.equal(fromFeed?.turns, 4)
  assert.equal(fromFeed?.workspace, '/opt/data/dev')
  // A timestamp already in milliseconds is left alone; one turn is the floor for a chat that exists.
  assert.equal(mirrorRowOf({ id: 's2', title: 'T', updated_at: 1798007520500, message_count: 0 })?.updated, 1798007520500)
  assert.equal(mirrorRowOf({ id: 's2', title: 'T', message_count: 0 })?.turns, 1)
  assert.equal(mirrorRowOf({ title: 'no id' }), null)
})

test('the placeholder rule is the app\'s list of names', () => {
  for (const title of ['', '   ', '<task>', 'New Chat', 'untitled', 'Untitled Session', 'new task']) {
    assert.equal(isPlaceholderTitle(title), true, title)
  }
  for (const title of ['Fix mounts', 'Untitled thoughts on tea']) assert.equal(isPlaceholderTitle(title), false, title)
})

// ── Writing, and not writing ────────────────────────────────────────────────

test('a fresh index gets one row per chat, in the order Hermes listed them', () => {
  const root = join(home(), 'v2')
  const result = mirror([storedRow(), storedRow({ id: 'local-b', title: 'Tea essay', message_count: 2 })], { root })
  assert.deepEqual(result, { added: 2, updated: 0, skipped: 0 })
  const written = lines(root)
  assert.equal(written.length, 2)
  assert.match(written[0], /^\{"op":"put","id":"local-a",.*"crc":"[0-9a-f]{8}"\}$/)
  assert.match(written[1], /"id":"local-b"/)
  // Nothing at all for a transcript: the app loads one over ACP, so only the index is ours.
  assert.equal(existsSync(join(root, 'log.jsonl')), false)
})

test('the directory is 0700 and the file 0600: titles name what the user was doing', () => {
  const root = join(home(), 'v2')
  mirror([storedRow()], { root })
  assert.equal(statSync(root).mode & 0o777, 0o700)
  assert.equal(statSync(join(root, 'index.jsonl')).mode & 0o777, 0o600)
})

test('a placeholder title or a chat with no id is skipped, never written', () => {
  const root = join(home(), 'v2')
  const result = mirror(
    [
      storedRow({ title: 'New chat' }),
      storedRow({ id: 'local-b', title: '' }),
      storedRow({ id: 'local-c', title: '<environment_context> hi' }),
      { title: 'no id at all', cwd: '/opt/data/dev' },
    ],
    { root },
  )
  assert.deepEqual(result, { added: 0, updated: 0, skipped: 4 })
  assert.equal(existsSync(join(root, 'index.jsonl')), false)
})

test('a chat with no folder is listed under home rather than dropped', () => {
  // Sessions started from the CLI or a chat platform carry no cwd; dropping them would hide a third
  // of a real history. The app groups an empty workspace under an unnamed project, so home is the
  // least surprising label.
  const root = join(home(), 'v2')
  const result = mirror([storedRow({ id: 'local-d', title: 'From telegram', cwd: '', workspace: '' })], {
    root,
    home: '/home/lucian',
  })
  assert.deepEqual(result, { added: 1, updated: 0, skipped: 0 })
  const row = JSON.parse(readFileSync(join(root, 'index.jsonl'), 'utf8').trim())
  assert.equal(row.workspace, '/home/lucian')
  assert.equal(row.title, 'From telegram')
})

test('a second run over the same chats writes not one byte', () => {
  const root = join(home(), 'v2')
  const chats = [storedRow(), storedRow({ id: 'local-b', title: 'Tea essay' })]
  assert.deepEqual(mirror(chats, { root }), { added: 2, updated: 0, skipped: 0 })
  const first = readFileSync(join(root, 'index.jsonl'), 'utf8')
  assert.deepEqual(mirror(chats, { root }), { added: 0, updated: 0, skipped: 0 })
  assert.equal(readFileSync(join(root, 'index.jsonl'), 'utf8'), first)
})

test('a changed title appends exactly one new line for that id', () => {
  const root = join(home(), 'v2')
  mirror([storedRow()], { root })
  const before = lines(root)
  const result = mirror([storedRow({ title: 'Fix Silo mounts for good', last_active_at: 1798007600 })], { root })
  assert.deepEqual(result, { added: 0, updated: 1, skipped: 0 })
  const after = lines(root)
  assert.equal(after.length, before.length + 1)
  assert.equal(after[0], before[0], 'the old line is history and stays where it is')
  assert.match(after[1], /"title":"Fix Silo mounts for good"/)
  // The last line per id wins, which is the rule the app reads by.
  assert.match(after.at(-1) as string, /"updated":1798007600000/)
})

test('a del line earlier in the file keeps the row gone until its chat is live again', () => {
  const root = join(home(), 'v2')
  const live = putLine({
    id: 'local-a',
    title: 'Fix Silo mounts',
    workspace: '/opt/data/dev',
    created: 1798007456114,
    updated: 1798007520500,
    turns: 4,
  })
  mkdirSync(root, { recursive: true })
  const deleted = `{"op":"del","id":"local-a","crc":"${referenceCrc('{"op":"del","id":"local-a"')}"}\n`
  writeFileSync(join(root, 'index.jsonl'), live + deleted)

  // A chat Hermes no longer lists is left alone: replaying the file must not bring it back.
  assert.deepEqual(mirror([], { root }), { added: 0, updated: 0, skipped: 0 })
  assert.equal(lines(root).length, 2)

  // A chat that is still live is put again, because the mirror is only ever about live chats.
  assert.deepEqual(mirror([storedRow()], { root }), { added: 1, updated: 0, skipped: 0 })
  assert.equal(lines(root).length, 3)
  assert.match(lines(root).at(-1) as string, /^\{"op":"put","id":"local-a"/)
})

test('a truncated last line is stepped over, not repaired and not fatal', () => {
  const root = join(home(), 'v2')
  mkdirSync(root, { recursive: true })
  const good = putLine({
    id: 'local-old',
    title: 'Old chat',
    workspace: '/opt/data/dev',
    created: 1,
    updated: 2,
    turns: 1,
  })
  // What an interrupted writer leaves behind: a line with no closing brace and no newline.
  writeFileSync(join(root, 'index.jsonl'), `${good}{"op":"put","id":"local-bro`)

  // The broken line names an id, so the row is not counted as present; the app skips the line too.
  assert.deepEqual(mirror([storedRow({ id: 'local-bro' })], { root }), { added: 1, updated: 0, skipped: 0 })
  const written = readFileSync(join(root, 'index.jsonl'), 'utf8')
  assert.ok(written.startsWith(`${good}{"op":"put","id":"local-bro\n`), 'the broken line was not rewritten')
  const all = written.split('\n').filter(Boolean)
  assert.equal(all.length, 3)
  assert.equal(JSON.parse(all[0]).id, 'local-old')
  assert.equal(JSON.parse(all[2]).id, 'local-bro')
  // The good line before the break is still a row: a chat whose state moved updates in place.
  assert.deepEqual(mirror([storedRow({ id: 'local-old', title: 'Old chat' })], { root }), { added: 0, updated: 1, skipped: 0 })
})

test('a row whose title and time match is not written again, even after other rows arrive', () => {
  const root = join(home(), 'v2')
  mirror([storedRow()], { root })
  assert.deepEqual(mirror([storedRow({ id: 'local-b', title: 'Tea essay' })], { root }), { added: 1, updated: 0, skipped: 0 })
  assert.deepEqual(mirror([storedRow(), storedRow({ id: 'local-b', title: 'Tea essay' })], { root }), { added: 0, updated: 0, skipped: 0 })
})

// ── Asking Hermes ───────────────────────────────────────────────────────────

test('fetchChats asks for the stored picker feed and follows its cursor', async () => {
  const calls: { method: string; params?: Record<string, unknown> }[] = []
  const pages = [
    { sessions: [storedRow()], next_cursor: 'c1' },
    { sessions: [storedRow({ id: 'local-b' })] },
  ]
  const api = {
    rpc: (method: string, params?: Record<string, unknown>) => {
      calls.push({ method, params })
      return Promise.resolve(pages[calls.length - 1])
    },
  }

  const rows = await fetchChats(api, { profile: 'work', limit: 10 })
  assert.equal(rows.length, 2)
  assert.deepEqual(calls[0], {
    method: 'session.list',
    params: { scope: 'stored', picker: true, limit: 10, profile: 'work' },
  })
  assert.deepEqual(calls[1].params, { scope: 'stored', picker: true, limit: 9, profile: 'work', cursor: 'c1' })
})

test('fetchChats stops on a repeated cursor instead of looping', async () => {
  let calls = 0
  const api = {
    rpc: () => {
      calls++
      return Promise.resolve({ sessions: [storedRow()], next_cursor: 'same' })
    },
  }
  const rows = await fetchChats(api, { limit: 50 })
  assert.equal(rows.length, 1, 'the same session arriving twice is kept once')
  assert.equal(calls, 2, 'one page past the first cursor, then the repeat ends the walk')
})

test('the crc the module writes is the one the app\'s bit loop would compute', () => {
  const root = join(home(), 'v2')
  mirror([storedRow()], { root })
  const line = lines(root)[0]
  const match = /^(.*),"crc":"([0-9a-f]{8})"\}$/.exec(line)
  assert.ok(match, `not a put line: ${line}`)
  assert.equal(match[2], referenceCrc(match[1]))
})

// ── The command ─────────────────────────────────────────────────────────────

/** `vouy-hermes index` with a stub gateway, so the verb is checked without a Hermes. */
async function runIndex(root: string, argv: string[]): Promise<{ code: number; out: string; params: Record<string, unknown>[] }> {
  const { runCli } = await import('../src/cli.ts')
  const params: Record<string, unknown>[] = []
  const out: string[] = []
  const api = {
    connection: { url: 'http://fake.local:9120', auth: 'local', sameMachine: true },
    rpc: (method: string, given?: Record<string, unknown>) => {
      params.push({ method, ...given })
      const page = method === 'session.list' ? { sessions: [storedRow(), storedRow({ id: 'local-b', title: 'Tea essay' })] } : {}
      return Promise.resolve(page)
    },
    chats: () => Promise.reject(new Error('chats() has no folder: index must not use it')),
    close: () => undefined,
  }
  const code = await runCli(argv, {
    connect: () => Promise.resolve(api as never),
    resolve: () => ({ auth: { mode: 'local' } as const }),
    indexRoot: () => root,
    out: (text) => out.push(text),
    err: (text) => out.push(text),
  })
  return { code, out: out.join(''), params }
}

test('the index verb mirrors into the root it was handed and says what it did', async () => {
  const root = join(home(), 'v2')
  const first = await runIndex(root, ['index', '--agent', 'work', '--limit', '5'])
  assert.equal(first.code, 0)
  assert.equal(first.out, 'index: 2 added, 0 updated\n')
  assert.deepEqual(first.params[0], { method: 'session.list', scope: 'stored', picker: true, limit: 5, profile: 'work' })

  const second = await runIndex(root, ['index'])
  assert.equal(second.code, 0)
  assert.equal(second.out, 'index: 0 added, 0 updated\n', 'the second run has nothing to add')
  assert.equal(lines(root).length, 2)
})

test('the index verb answers one JSON document with --json', async () => {
  const root = join(home(), 'v2')
  const { out } = await runIndex(root, ['index', '--json'])
  const doc = JSON.parse(out.trim()) as { ok: boolean; data: Record<string, unknown> }
  assert.equal(doc.ok, true)
  assert.deepEqual(
    { root: doc.data.root, chats: doc.data.chats, added: doc.data.added, updated: doc.data.updated, skipped: doc.data.skipped },
    { root, chats: 2, added: 2, updated: 0, skipped: 0 },
  )
})

test('listing chats also refreshes the index, and a feed that refuses does not break the listing', async () => {
  const { runCli } = await import('../src/cli.ts')
  const root = join(home(), 'v2')
  const listing = [
    { id: 'local-a', profile: 'default', title: 'Reply with BINARY-OK', source: 'local', startedAt: 1798007456, messageCount: 2, running: false },
  ]
  const run = async (rpc: () => Promise<unknown>) => {
    const out: string[] = []
    const code = await runCli(['chats', '--limit', '5'], {
      connect: () =>
        Promise.resolve({ connection: { url: 'http://fake.local:9120', auth: 'local', sameMachine: true }, rpc, chats: () => Promise.resolve(listing), close: () => undefined } as never),
      resolve: () => ({ auth: { mode: 'local' } as const }),
      indexRoot: () => root,
      out: (text) => out.push(text),
      err: (text) => out.push(text),
    })
    return { code, out: out.join('') }
  }

  const answered = await run(() => Promise.resolve({ sessions: [storedRow()] }))
  assert.equal(answered.code, 0)
  assert.match(answered.out, /Reply with BINARY-OK/)
  assert.equal(lines(root).length, 1, 'the chat list printed above is also what the sidebar can now read')

  // The same command on a Hermes that refuses that feed still prints its list and exits 0.
  const refused = await run(() => Promise.reject(new Error('permission_denied')))
  assert.equal(refused.code, 0)
  assert.match(refused.out, /Reply with BINARY-OK/)
  assert.ok(!refused.out.includes('permission_denied'))
  assert.equal(lines(root).length, 1)
})
