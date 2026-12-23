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

function titleOf(name: string, kind: string, args: Record<string, unknown> | undefined, preview?: string): string {
  const subject = subjectOf(args)
  if (preview) return preview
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
          title: titleOf(name, kind, args, str(p.preview)),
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
        return [
          {
            sessionUpdate: 'tool_call_update',
            toolCallId: id,
            status: 'in_progress',
            content: [{ type: 'content', content: textBlock(message) }]
          }
        ]
      }
      case 'tool.complete': {
        const id = str(p.tool_id) ?? `tool-${++this.seq}`
        const name = str(p.name) ?? 'tool'
        const kind = this.kinds.get(id) ?? toolKind(name)
        const args = asRecord(p.args)
        const summary = str(p.summary)
        const status = failedResult(p.result, summary) ? 'failed' : 'completed'
        const content: Record<string, unknown>[] = []
        const text = str(p.result_text) ?? summary ?? (typeof p.result === 'string' ? p.result : undefined)
        if (text) content.push({ type: 'content', content: textBlock(text) })
        for (const diff of diffsFor(name, kind, args, str(p.inline_diff))) {
          content.push({ type: 'diff', path: diff.path, oldText: diff.old, newText: diff.new })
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
      case 'session.title': {
        const title = str(p.title)
        return title ? [{ sessionUpdate: 'session_info_update', title }] : []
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
        title: titleOf(name, kind, args),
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
