// Drives memory.ts against a scripted gateway: REST answers the dashboard's learning routes and
// `rpc` answers the journey and insight methods, so no socket or real Hermes is involved.

import { test } from 'node:test'
import assert from 'node:assert/strict'
import type { HermesApi } from '../src/types.ts'
import { RpcError } from '../src/gateway.ts'
import { detail, edit, entries, forget, frames, insights } from '../src/memory.ts'

type RestCall = { method: string; path: string; body?: unknown }
type RpcCall = { method: string; params: Record<string, unknown> }
type Answer = unknown | ((params: Record<string, unknown>) => unknown)

class FakeGateway {
  readonly restCalls: RestCall[] = []
  readonly calls: RpcCall[] = []
  private readonly rpcAnswers = new Map<string, Answer>()
  /** Answers per method, in order; the last one serves every later call of that method. */
  private readonly restAnswers = new Map<string, Answer[]>()

  answer(method: string, value: Answer): this {
    this.rpcAnswers.set(method, value)
    return this
  }

  route(method: string, value: Answer): this {
    const queued = this.restAnswers.get(method) ?? []
    queued.push(value)
    this.restAnswers.set(method, queued)
    return this
  }

  async rpc(method: string, params: Record<string, unknown> = {}): Promise<unknown> {
    this.calls.push({ method, params })
    if (!this.rpcAnswers.has(method)) throw new RpcError(-32601, `no such method: ${method}`)
    const value = this.rpcAnswers.get(method)
    if (typeof value === 'function') return (value as (p: Record<string, unknown>) => unknown)(params)
    if (value instanceof Error) throw value
    return value
  }

  async rest(method: 'GET' | 'POST' | 'PUT' | 'DELETE', path: string, body?: unknown): Promise<unknown> {
    this.restCalls.push({ method, path, body })
    const queued = this.restAnswers.get(method) ?? []
    // The last scripted answer serves every later call, which is what a re-read after a mutation needs.
    const value = queued.length > 1 ? queued.shift() : queued[0]
    if (value === undefined) throw new Error(`no scripted ${method} answer`)
    if (value instanceof Error) throw value
    if (typeof value === 'function') return (value as (p: Record<string, unknown>) => unknown)({})
    return value
  }

  api(): HermesApi {
    // The modules only use rpc/rest; the rest of the interface belongs to L1 and is not under test.
    return this as unknown as HermesApi
  }
}

const graph = () => ({
  nodes: [
    { id: 'memory:memory:0:aaaa', kind: 'memory', label: 'Prefers dashes', memorySource: 'memory', timestamp: 100 },
    { id: 'memory:profile:1:bbbb', kind: 'memory', label: 'Denver', memorySource: 'profile', timestamp: 200 },
    { id: 'deploy', kind: 'skill', label: 'deploy', timestamp: 300 },
  ],
  memory: [
    {
      source: 'memory',
      timestamp: 100,
      title: 'Prefers dashes',
      body: 'Prefers dashes\nto underscores.',
      fingerprint: 'aaaa',
    },
    { source: 'profile', timestamp: 200, title: 'Denver', body: 'Denver\nMST', fingerprint: 'bbbb' },
  ],
  edges: [],
  clusters: [],
  stats: { memory_nodes: 2 },
})

// The dashboard's REST failures are worded by L1; this is the shape memory.ts reads a status from.
const notFound = (path: string) => new Error(`Hermes answered 404 for GET ${path}.`)
const refused = (path: string) => new Error(`Hermes answered 400 for PUT ${path}.`)

// ── Entries ────────────────────────────────────────────────────────────────

test('entries maps the graph memory cards and drops the skills', async () => {
  const fake = new FakeGateway().route('GET', graph())

  const page = await entries(fake.api(), { agent: 'work' })

  assert.equal(fake.restCalls[0].method, 'GET')
  assert.equal(fake.restCalls[0].path, '/api/learning/graph?profile=work')
  assert.deepEqual(page.entries, [
    {
      id: 'memory:memory:0:aaaa',
      kind: 'memory',
      source: 'memory',
      text: 'Prefers dashes\nto underscores.',
      title: 'Prefers dashes',
      timestamp: 100,
    },
    { id: 'memory:profile:1:bbbb', kind: 'memory', source: 'profile', text: 'Denver\nMST', title: 'Denver', timestamp: 200 },
  ])
  assert.equal(page.total, 2)
  assert.equal(page.hasMore, false)
})

test('entries filters on the query before it pages', async () => {
  const fake = new FakeGateway().route('GET', graph())

  const matched = await entries(fake.api(), { agent: 'work', query: 'DENVER' })
  assert.deepEqual(
    matched.entries.map((entry) => entry.id),
    ['memory:profile:1:bbbb'],
  )
  assert.equal(matched.total, 1)

  const first = await entries(fake.api(), { agent: 'work', limit: 1 })
  assert.equal(first.entries.length, 1)
  assert.equal(first.total, 2)
  assert.equal(first.hasMore, true)

  const last = await entries(fake.api(), { agent: 'work', limit: 1, offset: 1 })
  assert.equal(last.entries[0].id, 'memory:profile:1:bbbb')
  assert.equal(last.hasMore, false)
})

test('entries reports the graph route absent when the agent exists', async () => {
  const fake = new FakeGateway()
    .route('GET', notFound('/api/learning/graph?profile=work'))
    .answer('profiles.describe', { name: 'work' })

  await assert.rejects(entries(fake.api(), { agent: 'work' }), (error: unknown) => {
    assert.ok(error instanceof RpcError)
    assert.equal(error.code, -32601)
    assert.match(error.message, /GET \/api\/learning\/graph/)
    return true
  })
})

test('entries blames the name when the profile itself is unknown', async () => {
  const fake = new FakeGateway()
    .route('GET', notFound('/api/learning/graph?profile=nope'))
    .answer('profiles.describe', new RpcError(4064, "profile 'nope' not found"))

  await assert.rejects(entries(fake.api(), { agent: 'nope' }), /No agent named 'nope'/)
})

// ── One entry ──────────────────────────────────────────────────────────────

test('detail reads one entry through the profile-scoped route', async () => {
  const fake = new FakeGateway().route('GET', {
    ok: true,
    kind: 'memory',
    id: 'memory:profile:1:bbbb',
    label: 'Denver',
    content: 'Denver\nMST',
  })

  const entry = await detail(fake.api(), { id: 'memory:profile:1:bbbb', agent: 'work' })

  assert.equal(fake.restCalls[0].path, '/api/learning/node?id=memory%3Aprofile%3A1%3Abbbb&profile=work')
  assert.equal(fake.restCalls[0].body, undefined)
  assert.deepEqual(entry, { id: 'memory:profile:1:bbbb', kind: 'memory', label: 'Denver', text: 'Denver\nMST' })
})

test('detail says plainly when the entry is gone', async () => {
  const fake = new FakeGateway().route('GET', notFound('/api/learning/node?id=x&profile=work'))
  await assert.rejects(detail(fake.api(), { id: 'x', agent: 'work' }), /No memory entry 'x' on this agent/)
})

// ── Edit and forget ────────────────────────────────────────────────────────

test('edit writes the new text and answers with a re-read of the graph', async () => {
  const updated = graph()
  updated.memory[1].body = 'Denver\nMST, mountain time'
  const fake = new FakeGateway().route('PUT', { ok: true, message: "updated 'memory:profile:1:bbbb'" }).route('GET', updated)

  const page = await edit(fake.api(), { id: 'memory:profile:1:bbbb', text: 'Denver\nMST, mountain time', agent: 'work' })

  assert.deepEqual(fake.restCalls[0], {
    method: 'PUT',
    path: '/api/learning/node?id=memory%3Aprofile%3A1%3Abbbb&profile=work',
    body: { id: 'memory:profile:1:bbbb', content: 'Denver\nMST, mountain time' },
  })
  assert.equal(fake.restCalls[1].method, 'GET', 'the answer is the fresh list, not the edit receipt')
  assert.equal(page.entries[1].text, 'Denver\nMST, mountain time')
})

test('edit refuses an empty body before it calls Hermes', async () => {
  const fake = new FakeGateway()
  await assert.rejects(edit(fake.api(), { id: 'x', text: '   ', agent: 'work' }), /delete it instead/)
  assert.deepEqual(fake.restCalls, [])
})

test('edit turns a 400 into a message about a stale list', async () => {
  const fake = new FakeGateway().route('PUT', refused('/api/learning/node'))
  await assert.rejects(edit(fake.api(), { id: 'x', text: 'new text', agent: 'work' }), /refused the edit \(400\)/)
})

test('forget deletes the entry and answers with the fresh list', async () => {
  const remaining = graph()
  remaining.nodes = remaining.nodes.filter((node) => node.id !== 'memory:profile:1:bbbb')
  remaining.memory = remaining.memory.filter((card) => card.source !== 'profile')
  const fake = new FakeGateway().route('DELETE', { ok: true, message: "removed 'memory:profile:1:bbbb'" }).route('GET', remaining)

  const page = await forget(fake.api(), { id: 'memory:profile:1:bbbb', agent: 'work' })

  assert.deepEqual(fake.restCalls[0], {
    method: 'DELETE',
    path: '/api/learning/node?id=memory%3Aprofile%3A1%3Abbbb&profile=work',
    body: { id: 'memory:profile:1:bbbb' },
  })
  assert.deepEqual(
    page.entries.map((entry) => entry.id),
    ['memory:memory:0:aaaa'],
  )
  assert.equal(page.total, 1)
})

test('forget reports the route absent when the backend cannot change memory', async () => {
  const fake = new FakeGateway().route('DELETE', notFound('/api/learning/node'))
  await assert.rejects(forget(fake.api(), { id: 'x', agent: 'work' }), (error: unknown) => {
    assert.ok(error instanceof RpcError)
    assert.equal(error.code, -32601)
    assert.match(error.message, /DELETE \/api\/learning\/node/)
    return true
  })
})

// ── Frames ─────────────────────────────────────────────────────────────────

test('frames maps the journey payload and asks for the default grid', async () => {
  const fake = new FakeGateway().answer('learning.frames', {
    frames: [
      {
        reveal: 12,
        date: '2026-12-01',
        visible: 3,
        grid: [
          [['*', 'skill', 0.9, '#fff'], ['·', 'memory']],
          ['not a row'],
        ],
        labels: [{ row: 0, col: 0, text: 'deploy' }],
      },
    ],
    legend: [{ glyph: '*', label: 'skill', style: 'skill', color: '#fff' }],
    categories: [{ glyph: '·', label: 'memory' }],
    buckets: [
      {
        index: 0,
        label: 'December',
        date: '2026-12-01',
        skills: 1,
        memories: 2,
        total: 3,
        nodes: [{ id: 'deploy', glyph: '*', label: 'deploy', body: 'shipping' }],
      },
    ],
    summary: ['2 memories', 7, '1 skill'],
    axis: { start: '2026-12-01', end: '2026-12-22' },
    count: 1,
    cols: 80,
    rows: 24,
  })

  const journey = await frames(fake.api(), { agent: 'work' })

  assert.deepEqual(fake.calls[0], {
    method: 'learning.frames',
    params: { cols: 80, rows: 24, frames: 48 },
  })
  assert.equal(journey.frames[0].reveal, 12)
  assert.deepEqual(
    journey.frames[0].grid,
    [
      [
        ['*', 'skill', 0.9, '#fff'],
        ['·', 'memory'],
      ],
      [],
    ],
    'a row with nothing readable stays in place as a blank line',
  )
  assert.deepEqual(journey.legend, [{ glyph: '*', label: 'skill', style: 'skill', color: '#fff' }])
  assert.deepEqual(journey.summary, ['2 memories', '1 skill'])
  assert.deepEqual(journey.axis, { start: '2026-12-01', end: '2026-12-22' })
  assert.equal(journey.buckets[0].total, 3)
  assert.equal(journey.buckets[0].nodes[0].body, 'shipping')
})

test('frames names the missing feature when the backend has no journey', async () => {
  const fake = new FakeGateway()
  await assert.rejects(frames(fake.api(), { agent: 'work' }), (error: unknown) => {
    assert.ok(error instanceof RpcError)
    assert.equal(error.code, -32601)
    assert.match(error.message, /learning\.frames/)
    return true
  })
})

// ── Insights ───────────────────────────────────────────────────────────────

test('insights asks for the named profile over the period given', async () => {
  const fake = new FakeGateway().answer('insights.get', { days: 7, sessions: 4, messages: 91 })

  const numbers = await insights(fake.api(), { agent: 'work', days: 7 })

  assert.deepEqual(fake.calls[0], { method: 'insights.get', params: { profile: 'work', days: 7 } })
  assert.deepEqual(numbers, { days: 7, sessions: 4, messages: 91 })
})

test('insights reports the feature absent rather than zero', async () => {
  const fake = new FakeGateway()
  await assert.rejects(insights(fake.api(), { agent: 'work' }), (error: unknown) => {
    assert.ok(error instanceof RpcError)
    assert.equal(error.code, -32601)
    assert.match(error.message, /insights\.get/)
    return true
  })
})
