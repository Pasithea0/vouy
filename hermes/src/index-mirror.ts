// Keeping Vouy's session index current with the chats Hermes holds.
//
// The app's sidebar, its search and Settings → Usage never ask ACP for a list: they read
// `~/.vouy/sessions/v2/index.jsonl`, an append-only log of `put` / `del` lines where the last line
// for an id wins (app/src/threads.rs:226-287). Only the retired engine wrote it, so with this
// backend the list would stay empty while Hermes holds the conversations. This module writes the
// same lines the app writes, in the same format, so the existing UI lists real chats again.
//
// Nothing else is mirrored on purpose: no `log.jsonl` of transcripts. The app opens a chat through
// ACP `session/load`, which resumes the Hermes session by id, so the transcript stays in Hermes and
// only the rows the sidebar needs live here.

import { chmodSync, mkdirSync, readFileSync, statSync, appendFileSync } from 'node:fs'
import { homedir } from 'node:os'
import { join } from 'node:path'

/** Where the app looks by default: `dirs::home_dir()` joined with this. */
export const INDEX_DIR = '.vouy/sessions/v2'

/** Hermes refuses a `session.list` page wider than this. */
const MAX_PAGE = 200

/** The host the app stamps on rows it writes itself (threads.rs:218). */
const HOST = 'app'

export function defaultIndexRoot(): string {
  return join(homedir(), INDEX_DIR)
}

// ── crc32c, byte for byte what app/src/import.rs:112 computes ────────────────

/** Castagnoli, reflected: poly 0x82F6_3B78 read from the low bit, as the app's bit loop does. */
const CRC32C_TABLE = (() => {
  const table = new Uint32Array(256)
  for (let index = 0; index < 256; index++) {
    let crc = index
    for (let bit = 0; bit < 8; bit++) crc = (crc & 1) !== 0 ? (crc >>> 1) ^ 0x82f63b78 : crc >>> 1
    table[index] = crc >>> 0
  }
  return table
})()

export function crc32c(bytes: Uint8Array | string): number {
  const data = typeof bytes === 'string' ? new TextEncoder().encode(bytes) : bytes
  let crc = 0xffffffff
  for (const byte of data) crc = (crc >>> 8) ^ CRC32C_TABLE[(crc ^ byte) & 0xff]
  return (crc ^ 0xffffffff) >>> 0
}

/**
 * One index line: the JSON body without its closing brace, `,"crc":"…"}` and a newline. The crc
 * covers exactly the bytes before it, which is why the body is built by hand rather than
 * stringified twice (app/src/import.rs:124).
 */
export function formatEvent(bodyWithoutClosingBrace: string): string {
  const crc = crc32c(bodyWithoutClosingBrace).toString(16).padStart(8, '0')
  return `${bodyWithoutClosingBrace},"crc":"${crc}"}\n`
}

// ── Tolerant reading of what a caller calls a chat ───────────────────────────

/** A chat as this module needs it, whichever shape it arrived in. */
export type MirrorRow = {
  id: string
  title: string
  workspace: string
  agent?: string
  /** Milliseconds since the epoch. */
  created: number
  updated: number
  turns: number
}

export type MirrorResult = { added: number; updated: number; skipped: number }

export type MirrorOptions = {
  /** Where `index.jsonl` lives; `$HOME/.vouy/sessions/v2` when left out. */
  root?: string
  /** Folder given to a chat that has none, `$HOME` when left out: it groups under the home name. */
  home?: string
}

/**
 * One chat, normalised. Both shapes in play are accepted: what this backend's `api.chats()`
 * returns (`id`, `title`, `startedAt` in seconds, `messageCount`, `profile`) and the raw rows of
 * `session.list` with `picker: true`, which are the only ones carrying a `cwd` (snake_case, float
 * seconds). A caller with neither loses nothing: such a row is skipped, not guessed at.
 */
export function mirrorRowOf(raw: unknown): MirrorRow | null {
  if (!isRecord(raw)) return null
  const id = text(raw.id) ?? text(raw.session_id) ?? text(raw.sessionId)
  if (!id) return null
  const workspace = text(raw.cwd) ?? text(raw.workspace) ?? text(raw.origin) ?? text(raw.directory)
  const updated = stamp(
    raw.updatedAt ?? raw.updated_at ?? raw.lastActiveAt ?? raw.last_active_at ?? raw.startedAt ?? raw.started_at,
  )
  const created =
    stamp(raw.createdAt ?? raw.created_at ?? raw.startedAt ?? raw.started_at ?? raw.updatedAt ?? raw.updated_at) ?? updated
  const count = number(raw.messageCount ?? raw.message_count ?? raw.turns)
  const agent = text(raw.agent) ?? text(raw.agent_name) ?? text(raw.profile)
  return {
    id,
    title: (text(raw.title) ?? '').trim(),
    workspace: workspace ?? '',
    // The default profile is on every row, so naming it would only be noise in the sidebar.
    agent: agent && agent !== 'default' ? agent : undefined,
    created: created ?? 0,
    updated: updated ?? created ?? 0,
    // A chat that exists has been opened at least once; the app's own writer never says zero.
    turns: Math.max(1, Math.trunc(count ?? 0)),
  }
}

/**
 * The titles the app hides (threads.rs:320): a placeholder means the session has no name yet, so
 * writing it would add an invisible row that every later run has to carry.
 */
export function isPlaceholderTitle(title: string): boolean {
  const trimmed = title.trim()
  if (trimmed === '' || trimmed.startsWith('<')) return true
  const plain = trimmed.toLowerCase()
  return [
    'new task',
    'new chat',
    'untitled',
    'untitled session',
    'untitled chat',
    'untitled task',
    'untitled conversation',
  ].includes(plain)
}

// ── Reading the index back ──────────────────────────────────────────────────

type Indexed = {
  /** The last `put` row per id, as it was written. */
  rows: Map<string, Record<string, unknown>>
  /** Whether the file ends mid-line, so the next line needs a newline of its own first. */
  openTail: boolean
}

/**
 * The file as the app's reader sees it: last line per id wins, `del` removes, `opened` is not a
 * row, and a line that does not parse is skipped rather than repaired — a truncated write must
 * cost one row, never the file.
 */
export function readIndex(path: string): Indexed | null {
  let contents: string
  try {
    contents = readFileSync(path, 'utf8')
  } catch {
    return null
  }
  const rows = new Map<string, Record<string, unknown>>()
  for (const line of contents.split('\n')) {
    if (!line.trim()) continue
    let event: unknown
    try {
      event = JSON.parse(line)
    } catch {
      continue
    }
    if (!isRecord(event)) continue
    const id = text(event.id)
    if (!id) continue
    if (event.op === 'del') {
      rows.delete(id)
      continue
    }
    if (event.op === 'opened') continue
    rows.set(id, event)
  }
  return { rows, openTail: contents.length > 0 && !contents.endsWith('\n') }
}

// ── Writing ─────────────────────────────────────────────────────────────────

/**
 * The `put` line for one chat: the app's own fields and order (threads.rs:217), with `agent_name`
 * last because it is optional. `origin` mirrors `workspace`, as the app sets it.
 */
export function putLine(row: MirrorRow): string {
  const fields: Record<string, unknown> = {
    op: 'put',
    id: row.id,
    role: 'root',
    host: HOST,
    title: row.title,
    workspace: row.workspace,
    origin: row.workspace,
    created: row.created,
    updated: row.updated,
    turns: row.turns,
    opened: [0, 0, 0, 0, 0],
  }
  if (row.agent) fields.agent_name = row.agent
  return formatEvent(JSON.stringify(fields).slice(0, -1))
}

/** Whether the row already on disk says what this chat says. */
function unchanged(known: Record<string, unknown>, row: MirrorRow): boolean {
  return (
    text(known.title) === row.title &&
    number(known.updated) === row.updated &&
    number(known.turns) === row.turns &&
    text(known.workspace) === row.workspace
  )
}

/**
 * Append a row for every chat the index is missing or no longer describes, and nothing else: the
 * file is a log the app reads and never rewrites, so history stays readable and a second run over
 * the same chats writes no line at all.
 */
export function mirror(chats: unknown, options: MirrorOptions = {}): MirrorResult {
  const root = options.root ?? defaultIndexRoot()
  const path = join(root, 'index.jsonl')
  const indexed = readIndex(path)
  const known = new Map<string, Record<string, unknown>>(indexed?.rows ?? [])
  const result: MirrorResult = { added: 0, updated: 0, skipped: 0 }
  const lines: string[] = []

  for (const raw of Array.isArray(chats) ? chats : []) {
    const row = mirrorRowOf(raw)
    // A chat with no folder still belongs in the list: the app groups an empty workspace under an
    // unnamed project, and the sessions without a cwd are only the ones started from the CLI or a
    // chat platform — a third of a typical history. Home is the least surprising folder to give them.
    if (row && !row.workspace) row.workspace = options.home ?? homedir()
    // No name yet leaves nothing to show: that row is skipped, and counted so a caller can say how
    // many chats the list is missing.
    if (!row || !row.id || isPlaceholderTitle(row.title)) {
      result.skipped++
      continue
    }
    const before = known.get(row.id)
    if (before && unchanged(before, row)) continue
    lines.push(putLine(row))
    known.set(row.id, { op: 'put', title: row.title, updated: row.updated, turns: row.turns, workspace: row.workspace })
    if (before) result.updated++
    else result.added++
  }

  if (lines.length) write(path, root, lines, indexed?.openTail === true)
  return result
}

/**
 * Append the lines in one write. The directory is 0700 and the file 0600 because these titles name
 * what the user was working on; both are set even when something else created them first.
 */
function write(path: string, root: string, lines: string[], needsNewline: boolean): void {
  const fresh = !exists(root)
  mkdirSync(root, { recursive: true, mode: 0o700 })
  if (fresh) chmodSync(root, 0o700)
  const fileFresh = !exists(path)
  // A file that ends mid-line (an interrupted writer) is closed off first: the app skips the
  // broken line, and ours must not be glued onto it.
  const text = `${needsNewline ? '\n' : ''}${lines.join('')}`
  appendFileSync(path, text, { mode: 0o600 })
  if (fileFresh) chmodSync(path, 0o600)
}

function exists(path: string): boolean {
  try {
    statSync(path)
    return true
  } catch {
    return false
  }
}

// ── Asking Hermes for the chats to mirror ───────────────────────────────────

/** Just enough of `HermesApi` to list sessions; a test passes a stub with the same one method. */
export type SessionSource = { rpc: (method: string, params?: Record<string, unknown>) => Promise<unknown> }

export type FetchOptions = { profile?: string; limit?: number }

/**
 * The sessions to mirror, from `session.list` in its stored scope with `picker: true`: the live
 * feed carries no folder, and the folder is what the sidebar groups by.
 */
export async function fetchChats(api: SessionSource, options: FetchOptions = {}): Promise<unknown[]> {
  const limit = Math.max(1, Math.trunc(options.limit ?? MAX_PAGE))
  const rows: unknown[] = []
  const seen = new Set<string>()
  let cursor: string | undefined
  while (rows.length < limit) {
    const params: Record<string, unknown> = {
      scope: 'stored',
      picker: true,
      limit: Math.min(MAX_PAGE, limit - rows.length),
    }
    if (options.profile) params.profile = options.profile
    if (cursor) params.cursor = cursor
    const out = await api.rpc('session.list', params)
    const page = isRecord(out) && Array.isArray(out.sessions) ? out.sessions : []
    for (const row of page) {
      // A feed that hands the same session back twice would otherwise fill the page with it.
      const id = isRecord(row) ? text(row.id) ?? text(row.session_id) : undefined
      if (id) {
        if (seen.has(id)) continue
        seen.add(id)
      }
      rows.push(row)
      if (rows.length === limit) break
    }
    const next = isRecord(out) ? text(out.next_cursor) : undefined
    // A cursor that repeats or a page that came back empty means the feed is done.
    if (!next || next === cursor || page.length === 0) break
    cursor = next
  }
  return rows
}

// ── Small readers ───────────────────────────────────────────────────────────

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function text(value: unknown): string | undefined {
  return typeof value === 'string' && value.trim() !== '' ? value : undefined
}

function number(value: unknown): number | undefined {
  return typeof value === 'number' && Number.isFinite(value) ? value : undefined
}

/**
 * A timestamp in milliseconds. Hermes reports seconds, sometimes as a float; anything past 1e11 is
 * already milliseconds (1e11 ms is 1973, so the line sits far from any chat's real age).
 */
function stamp(value: unknown): number | undefined {
  const raw = number(value)
  if (raw === undefined) return undefined
  return Math.round(raw < 1e11 ? raw * 1000 : raw)
}
