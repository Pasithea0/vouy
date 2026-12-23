// What an agent remembers, and how the user changes it.
//
// Hermes keeps memory two ways: the learning graph (skills and memory entries with ids that can
// be opened, edited and deleted) and the rendered frames the journey view walks through. The
// graph is read over the dashboard's REST routes because only those take a `profile`: the
// `learning.*` socket methods act on the gateway's own home, so editing another agent's memory
// through them would rewrite the wrong profile's file. Nothing here is cached; every call reads
// Hermes afresh and every mutation hands back the new list.

import type { HermesApi } from './types.ts'
import { RpcError, isMissingMethod } from './gateway.ts'

/** JSON-RPC "method not found": the backend predates the feature. */
const ABSENT = -32601

/** What `profiles.describe` answers for a name the gateway does not have. */
const PROFILE_NOT_FOUND = 4064

/** A feature this backend does not carry. `code` stays -32601 so callers can tell it from a failure. */
function absent(feature: string, method: string): RpcError {
  return new RpcError(ABSENT, `${feature} is not available from this Hermes: it has no ${method}.`)
}

async function callRpc(
  api: HermesApi,
  method: string,
  params: Record<string, unknown>,
  feature: string,
): Promise<Record<string, unknown>> {
  try {
    const out = await api.rpc(method, params)
    return isRecord(out) ? out : {}
  } catch (error) {
    if (isMissingMethod(error)) throw absent(feature, method)
    throw error
  }
}

// ── Entries ────────────────────────────────────────────────────────────────

/** One thing an agent remembers. `kind` is the graph's node kind (`memory` here). */
export type MemoryEntry = {
  /** The id Hermes wants back for an edit or a delete: `memory:<source>:<index>:<fingerprint>`. */
  id: string
  kind: string
  /** `memory` for MEMORY.md, `profile` for USER.md. */
  source: string
  /** The entry as Hermes stores it, which is what an edit replaces. */
  text: string
  /** The first line, which is the entry's own heading. */
  title: string
  /** Seconds since the epoch, as Hermes reports it. */
  timestamp?: number
}

export type EntriesInput = {
  agent: string
  /** Filter on the entry's heading and body, case-insensitive. Applied before paging. */
  query?: string
  limit?: number
  offset?: number
}

export type Entries = {
  entries: MemoryEntry[]
  /** How many entries matched, before the page was cut. */
  total: number
  hasMore: boolean
}

/** The agent's memory entries in the order Hermes keeps them, filtered and paged here. */
export async function entries(api: HermesApi, input: EntriesInput): Promise<Entries> {
  const agent = input.agent.trim()
  if (!agent) throw new Error('entries needs an agent name.')
  const graph = await readGraph(api, agent)
  const cards = records(graph.memory)
  const nodes = records(graph.nodes).filter((node) => text(node.kind) === 'memory')

  const all: MemoryEntry[] = []
  for (let index = 0; index < nodes.length; index++) {
    const node = nodes[index]
    const id = text(node.id)
    // Without an id the entry can be shown but never opened or edited; Hermes always sends one.
    if (!id) continue
    // The graph's memory cards and its memory nodes are built in one pass over the same entries,
    // so they line up. The label is the fallback if a backend ever reorders them.
    const card = cards[index] ?? cards.find((candidate) => text(candidate.title) === text(node.label))
    const body = text(card?.body) ?? text(node.label) ?? ''
    all.push({
      id,
      kind: 'memory',
      source: text(card?.source) ?? text(node.memorySource) ?? 'memory',
      text: body,
      title: text(card?.title) ?? text(node.label) ?? body.split('\n')[0].slice(0, 80),
      timestamp: count(card?.timestamp) ?? count(node.timestamp),
    })
  }

  const query = input.query?.trim().toLowerCase()
  const matched = query
    ? all.filter((entry) => `${entry.title}\n${entry.source}\n${entry.text}`.toLowerCase().includes(query))
    : all

  const offset = Math.max(0, Math.floor(input.offset ?? 0))
  const limit = input.limit === undefined ? matched.length : Math.max(0, Math.floor(input.limit))
  const page = matched.slice(offset, offset + limit)
  return { entries: page, total: matched.length, hasMore: offset + page.length < matched.length }
}

export type MemoryEntryDetail = {
  id: string
  kind?: string
  label?: string
  /** The full body, which is what an edit prefill shows. */
  text: string
}

/** One entry in full. The profile is named because the route scopes by it. */
export async function detail(api: HermesApi, input: { id: string; agent?: string }): Promise<MemoryEntryDetail> {
  const id = input.id.trim()
  if (!id) throw new Error('detail needs a memory id.')
  const out = await nodeCall(api, 'GET', id, input.agent)
  return {
    id: text(out.id) ?? id,
    kind: text(out.kind),
    label: text(out.label),
    text: text(out.content) ?? '',
  }
}

/**
 * Replace one entry's text. Hermes refuses an empty body (an entry is deleted, not blanked), so
 * that is refused here first rather than as a failed round trip.
 */
export async function edit(
  api: HermesApi,
  input: { id: string; text: string; agent: string },
): Promise<Entries> {
  const id = input.id.trim()
  const agent = input.agent.trim()
  if (!id) throw new Error('edit needs a memory id.')
  if (!agent) throw new Error('edit needs an agent name.')
  if (!input.text.trim()) throw new Error('An entry cannot be emptied; delete it instead.')
  await nodeCall(api, 'PUT', id, agent, { id, content: input.text })
  // The graph is rebuilt from what Hermes now has, which is the only honest answer to an edit.
  return entries(api, { agent })
}

/** Forget one entry. Skills in the graph are archived by Hermes; memory entries are removed. */
export async function forget(api: HermesApi, input: { id: string; agent: string }): Promise<Entries> {
  const id = input.id.trim()
  const agent = input.agent.trim()
  if (!id) throw new Error('forget needs a memory id.')
  if (!agent) throw new Error('forget needs an agent name.')
  await nodeCall(api, 'DELETE', id, agent, { id })
  return entries(api, { agent })
}

// ── Frames ─────────────────────────────────────────────────────────────────

/** One run of glyphs: `[text, styleKey, alpha?, hexOverride?]`, as Hermes renders it. */
export type FrameCell = [text: string, style: string, alpha?: number, hex?: string]

export type MemoryFrame = {
  reveal: number
  date: string
  visible: number
  grid: FrameCell[][]
  labels: Record<string, unknown>[]
}

export type FrameLegend = { glyph: string; label: string; style?: string; color?: string }

export type FrameBucket = {
  index: number
  label: string
  date: string
  skills: number
  memories: number
  total: number
  nodes: { id: string; glyph?: string; label?: string; fullLabel?: string; meta?: string; body?: string }[]
}

export type MemoryFrames = {
  frames: MemoryFrame[]
  legend: FrameLegend[]
  categories: FrameLegend[]
  buckets: FrameBucket[]
  summary: string[]
  axis: { start: string; end: string }
  count: number
  cols: number
  rows: number
}

export type FramesInput = {
  /**
   * Accepted for callers that already know which agent they are showing, but `learning.frames`
   * has no profile parameter: Hermes renders the graph of the home its gateway runs on. The
   * profile-scoped read of the same material is `entries`.
   */
  agent?: string
  cols?: number
  rows?: number
  frames?: number
}

/** The pre-rendered journey frames Hermes draws from its learning graph. */
export async function frames(api: HermesApi, input: FramesInput = {}): Promise<MemoryFrames> {
  const params: Record<string, unknown> = { cols: input.cols ?? 80, rows: input.rows ?? 24, frames: input.frames ?? 48 }
  const out = await callRpc(api, 'learning.frames', params, 'The memory journey')
  const axis: Record<string, unknown> = isRecord(out.axis) ? out.axis : {}
  return {
    frames: records(out.frames).map((frame) => ({
      reveal: count(frame.reveal) ?? 0,
      date: text(frame.date) ?? '',
      visible: count(frame.visible) ?? 0,
      grid: rowsOf(frame.grid),
      labels: records(frame.labels),
    })),
    legend: legendsOf(out.legend),
    categories: legendsOf(out.categories),
    buckets: records(out.buckets).map((bucket) => ({
      index: count(bucket.index) ?? 0,
      label: text(bucket.label) ?? '',
      date: text(bucket.date) ?? '',
      skills: count(bucket.skills) ?? 0,
      memories: count(bucket.memories) ?? 0,
      total: count(bucket.total) ?? 0,
      nodes: records(bucket.nodes).map((node) => ({
        id: text(node.id) ?? '',
        glyph: text(node.glyph),
        label: text(node.label),
        fullLabel: text(node.fullLabel),
        meta: text(node.meta),
        body: text(node.body),
      })),
    })),
    summary: Array.isArray(out.summary) ? out.summary.filter((line): line is string => typeof line === 'string') : [],
    axis: { start: text(axis.start) ?? '', end: text(axis.end) ?? '' },
    count: count(out.count) ?? 0,
    cols: count(out.cols) ?? 0,
    rows: count(out.rows) ?? 0,
  }
}

// ── Insights ───────────────────────────────────────────────────────────────

export type MemoryInsights = { days: number; sessions: number; messages: number }

/** How much this agent has been used lately; the memory screen's header numbers. */
export async function insights(api: HermesApi, input: { agent: string; days?: number }): Promise<MemoryInsights> {
  const agent = input.agent.trim()
  if (!agent) throw new Error('insights needs an agent name.')
  const params: Record<string, unknown> = { profile: agent }
  if (input.days !== undefined) params.days = input.days
  const out = await callRpc(api, 'insights.get', params, 'Agent insights')
  return { days: count(out.days) ?? 0, sessions: count(out.sessions) ?? 0, messages: count(out.messages) ?? 0 }
}

// ── The dashboard routes ───────────────────────────────────────────────────

/**
 * The learning graph for one profile. `/api/learning/graph` is the only profile-scoped list of
 * memory entries; the `learning.*` methods answer for the gateway's own home.
 */
async function readGraph(api: HermesApi, agent: string): Promise<Record<string, unknown>> {
  let out: unknown
  try {
    out = await api.rest('GET', `/api/learning/graph?profile=${encodeURIComponent(agent)}`)
  } catch (error) {
    const status = restStatus(error)
    if (status === 404 || status === 405) throw await graphAbsent(api, agent, error)
    throw error
  }
  if (!isRecord(out)) throw new Error(`Hermes returned no learning graph for '${agent}'.`)
  return out
}

/**
 * A 404 from the graph route means either an unknown profile (the route scopes by it) or a
 * backend that never had the route. The roster says which, so the caller gets the right answer
 * instead of a guess dressed up as one.
 */
async function graphAbsent(api: HermesApi, agent: string, cause: unknown): Promise<Error> {
  try {
    await api.rpc('profiles.describe', { name: agent })
  } catch (error) {
    if (isMissingMethod(error)) return absent('Reading agent memory', 'GET /api/learning/graph')
    if (error instanceof RpcError && error.code === PROFILE_NOT_FOUND) {
      return new Error(`No agent named '${agent}'.`)
    }
    return cause instanceof Error ? cause : new Error(String(cause))
  }
  return absent('Reading agent memory', 'GET /api/learning/graph')
}

function nodePath(id: string, agent?: string): string {
  const query = new URLSearchParams({ id })
  if (agent) query.set('profile', agent)
  return `/api/learning/node?${query.toString()}`
}

async function nodeCall(
  api: HermesApi,
  method: 'GET' | 'PUT' | 'DELETE',
  id: string,
  agent: string | undefined,
  body?: unknown,
): Promise<Record<string, unknown>> {
  try {
    const out = await api.rest(method, nodePath(id, agent), body)
    return isRecord(out) ? out : {}
  } catch (error) {
    const status = restStatus(error)
    if (status === 404 || status === 405) {
      // The GET route answers 404 for an id it does not hold, so that is what this says. A
      // backend with no route at all answers the same way; the graph read fails first there.
      if (method === 'GET') throw new Error(`No memory entry '${id}' on this agent.`)
      throw absent('Changing agent memory', `${method} /api/learning/node`)
    }
    if (status === 400) {
      // Hermes's own reason for a refusal is in the response body, which `rest` does not hand
      // back; the common cause is a stale id, so say that and leave the retry to the user.
      const verb = method === 'PUT' ? 'edit' : 'delete'
      throw new Error(
        `Hermes refused the ${verb} (400). If the entry changed since this list was read, ` +
          're-read the agent memory and try again.',
      )
    }
    throw error
  }
}

/** The status out of `HermesApi.rest`'s failure, which is worded `Hermes answered <status> for …`. */
function restStatus(error: unknown): number | undefined {
  if (!(error instanceof Error)) return undefined
  const found = error.message.match(/answered (\d{3})\b/)
  return found ? Number(found[1]) : undefined
}

// ── Mapping ────────────────────────────────────────────────────────────────

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null
}

function records(value: unknown): Record<string, unknown>[] {
  if (!Array.isArray(value)) return []
  return value.filter(isRecord)
}

function text(value: unknown): string | undefined {
  return typeof value === 'string' ? value : undefined
}

function count(value: unknown): number | undefined {
  return typeof value === 'number' && Number.isFinite(value) ? value : undefined
}

/** One frame's rows, each row a list of draw runs. A malformed run is dropped, not guessed at. */
function rowsOf(value: unknown): FrameCell[][] {
  if (!Array.isArray(value)) return []
  // Rows are screen lines, so their number and order carry the picture: a row we cannot read
  // stays as a blank line rather than vanishing and shifting everything below it.
  return value.map((row) =>
    !Array.isArray(row)
      ? []
      : (row as unknown[])
          .filter(Array.isArray)
          .map((cell) => {
            const run = cell as unknown[]
            const out: FrameCell = [typeof run[0] === 'string' ? run[0] : '', typeof run[1] === 'string' ? run[1] : '']
            if (typeof run[2] === 'number') out[2] = run[2]
            if (typeof run[3] === 'string') out[3] = run[3]
            return out
          }),
  )
}

function legendsOf(value: unknown): FrameLegend[] {
  return records(value)
    .filter((item) => typeof item.label === 'string')
    .map((item) => ({
      glyph: typeof item.glyph === 'string' ? item.glyph : '',
      label: String(item.label),
      style: typeof item.style === 'string' ? item.style : undefined,
      color: typeof item.color === 'string' ? item.color : undefined,
    }))
}
