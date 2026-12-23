// The ACP server Vouy's desktop GUI spawns as `vouy-hermes acp`.
//
// Newline-delimited JSON-RPC 2.0 on stdio, nothing else on stdout. All knowledge of Hermes is
// behind `HermesApi` (src/types.ts); this file only turns its events into ACP notifications and
// its approvals into `session/request_permission` requests. The shapes are in acp-map.ts.

import { createInterface } from 'node:readline'
import type { Readable, Writable } from 'node:stream'
import type { Approval, Chat, Command, HermesApi, HermesEvent } from './types.ts'
import type { AcpUpdate, ClarifyQuestion, ModelCatalog, Mode } from './acp-map.ts'
// The slash catalogue, resolved the way Hermes's own clients resolve it: aliases, retired names,
// and the commands the gateway will not run for a shared session at all.
import { palette, parseCatalog, resolveCommand, type Catalog, type LocalPlan, type Resolution } from './commands.ts'
import {
  ChildView,
  SessionMapper,
  clarifyQuestions,
  effortOption,
  fastOption,
  historyUpdates,
  meaningfulTitle,
  modeOption,
  modesPayload,
  modelOption,
  notice,
  permissionPlan,
  promptUsage,
  questionPlan,
  selectedOptionId,
  splitModelValue
} from './acp-map.ts'
// A restart this process asked for is not an outage; messaging.ts is the only thing that restarts.
import { restartInFlight, restartSettled } from './messaging.ts'
// The team panel's domain layer: rooms are Hermes's, and teams.ts only names what they mean.
import {
  approveTeam,
  continueTeam,
  createTeam,
  disbandTeam,
  listTeams,
  renameTeam,
  sendToTeam,
  setTeamMembers,
  stopTeam,
  teamContext,
  teamLog,
  teamState
} from './teams.ts'

// Kept in step with hermes/package.json. The GUI shows it, it never gates anything.
const AGENT_VERSION = '0.1.0'

const PARSE_ERROR = -32700
const INVALID_REQUEST = -32600
const METHOD_NOT_FOUND = -32601
const INVALID_PARAMS = -32602
/** The crew actions that name a room. `list` and `create` are about no room in particular. */
const CREW_ROOM_ACTIONS = new Set(['log', 'send', 'rename', 'members', 'stop', 'continue', 'approve', 'disband', 'state', 'context'])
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

/** A whole number from a number or the digits of a string; anything else is “not given”. */
function whole(value: unknown): number | undefined {
  const number = typeof value === 'string' && value.trim() !== '' ? Number(value) : value
  return typeof number === 'number' && Number.isFinite(number) ? Math.trunc(number) : undefined
}

/** A roster as the crew request spells it: a list of profiles, or one comma-separated string. */
function profilesOf(value: unknown): string[] {
  const rows = Array.isArray(value) ? value : typeof value === 'string' ? value.split(',') : []
  return rows
    .map((row) => (typeof row === 'string' ? row.trim() : ''))
    .filter((profile) => profile !== '')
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
  /** `service_tier` as Hermes reports it; empty means this route has no fast chip. */
  serviceTier?: string
  mode: Mode
  mapper: SessionMapper
  turn?: Turn
  /** The gateway's command catalogue, fetched once: the composer's list and what `/x` may run. */
  commands?: Command[]
  /** The same catalogue unflattened: what `/x` takes, its aliases, and what may not be dispatched. */
  catalog?: Catalog
  /** Where this chat's context went, fetched at most once and then carried on every meter update. */
  breakdown?: Json
  breakdownPending?: boolean
  /** The last token window seen, so the breakdown can be added to it when it arrives late. */
  usage?: { used: number; size: number }
  /** Updates seen before the opening reply are held back: the client registers the session first. */
  ready: boolean
  pending: AcpUpdate[]
}

/** One prompt block that has to be handed to Hermes before the turn can carry it. */
type PromptAttachment =
  | { kind: 'image' | 'media' | 'pdf'; dataBase64: string; mime: string; filename: string }
  | { kind: 'file'; name: string; dataUrl?: string; path?: string }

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
  /** Delegated children by their own session id: they are panes, but they are not our sessions. */
  private readonly children = new Map<string, ChildView>()
  private readonly aliases = new Map<string, string>()
  private readonly outbound = new Map<number, (frame: Json | null) => void>()
  private nextOutboundId = 1
  private initialized = false
  private client = { notices: false, configOptionUpdates: false }
  /** A restart we told the client about is in flight; the redial's `ready` closes it out. */
  private restarting = false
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
        case '_vouy/subagent':
          // The GUI's own request: its subagent panel asks us to list, read, steer and answer
          // children, none of which is a session in its own right.
          await this.handleSubagent(id, params)
          return
        case '_vouy/crew':
          // The same shape for the window's Crew: rooms are Hermes's hosted group chats, and the
          // panel lists, reads, writes and seats them without any of it being a session.
          await this.handleCrew(id, params)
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
    // After the reply: the client only accepts session updates for a session it already knows.
    await this.announceCommands(session)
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
    for (const entry of this.replayed(history)) {
      this.notify('session/update', { sessionId: session.id, update: entry.update })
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
    await this.announceCommands(session)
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
      // One command still makes sense mid-turn: the one that ends it. Anything else is steering.
      const stop = attachments.length ? null : await this.resolveAt(session, text)
      if (stop?.kind === 'local' && stop.plan.call === 'session.interrupt') {
        try {
          await this.api.interrupt(session.hermesId, session.profile)
        } catch (err) {
          this.replyError(id, INTERNAL_ERROR, `Hermes would not stop the turn: ${message(err)}`)
          return
        }
        if (this.client.notices) this.notifyUpdate(session, notice('info', 'Stopped', 'The turn is ending.'))
        this.reply(id, { stopReason: 'end_turn' })
        return
      }
      await this.steer(id, session, text, attachments)
      return
    }
    // A line that is only a command belongs to Hermes. With a pasted file on it, it is a turn:
    // the file has nowhere to go in a command, and dropping it silently is worse than ignoring `/`.
    const command = attachments.length ? null : await this.resolveAt(session, text)
    if (command?.kind === 'dispatch') {
      await this.runCommand(id, session, command.name + (command.args ? ` ${command.args}` : ''))
      return
    }
    if (command?.kind === 'local') {
      await this.runLocal(id, session, command.name, command.plan)
      return
    }
    // A retired name is answered, not sent: the notice says what replaced it.
    if (command?.kind === 'retired') {
      await this.runLocal(id, session, text.trim(), { call: 'none', notice: command.notice })
      return
    }
    await this.runTurn(id, session, text, attachments)
  }

  /** What a `/name …` prompt resolves to, by the gateway's own rules for names and aliases. */
  private async resolveAt(session: Session, text: string): Promise<Resolution | null> {
    const trimmed = text.trim()
    if (!trimmed.startsWith('/')) return null
    const catalog = await this.catalogFor(session)
    const resolution = resolveCommand(catalog, trimmed)
    return resolution.kind === 'unknown' ? null : resolution
  }

  /** The unflattened catalogue, fetched once per session; a failure is not cached. */
  private async catalogFor(session: Session): Promise<Catalog> {
    if (session.catalog) return session.catalog
    try {
      const raw = await this.api.commandCatalog({ sessionId: session.hermesId })
      const catalog = parseCatalog(raw)
      if (catalog.entries.size) {
        session.catalog = catalog
        return catalog
      }
    } catch (err) {
      debug(`command catalog unavailable: ${message(err)}`)
    }
    // A gateway older than the catalogue still lists its names: those are dispatchable by
    // definition, which is all the resolver needs to send `/title x` where it belongs.
    const commands = await this.commandsFor(session)
    if (commands.length) {
      const fallback = parseCatalog({
        pairs: commands.map(command => [command.name, command.description]),
        commands: Object.fromEntries(commands.map(command => [command.name, {
          argument_mode: null,
          slash_exec: true,
          ...(command.hint ? { hint: command.hint } : {})
        }]))
      })
      return fallback
    }
    // Nothing to resolve against: every line becomes an ordinary turn, which is the old behaviour.
    return parseCatalog({})
  }

  /** The catalogue, fetched once per session. A failure is not cached: the next prompt asks again. */
  private async commandsFor(session: Session): Promise<Command[]> {
    if (session.commands) return session.commands
    try {
      // The session already names its profile; sending one alongside it is refused as a mismatch
      // when the two spellings differ (a local gateway calls the same profile `default`).
      const commands = await this.api.commands({ sessionId: session.hermesId })
      session.commands = Array.isArray(commands) ? commands : []
      return session.commands
    } catch (err) {
      debug(`commands unavailable: ${message(err)}`)
      return []
    }
  }

  /** Hermes's command names carry a leading slash; ACP wants the bare name. */
  private async announceCommands(session: Session): Promise<void> {
    // The unflattened catalogue carries the choices each command takes, so the composer can show
    // `/backup snapshot` rather than a bare name. Without it, the flat list is still correct.
    const catalog = await this.catalogFor(session)
    if (catalog.entries.size) {
      const rows = palette(catalog.entries.values())
      if (rows.length) {
        this.notifyUpdate(session, {
          sessionUpdate: 'available_commands_update',
          availableCommands: rows.map(row => ({
            name: row.name,
            description: row.description,
            ...(row.hint ? { input: { hint: row.hint } } : {})
          }))
        })
        return
      }
    }
    const commands = await this.commandsFor(session)
    if (!commands.length) return
    this.notifyUpdate(session, {
      sessionUpdate: 'available_commands_update',
      availableCommands: commands.map(command => ({
        name: command.name.replace(/^\//, ''),
        description: command.description,
        ...(command.hint ? { input: { hint: command.hint } } : {})
      }))
    })
  }

  /**
   * A command the gateway refuses to dispatch for a shared session, done here instead. Where
   * Hermes has a method for what the command means, this calls it; where the effect belongs to a
   * terminal or to the window, the answer says which. Either way it lands as a transcript line, so
   * the window needs no special case for it.
   */
  private async runLocal(id: unknown, session: Session, typed: string, plan: LocalPlan): Promise<void> {
    const turn = makeTurn()
    session.turn = turn
    session.mapper.reset()

    let text: string
    try {
      switch (plan.call) {
        case 'session.interrupt':
          await this.api.interrupt(session.hermesId, session.profile)
          text = 'Stopped.'
          break
        case 'session.undo': {
          const out = await this.api.rpc('session.undo', {
            session_id: session.hermesId,
            intent: plan.intent,
            ...(session.profile ? { profile: session.profile } : {})
          })
          const removed = typeof (out as Record<string, unknown> | null)?.removed === 'number'
            ? ((out as Record<string, unknown>).removed as number)
            : 0
          const what = removed === 1 ? 'the last turn' : `the last ${removed} turns`
          text = removed === 0
            ? 'There was nothing to undo.'
            : plan.intent === 'retry'
              ? `Dropped ${what}; send it again when you are ready.`
              : `Removed ${what}.`
          break
        }
        case 'session.save': {
          const out = await this.api.rpc('session.save', {
            session_id: session.hermesId,
            ...(session.profile ? { profile: session.profile } : {})
          })
          const file = str((out as Record<string, unknown> | null)?.file)
          text = file ? `Saved to ${file}.` : 'Saved.'
          break
        }
        case 'session.history': {
          const history = await this.api.history(session.hermesId, session.profile)
          const stored = Array.isArray(history.messages) ? history.messages.length : 0
          text = stored === 1 ? 'Hermes has 1 message stored for this chat.' : `Hermes has ${stored} messages stored for this chat.`
          break
        }
        case 'none':
          text = plan.notice
          break
      }
    } catch (err) {
      if (session.turn === turn) session.turn = undefined
      turn.done({ stopReason: 'refusal' })
      // A Hermes that does not implement the method behind a command is not an outage: say which
      // command it was and that this backend cannot do it, in the transcript where it was typed.
      if (/unknown method|not available on this Hermes/i.test(message(err))) {
        for (const update of session.mapper.commandOutput(`${typed}: this Hermes has no backend for that command.`)) {
          this.emitUpdate(session, update)
        }
        this.reply(id, await turn.result)
        return
      }
      this.replyError(id, INTERNAL_ERROR, `${typed}: ${message(err)}`)
      return
    }

    for (const update of session.mapper.commandOutput(text)) this.emitUpdate(session, update)
    void this.refreshSession(session)
    this.endTurn(session, { stopReason: 'end_turn' })
    this.reply(id, await turn.result)
  }

  /**
   * A slash command runs against the stored session and answers in the transcript, so the GUI
   * needs no special case for it. `/title x` and friends change the session itself, which is why
   * the info is re-read afterwards: nothing about that is in the command's output.
   */
  private async runCommand(id: unknown, session: Session, text: string): Promise<void> {
    const turn = makeTurn()
    session.turn = turn
    session.mapper.reset()

    let answer: Json
    try {
      answer = await this.api.dispatchCommand(session.hermesId, text.trim(), session.profile)
    } catch (err) {
      session.turn = undefined
      turn.done({ stopReason: 'refusal' })
      this.replyError(id, INTERNAL_ERROR, `Hermes could not run ${text.trim()}: ${message(err)}`)
      return
    }

    const noticeText = str(answer.notice)
    if (noticeText && this.client.notices) this.notifyUpdate(session, notice('info', noticeText))

    // `send` and `skill` commands answer with a prompt to run: they are a turn, not text.
    const prompt = str(answer.message)
    const wantsTurn = (str(answer.type) === 'send' || str(answer.type) === 'skill') && Boolean(prompt)
    if (!wantsTurn) {
      for (const update of session.mapper.commandOutput(str(answer.output) ?? '')) this.emitUpdate(session, update)
    }

    try {
      if (wantsTurn && prompt) await this.submitPrompt(session, prompt, [])
    } catch (err) {
      if (session.turn === turn) session.turn = undefined
      turn.done({ stopReason: 'refusal' })
      this.replyError(id, INTERNAL_ERROR, `Hermes could not take the prompt: ${message(err)}`)
      return
    }

    if (!wantsTurn) {
      void this.refreshSession(session)
      this.endTurn(session, { stopReason: 'end_turn' })
    }
    this.reply(id, await turn.result)
  }

  private async runTurn(id: unknown, session: Session, text: string, attachments: PromptAttachment[]): Promise<void> {
    const turn = makeTurn()
    session.turn = turn
    session.mapper.reset()

    // Stage first: `prompt.submit` names the files it carries by the path Hermes stored them at,
    // and inline bytes are refused outright. A failure here leaves nothing to submit.
    let refs: Json[] = []
    if (attachments.length) {
      try {
        refs = await this.stage(session, attachments)
      } catch (err) {
        if (session.turn === turn) session.turn = undefined
        turn.done({ stopReason: 'refusal' })
        // A notice, not an error frame: the turn is over, but the reason has to be readable.
        if (this.client.notices) this.notifyUpdate(session, notice('error', 'Could not attach that file', message(err)))
        this.reply(id, { stopReason: 'refusal' })
        return
      }
    }

    let failure: unknown = null
    try {
      await this.submitPrompt(session, text, refs)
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
   * Stage each attachment with Hermes and answer the `{path, mime}` refs the prompt carries.
   * The refs are by name because that is all `prompt.submit` accepts.
   */
  private async stage(session: Session, attachments: PromptAttachment[]): Promise<Json[]> {
    const refs: Json[] = []
    for (const attachment of attachments) {
      let result: Record<string, unknown>
      try {
        result = await this.attachOne(session, attachment)
      } catch (err) {
        throw new Error(`${attachment.name}: ${message(err)}`)
      }
      const path = str(result.path)
      if (!path) {
        // A gateway that predates explicit attachments queued the bytes for the next plain submit.
        debug(`attachment ${attachment.name} staged without a path`)
        continue
      }
      // A PDF is stored as page images, one path per page.
      refs.push({ path, mime: str(result.mime) ?? (attachment.kind === 'file' ? 'text/plain' : attachment.mime) })
    }
    return refs
  }

  private attachOne(session: Session, attachment: PromptAttachment): Promise<Record<string, unknown>> {
    if (attachment.kind === 'image') {
      return this.api.attachImage(
        session.hermesId,
        { dataBase64: attachment.dataBase64, mime: attachment.mime, filename: attachment.filename },
        session.profile
      )
    }
    if (attachment.kind === 'pdf') {
      return this.api.attachPdf(
        session.hermesId,
        { dataBase64: attachment.dataBase64, filename: attachment.filename },
        session.profile
      )
    }
    if (attachment.kind === 'media') {
      return this.api.attachMedia(
        session.hermesId,
        { dataBase64: attachment.dataBase64, mime: attachment.mime, filename: attachment.filename },
        session.profile
      )
    }
    return this.api.attachFile(
      session.hermesId,
      { ...(attachment.path ? { path: attachment.path } : {}), ...(attachment.dataUrl ? { dataUrl: attachment.dataUrl } : {}), name: attachment.name },
      session.profile
    )
  }

  /** One submit, with the staged refs when there are any. */
  private async submitPrompt(session: Session, text: string, refs: Json[]): Promise<{ status?: string }> {
    const base = { sessionId: session.hermesId, profile: session.profile, text }
    if (!refs.length) return this.api.submit(base)
    try {
      return await this.api.submit({ ...base, attachments: refs })
    } catch (err) {
      // An older gateway refuses the key at all; it has already queued the staged bytes, so the
      // text still goes. The old block shape is never sent, on any gateway.
      if (!refusedAttachments(err)) throw err
      debug(`attachments refused, sending the text alone: ${message(err)}`)
      return this.api.submit(base)
    }
  }

  /**
   * A prompt while a turn runs is steering, not a second turn. Hermes admits it and reports
   * `status: 'steered'`; the turn itself keeps its own `session/prompt` open.
   */
  private async steer(id: unknown, session: Session, text: string, attachments: PromptAttachment[]): Promise<void> {
    try {
      const refs = attachments.length ? await this.stage(session, attachments) : []
      const admitted = await this.submitPrompt(session, text, refs)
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

    if (configId === 'fast') {
      const value = str(params.value)
      // No tier reported means no chip, so the id is as unknown as any other.
      if (!value || !session.serviceTier) {
        this.replyError(id, INVALID_PARAMS, 'Unknown config option')
        return
      }
      try {
        await this.api.rpc('config.set', {
          profile: session.profile,
          session_id: session.hermesId,
          key: 'fast',
          value
        })
      } catch (err) {
        this.replyError(id, INTERNAL_ERROR, `Could not change the service tier: ${message(err)}`)
        return
      }
      session.serviceTier = value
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
    const fast = fastOption(session.serviceTier)
    if (fast) options.push(fast)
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

  // ── Subagents ───────────────────────────────────────────────────────────────────────────────

  /**
   * A stored transcript as the updates a pane applies. `session/load` streams these before its
   * reply and a child's history hands the same entries back in its reply, so a saved turn reads
   * the same whichever pane opened it.
   */
  private replayed(history: unknown): { update: AcpUpdate }[] {
    return historyUpdates(history).map(update => ({ update }))
  }

  /**
   * `_vouy/subagent`: the GUI's own request. A delegated child is not one of our sessions — it is
   * opened, streamed and steered through here, and its id is its own Hermes session id.
   */
  private async handleSubagent(id: unknown, params: Json): Promise<void> {
    const action = str(params.action)
    const parent = this.sessionFor(params.sessionId)
    const childId = str(params.childId)
    switch (action) {
      case 'list':
        await this.subagentList(id, str(params.sessionId) ?? '', parent)
        return
      case 'history':
        await this.subagentHistory(id, childId, parent)
        return
      case 'send':
        await this.subagentSend(id, childId, str(params.message), parent)
        return
      case 'stop':
        await this.subagentStop(id, childId, parent)
        return
      case 'answer':
        await this.subagentAnswer(id, childId, params.allow === true, parent)
        return
      default:
        // A newer GUI asking for something this engine does not know must hear so, not hang.
        this.replyError(id, INVALID_PARAMS, `Unknown subagent action: ${action ?? 'none'}`)
    }
  }

  private async subagentList(id: unknown, parentId: string, parent: Session | undefined): Promise<void> {
    const views = new Map<string, ChildView>()
    for (const child of this.childrenOf(parentId, parent)) views.set(child.id, child)

    // A child that started before this process was listening is only in the roster. Without this
    // the panel of a chat reopened from the sidebar would show nothing while a child works.
    for (const row of await this.roster(parent)) {
      if (!this.ownedBy(row, parentId, parent)) continue
      const subagentId = str(row.subagent_id)
      // The roster names no child session, so a row we have never seen is opened by subagent id.
      if (!subagentId) continue
      const known = this.childBySubagent(subagentId)
      const view = known ?? this.registerChild(subagentId, parentId, parent)
      if (!known) view.provisional = true
      view.fold(row)
      views.set(view.id, view)
    }
    this.reply(id, { agents: [...views.values()].map(view => view.row()) })
  }

  private async subagentHistory(id: unknown, requested: string | undefined, parent: Session | undefined): Promise<void> {
    if (!requested) {
      this.replyError(id, INVALID_PARAMS, 'childId is required')
      return
    }
    const child = this.childByAny(requested)
    // An id we never saw could still be a child of a chat this process did not open: read it, and
    // let the gateway say whether it exists.
    const sessionId = child?.id ?? requested
    let history: unknown
    try {
      history = await this.api.history(sessionId, parent?.profile ?? this.defaultProfile)
    } catch (err) {
      this.replyError(id, INTERNAL_ERROR, `Could not read that subagent's chat: ${message(err)}`)
      return
    }
    this.reply(id, {
      updates: this.replayed(history),
      // Our history has no pages, so there is never an earlier one to offer.
      earlier: false,
      // The GUI reads a null agent as "closed", i.e. this child takes no more messages.
      agent: child?.open ? child.row() : null
    })
  }

  private async subagentSend(
    id: unknown,
    requested: string | undefined,
    text: string | undefined,
    parent: Session | undefined
  ): Promise<void> {
    const child = this.childByAny(requested)
    const body = text?.trim()
    if (!body) {
      this.reply(id, { taken: false, note: 'The message was empty' })
      return
    }
    if (!child?.subagentId) {
      this.reply(id, { taken: false, note: 'This subagent takes no more messages' })
      return
    }
    // A settled child has no inbox: asking Hermes anyway only earns a rejection.
    if (!child.open) {
      this.reply(id, { taken: false, note: 'That subagent has finished, so it cannot take more messages' })
      return
    }
    // Steering is a call on the *parent* session: the child has no inbox of its own.
    const sessionId = parent?.hermesId ?? child.parentKey
    try {
      const out = asRecord(await this.api.rpc('subagent.steer', { session_id: sessionId, subagent_id: child.subagentId, text: body }))
      const status = str(out?.status)
      if (status === 'queued') {
        this.reply(id, { taken: true })
        return
      }
      const note = status ? `Hermes would not take it (${status})` : 'The message was not taken'
      this.reply(id, { taken: false, note })
    } catch (err) {
      debug(`subagent.steer failed: ${message(err)}`)
      this.reply(id, { taken: false, note: message(err) })
    }
  }

  private async subagentStop(id: unknown, requested: string | undefined, parent: Session | undefined): Promise<void> {
    const child = this.childByAny(requested)
    if (!child) {
      this.reply(id, { stopped: false, note: 'Unknown subagent' })
      return
    }
    try {
      await this.api.interrupt(child.id, parent?.profile)
    } catch (err) {
      debug(`could not stop a subagent: ${message(err)}`)
      this.reply(id, { stopped: false, note: message(err) })
      return
    }
    this.reply(id, { stopped: true })
  }

  private async subagentAnswer(
    id: unknown,
    requested: string | undefined,
    allow: boolean,
    parent: Session | undefined
  ): Promise<void> {
    const child = this.childByAny(requested)
    const requestId = child?.pendingRequest
    // The turn may have ended while the panel was open. Saying so is the answer, not an error.
    if (!child || !requestId) {
      this.reply(id, { answered: false, note: 'Nothing is waiting for an answer' })
      return
    }
    let failure: unknown = null
    try {
      await this.api.answer({
        sessionId: child.id,
        requestId,
        choice: child.choiceFor(allow),
        profile: parent?.profile
      })
    } catch (err) {
      failure = err
      debug(`could not answer a subagent's approval: ${message(err)}`)
    }
    child.answered()
    if (failure) this.reply(id, { answered: false, note: message(failure) })
    else this.reply(id, { answered: true })
  }

  /** A child's own updates, streamed under the child's id: its pane applies frames by that id. */
  private emitChild(childId: string, updates: AcpUpdate[]): void {
    for (const update of updates) this.notify('session/update', { sessionId: childId, update })
  }

  /**
   * The panel's cue. `turn` is one of the words the GUI acts on — `started`, `ended`
   * (view_subchat.rs), and `approval`, which only refreshes the list; `status` rides along so the
   * row can word the end without waiting for a `list`.
   */
  private changed(child: ChildView, turn: string): void {
    if (!child.parentId) return
    const params: Json = { childId: child.id, sessionId: child.parentId, turn }
    if (child.outcome) params.status = child.outcome
    this.notify('_vouy/subagent/changed', params)
  }

  private registerChild(id: string, parentId: string, parent: Session | undefined): ChildView {
    const view = new ChildView(id, parent?.id ?? parentId, parent?.hermesId ?? parentId)
    this.children.set(id, view)
    return view
  }

  /** A child by its own session id, or by the subagent id a roster row named. */
  private childByAny(value: string | undefined): ChildView | undefined {
    if (!value) return undefined
    return this.children.get(value) ?? this.childBySubagent(value)
  }

  private childBySubagent(subagentId: string): ChildView | undefined {
    for (const child of this.children.values()) if (child.subagentId === subagentId) return child
    return undefined
  }

  /** The children of one chat, matched on either id: the roster and the events spell it differently. */
  private childrenOf(parentId: string, parent: Session | undefined): ChildView[] {
    const keys = new Set([parentId, parent?.id, parent?.hermesId].filter((key): key is string => Boolean(key)))
    return [...this.children.values()].filter(child => keys.has(child.parentId) || keys.has(child.parentKey))
  }

  /** `delegation.status`: the roster of children this gateway is running, including ones we missed. */
  private async roster(parent: Session | undefined): Promise<Json[]> {
    try {
      const status = asRecord(await this.api.rpc('delegation.status', { profile: parent?.profile ?? this.defaultProfile }))
      const active = Array.isArray(status?.active) ? status.active : []
      return active.map(asRecord).filter((row): row is Json => Boolean(row))
    } catch (err) {
      debug(`delegation.status unavailable: ${message(err)}`)
      return []
    }
  }

  /**
   * Whether a roster row belongs to this chat. A row that names no owner is a top-level child of
   * whatever this profile is running; listing it beats hiding a working child behind an id
   * spelling we did not expect.
   */
  private ownedBy(row: Json, parentId: string, parent: Session | undefined): boolean {
    const named = str(row.owner_agent_session_id) ?? str(row.parent_id)
    if (!named) return true
    const ours = [parentId, parent?.id, parent?.hermesId].filter((key): key is string => Boolean(key))
    return ours.includes(named)
  }

  private childForEvent(params: Json): ChildView | undefined {
    const childId = str(params.child_session_id)
    // Identity fields are optional on older emitters. A frame that names no child belongs to no
    // pane, and guessing would put a child's words into its parent's transcript.
    if (!childId) return undefined
    const parent = this.subagentParent(params)
    const parentKey = str(params.session_id) ?? str(params.parent_id) ?? ''
    const existing = this.children.get(childId)
    if (existing) {
      // The parent's client id is the only way a changed notification finds the right window.
      if (parent) existing.parentId = parent.id
      return existing
    }
    const subagentId = str(params.subagent_id)
    const provisional = subagentId ? this.childBySubagent(subagentId) : undefined
    if (provisional?.provisional) {
      // The roster knew it only by subagent id; its own events now name its session. One child,
      // one row: the id-only view gives way to the one the panel can actually open.
      this.children.delete(provisional.id)
      const view = this.registerChild(childId, parentKey, parent)
      view.inherit(provisional)
      return view
    }
    return this.registerChild(childId, parentKey, parent)
  }

  /** The chat a child belongs to: the session the event was written on, never a guess. */
  private subagentParent(params: Json): Session | undefined {
    const named = str(params.session_id) ?? str(params.parent_id)
    if (named) return this.sessionFor(named)
    // Nothing named at all: only an unambiguous single chat can own it.
    return this.sessions.size === 1 ? [...this.sessions.values()][0] : undefined
  }

  private onSubagentEvent(method: string, params: Json): void {
    const child = this.childForEvent(params)
    if (!child) return
    switch (method) {
      case 'subagent.spawn_requested':
        // Accepted before the child says anything: the goal is worth keeping, nothing to show.
        child.spawn(params)
        return
      case 'subagent.start':
        // It can speak before its first DB flush, so the goal is said here, once.
        this.emitChild(child.id, child.start(params))
        this.changed(child, 'started')
        return
      case 'subagent.thinking':
        this.emitChild(child.id, child.thinking(params))
        return
      case 'subagent.tool':
        this.emitChild(child.id, child.tool(params))
        return
      case 'subagent.progress':
        this.emitChild(child.id, child.progress(params))
        return
      case 'subagent.complete':
        this.emitChild(child.id, child.complete(params))
        this.changed(child, 'ended')
        return
      default:
        // `subagent.text` is the child's own delta stream; its pane reads the transcript instead.
        return
    }
  }

  /**
   * A child's approval is parked, not drawn. The GUI has no card for a session it never opened:
   * the panel shows the waiting child and answers through `_vouy/subagent` action `answer`.
   */
  private parkChildApproval(child: ChildView, params: Json): void {
    const requestId = str(params.request_id) ?? str(params.requestId)
    if (!requestId) return
    const offered = (Array.isArray(params.choices) ? params.choices : [])
      .map(entry => str(asRecord(entry)?.option_id) ?? str(asRecord(entry)?.id) ?? str(entry))
      .filter((optionId): optionId is string => Boolean(optionId))
    const subject =
      str(params.description) ??
      str(params.command) ??
      (str(params.path) ? `Access ${str(params.path)}` : undefined) ??
      (str(params.host) ? `Connect to ${str(params.host)}` : undefined) ??
      'Needs your OK'
    child.awaitApproval(requestId, subject, offered)
    this.changed(child, 'approval')
  }

  /**
   * `_vouy/crew`: the window's team panel. Every verb is a hosted-room call; this file decides
   * nothing about a room, it asks and hands back what the gateway answered. A refusal a person
   * can act on comes back as `{ok: false, error}`, the way a pane can show it without a crash.
   */
  private async handleCrew(id: unknown, params: Json): Promise<void> {
    const action = str(params.action)
    const profile = str(params.profile) ?? this.defaultProfile
    const options = profile ? { profile } : {}
    const groups = this.api.groups
    const roomId = str(params.roomId)
    const where = roomId ?? ''
    try {
      // Everything but `list` and `create` is about one room: asking about none is a bad request.
      if (!roomId && action !== undefined && CREW_ROOM_ACTIONS.has(action)) {
        this.replyError(id, INVALID_PARAMS, 'roomId is required')
        return
      }
      switch (action) {
        case 'list':
          this.reply(id, { ok: true, teams: await listTeams(groups, options) })
          return
        case 'log':
          this.reply(id, {
            ok: true,
            ...(await teamLog(groups, where, { ...options, sinceSeq: whole(params.sinceSeq), limit: whole(params.limit) }))
          })
          return
        case 'send': {
          const text = str(params.text)?.trim()
          if (!text) {
            this.replyError(id, INVALID_PARAMS, 'text is required')
            return
          }
          this.reply(id, { ok: true, ...(await sendToTeam(groups, where, text, options)) })
          return
        }
        case 'create': {
          const name = str(params.name)?.trim()
          if (!name) {
            this.replyError(id, INVALID_PARAMS, 'name is required')
            return
          }
          this.reply(id, { ok: true, team: await createTeam(groups, name, profilesOf(params.profiles), options) })
          return
        }
        case 'rename': {
          const name = str(params.name)?.trim()
          if (!name) {
            this.replyError(id, INVALID_PARAMS, 'name is required')
            return
          }
          this.reply(id, { ok: true, team: await renameTeam(groups, where, name, options) })
          return
        }
        case 'members':
          this.reply(id, { ok: true, team: await setTeamMembers(groups, where, profilesOf(params.profiles), options) })
          return
        case 'stop':
          this.reply(id, { ok: true, roomId: where, ...(await stopTeam(groups, where, options)) })
          return
        case 'continue':
          this.reply(id, { ok: true, roomId: where, ...(await continueTeam(groups, where, options)) })
          return
        case 'approve': {
          const actionId = str(params.actionId)?.trim()
          const choice = str(params.choice)?.trim()
          if (!actionId || !choice) {
            this.replyError(id, INVALID_PARAMS, 'actionId and choice are required')
            return
          }
          this.reply(id, { ok: true, roomId: where, ...(await approveTeam(groups, where, actionId, choice, options)) })
          return
        }
        case 'disband':
          this.reply(id, { ok: true, ...(await disbandTeam(groups, where, options)) })
          return
        case 'state':
          this.reply(id, { ok: true, state: await teamState(groups, where, options) })
          return
        case 'context':
          this.reply(id, { ok: true, roomId: where, context: await teamContext(groups, where, options) })
          return
        default:
          // A newer GUI asking for something this engine does not know must hear so, not hang.
          this.replyError(id, INVALID_PARAMS, `Unknown crew action: ${action ?? 'none'}`)
      }
    } catch (err) {
      debug(`_vouy/crew ${action ?? 'none'} failed: ${message(err)}`)
      this.reply(id, { ok: false, error: message(err) })
    }
  }

  /**
   * `_vouy/crew/changed`: a room moved. There is no session to land this in, so it is a bare
   * notification with the rooms the gateway named and whatever revision or sequence rode along.
   */
  private crewChanged(params: Json): void {
    const roomIds = (Array.isArray(params.room_ids) ? params.room_ids : []).filter(
      (value): value is string => typeof value === 'string'
    )
    const notice: Json = { roomIds }
    if (roomIds.length === 1) notice.roomId = roomIds[0]
    const broadcastId = str(params.broadcast_id)
    if (broadcastId) notice.broadcastId = broadcastId
    for (const [from, to] of [['revision', 'revision'], ['latest_seq', 'latestSeq'], ['seq', 'seq']] as const) {
      const value = whole(params[from])
      if (value !== undefined) notice[to] = value
    }
    // No room named at all means the roster moved wholesale: every open room re-reads.
    if (!roomIds.length) notice.refresh = true
    this.notify('_vouy/crew/changed', notice)
  }

  // ── Hermes events ───────────────────────────────────────────────────────────────────────────

  private onEvent(event: HermesEvent): void {
    const params = event.params ?? {}

    // A room's change frame names no session: routing it by session would only drop it.
    if (event.method === 'groups.changed') {
      this.crewChanged(params)
      return
    }

    // A child's own frames are relayed on its parent's session id, so they must be routed before
    // any lookup by session: everything below would land them in the parent's transcript.
    if (event.method.startsWith('subagent.')) {
      this.onSubagentEvent(event.method, params)
      return
    }

    if (event.method === 'approval.request') {
      const child = this.childByAny(str(params.session_id) ?? str(params.sessionId))
      if (child) {
        this.parkChildApproval(child, params)
        return
      }
      const session = this.sessionForEvent(params)
      if (!session) {
        debug('approval for an unknown session dropped')
        return
      }
      void this.handleApproval(params, session)
      return
    }

    if (event.method === 'clarify.request') {
      const session = this.sessionForEvent(params)
      if (!session) {
        debug('clarify for an unknown session dropped')
        return
      }
      void this.handleClarify(params, session)
      return
    }

    const session = this.sessionForEvent(params)
    if (!session) {
      debug(`event ${event.method} had no session to land in`)
      return
    }

    for (const update of session.mapper.onEvent(event)) this.emitUpdate(session, update)
    // The chips come from the session record, not from the turn: `fast` appears and disappears
    // with the route, and only `session.info` says which one this chat is on.
    if (event.method === 'session.info' || event.method === 'session.updated') this.applyInfo(session, params)

    if (event.method === 'message.complete') {
      const status = str(params.status)
      const failed = status === 'error' || Boolean(str(params.error))
      const stopReason = status === 'interrupted' ? 'cancelled' : failed ? 'refusal' : 'end_turn'
      const usage = promptUsage(params.usage)
      this.endTurn(session, usage ? { stopReason, usage } : { stopReason })
    }
  }

  /** One update out, with the two things every session keeps in step with it. */
  private emitUpdate(session: Session, update: AcpUpdate): void {
    if (update.sessionUpdate === 'session_info_update' && typeof update.title === 'string') {
      session.title = update.title
    }
    this.notifyUpdate(session, this.decorateUsage(session, update))
  }

  /**
   * The context meter carries the breakdown, but that is a REST call: it is fetched once per
   * session, never per delta, and added to the next meter update when it lands.
   */
  private decorateUsage(session: Session, update: AcpUpdate): AcpUpdate {
    if (update.sessionUpdate !== 'usage_update') return update
    const used = typeof update.used === 'number' ? update.used : undefined
    const size = typeof update.size === 'number' ? update.size : undefined
    if (used !== undefined && size !== undefined) session.usage = { used, size }
    if (session.breakdown) return withBreakdown(update, session.breakdown)
    if (!session.breakdownPending) void this.fillBreakdown(session)
    return update
  }

  private async fillBreakdown(session: Session): Promise<void> {
    session.breakdownPending = true
    try {
      const breakdown = await this.api.contextBreakdown(session.hermesId, session.profile)
      const categories = Array.isArray(breakdown?.categories) ? breakdown.categories : []
      // Nothing to show is a supported answer: no categories means no breakdown on the meter.
      if (!categories.length) return
      session.breakdown = breakdown
      const usage = session.usage
      if (usage && session.turn) {
        this.notifyUpdate(session, withBreakdown({ sessionUpdate: 'usage_update', ...usage }, breakdown))
      }
    } catch (err) {
      debug(`context breakdown unavailable: ${message(err)}`)
    } finally {
      session.breakdownPending = false
    }
  }

  /** Title, model and service tier as the gateway reports them — the same fields a turn mutates. */
  private applyInfo(session: Session, info: Json): void {
    const title = meaningfulTitle(info.title)
    if (title) {
      const update = session.mapper.titleUpdate(title)
      if (update) this.emitUpdate(session, update)
    }
    const model = str(info.model)
    if (model) session.model = model
    // Absent rather than empty means the payload says nothing about tiers at all.
    if (!('service_tier' in info) && !('fast' in info)) return
    const tier = str(info.service_tier)?.trim().toLowerCase() ?? ''
    const next = tier || (info.fast === true ? 'fast' : '')
    if (next === (session.serviceTier ?? '')) return
    session.serviceTier = next || undefined
    // The chip is part of the config options, so removing it is an update like any other.
    this.emitConfigUpdate(session, null)
  }

  /** Re-read the session after something that changed it without a turn (a `/title`, mostly). */
  private async refreshSession(session: Session): Promise<void> {
    try {
      this.applyInfo(session, await this.api.sessionInfo(session.hermesId))
    } catch (err) {
      debug(`session.info unavailable: ${message(err)}`)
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
    if (state === 'ready') {
      if (!this.restarting) return
      this.restarting = false
      restartSettled()
      for (const session of this.sessions.values()) {
        if (this.client.notices) this.notifyUpdate(session, notice('info', 'Hermes is back'))
      }
      return
    }
    if (state !== 'error' && state !== 'closed' && state !== 'reconnecting') return
    // A restart this window asked for drops the socket exactly like a crash does. Say which one
    // it is, once, and keep the error notice for an outage nobody asked for.
    const deliberate = restartInFlight()
    if (deliberate && this.restarting) return
    this.restarting = deliberate
    if (!deliberate) restartSettled()
    for (const session of this.sessions.values()) {
      if (deliberate) {
        if (this.client.notices) this.notifyUpdate(session, notice('info', 'Restarting Hermes…'))
      } else if (session.turn && this.client.notices) {
        this.notifyUpdate(session, notice('error', 'Lost the connection to Hermes'))
      }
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

  // ── questions ──────────────────────────────────────────────────────────────────────────────

  /**
   * Hermes blocks its tool on a question; the only blocking ask ACP has is a permission request,
   * so the question goes out as a card whose `_meta.vouy.question` tells the GUI to draw numbered
   * choices and a text box instead of Allow/Deny.
   *
   * One card per request, answering the first question only: a response frame carries a single
   * answer string, and a live gateway asks one question per request anyway, so a batch's later
   * questions come as their own requests rather than being guessed at here.
   */
  private async handleClarify(raw: Json, session: Session): Promise<void> {
    const questions = clarifyQuestions(raw)
    const question = questions[0]
    if (!question) {
      debug('clarify without a question dropped')
      return
    }
    if (questions.length > 1) debug(`clarify carried ${questions.length} questions; asking the first`)

    const plan = questionPlan(question)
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

    // A dismissed card answers nothing, which both wire shapes read as the question being skipped.
    const answer = plan.choiceFor(selectedOptionId(frame))
    try {
      await this.answerClarify(raw, session, answer)
    } catch (err) {
      debug(`could not answer the clarify request: ${message(err)}`)
    }
  }

  /**
   * Hand the answer back. A live gateway asks through `clarify.respond`, fenced on the prompt id
   * and the turn it belongs to; an older one parks a server→client frame, which `answer` settles.
   */
  private async answerClarify(raw: Json, session: Session, answer: string): Promise<void> {
    const promptId = str(raw.prompt_id)
    const generation = typeof raw.execution_generation === 'number' ? raw.execution_generation : undefined
    if (promptId) {
      await this.api.rpc('clarify.respond', {
        session_id: session.hermesId,
        prompt_id: promptId,
        ...(generation !== undefined ? { execution_generation: generation } : {}),
        answer
      })
      return
    }
    const requestId = str(raw.request_id)
    if (requestId) {
      await this.api.answer({ sessionId: session.hermesId, requestId, choice: answer, profile: session.profile })
      return
    }
    throw new Error('the clarify request carried no prompt id')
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
  // The subagent panel exists for a turn that is running: it must be answerable mid-turn.
  if (method === '_vouy/subagent') return true
  // So does the Crew panel: a room is not a session, so it is never blocked by one.
  if (method === '_vouy/crew') return true
  if (method === 'session/cancel' || method === 'session/prompt' || method === 'session/set_mode') return true
  return method === 'session/set_config_option' && str(params.configId) === 'mode'
}

/**
 * A token window with the breakdown attached. The GUI's meter reads `used`/`size` and ignores
 * `_meta`, so this is additive for whoever draws the split later.
 */
function withBreakdown(update: AcpUpdate, breakdown: Json): AcpUpdate {
  const meta = asRecord(update._meta) ?? {}
  const vouy = asRecord(meta.vouy) ?? {}
  return { ...update, _meta: { ...meta, vouy: { ...vouy, context: breakdown } } }
}

/**
 * Whether the gateway refused `prompt.submit` because of a key it does not know. Hermes answers
 * unknown params with `4001 invalid_params`; a JSON-RPC `-32602` is the same complaint.
 */
function refusedAttachments(error: unknown): boolean {
  const code = asRecord(error)?.code
  if (code === -32602 || code === 4000 || code === 4001) return true
  const detail = asRecord(error)?.detail
  if (typeof detail === 'string' && detail.includes('invalid_params')) return true
  return message(error).includes('invalid_params')
}

/** A data URL as bytes plus the mime it declares; anything else is not one. */
function dataUrlParts(value: string): { mime: string; base64: string } | null {
  if (!value.startsWith('data:')) return null
  const comma = value.indexOf(',')
  if (comma < 0) return null
  const meta = value.slice(5, comma)
  if (!meta.endsWith(';base64')) return null
  return { mime: meta.slice(0, -';base64'.length) || 'application/octet-stream', base64: value.slice(comma + 1) }
}

/** A filename the gateway can log: its extension is what the stored copy keeps. */
function uploadName(mime: string, index: number): string {
  const extension = mime.split('/')[1]?.split('+')[0]?.replace(/[^a-z0-9]/gi, '') || 'bin'
  return `pasted-${index}.${extension}`
}

/**
 * ACP prompt blocks in, a Hermes prompt out.
 *
 * Nothing here is a block shape for `prompt.submit`: Hermes refuses inline bytes outright, so an
 * image, a PDF, audio/video or a binary resource comes back as something to stage first, and
 * `runTurn` submits the text with the staged paths. Text resources stay inline — they are text.
 */
export function promptParts(prompt: unknown): { text: string; attachments: PromptAttachment[] } {
  const texts: string[] = []
  const attachments: PromptAttachment[] = []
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
      const mime = str(resource?.mimeType) ?? str(resource?.mime) ?? 'application/octet-stream'
      const blob = str(resource?.blob)
      if (text) texts.push(text)
      else if (uri) texts.push(uri)
      if (blob) {
        // A blob is bytes: they cannot ride the prompt, whatever the mime says.
        if (mime.startsWith('image/')) {
          attachments.push({ kind: 'image', dataBase64: blob, mime, filename: uploadName(mime, attachments.length + 1) })
        } else if (mime === 'application/pdf') {
          attachments.push({ kind: 'pdf', dataBase64: blob, mime, filename: uploadName(mime, attachments.length + 1) })
        } else if (mime.startsWith('audio/') || mime.startsWith('video/')) {
          attachments.push({ kind: 'media', dataBase64: blob, mime, filename: uploadName(mime, attachments.length + 1) })
        } else {
          const name = uri ? decodeURIComponent(uri.split('/').pop() ?? '') : ''
          attachments.push({
            kind: 'file',
            dataUrl: `data:${mime};base64,${blob}`,
            name: name || uploadName(mime, attachments.length + 1)
          })
        }
      } else if (!text) {
        // A resource with neither text nor bytes is a path the gateway can read itself.
        const path = uri?.startsWith('file://') ? decodeURIComponent(uri.slice('file://'.length)) : undefined
        if (path) attachments.push({ kind: 'file', path, name: path.split('/').pop() ?? path })
      }
      continue
    }
    if (type === 'image') {
      const data = str(b.data)
      const mime = str(b.mimeType) ?? 'image/png'
      if (data) {
        const embedded = dataUrlParts(data)
        attachments.push({
          kind: 'image',
          dataBase64: embedded?.base64 ?? data,
          mime: embedded?.mime ?? mime,
          filename: uploadName(embedded?.mime ?? mime, attachments.length + 1)
        })
      } else {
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
