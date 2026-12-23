// The ACP server Vouy's desktop GUI spawns as `vouy-hermes acp`.
//
// Newline-delimited JSON-RPC 2.0 on stdio, nothing else on stdout. All knowledge of Hermes is
// behind `HermesApi` (src/types.ts); this file only turns its events into ACP notifications and
// its approvals into `session/request_permission` requests. The shapes are in acp-map.ts.

import { createInterface } from 'node:readline'
import type { Readable, Writable } from 'node:stream'
import type { Approval, Chat, HermesApi, HermesEvent } from './types.ts'
import type { AcpUpdate, ModelCatalog, Mode } from './acp-map.ts'
import {
  SessionMapper,
  effortOption,
  historyUpdates,
  modeOption,
  modesPayload,
  modelOption,
  notice,
  permissionPlan,
  promptUsage,
  selectedOptionId,
  splitModelValue
} from './acp-map.ts'

// Kept in step with hermes/package.json. The GUI shows it, it never gates anything.
const AGENT_VERSION = '0.1.0'

const PARSE_ERROR = -32700
const INVALID_REQUEST = -32600
const METHOD_NOT_FOUND = -32601
const INVALID_PARAMS = -32602
const INTERNAL_ERROR = -32603

const DEBUG = Boolean(process.env.VOUY_HERMES_DEBUG)

/** Diagnostics only: stdout belongs to ACP frames. */
export function debug(message: string): void {
  if (DEBUG) process.stderr.write(`[vouy-hermes] ${message}\n`)
}

type Json = Record<string, unknown>

function asRecord(value: unknown): Json | undefined {
  return value && typeof value === 'object' && !Array.isArray(value) ? (value as Json) : undefined
}

function str(value: unknown): string | undefined {
  return typeof value === 'string' ? value : undefined
}

function message(err: unknown): string {
  return err instanceof Error ? err.message : String(err)
}

/** One in-flight `session/prompt`. `done` may be called once; later calls are ignored. */
type Turn = {
  approvals: Set<number>
  result: Promise<Json>
  done: (value: Json) => void
  finished: () => boolean
}

function makeTurn(): Turn {
  let settle: (value: Json) => void = () => {}
  let finished = false
  const result = new Promise<Json>(resolve => {
    settle = resolve
  })
  return {
    approvals: new Set<number>(),
    result,
    done: value => {
      if (finished) return
      finished = true
      settle(value)
    },
    finished: () => finished
  }
}

type Session = {
  /** What the client holds and sends back. */
  id: string
  /** What Hermes answers to; differs only when `newChat` reported a resolved id. */
  hermesId: string
  profile: string
  cwd?: string
  title?: string
  model?: string
  provider?: string
  effort?: string
  mode: Mode
  mapper: SessionMapper
  turn?: Turn
  /** Updates seen before the opening reply are held back: the client registers the session first. */
  ready: boolean
  pending: AcpUpdate[]
}

export type AcpServerOptions = {
  input: Readable
  output: Writable
  api: HermesApi
  profile?: string
  version?: string
  /** Called when stdin ends, so the entry point can close the connection and exit 0. */
  onClose?: () => void
}

export class AcpServer {
  private readonly input: Readable
  private readonly output: Writable
  private readonly api: HermesApi
  private readonly defaultProfile: string
  private readonly version: string
  private readonly onClose: (() => void) | undefined

  private rl: ReturnType<typeof createInterface> | null = null
  private readonly unsubscribers: (() => void)[] = []
  private readonly sessions = new Map<string, Session>()
  private readonly aliases = new Map<string, string>()
  private readonly outbound = new Map<number, (frame: Json | null) => void>()
  private nextOutboundId = 1
  private initialized = false
  private client = { notices: false, configOptionUpdates: false }
  private stopped = false

  constructor(options: AcpServerOptions) {
    this.input = options.input
    this.output = options.output
    this.api = options.api
    this.defaultProfile = options.profile ?? 'default'
    this.version = options.version ?? AGENT_VERSION
    this.onClose = options.onClose
  }

  start(): void {
    this.unsubscribers.push(this.api.on(event => this.onEvent(event)))
    this.unsubscribers.push(this.api.onStatus(state => this.onStatus(state)))
    this.rl = createInterface({ input: this.input, crlfDelay: Infinity, terminal: false })
    this.rl.on('line', line => {
      const text = line.trim()
      if (text) void this.onLine(text)
    })
    this.rl.on('close', () => this.shutdown())
  }

  stop(): void {
    if (this.stopped) return
    this.stopped = true
    this.rl?.close()
    this.rl = null
    for (const off of this.unsubscribers.splice(0)) off()
    for (const [id, settle] of [...this.outbound]) {
      this.outbound.delete(id)
      settle(null)
    }
    for (const session of this.sessions.values()) this.endTurn(session, { stopReason: 'cancelled' })
  }

  // ── Framing ─────────────────────────────────────────────────────────────────────────────────

  private write(frame: Json): void {
    if (this.stopped) return
    try {
      this.output.write(`${JSON.stringify(frame)}\n`)
    } catch (err) {
      // The client closed its end. Nothing to report to: stderr is all that is left.
      debug(`write failed: ${message(err)}`)
    }
  }

  private reply(id: unknown, result: unknown): void {
    this.write({ jsonrpc: '2.0', id: id ?? null, result: result === undefined ? null : result })
  }

  private replyError(id: unknown, code: number, text: string, data?: unknown): void {
    const error: Json = { code, message: text }
    if (data !== undefined) error.data = data
    this.write({ jsonrpc: '2.0', id: id ?? null, error })
  }

  private notify(method: string, params: Json): void {
    this.write({ jsonrpc: '2.0', method, params })
  }

  private notifyUpdate(session: Session, update: AcpUpdate): void {
    // `notice` is gated on the client's capability: a client without it has nowhere to show one.
    if (update.sessionUpdate === 'notice' && !this.client.notices) return
    if (!session.ready) {
      session.pending.push(update)
      return
    }
    this.notify('session/update', { sessionId: session.id, update })
  }

  private flush(session: Session): void {
    session.ready = true
    for (const update of session.pending.splice(0)) {
      this.notify('session/update', { sessionId: session.id, update })
    }
  }

  /** A request to the client. `reply` settles with null if the answer can no longer matter. */
  private sendRequest(method: string, params: Json): { id: number; reply: Promise<Json | null> } {
    const id = this.nextOutboundId++
    const reply = new Promise<Json | null>(settle => this.outbound.set(id, settle))
    this.write({ jsonrpc: '2.0', id, method, params })
    return { id, reply }
  }

  private settleOutbound(id: number): void {
    const settle = this.outbound.get(id)
    if (!settle) return
    this.outbound.delete(id)
    settle(null)
  }

  // ── Inbound frames ──────────────────────────────────────────────────────────────────────────

  private async onLine(text: string): Promise<void> {
    let frame: unknown
    try {
      frame = JSON.parse(text)
    } catch {
      // A bad line must not kill the engine: the GUI keeps the pipe open and retries nothing.
      this.replyError(null, PARSE_ERROR, 'Parse error')
      return
    }
    const body = asRecord(frame)
    if (!body) {
      // Batches are not part of ACP; a bare value is not a JSON-RPC message.
      this.replyError(null, INVALID_REQUEST, 'Invalid request')
      return
    }
    const method = str(body.method)
    if (method !== undefined) {
      if (body.id === undefined || body.id === null) this.onNotification(method, asRecord(body.params) ?? {})
      else await this.onRequest(body.id, method, asRecord(body.params) ?? {})
      return
    }
    if (body.id !== undefined && body.id !== null) {
      this.onResponse(body)
      return
    }
    this.replyError(null, INVALID_REQUEST, 'Invalid request')
  }

  private onResponse(frame: Json): void {
    const id = typeof frame.id === 'number' ? frame.id : Number(frame.id)
    if (!Number.isInteger(id)) return
    const settle = this.outbound.get(id)
    if (!settle) return
    this.outbound.delete(id)
    settle(frame)
  }

  private async onRequest(id: unknown, method: string, params: Json): Promise<void> {
    try {
      if (method === 'initialize') {
        this.handleInitialize(id, params)
        return
      }
      if (!this.initialized) {
        this.replyError(id, INVALID_REQUEST, 'Not initialized. Call initialize first.')
        return
      }

      // One turn at a time per session. A prompt mid-turn is steering, a mode change is allowed,
      // and cancel must always get through; everything else waits for the turn to end.
      const target = this.sessionFor(params.sessionId)
      if (target?.turn && !allowedDuringTurn(method, params)) {
        this.replyError(id, INVALID_REQUEST, 'Prompt already in progress')
        return
      }

      switch (method) {
        case 'authenticate':
          // Vouy authenticates to Hermes itself; ACP has no credentials to check.
          this.reply(id, {})
          return
        case 'session/new':
          await this.handleNew(id, params)
          return
        case 'session/load':
          await this.handleLoad(id, params)
          return
        case 'session/resume':
          await this.handleResume(id, params)
          return
        case 'session/list':
          this.handleList(id, params)
          return
        case 'session/close':
          this.handleClose(id, params)
          return
        case 'session/prompt':
          await this.handlePrompt(id, params)
          return
        case 'session/cancel':
          await this.handleCancelRequest(id, params)
          return
        case 'session/set_config_option':
          await this.handleSetConfig(id, params)
          return
        case 'session/set_mode':
          this.handleSetMode(id, params)
          return
        default:
          this.replyError(id, METHOD_NOT_FOUND, 'Method not found')
      }
    } catch (err) {
      debug(`${method} failed: ${message(err)}`)
      this.replyError(id, INTERNAL_ERROR, message(err))
    }
  }

  private onNotification(method: string, params: Json): void {
    if (method === 'session/cancel') {
      const session = this.sessionFor(params.sessionId)
      if (session) void this.cancelTurn(session)
      return
    }
    // Unknown notifications are ignored: JSON-RPC forbids replying to them.
    debug(`ignored notification ${method}`)
  }

  // ── initialize ──────────────────────────────────────────────────────────────────────────────

  private handleInitialize(id: unknown, params: Json): void {
    const capabilities = asRecord(params.clientCapabilities) ?? {}
    const sessionCaps = asRecord(capabilities.session) ?? {}
    const meta = asRecord(asRecord(capabilities._meta)?.vouy) ?? {}
    this.client = {
      // Presence of the object, not its contents, is what the app's own engine checks.
      notices: capabilities.session !== undefined && sessionCaps.notices !== undefined,
      configOptionUpdates: meta.configOptionUpdates === true
    }
    this.initialized = true
    const version = str(asRecord(params.clientInfo)?.version)
    debug(`initialize from ${str(asRecord(params.clientInfo)?.name) ?? 'unknown client'} ${version ?? ''}`)

    this.reply(id, {
      protocolVersion: 1,
      agentCapabilities: {
        loadSession: true,
        promptCapabilities: { image: true, audio: false, embeddedContext: true },
        // MCP is Hermes's own business; these flags mirror the app's engine so the client's
        // capability checks behave the same, and we never send `mcp/message` ourselves.
        mcpCapabilities: { http: true, sse: true, acp: false },
        sessionCapabilities: { list: {}, resume: {}, close: {}, systemPrompt: {} },
        _meta: { vouy: { steering: true, historyPages: true } }
      },
      agentInfo: { name: 'vouy-hermes', title: 'Vouy Hermes', version: this.version },
      authMethods: []
    })
  }

  // ── sessions ────────────────────────────────────────────────────────────────────────────────

  private handleNew(id: unknown, params: Json): Promise<void> {
    return this.openSession(id, params)
  }

  private async openSession(id: unknown, params: Json): Promise<void> {
    const profile = this.profileFrom(asRecord(params._meta))
    const cwd = str(params.cwd) || undefined

    let chat: Chat
    try {
      chat = await this.api.newChat({ profile, cwd })
    } catch (err) {
      this.replyError(id, INTERNAL_ERROR, `Could not open a new chat: ${message(err)}`)
      return
    }
    if (!chat || !chat.id) {
      this.replyError(id, INTERNAL_ERROR, 'Hermes did not return a session id')
      return
    }

    const session = this.addSession(chat.id, chat.resolvedId ?? chat.id, profile, cwd, chat.model)
    const configOptions = await this.configOptions(session)
    this.reply(id, {
      sessionId: session.id,
      configOptions,
      modes: modesPayload(session.mode),
      // The app ignores this; it is the marker its own engine sends next to hook notifications.
      _meta: { vouy: { hooksVersion: 1 } }
    })
    if (this.client.configOptionUpdates) this.emitConfigUpdate(session, configOptions)
    this.flush(session)
    this.surfacePendingApprovals(session)
  }

  private async handleLoad(id: unknown, params: Json): Promise<void> {
    const requested = str(params.sessionId)
    if (!requested) {
      this.replyError(id, INVALID_PARAMS, 'sessionId is required')
      return
    }
    const existing = this.sessionFor(requested)
    const profile = this.profileFrom(asRecord(params._meta), existing?.profile)
    const cwd = str(params.cwd) || existing?.cwd

    let history: { messages?: unknown[]; [key: string]: unknown }
    try {
      history = await this.api.history(requested, profile)
    } catch (err) {
      // The GUI falls back to its own copy and shows the thread read-only, which is better than
      // an empty pane and better than pretending the load worked.
      this.replyError(id, INTERNAL_ERROR, `Could not reopen that chat: ${message(err)}`)
      return
    }

    const session = existing ?? this.addSession(requested, requested, profile, cwd)
    // Replay first: the reducer flips its `loaded` flag when the reply arrives.
    for (const update of historyUpdates(history)) {
      this.notify('session/update', { sessionId: session.id, update })
    }
    const configOptions = await this.configOptions(session)
    // No sessionId in a load result: the client keys everything off the id it sent.
    this.reply(id, {
      configOptions,
      modes: modesPayload(session.mode),
      _meta: { vouy: { hooksVersion: 1 } }
    })
    if (this.client.configOptionUpdates) this.emitConfigUpdate(session, configOptions)
    this.flush(session)
    this.surfacePendingApprovals(session)
  }

  private async handleResume(id: unknown, params: Json): Promise<void> {
    const requested = str(params.sessionId)
    if (!requested) {
      this.replyError(id, INVALID_PARAMS, 'sessionId is required')
      return
    }
    const session =
      this.sessionFor(requested) ??
      this.addSession(requested, requested, this.profileFrom(asRecord(params._meta)), str(params.cwd) || undefined)
    const configOptions = await this.configOptions(session)
    this.reply(id, { configOptions, modes: modesPayload(session.mode) })
    this.flush(session)
    this.surfacePendingApprovals(session)
  }

  private handleList(id: unknown, params: Json): void {
    const cwd = str(params.cwd)
    const sessions = [...this.sessions.values()]
      .filter(session => !cwd || session.cwd === cwd)
      .map(session => ({
        sessionId: session.id,
        ...(session.cwd ? { cwd: session.cwd } : {}),
        ...(session.title ? { title: session.title } : {})
      }))
    this.reply(id, { sessions })
  }

  private handleClose(id: unknown, params: Json): void {
    const session = this.sessionFor(params.sessionId)
    if (session) {
      this.endTurn(session, { stopReason: 'cancelled' })
      this.sessions.delete(session.id)
      for (const [alias, target] of [...this.aliases]) if (target === session.id) this.aliases.delete(alias)
    }
    this.reply(id, {})
  }

  // ── prompts ─────────────────────────────────────────────────────────────────────────────────

  private async handlePrompt(id: unknown, params: Json): Promise<void> {
    const session = this.sessionFor(params.sessionId)
    if (!session) {
      this.replyError(id, INVALID_PARAMS, 'Unknown session')
      return
    }
    const { text, attachments } = promptParts(params.prompt)
    if (!text && !attachments.length) {
      this.replyError(id, INVALID_PARAMS, 'The prompt was empty')
      return
    }
    if (session.turn) {
      await this.steer(id, session, text, attachments)
      return
    }
    await this.runTurn(id, session, text, attachments)
  }

  private async runTurn(
    id: unknown,
    session: Session,
    text: string,
    attachments: Record<string, unknown>[]
  ): Promise<void> {
    const turn = makeTurn()
    session.turn = turn
    session.mapper.reset()

    let failure: unknown = null
    try {
      await this.api.submit({
        sessionId: session.hermesId,
        profile: session.profile,
        text,
        attachments: attachments.length ? attachments : undefined
      })
    } catch (err) {
      failure = err
    }

    if (failure !== null && !turn.finished()) {
      // The turn never started, so no `message.complete` is coming: answer the request now.
      if (session.turn === turn) session.turn = undefined
      turn.done({ stopReason: 'refusal' })
      this.replyError(id, INTERNAL_ERROR, `Hermes could not take the prompt: ${message(failure)}`)
      return
    }

    const result = await turn.result
    this.reply(id, result)
  }

  /**
   * A prompt while a turn runs is steering, not a second turn. Hermes admits it and reports
   * `status: 'steered'`; the turn itself keeps its own `session/prompt` open.
   */
  private async steer(
    id: unknown,
    session: Session,
    text: string,
    attachments: Record<string, unknown>[]
  ): Promise<void> {
    try {
      const admitted = await this.api.submit({
        sessionId: session.hermesId,
        profile: session.profile,
        text,
        attachments: attachments.length ? attachments : undefined
      })
      const absorbed = admitted?.status !== 'failed'
      this.reply(id, {
        stopReason: 'end_turn',
        _meta: { vouy: { steering: absorbed ? 'absorbed' : 'dropped' } }
      })
    } catch (err) {
      debug(`steering prompt rejected: ${message(err)}`)
      this.replyError(id, INTERNAL_ERROR, `Hermes could not take the steering prompt: ${message(err)}`)
    }
  }

  private async handleCancelRequest(id: unknown, params: Json): Promise<void> {
    const session = this.sessionFor(params.sessionId)
    if (session) await this.cancelTurn(session)
    // The contract's cancel result is null; an unknown session is a no-op, not an error.
    this.reply(id, null)
  }

  private async cancelTurn(session: Session): Promise<void> {
    try {
      await this.api.interrupt(session.hermesId, session.profile)
    } catch (err) {
      debug(`interrupt failed: ${message(err)}`)
    }
    // Resolve here rather than waiting for a `message.complete` that a wedged turn may never
    // send: an unanswered `session/prompt` stalls the GUI until it closes the window.
    this.endTurn(session, { stopReason: 'cancelled' })
  }

  private endTurn(session: Session, result: Json): void {
    const turn = session.turn
    if (!turn) return
    session.turn = undefined
    // Any card still on screen can no longer be answered: settle it, which answers Hermes deny.
    for (const requestId of [...turn.approvals]) this.settleOutbound(requestId)
    turn.approvals.clear()
    turn.done(result)
  }

  // ── config ──────────────────────────────────────────────────────────────────────────────────

  private async handleSetConfig(id: unknown, params: Json): Promise<void> {
    const session = this.sessionFor(params.sessionId)
    if (!session) {
      this.replyError(id, INVALID_PARAMS, 'Unknown session')
      return
    }
    const configId = str(params.configId)
    if (configId === 'mode') {
      if (!this.setMode(session, str(params.value))) {
        this.replyError(id, INVALID_PARAMS, 'Unknown mode')
        return
      }
      const configOptions = await this.configOptions(session)
      this.reply(id, { configOptions })
      this.emitConfigUpdate(session, configOptions)
      return
    }
    if (session.turn) {
      this.replyError(id, INVALID_REQUEST, 'Prompt already in progress')
      return
    }

    if (configId === 'model') {
      const value = str(params.value)
      if (!value) {
        this.replyError(id, INVALID_PARAMS, 'Unknown config option')
        return
      }
      try {
        await this.api.rpc('config.set', {
          profile: session.profile,
          session_id: session.hermesId,
          key: 'model',
          value
        })
      } catch (err) {
        this.replyError(id, INTERNAL_ERROR, `Could not switch model: ${message(err)}`)
        return
      }
      const split = splitModelValue(value)
      session.model = split.model
      if (split.label) session.provider = split.label
      const configOptions = await this.configOptions(session)
      this.reply(id, { configOptions })
      this.emitConfigUpdate(session, configOptions)
      return
    }

    if (configId === 'effort') {
      const value = str(params.value)
      if (!value) {
        this.replyError(id, INVALID_PARAMS, 'Unknown config option')
        return
      }
      try {
        await this.api.rpc('config.set', {
          profile: session.profile,
          session_id: session.hermesId,
          key: 'reasoning_effort',
          value
        })
      } catch (err) {
        this.replyError(id, INTERNAL_ERROR, `Could not change effort: ${message(err)}`)
        return
      }
      session.effort = value
      const configOptions = await this.configOptions(session)
      this.reply(id, { configOptions })
      this.emitConfigUpdate(session, configOptions)
      return
    }

    this.replyError(id, INVALID_PARAMS, 'Unknown config option')
  }

  private handleSetMode(id: unknown, params: Json): void {
    const session = this.sessionFor(params.sessionId)
    if (!session) {
      this.replyError(id, INVALID_PARAMS, 'Unknown session')
      return
    }
    if (!this.setMode(session, str(params.modeId))) {
      this.replyError(id, INVALID_PARAMS, 'Unknown mode')
      return
    }
    this.reply(id, {})
    this.emitConfigUpdate(session, null)
  }

  private setMode(session: Session, value: string | undefined): boolean {
    if (value !== 'default' && value !== 'auto') return false
    session.mode = value
    return true
  }

  /** Mode is the one family the contract says to push as a config option, never as a mode event. */
  private emitConfigUpdate(session: Session, options: Record<string, unknown>[] | null): void {
    if (!this.client.configOptionUpdates) return
    if (options) {
      this.notifyUpdate(session, { sessionUpdate: 'config_option_update', configOptions: options })
      return
    }
    void this.configOptions(session).then(built => {
      this.notifyUpdate(session, { sessionUpdate: 'config_option_update', configOptions: built })
    })
  }

  private async configOptions(session: Session): Promise<Record<string, unknown>[]> {
    const catalog = await this.modelCatalog(session)
    if (!session.model && catalog.model) session.model = catalog.model
    if (!session.provider && catalog.provider) session.provider = catalog.provider
    const options: Record<string, unknown>[] = []
    const model = modelOption({ model: session.model, provider: session.provider }, catalog)
    if (model) options.push(model)
    options.push(modeOption(session.mode))
    const effort = effortOption(
      { model: session.model, provider: session.provider, effort: session.effort },
      catalog
    )
    if (effort) options.push(effort)
    return options
  }

  private async modelCatalog(session: Session): Promise<ModelCatalog> {
    try {
      const data = asRecord(
        await this.api.rpc('model.options', { profile: session.profile, session_id: session.hermesId })
      )
      const providers: Record<string, unknown>[] = []
      for (const entry of Array.isArray(data?.providers) ? data.providers : []) {
        const provider = asRecord(entry)
        if (provider) providers.push(provider)
      }
      return { providers, model: str(data?.model), provider: str(data?.provider) }
    } catch (err) {
      // A catalog is a convenience: no chips is a supported state, a broken turn is not.
      debug(`model.options unavailable: ${message(err)}`)
      return { providers: [] }
    }
  }

  // ── Hermes events ───────────────────────────────────────────────────────────────────────────

  private onEvent(event: HermesEvent): void {
    const params = event.params ?? {}

    if (event.method === 'approval.request') {
      const session = this.sessionForEvent(params)
      if (!session) {
        debug('approval for an unknown session dropped')
        return
      }
      void this.handleApproval(params, session)
      return
    }

    const session = this.sessionForEvent(params)
    if (!session) {
      debug(`event ${event.method} had no session to land in`)
      return
    }

    for (const update of session.mapper.onEvent(event)) this.notifyUpdate(session, update)

    if (event.method === 'message.complete') {
      const status = str(params.status)
      const failed = status === 'error' || Boolean(str(params.error))
      const stopReason = status === 'interrupted' ? 'cancelled' : failed ? 'refusal' : 'end_turn'
      const usage = promptUsage(params.usage)
      this.endTurn(session, usage ? { stopReason, usage } : { stopReason })
    }
  }

  /** Event payloads carry the session id in `params`, except deltas, which rely on being alone. */
  private sessionForEvent(params: Json): Session | undefined {
    const id =
      str(params.session_id) ??
      str(params.sessionId) ??
      str(asRecord(params.payload)?.session_id)
    if (id) return this.sessionFor(id)
    const running = [...this.sessions.values()].filter(session => session.turn)
    if (running.length === 1) return running[0]
    if (this.sessions.size === 1) return [...this.sessions.values()][0]
    return undefined
  }

  private onStatus(state: string): void {
    if (state !== 'error' && state !== 'closed') return
    for (const session of this.sessions.values()) {
      if (!session.turn) continue
      if (this.client.notices) this.notifyUpdate(session, notice('error', 'Lost the connection to Hermes'))
      this.endTurn(session, { stopReason: 'cancelled' })
    }
  }

  // ── approvals ──────────────────────────────────────────────────────────────────────────────

  private async surfacePendingApprovals(session: Session): Promise<void> {
    try {
      const waiting = await this.api.pendingApprovals(session.hermesId, session.profile)
      for (const approval of waiting) void this.handleApproval(approval, session)
    } catch (err) {
      debug(`pending approvals unavailable: ${message(err)}`)
    }
  }

  private async handleApproval(raw: Json | Approval, session: Session): Promise<void> {
    const approval = normalizeApproval(raw, session.hermesId)
    if (!approval.requestId) {
      debug('approval without a request id dropped')
      return
    }

    if (session.mode === 'auto' && !('smart_denied' in raw && raw.smart_denied === true)) {
      // Auto mode is the user's standing answer: allow this one action without a card. A
      // smart-denied approval is the exception — Hermes decided it needs a human, so show it.
      const offered = new Set(approval.choices.map(choice => choice.id))
      try {
        await this.api.answer({
          sessionId: session.hermesId,
          requestId: approval.requestId,
          choice: offered.size && !offered.has('once') ? 'deny' : 'once',
          profile: session.profile
        })
      } catch (err) {
        debug(`auto approval failed: ${message(err)}`)
      }
      if (this.client.notices) {
        this.notifyUpdate(session, notice('info', 'Approved automatically', approval.command ?? approval.description))
      }
      return
    }

    const plan = permissionPlan(approval)
    const request = this.sendRequest('session/request_permission', {
      sessionId: session.id,
      toolCall: plan.toolCall,
      options: plan.options
    })
    const turn = session.turn
    if (turn) turn.approvals.add(request.id)

    let frame: Json | null = null
    try {
      frame = await request.reply
    } finally {
      if (turn) turn.approvals.delete(request.id)
    }

    const choice = plan.choiceFor(selectedOptionId(frame))
    try {
      await this.api.answer({
        sessionId: session.hermesId,
        requestId: approval.requestId,
        choice,
        profile: session.profile
      })
    } catch (err) {
      // The turn may have ended while the card was up; Hermes then has nothing to answer.
      debug(`could not answer approval ${approval.requestId}: ${message(err)}`)
    }
  }

  // ── helpers ────────────────────────────────────────────────────────────────────────────────

  private addSession(id: string, hermesId: string, profile: string, cwd?: string, model?: string): Session {
    const session: Session = {
      id,
      hermesId,
      profile,
      cwd,
      model,
      mode: 'default',
      mapper: new SessionMapper(hermesId),
      ready: false,
      pending: []
    }
    this.sessions.set(session.id, session)
    // Hermes may answer to a different id than the one we handed the client; events arrive with
    // Hermes's id, so keep both spellings pointing at the session.
    this.aliases.set(id, id)
    if (hermesId !== id) this.aliases.set(hermesId, id)
    return session
  }

  private sessionFor(value: unknown): Session | undefined {
    const id = str(value)
    if (!id) return undefined
    const resolved = this.aliases.get(id) ?? id
    return this.sessions.get(resolved)
  }

  private profileFrom(meta: Json | undefined, fallback?: string): string {
    const vouy = asRecord(meta?.vouy)
    return (
      str(meta?.agent) ??
      str(meta?.profile) ??
      str(vouy?.agent) ??
      str(vouy?.profile) ??
      fallback ??
      this.defaultProfile
    )
  }

  private shutdown(): void {
    this.stop()
    this.onClose?.()
  }
}

/** Only a mode change and a cancel get through a running turn; a prompt is steering. */
function allowedDuringTurn(method: string, params: Json): boolean {
  if (method === 'session/cancel' || method === 'session/prompt' || method === 'session/set_mode') return true
  return method === 'session/set_config_option' && str(params.configId) === 'mode'
}

/** ACP prompt blocks in, Hermes's `{text, attachments}` out. */
export function promptParts(prompt: unknown): { text: string; attachments: Record<string, unknown>[] } {
  const texts: string[] = []
  const attachments: Record<string, unknown>[] = []
  for (const block of Array.isArray(prompt) ? prompt : []) {
    const b = asRecord(block)
    if (!b) continue
    const type = str(b.type)
    if (type === 'text') {
      const text = str(b.text)
      if (text) texts.push(text)
      continue
    }
    if (type === 'resource_link') {
      // The GUI puts the link's own line in a text block; keep the URI as the reference.
      const uri = str(b.uri) ?? str(b.name)
      if (uri) texts.push(uri)
      continue
    }
    if (type === 'resource') {
      const resource = asRecord(b.resource)
      const text = str(resource?.text)
      const uri = str(resource?.uri)
      if (text) texts.push(text)
      else if (uri) texts.push(uri)
      const blob = str(resource?.blob)
      if (blob) {
        attachments.push({
          type: 'resource',
          uri: uri ?? '',
          mimeType: str(resource?.mimeType) ?? 'application/octet-stream',
          data: blob
        })
      }
      continue
    }
    if (type === 'image') {
      const data = str(b.data)
      const mimeType = str(b.mimeType) ?? 'image/png'
      if (data) attachments.push({ type: 'image', mimeType, data })
      else {
        const uri = str(b.uri)
        if (uri) texts.push(uri)
      }
      continue
    }
    // Unknown block types are skipped rather than refused: a newer client may add one.
  }
  return { text: texts.join('\n'), attachments }
}

/** Approval payloads arrive as raw event params or already typed by `pendingApprovals`. */
function normalizeApproval(raw: Json | Approval, sessionId: string): Approval {
  if ('choices' in raw && Array.isArray((raw as Approval).choices) && 'requestId' in raw) {
    return raw as Approval
  }
  const p = raw as Json
  const choices = Array.isArray(p.choices)
    ? p.choices.map(entry => {
        const c = asRecord(entry)
        const id = str(c?.id) ?? str(entry) ?? ''
        return { id, label: str(c?.label) ?? id, kind: str(c?.kind) }
      })
    : []
  return {
    sessionId: str(p.session_id) ?? str(p.sessionId) ?? sessionId,
    requestId: str(p.request_id) ?? str(p.requestId) ?? '',
    kind: p.kind === 'command' || p.kind === 'access' || p.kind === 'network' ? p.kind : undefined,
    command: str(p.command),
    description: str(p.description),
    path: str(p.path),
    host: str(p.host),
    risk: str(p.risk),
    choices: choices.filter(choice => choice.id)
  }
}
