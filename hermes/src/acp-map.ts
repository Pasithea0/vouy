// Hermes gateway events -> ACP `session/update` payloads.
//
// The GUI's reducer (`app/src/session.rs`) reads exactly the shapes built here, so every field
// name is the ACP wire name (camelCase), never Hermes's own (snake_case). Nothing here touches
// the network or the connection: it maps one event or one history page at a time, so it can be
// exercised on its own.

import type { Approval, ApprovalChoice, HermesEvent } from './types.ts'

/** One `update` object, ready to nest under `session/update` `params.update`. */
export type AcpUpdate = Record<string, unknown>

function asRecord(value: unknown): Record<string, unknown> | undefined {
  return value && typeof value === 'object' && !Array.isArray(value) ? (value as Record<string, unknown>) : undefined
}

function str(value: unknown): string | undefined {
  return typeof value === 'string' ? value : undefined
}

function num(value: unknown): number | undefined {
  return typeof value === 'number' && Number.isFinite(value) ? value : undefined
}

function textBlock(text: string): Record<string, unknown> {
  return { type: 'text', text }
}

function agentChunk(messageId: string, text: string): AcpUpdate {
  return { sessionUpdate: 'agent_message_chunk', messageId, content: textBlock(text) }
}

function thoughtChunk(text: string): AcpUpdate {
  return { sessionUpdate: 'agent_thought_chunk', content: textBlock(text) }
}

/** A notice is the only way to show a plain message: the reducer has no `error` variant. */
export function notice(severity: string, title: string, detail?: string): AcpUpdate {
  const update: AcpUpdate = { sessionUpdate: 'notice', severity, title }
  if (detail) update.detail = detail
  return update
}

// ── Tool shapes ────────────────────────────────────────────────────────────────────────────────

/**
 * ACP `kind` decides which verb the row gets. Names arrive from Hermes as tool names
 * (`read_file`, `shell`, …) with no kind, so infer one from the name.
 */
export function toolKind(name: string): string {
  const n = name.toLowerCase()
  if (/(^|_)(read|view|cat|open|ls|list)/.test(n)) return 'read'
  if (/(edit|write|patch|apply|create_file|replace|insert)/.test(n)) return 'edit'
  if (/(delete|remove|rm|unlink)/.test(n)) return 'delete'
  if (/(move|rename|mv)/.test(n)) return 'move'
  if (/(search|grep|glob|find|query)/.test(n)) return 'search'
  if (/(exec|shell|bash|terminal|run|command|subprocess)/.test(n)) return 'execute'
  if (/(fetch|http|curl|browse|web)/.test(n)) return 'fetch'
  if (/(think|reason|plan|todo)/.test(n)) return 'think'
  return 'other'
}

function subjectOf(args: Record<string, unknown> | undefined): string {
  if (!args) return ''
  for (const key of ['command', 'path', 'file_path', 'filename', 'pattern', 'query', 'url', 'target']) {
    const value = args[key]
    if (typeof value === 'string' && value) return value
    if (Array.isArray(value)) {
      const joined = value.filter((v): v is string => typeof v === 'string').join(' ')
      if (joined) return joined
    }
  }
  return ''
}

/**
 * The title Hermes itself would put on the row. `context` is the gateway's own preview of the call
 * (`agent.display.build_tool_preview`), which is what a person recognises; the args are the
 * fallback for a backend that sends none.
 */
function titleOf(name: string, kind: string, args: Record<string, unknown> | undefined, context?: string): string {
  const subject = subjectOf(args)
  if (context) return context
  if (!subject) return name
  switch (kind) {
    case 'read':
      return `Read ${subject}`
    case 'edit':
      return `Edit ${subject}`
    case 'delete':
      return `Delete ${subject}`
    case 'move':
      return `Move ${subject}`
    case 'search':
      return subject ? `Search ${subject}` : 'Search'
    case 'fetch':
      return `Fetch ${subject}`
    case 'execute':
      return subject
    default:
      return subject
  }
}

function pathsOf(args: Record<string, unknown> | undefined): { path: string }[] | undefined {
  if (!args) return undefined
  const path = str(args.path) ?? str(args.file_path)
  return path ? [{ path }] : undefined
}

// ── Diffs ──────────────────────────────────────────────────────────────────────────────────────

type Diff = { path: string; old: string | null; new: string }

/**
 * A unified diff as a plain string, for tools that report one. Only the first file is used: the
 * reducer's card shows one diff per block, and a multi-file patch is a summary at best.
 */
export function diffFromUnified(text: string, fallbackPath: string): Diff | null {
  if (!text.includes('@@') && !/^[-+]{3} /m.test(text)) return null
  const oldLines: string[] = []
  const newLines: string[] = []
  let path = fallbackPath
  for (const line of text.split('\n')) {
    if (line.startsWith('+++ ')) {
      const shown = line.slice(4).trim().replace(/^[ab]\//, '')
      if (shown && shown !== '/dev/null') path = shown
      continue
    }
    if (line.startsWith('--- ') || line.startsWith('diff ') || line.startsWith('index ')) continue
    if (line.startsWith('@@')) continue
    if (line.startsWith('+')) newLines.push(line.slice(1))
    else if (line.startsWith('-')) oldLines.push(line.slice(1))
    else if (line.startsWith(' ')) {
      oldLines.push(line.slice(1))
      newLines.push(line.slice(1))
    }
  }
  if (!oldLines.length && !newLines.length) return null
  return { path, old: oldLines.join('\n'), new: newLines.join('\n') }
}

/**
 * Edit diffs for one finished tool. Structured `old_string`/`new_string` arguments are exact, so
 * they win; a whole-file write or a unified diff is the next best evidence.
 */
function diffsFor(
  name: string,
  kind: string,
  args: Record<string, unknown> | undefined,
  inline: string | undefined
): Diff[] {
  const path = str(args?.path) ?? str(args?.file_path) ?? ''
  const oldText = args?.old_string ?? args?.oldText
  const newText = args?.new_string ?? args?.newText
  if (path && typeof oldText === 'string' && typeof newText === 'string') {
    return [{ path, old: oldText, new: newText }]
  }
  if (path && (kind === 'edit' || /(write|create|append|replace)/.test(name.toLowerCase()))) {
    const content = str(args?.content) ?? str(args?.text) ?? str(args?.new_content)
    if (content !== undefined) return [{ path, old: null, new: content }]
  }
  if (inline) {
    const parsed = diffFromUnified(inline, path)
    if (parsed) return [parsed]
  }
  return []
}

function failedResult(result: unknown, summary: string | undefined): boolean {
  const obj = asRecord(result)
  if (obj) {
    if (obj.ok === false || obj.success === false) return true
    const error = str(obj.error)
    if (error) return true
  }
  return summary ? /^error\b/i.test(summary) : false
}

// ── Plan (todos) ──────────────────────────────────────────────────────────────────────────────

function todoStatus(value: unknown): string {
  const status = (str(value) ?? '').toLowerCase()
  if (status === 'completed' || status === 'complete' || status === 'done') return 'completed'
  if (status === 'in_progress' || status === 'in-progress' || status === 'active' || status === 'running') {
    return 'in_progress'
  }
  return 'pending'
}

/** Hermes sends a full todo snapshot; each entry is either a string or `{content,status}`. */
export function planUpdate(todos: unknown): AcpUpdate | null {
  if (!Array.isArray(todos)) return null
  const entries = todos
    .map(item => {
      if (typeof item === 'string') return { content: item, status: 'pending' }
      const obj = asRecord(item)
      if (!obj) return null
      const content = str(obj.content) ?? str(obj.text) ?? str(obj.task) ?? str(obj.title) ?? ''
      return content ? { content, status: todoStatus(obj.status) } : null
    })
    .filter((entry): entry is { content: string; status: string } => entry !== null)
  return entries.length ? { sessionUpdate: 'plan', entries } : null
}

// ── Usage ─────────────────────────────────────────────────────────────────────────────────────

function contextPair(source: unknown): { used: number; size: number } | null {
  const obj = asRecord(source)
  if (!obj) return null
  const used = num(obj.context_used) ?? num(obj.contextUsed)
  const size = num(obj.context_max) ?? num(obj.contextMax)
  if (used === undefined || size === undefined || size <= 0) return null
  return { used, size }
}

/** `usage_update` wants absolute context tokens; token totals are not a window and are skipped. */
export function usageUpdate(source: unknown): AcpUpdate | null {
  const direct = contextPair(source)
  if (direct) return { sessionUpdate: 'usage_update', used: direct.used, size: direct.size }
  const nested = contextPair(asRecord(source)?.usage)
  return nested ? { sessionUpdate: 'usage_update', used: nested.used, size: nested.size } : null
}

/** The `usage` on a `session/prompt` reply, in the ACP token names. */
export function promptUsage(usage: unknown): Record<string, number> | undefined {
  const obj = asRecord(usage)
  if (!obj) return undefined
  const out: Record<string, number> = {}
  const put = (key: string, value: number | undefined) => {
    if (value !== undefined) out[key] = value
  }
  put('inputTokens', num(obj.input) ?? num(obj.prompt) ?? num(obj.input_tokens))
  put('outputTokens', num(obj.output) ?? num(obj.completion) ?? num(obj.output_tokens))
  put('cacheReadTokens', num(obj.cache_read))
  put('cacheWriteTokens', num(obj.cache_write))
  put('reasoningTokens', num(obj.reasoning))
  put('totalTokens', num(obj.total) ?? num(obj.total_tokens))
  return Object.keys(out).length ? out : undefined
}

// ── The live mapper ───────────────────────────────────────────────────────────────────────────

/**
 * One per session, because ACP message ids and the open assistant message belong to the session.
 * `message.start` rotates the message id so a new turn never appends to the previous reply.
 */
export class SessionMapper {
  private readonly sessionId: string
  private seq = 0
  private messageId: string | null = null
  private textSeen = false
  private readonly kinds = new Map<string, string>()
  private title: string | null = null

  constructor(sessionId: string) {
    this.sessionId = sessionId
  }

  /** Start of a turn: the next chunk opens a fresh assistant message. */
  reset(): void {
    this.messageId = null
    this.textSeen = false
  }

  private openMessage(): string {
    if (this.messageId === null) this.messageId = `message-${++this.seq}`
    return this.messageId
  }

  /**
   * A `session_info_update` for a title the GUI would actually show. Repeats are dropped here so a
   * `session.info` every turn does not redraw the header, and Hermes's placeholders count as no
   * title at all.
   */
  titleUpdate(value: unknown): AcpUpdate | null {
    const title = meaningfulTitle(value)
    if (!title || title === this.title) return null
    this.title = title
    return { sessionUpdate: 'session_info_update', title }
  }

  /**
   * A `tool_call` for work the client never saw start. Without it the GUI has no row to update and
   * the call would run invisibly; the title and kind come from whatever the frame does carry.
   */
  private openingCall(id: string, p: Record<string, unknown>, content?: Record<string, unknown>[]): AcpUpdate & {
    status: string
  } {
    const name = str(p.name) ?? str(p.tool_name) ?? 'tool'
    const kind = this.kinds.get(id) ?? toolKind(name)
    this.kinds.set(id, kind)
    const args = asRecord(p.args)
    const update: AcpUpdate & { status: string } = {
      sessionUpdate: 'tool_call',
      toolCallId: id,
      name,
      title: titleOf(name, kind, args, str(p.context) ?? str(p.message)),
      kind,
      status: 'in_progress',
      rawInput: args ?? {}
    }
    if (content?.length) update.content = content
    const locations = pathsOf(args)
    if (locations) update.locations = locations
    return update
  }

  /**
   * The reply to a slash command, as one assistant message. A command answers in the transcript the
   * way a turn would, so the GUI needs no special case for it.
   */
  commandOutput(text: string): AcpUpdate[] {
    if (!text) return []
    this.textSeen = true
    return [agentChunk(this.openMessage(), text)]
  }

  onEvent(event: HermesEvent): AcpUpdate[] {
    const p = event.params ?? {}
    switch (event.method) {
      case 'message.start': {
        // A turn header. Automation admissions carry the text the submitter would have shown.
        this.messageId = `message-${++this.seq}`
        this.textSeen = false
        const text = str(p.text) ?? str(p.display_text)
        if (!text) return []
        this.textSeen = true
        return [agentChunk(this.messageId, text)]
      }
      case 'message.delta': {
        // A null or empty chunk is a segment boundary, not text; the reducer drops empties anyway.
        const text = str(p.text) ?? ''
        if (!text) return []
        // `offset` is how much of this segment (in UTF-16 units) has already been sent, so a
        // re-delivered segment yields only the tail instead of doubling the text.
        const offset = num(p.offset) ?? 0
        const chunk = offset > 0 ? text.slice(offset) : text
        if (!chunk) return []
        this.textSeen = true
        return [agentChunk(this.openMessage(), chunk)]
      }
      case 'thinking.delta':
      case 'reasoning.delta': {
        const text = str(p.text) ?? ''
        return text ? [thoughtChunk(text)] : []
      }
      case 'message.complete': {
        const out: AcpUpdate[] = []
        // Some routes send only the final body. Emit it when nothing was streamed, never twice.
        const text = str(p.text) ?? ''
        if (text && !this.textSeen) {
          this.textSeen = true
          out.push(agentChunk(this.openMessage(), text))
        }
        const usage = usageUpdate(p.usage)
        if (usage) out.push(usage)
        const error = str(p.error)
        const warning = str(p.warning)
        if (error) out.push(notice('error', 'Hermes could not finish the turn', error))
        else if (warning) out.push(notice('warning', 'Hermes warning', warning))
        return out
      }
      case 'tool.start': {
        const id = str(p.tool_id) ?? `tool-${++this.seq}`
        const name = str(p.name) ?? 'tool'
        const kind = toolKind(name)
        this.kinds.set(id, kind)
        const args = asRecord(p.args)
        const update: AcpUpdate = {
          sessionUpdate: 'tool_call',
          toolCallId: id,
          name,
          title: titleOf(name, kind, args, str(p.context)),
          kind,
          status: 'in_progress',
          rawInput: args ?? {}
        }
        const locations = pathsOf(args)
        if (locations) update.locations = locations
        return [update]
      }
      case 'tool.progress': {
        const id = str(p.tool_id)
        if (!id) return []
        const message = str(p.message)
        if (!message) return []
        const content = [{ type: 'content', content: textBlock(message) }]
        // A row nobody started (a resumed turn, a lost frame) has to be created: an update the GUI
        // cannot find is dropped, and the work would run invisibly.
        if (!this.kinds.has(id)) return [this.openingCall(id, p, content)]
        return [{ sessionUpdate: 'tool_call_update', toolCallId: id, status: 'in_progress', content }]
      }
      case 'tool.complete': {
        const id = str(p.tool_id) ?? `tool-${++this.seq}`
        const name = str(p.name) ?? 'tool'
        const known = this.kinds.has(id)
        const kind = this.kinds.get(id) ?? toolKind(name)
        const args = asRecord(p.args)
        const summary = str(p.summary)
        // `is_error` is the gateway's own verdict; the result body is the fallback for older routes.
        const status = p.is_error === true || failedResult(p.result, summary) ? 'failed' : 'completed'
        const content: Record<string, unknown>[] = []
        const text = str(p.result_text) ?? summary ?? (typeof p.result === 'string' ? p.result : undefined)
        if (text) content.push({ type: 'content', content: textBlock(text) })
        for (const diff of diffsFor(name, kind, args, str(p.inline_diff))) {
          content.push({ type: 'diff', path: diff.path, oldText: diff.old, newText: diff.new })
        }
        if (!known) {
          const opening = this.openingCall(id, p, content)
          opening.status = status
          return [opening]
        }
        const update: AcpUpdate = { sessionUpdate: 'tool_call_update', toolCallId: id, status }
        if (content.length) update.content = content
        const locations = pathsOf(args)
        if (locations) update.locations = locations
        return [update]
      }
      case 'todo.updated': {
        const plan = planUpdate(p.todos)
        return plan ? [plan] : []
      }
      case 'session.title':
      case 'session.info':
      case 'session.updated': {
        // `session.info` is what a live gateway sends (with the whole status record); `session.title`
        // is the narrow shape older ones use, and `session.updated` nests the rename in its payload.
        const update = this.titleUpdate(str(p.title) ?? str(asRecord(p.payload)?.title))
        return update ? [update] : []
      }
      case 'session.usage':
      case 'usage.bars': {
        // `session.usage` carries context_used/context_max directly; a bars payload nests it.
        const usage = usageUpdate(p) ?? usageUpdate(p.usage)
        return usage ? [usage] : []
      }
      case 'notification.show': {
        const level = str(p.level) ?? 'info'
        const severity = level === 'warn' ? 'warning' : level
        const text = str(p.text)
        return text ? [notice(severity, text, str(p.detail))] : []
      }
      default:
        return []
    }
  }
}

// ── History ───────────────────────────────────────────────────────────────────────────────────

function messageText(message: Record<string, unknown>): string {
  const direct = str(message.text)
  if (direct) return direct
  const content = message.content
  if (typeof content === 'string') return content
  if (Array.isArray(content)) {
    const parts: string[] = []
    for (const block of content) {
      const b = asRecord(block)
      if (!b) continue
      const text = str(b.text)
      if (text) parts.push(text)
      else {
        const uri = str(b.uri)
        if (uri) parts.push(uri)
      }
    }
    return parts.join('\n')
  }
  return ''
}

/**
 * A stored transcript as updates. `session/load` must send these before its reply, so the GUI's
 * reducer sees the same items it would have streamed live. Ids are synthetic and only need to
 * differ from the live ones.
 */
export function historyUpdates(history: unknown): AcpUpdate[] {
  const messages = asRecord(history)?.messages
  if (!Array.isArray(messages)) return []
  const out: AcpUpdate[] = []
  let seq = 0
  for (const raw of messages) {
    const message = asRecord(raw)
    if (!message) continue
    const role = (str(message.role) ?? '').toLowerCase()
    const text = messageText(message)
    if (role === 'user') {
      if (text) out.push({ sessionUpdate: 'user_message_chunk', messageId: `history-user-${++seq}`, content: textBlock(text) })
      continue
    }
    if (role === 'assistant' || role === 'system') {
      const reasoning = str(message.reasoning)
      if (reasoning) out.push(thoughtChunk(reasoning))
      if (text) out.push(agentChunk(`history-agent-${++seq}`, text))
      continue
    }
    if (role === 'tool' || message.tool_call_id) {
      const name = str(message.name) ?? 'tool'
      const kind = toolKind(name)
      const args = asRecord(message.args)
      const update: AcpUpdate = {
        sessionUpdate: 'tool_call',
        toolCallId: str(message.tool_call_id) ?? `history-tool-${++seq}`,
        name,
        title: titleOf(name, kind, args, str(message.context)),
        kind,
        status: 'completed',
        rawInput: args ?? {}
      }
      if (text) update.content = [{ type: 'content', content: textBlock(text) }]
      out.push(update)
    }
  }
  return out
}

// ── Subagents ────────────────────────────────────────────────────────────────────────────────

/** The first line of a blob of text, short enough to sit in a row. */
function firstLine(text: string): string {
  const line = text.split('\n').map(part => part.trim()).find(Boolean) ?? ''
  return line.length > 120 ? `${line.slice(0, 117)}…` : line
}

/** The end of a child's turn in the one word the panel words it with. */
function settleStatus(p: Record<string, unknown>): string {
  const status = (str(p.status) ?? '').toLowerCase()
  if (status === 'completed' || status === 'complete' || status === 'done') return 'completed'
  if (status === 'failed' || status === 'error' || status === 'timeout') return 'failed'
  if (status === 'interrupted' || status === 'cancelled' || status === 'stopped') return 'interrupted'
  // With no status word the rollup's last row is the only evidence of how it went.
  const tail = Array.isArray(p.output_tail) ? p.output_tail : []
  const last = asRecord(tail[tail.length - 1])
  return last?.is_error === true ? 'failed' : 'completed'
}

/**
 * One delegated child of a chat, and the ACP frames its pane applies.
 *
 * A child's activity reaches the gateway only as `subagent.*` events relayed on the *parent's*
 * session id, so this is the only place that knows which frame belongs to which child. The row it
 * exposes is what the GUI's subagent panel reads; the updates it returns are streamed under the
 * child's own session id, which is the pane the user opens with that same id.
 */
export class ChildView {
  /** The child's own session id: its history is read with this, and its pane keyed by it. */
  readonly id: string
  /** The parent chat as the client named it, so a changed notification lands on the right window. */
  parentId: string
  /** The parent's Hermes session id: the envelope a relayed event was written on. */
  readonly parentKey: string

  /** What `subagent.steer` names. */
  subagentId?: string
  goal = ''
  name = ''
  model?: string
  depth?: number
  startedAt?: number
  toolCount = 0
  /** The tool it is on, or the first line of what it is thinking: the row's "now". */
  activity = ''
  /** The approval it is parked on, if one is waiting. */
  approval = ''
  /** `queued | running | completed | failed | …` — the gateway's own word. */
  status = 'queued'
  /** How the last turn settled, which is the only thing said once it stops. */
  outcome = ''
  /** True once any of its own events arrived: those facts beat a stale `delegation.status` row. */
  live = false
  /** True while its id is the subagent id from the roster: its own events have not named it yet. */
  provisional = false

  private pending?: { requestId: string; offered: string[] }
  private seq = 0
  /** Tool calls this child opened and has not closed yet, newest last. */
  private readonly openCalls = new Map<string, string>()

  constructor(id: string, parentId: string, parentKey: string) {
    this.id = id
    this.parentId = parentId
    this.parentKey = parentKey
  }

  /** A child that has not settled can still be steered, and its pane is not read-only. */
  get open(): boolean {
    return this.status === 'queued' || this.status === 'running'
  }

  /** The panel's state word. It knows `working`, the two waiting words, and idle (empty). */
  get state(): string {
    if (this.approval) return 'awaiting_approval'
    return this.open ? 'working' : ''
  }

  get pendingRequest(): string | undefined {
    return this.pending?.requestId
  }

  /** The seven keys the GUI's `Agent` reads. Extra keys are allowed; missing ones are not. */
  row(): Record<string, unknown> {
    return {
      id: this.id,
      name: this.name,
      purpose: this.goal,
      activity: this.activity,
      approval: this.approval,
      state: this.state,
      lastOutcome: this.outcome
    }
  }

  /** `subagent.spawn_requested`: the goal is known before the child says anything. */
  spawn(p: Record<string, unknown>): void {
    this.absorb(p)
    if (this.open) this.status = 'queued'
  }

  /** `subagent.start`: the goal, once, as the first thing its pane shows. */
  start(p: Record<string, unknown>): AcpUpdate[] {
    this.absorb(p)
    this.live = true
    this.status = 'running'
    this.outcome = ''
    const text = this.goal || (str(p.text) ?? '').trim()
    if (!text) return []
    return [agentChunk(`child-${++this.seq}`, text)]
  }

  thinking(p: Record<string, unknown>): AcpUpdate[] {
    this.absorb(p)
    this.live = true
    const text = str(p.text) ?? ''
    if (!text) return []
    this.activity = firstLine(text) || this.activity
    return [thoughtChunk(text)]
  }

  /** `subagent.tool`: one row per call, opened and then given its count. */
  tool(p: Record<string, unknown>): AcpUpdate[] {
    this.absorb(p)
    this.live = true
    if (this.status === 'queued') this.status = 'running'
    const name = str(p.tool_name) ?? 'tool'
    this.activity = name
    const id = `child-tool-${++this.seq}`
    this.openCalls.set(id, name)
    const kind = toolKind(name)
    const call: AcpUpdate = {
      sessionUpdate: 'tool_call',
      toolCallId: id,
      name,
      // Hermes's own preview of the call is what a person recognises; the name is the fallback.
      title: str(p.tool_preview) ?? name,
      kind,
      status: 'in_progress',
      rawInput: {}
    }
    return [call, { sessionUpdate: 'tool_call_update', toolCallId: id, status: 'in_progress', content: [this.said(name)] }]
  }

  /** `subagent.progress`: batched tool names, shown on the call that is open. */
  progress(p: Record<string, unknown>): AcpUpdate[] {
    this.absorb(p)
    this.live = true
    const name = str(p.tool_name)
    if (name) this.activity = name
    const id = this.newestCall()
    // A progress frame with no row behind it would be dropped, and the work would run invisibly.
    if (!id) return this.tool(p)
    const said = [name ?? this.openCalls.get(id) ?? 'tool', this.toolCount > 1 ? `${this.toolCount} tools` : '']
      .filter(Boolean)
      .join(' · ')
    return [{ sessionUpdate: 'tool_call_update', toolCallId: id, status: 'in_progress', content: [this.said(said)] }]
  }

  /** `subagent.complete`: close every call it left open, then say how it ended. */
  complete(p: Record<string, unknown>): AcpUpdate[] {
    this.absorb(p)
    this.live = true
    const status = settleStatus(p)
    this.status = status
    this.outcome = status
    const summary = str(p.summary) ?? str(p.text)
    if (summary) this.activity = firstLine(summary) || this.activity
    const closed: AcpUpdate[] = []
    for (const id of this.openCalls.keys()) {
      closed.push({ sessionUpdate: 'tool_call_update', toolCallId: id, status: status === 'failed' ? 'failed' : 'completed' })
    }
    this.openCalls.clear()
    return closed
  }

  /** A `delegation.status` row: facts for a child that started before this process was listening. */
  fold(row: Record<string, unknown>): void {
    this.absorb(row)
    const started = num(row.started_at)
    if (started !== undefined) this.startedAt = started
    // Its own events are fresher than the roster, which reaps a finished child late.
    if (this.live) return
    const status = str(row.status)
    if (status) this.status = status
  }

  /** Take over what a roster-only row knew, when its own events finally name its session. */
  inherit(other: ChildView): void {
    this.goal = this.goal || other.goal
    this.name = this.name || other.name
    this.model ??= other.model
    this.depth ??= other.depth
    this.startedAt ??= other.startedAt
    this.toolCount = Math.max(this.toolCount, other.toolCount)
    if (!this.live) this.status = other.status
  }

  /** Park the approval it is blocked on. The panel answers it; no card is drawn for a child. */
  awaitApproval(requestId: string, subject: string, offered: string[]): void {
    this.pending = { requestId, offered }
    this.approval = subject
  }

  answered(): void {
    this.pending = undefined
    this.approval = ''
  }

  /** The choice to send, never wider than what Hermes offered this approval. */
  choiceFor(allow: boolean): string {
    const offered = this.pending?.offered ?? []
    const choice = allow ? 'once' : 'deny'
    return offered.length && !offered.includes(choice) ? 'deny' : choice
  }

  private said(text: string): Record<string, unknown> {
    return { type: 'content', content: textBlock(text) }
  }

  private newestCall(): string | undefined {
    let newest: string | undefined
    for (const id of this.openCalls.keys()) newest = id
    return newest
  }

  private absorb(p: Record<string, unknown>): void {
    const subagentId = str(p.subagent_id)
    if (subagentId) this.subagentId = subagentId
    const goal = str(p.goal)
    if (goal && !this.goal) this.goal = goal
    const name = str(p.name) ?? str(p.agent) ?? str(p.subagent_name)
    if (name) this.name = name
    const model = str(p.model)
    if (model) this.model = model
    const depth = num(p.depth)
    if (depth !== undefined) this.depth = depth
    const count = num(p.tool_count)
    if (count !== undefined) this.toolCount = count
  }
}

// ── Permissions ───────────────────────────────────────────────────────────────────────────────

export type PermissionOption = { optionId: string; name: string; kind: string }

export type PermissionPlan = {
  toolCall: Record<string, unknown>
  options: PermissionOption[]
  /** Hermes choice id for the option the GUI picked; never one Hermes did not offer. */
  choiceFor: (optionId: string | null) => string
}

function approvalKind(kind: string | undefined): string {
  if (kind === 'command') return 'execute'
  if (kind === 'access') return 'edit'
  if (kind === 'network') return 'fetch'
  return 'other'
}

/**
 * An approval card as a `session/request_permission`. The option ids are fixed by the GUI
 * (`allow_once | allow_always | reject_once`); the mapping to Hermes's own choice ids
 * (`once | always | deny`) happens here so the caller only has to send the answer.
 */
export function permissionPlan(approval: Approval): PermissionPlan {
  const kind = approvalKind(approval.kind)
  const title =
    approval.description ??
    approval.command ??
    (approval.path ? `Access ${approval.path}` : undefined) ??
    (approval.host ? `Connect to ${approval.host}` : undefined) ??
    'Hermes needs your OK'

  const rawInput: Record<string, unknown> = {}
  if (approval.command) rawInput.command = approval.command
  if (approval.path) rawInput.path = approval.path
  if (approval.host) rawInput.host = approval.host

  const detail = [approval.description, approval.risk].filter((v): v is string => Boolean(v)).join(' · ')
  const toolCall: Record<string, unknown> = {
    toolCallId: `approval-${approval.requestId}`,
    name: approval.kind === 'network' ? 'fetch' : approval.kind === 'access' ? 'access' : 'run',
    title,
    kind,
    status: 'pending',
    rawInput
  }
  if (detail) toolCall.content = [{ type: 'content', content: textBlock(detail) }]

  const offered = new Set(
    (approval.choices ?? []).map((choice: ApprovalChoice) => choice.id).filter(Boolean)
  )
  // Hermes sometimes narrows the choice set (a smart-denied command offers only deny). Never show
  // a button whose answer we would have to downgrade.
  const candidates: { optionId: string; name: string; kind: string; choice: string }[] = [
    { optionId: 'allow_once', name: 'Allow once', kind: 'allow_once', choice: 'once' },
    { optionId: 'allow_always', name: 'Allow for this session', kind: 'allow_always', choice: 'always' },
    { optionId: 'reject_once', name: 'Reject', kind: 'reject_once', choice: 'deny' }
  ]
  const options: PermissionOption[] = candidates
    .filter(candidate => !offered.size || offered.has(candidate.choice))
    .map(({ optionId, name, kind }) => ({ optionId, name, kind }))
  const choiceFor = (optionId: string | null): string => {
    const choice = optionId === 'allow_once' ? 'once' : optionId === 'allow_always' ? 'always' : 'deny'
    // Hermes filters its choices, and its parser denies anything it did not offer. Never answer
    // with a wider permission than the one the user picked: fall back to deny, not to a sibling.
    if (offered.size && !offered.has(choice)) return 'deny'
    return choice
  }

  return { toolCall, options, choiceFor }
}

/** The option id out of a `session/request_permission` reply; `null` means cancelled or refused. */
export function selectedOptionId(frame: unknown): string | null {
  const body = asRecord(frame)
  if (!body || body.error) return null
  const result = asRecord(body.result)
  if (!result) return null
  const outcome = asRecord(result.outcome)
  if (outcome) {
    if ((str(outcome.outcome) ?? '') === 'cancelled') return null
    return str(outcome.optionId) ?? null
  }
  // Tolerate the flat form some clients use instead of the ACP outcome union.
  return str(result.selected) ?? str(result.optionId) ?? null
}

// ── Questions ────────────────────────────────────────────────────────────────────────────────

/** One thing Hermes is blocked on: its `clarify` question, in either wire shape. */
export type ClarifyQuestion = {
  /** Hermes's own id for the question (`qid` on a batch, the prompt id on a single one). */
  id: string
  text: string
  choices: string[]
  multi: boolean
}

function choiceLabels(value: unknown): string[] {
  if (!Array.isArray(value)) return []
  const labels: string[] = []
  for (const entry of value) {
    // A plain string is the documented shape; an object is what a newer gateway sends.
    const label = typeof entry === 'string' ? entry : str(asRecord(entry)?.label) ?? str(asRecord(entry)?.text)
    if (label) labels.push(label)
  }
  return labels
}

/**
 * The questions in a `clarify` request. A live gateway asks one at a time with the question at the
 * top level; a classic-CLI batch nests them under `questions`, which is the shape a parked
 * server→client frame carries.
 */
export function clarifyQuestions(params: Record<string, unknown>): ClarifyQuestion[] {
  const batch = Array.isArray(params.questions) ? params.questions : []
  if (batch.length) {
    const out: ClarifyQuestion[] = []
    for (const entry of batch) {
      const q = asRecord(entry)
      if (!q) continue
      const text = str(q.question) ?? str(q.text) ?? ''
      const choices = choiceLabels(q.choices)
      if (!text && !choices.length) continue
      out.push({
        id: str(q.qid) ?? str(q.id) ?? `q${out.length}`,
        text,
        choices,
        multi: q.multi_select === true || q.multiSelect === true
      })
    }
    return out
  }
  const text = str(params.question) ?? str(params.text) ?? ''
  if (!text) return []
  return [
    {
      id: str(params.qid) ?? str(params.prompt_id) ?? str(params.request_id) ?? 'q0',
      text,
      choices: choiceLabels(params.choices),
      multi: params.multi_select === true || params.multiSelect === true
    }
  ]
}

/** Free text typed into a question card arrives with this prefix (`app/src/view_chat.rs`). */
const TYPED_ANSWER = '__text__:'

/**
 * A question as a `session/request_permission`, the only blocking question ACP has. `_meta.vouy.
 * question` is what makes the GUI draw numbered choices and a free-text box instead of an approval,
 * and option ids are indices so a label with any punctuation in it still round-trips.
 */
export function questionPlan(question: ClarifyQuestion): PermissionPlan {
  const options: PermissionOption[] = question.choices.map((label, index) => ({
    optionId: `q${index}`,
    name: label,
    kind: 'allow_once'
  }))
  const toolCall: Record<string, unknown> = {
    toolCallId: `question-${question.id}`,
    name: 'clarify',
    title: question.text,
    kind: 'other',
    status: 'pending',
    rawInput: question.choices.length ? { choices: question.choices } : {},
    _meta: { vouy: { question: true, multiSelect: question.multi } }
  }
  const choiceFor = (optionId: string | null): string => {
    if (optionId === null) return ''
    if (optionId.startsWith(TYPED_ANSWER)) return optionId.slice(TYPED_ANSWER.length)
    if (optionId.startsWith('q')) {
      const index = Number(optionId.slice(1))
      // A pick that names no offered choice (a stale card) answers nothing rather than a guess.
      const label = Number.isInteger(index) ? question.choices[index] : undefined
      if (label !== undefined) return label
    }
    return optionId
  }
  return { toolCall, options, choiceFor }
}

// ── Config options ───────────────────────────────────────────────────────────────────────────

export type Mode = 'default' | 'auto'

export type ModelCatalog = {
  providers: Record<string, unknown>[]
  model?: string
  provider?: string
}

export function modesPayload(current: Mode): Record<string, unknown> {
  return {
    currentModeId: current,
    availableModes: [
      { id: 'default', name: 'Default', description: 'Ask before running commands or editing files' },
      { id: 'auto', name: 'Auto', description: 'Approve tool use without asking' }
    ]
  }
}

export function modeOption(current: Mode): Record<string, unknown> {
  return {
    id: 'mode',
    name: 'Session Mode',
    description: 'Controls how the agent requests permission',
    category: 'mode',
    type: 'select',
    currentValue: current,
    options: [
      {
        value: 'default',
        name: 'Default',
        description: 'Ask before running commands or editing files',
        _meta: { vouy: { permissionMode: 'default' } }
      },
      {
        value: 'auto',
        name: 'Auto',
        description: 'Approve tool use without asking',
        _meta: { vouy: { permissionMode: 'auto' } }
      }
    ]
  }
}

function providerRows(catalog: ModelCatalog): Record<string, unknown>[] {
  return catalog.providers.filter(provider => {
    const models = provider.models
    return Array.isArray(models) && models.some(model => typeof model === 'string')
  })
}

function providerLabel(provider: Record<string, unknown>): string {
  return str(provider.name) ?? str(provider.slug) ?? ''
}

/** Per-model effort lists live here; the GUI's effort submenu reads `_meta.vouy.efforts`. */
function effortsOf(provider: Record<string, unknown>, model: string): string[] | null {
  const capabilities = asRecord(provider.capabilities)
  const caps = asRecord(capabilities?.[model])
  const efforts = caps?.reasoning_efforts
  if (!Array.isArray(efforts)) return null
  const values = efforts.filter((e): e is string => typeof e === 'string' && e.length > 0)
  return values.length ? values : null
}

function effortEntries(values: string[]): { value: string; name: string }[] {
  return values.map(value => ({ value, name: value.replace(/^./, c => c.toUpperCase()) }))
}

/** `<provider label>/<model-id>` is the only model value the GUI understands. */
export function modelValue(label: string | undefined, model: string): string {
  return label ? `${label}/${model}` : model
}

export function splitModelValue(value: string): { label?: string; model: string } {
  const cut = value.indexOf('/')
  if (cut <= 0) return { model: value }
  return { label: value.slice(0, cut), model: value.slice(cut + 1) }
}

/** The `model` chip: options grouped by provider, current value in `<label>/<id>` form. */
export function modelOption(
  current: { model?: string; provider?: string },
  catalog: ModelCatalog
): Record<string, unknown> | null {
  const rows = providerRows(catalog)
  const currentModel = current.model ?? catalog.model
  const currentProvider = current.provider ?? catalog.provider

  const groups: Record<string, unknown>[] = []
  for (const provider of rows) {
    const label = providerLabel(provider)
    if (!label) continue
    const models = (provider.models as unknown[]).filter((m): m is string => typeof m === 'string' && m.length > 0)
    groups.push({
      group: label,
      name: label,
      options: models.map(model => {
        const entry: Record<string, unknown> = { value: modelValue(label, model), name: model }
        const efforts = effortsOf(provider, model)
        if (efforts) entry._meta = { vouy: { efforts: effortEntries(efforts) } }
        return entry
      })
    })
  }

  if (!groups.length && !currentModel) return null

  let label: string | undefined
  if (currentProvider) {
    label = providerLabel(rows.find(p => p.slug === currentProvider || p.name === currentProvider) ?? {}) || currentProvider
  }
  const option: Record<string, unknown> = {
    id: 'model',
    name: 'Model',
    category: 'model',
    type: 'select',
    options: groups.length
      ? groups
      : currentModel
        ? [{ value: modelValue(label, currentModel), name: currentModel }]
        : []
  }
  if (currentModel) option.currentValue = modelValue(label, currentModel)
  return option
}

/** The `effort` chip, only when the current model advertises reasoning efforts. */
export function effortOption(
  current: { model?: string; provider?: string; effort?: string },
  catalog: ModelCatalog
): Record<string, unknown> | null {
  const rows = providerRows(catalog)
  const currentModel = current.model ?? catalog.model
  const provider =
    rows.find(p => p.slug === current.provider || p.name === current.provider) ?? rows.find(p => p.is_current === true)
  const values = provider && currentModel ? effortsOf(provider, currentModel) : null
  if (!values) return null
  const chosen = current.effort && values.includes(current.effort) ? current.effort : values[0]
  return {
    id: 'effort',
    name: 'Effort',
    category: 'thought_level',
    type: 'select',
    currentValue: chosen,
    options: effortEntries(values),
    _meta: { vouy: { efforts: effortEntries(values) } }
  }
}

/**
 * The `fast` chip. Hermes reports the route's service tier as a word (`normal`, `fast`, `auto`,
 * `cold`, `ultrafast`); an empty one means this route has no tier to choose, so there is no chip —
 * a control that cannot do anything is worse than none.
 */
export function fastOption(tier: string | undefined): Record<string, unknown> | null {
  const current = str(tier)?.trim().toLowerCase()
  if (!current) return null
  const values = ['normal', 'fast']
  if (!values.includes(current)) values.push(current)
  return {
    id: 'fast',
    name: 'Fast',
    category: 'fast',
    type: 'select',
    currentValue: current,
    options: values.map(value => ({ value, name: value === 'fast' ? 'On' : value === 'normal' ? 'Off' : value }))
  }
}

/** The GUI's own list of titles that mean "no title yet" (`app/src/threads.rs`). */
const PLACEHOLDER_TITLES = [
  'new task',
  'new chat',
  'untitled',
  'untitled session',
  'untitled chat',
  'untitled task',
  'untitled conversation'
]

/**
 * A title worth showing, or nothing. Hermes writes `<session …>` style placeholders before it has
 * a real name, and the GUI's list has to be honoured here too: a placeholder that arrives as an
 * update would erase the name it already shows.
 */
export function meaningfulTitle(value: unknown): string | undefined {
  const title = str(value)?.trim()
  if (!title || title.startsWith('<')) return undefined
  if (PLACEHOLDER_TITLES.includes(title.toLowerCase())) return undefined
  return title
}
