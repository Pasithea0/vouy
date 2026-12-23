// A complete in-memory HermesApi. No sockets, no files, no timers: the ACP tests script events
// through `emit` and inspect the calls the server made.

import type {
  Agent,
  Approval,
  AttachmentResult,
  ByteAttachment,
  Chat,
  ChatPage,
  ChatQuery,
  Command,
  ConnState,
  ConnectionInfo,
  FileAttachment,
  HermesApi,
  HermesEvent,
  Inbox,
  PdfAttachment,
  SessionOperation,
  SessionSearchRow,
  Unsubscribe
} from '../src/types.ts'
import { FakeGroups } from './fake-groups.ts'

type SubmitInput = { sessionId: string; profile?: string; text: string; attachments?: Record<string, unknown>[] }
type AnswerInput = { sessionId: string; requestId: string; choice: string; profile?: string }
type AttachCall = { kind: 'image' | 'file' | 'pdf' | 'media'; sessionId: string; input: Record<string, unknown> }

export class StubHermes implements HermesApi {
  readonly connection: ConnectionInfo = {
    url: 'http://stub.local:9120',
    auth: 'local',
    version: 'stub',
    sameMachine: true
  }

  readonly newChatCalls: { profile?: string; cwd?: string; model?: string }[] = []
  /** The hosted rooms this stub serves: in memory, with the default room already in it. */
  readonly groups = new FakeGroups()
  readonly submits: SubmitInput[] = []
  readonly interrupts: string[] = []
  readonly answers: AnswerInput[] = []
  readonly rpcCalls: { method: string; params?: Record<string, unknown> }[] = []
  readonly historyCalls: string[] = []
  /** Every staging call, in order: this is how a test proves bytes were handed over before submit. */
  readonly attaches: AttachCall[] = []
  /** Per-session command catalogues the composer is offered. */
  readonly commandsCalls: { profile?: string; sessionId?: string }[] = []
  /** What `dispatchCommand` was asked to run, in order. */
  readonly dispatched: { sessionId: string; text: string; profile?: string }[] = []
  readonly breakdownCalls: string[] = []
  readonly infoCalls: string[] = []

  /** Answers `commands()`; empty means the composer offers nothing. */
  commandList: Command[] = []
  /** Answers `dispatchCommand`. A `send` type makes the command a turn instead of an answer. */
  commandAnswer: Record<string, unknown> = { type: 'exec', output: 'ran' }
  /** Answers `sessionInfo`; the title here is what `session/list` and `session.info` report. */
  sessionInfoValue: Record<string, unknown> = {}
  breakdown: Record<string, unknown> = {}
  /** When set, the next attach call fails with this message. */
  attachFailure: string | undefined
  /** When set, `submit` refuses `attachments` outright, as a gateway that predates them does. */
  refuseAttachments = false

  readonly agentsList: Agent[] = [
    { name: 'default', isDefault: true, model: 'stub-model', provider: 'stub' },
    { name: 'work', model: 'stub-model', provider: 'stub' }
  ]

  /** Answers `model.options`; the shape the config chips are built from. */
  catalog: Record<string, unknown> = {
    providers: [
      {
        slug: 'stub',
        name: 'Stub',
        is_current: true,
        models: ['stub-model', 'stub-large'],
        capabilities: { 'stub-model': { reasoning_efforts: ['low', 'high'] } }
      }
    ],
    model: 'stub-model',
    provider: 'stub'
  }

  failHistory = false
  /** Answers `delegation.status`; empty by default, as a gateway with no children running. */
  delegation: Record<string, unknown> = { active: [], paused: false, max_spawn_depth: 2, max_concurrent_children: 4 }
  /** Answers `subagent.steer`: `status` is the gateway's word, `failure` throws instead. */
  steer: { status?: string; failure?: string } = { status: 'queued' }
  closed = false
  /** When set, the next `newChat` reports a different gateway id, as Hermes does after a fork. */
  resolvedId: string | undefined

  private readonly chatsById = new Map<string, Chat>()
  private readonly chatSeq = { value: 0 }
  private readonly running = new Set<string>()
  private readonly approvals = new Map<string, Approval>()
  private readonly resolved = new Set<string>()
  private readonly histories = new Map<string, { messages: unknown[] }>()
  private readonly eventHandlers: ((event: HermesEvent) => void)[] = []
  private readonly statusHandlers: ((state: ConnState) => void)[] = []

  // ── HermesApi ──────────────────────────────────────────────────────────────────────────────

  async agents(): Promise<Agent[]> {
    return this.agentsList.map(agent => ({ ...agent }))
  }

  async chats(profile?: string, limit?: number): Promise<Chat[]> {
    const all = [...this.chatsById.values()].filter(chat => !profile || chat.profile === profile)
    return all.slice(0, limit ?? all.length).map(chat => ({ ...chat }))
  }

  async newChat(input: { profile?: string; cwd?: string; model?: string }): Promise<Chat> {
    this.newChatCalls.push({ ...input })
    const id = `chat-${++this.chatSeq.value}`
    const chat: Chat = {
      id,
      profile: input.profile ?? 'default',
      title: 'Stub chat',
      source: 'local',
      startedAt: this.chatSeq.value,
      messageCount: 0,
      model: input.model ?? 'stub-model',
      running: false
    }
    if (this.resolvedId) {
      chat.resolvedId = this.resolvedId
      this.resolvedId = undefined
    }
    this.chatsById.set(id, chat)
    return { ...chat }
  }

  async submit(input: SubmitInput): Promise<{ status?: string }> {
    this.submits.push({ ...input })
    if (input.attachments?.length && this.refuseAttachments) {
      // What a gateway that has never heard of explicit attachments answers.
      throw Object.assign(new Error('invalid_params'), { code: 4001, detail: 'invalid_params' })
    }
    const steered = this.running.has(input.sessionId)
    // A prompt while the session is busy is steering; Hermes reports it as such.
    if (!steered) this.running.add(input.sessionId)
    return { status: steered ? 'steered' : 'accepted' }
  }

  async interrupt(sessionId: string, _profile?: string): Promise<void> {
    this.interrupts.push(sessionId)
    this.running.delete(sessionId)
  }

  async answer(input: AnswerInput): Promise<void> {
    if (!this.approvals.has(input.requestId)) {
      throw new Error(`no approval ${input.requestId} is waiting`)
    }
    this.answers.push({ ...input })
    this.resolved.add(input.requestId)
    this.approvals.delete(input.requestId)
  }

  async pendingApprovals(sessionId: string, _profile?: string): Promise<Approval[]> {
    return [...this.approvals.values()]
      .filter(approval => approval.sessionId === sessionId && !this.resolved.has(approval.requestId))
      .map(approval => ({ ...approval, choices: [...approval.choices] }))
  }

  async history(sessionId: string, _profile?: string): Promise<{ messages?: unknown[] }> {
    this.historyCalls.push(sessionId)
    if (this.failHistory) throw new Error('stub history failure')
    return { messages: this.histories.get(sessionId)?.messages ?? [] }
  }

  async rpc(method: string, params?: Record<string, unknown>): Promise<unknown> {
    this.rpcCalls.push({ method, params })
    if (method === 'model.options') return this.catalog
    if (method === 'session.undo') {
      if (this.undoUnsupported) throw new Error('unknown method: session.undo — not available on this Hermes backend')
      return { removed: this.undoRemoved }
    }
    if (method === 'session.save') return { file: '/tmp/vouy-save.md' }
    if (method === 'config.set') return { key: params?.key, value: params?.value }
    if (method === 'clarify.respond') return { answered: true }
    if (method === 'delegation.status') return this.delegation
    if (method === 'subagent.steer') {
      if (this.steer.failure) throw new Error(this.steer.failure)
      return { subagent_id: params?.subagent_id, status: this.steer.status ?? 'queued' }
    }
    return {}
  }

  async sessionInfo(sessionId: string): Promise<Record<string, unknown>> {
    this.infoCalls.push(sessionId)
    const chat = this.chatsById.get(sessionId)
    return { session_id: sessionId, title: chat?.title, ...this.sessionInfoValue }
  }

  async stats(_sessionId: string): Promise<Record<string, unknown>> {
    return {}
  }

  async contextBreakdown(sessionId: string, _profile?: string): Promise<Record<string, unknown>> {
    this.breakdownCalls.push(sessionId)
    return this.breakdown
  }

  async spend(_days: number, _profile?: string): Promise<Record<string, unknown>> {
    return {}
  }

  async searchSessions(_q: string, _options?: { profile?: string; limit?: number }): Promise<SessionSearchRow[]> {
    return []
  }

  async chatPage(_query?: ChatQuery): Promise<ChatPage> {
    return { chats: await this.chats(), scope: 'stored' }
  }

  async mutateSession(
    sessionId: string,
    operation: SessionOperation,
    _payload?: Record<string, unknown>,
    _options?: { profile?: string; expectedRevision?: number; expectedGeneration?: number }
  ): Promise<Record<string, unknown>> {
    return { session_id: sessionId, operation }
  }

  async inbox(_options?: { profile?: string; limit?: number }): Promise<Inbox> {
    return { items: [], unreadCount: 0 }
  }

  async inboxRead(ids: string[], _profile?: string): Promise<{ read: number }> {
    return { read: ids.length }
  }

  async commands(options: { profile?: string; sessionId?: string } = {}): Promise<Command[]> {
    this.commandsCalls.push({ ...options })
    return this.commandList.map(command => ({ ...command }))
  }

  /** The unflattened catalogue; `null` pretends the gateway is too old to have one. */
  catalogValue: Record<string, unknown> | null = null

  /** How many turns `session.undo` claims to have removed. */
  undoRemoved = 1

  /** True pretends this Hermes has no `session.undo` at all, as a real 1.0.8 gateway does. */
  undoUnsupported = false

  async commandCatalog(options: { profile?: string; sessionId?: string } = {}): Promise<Record<string, unknown>> {
    this.catalogCalls.push({ ...options })
    if (!this.catalogValue) throw new Error('stub has no catalogue')
    return this.catalogValue
  }

  readonly catalogCalls: { profile?: string; sessionId?: string }[] = []

  async dispatchCommand(sessionId: string, text: string, profile?: string): Promise<Record<string, unknown>> {
    this.dispatched.push({ sessionId, text, ...(profile ? { profile } : {}) })
    return { ...this.commandAnswer }
  }

  async eventsSince(_sessionId: string, _lastSeen?: number): Promise<Record<string, unknown>> {
    return { events: [] }
  }

  async readDataUrl(path: string): Promise<string> {
    return `data:text/plain;base64,${Buffer.from(path).toString('base64')}`
  }

  async exportSession(sessionId: string, _format?: string): Promise<Record<string, unknown>> {
    return { session_id: sessionId, body: '' }
  }

  async attachImage(sessionId: string, input: ByteAttachment, _profile?: string): Promise<AttachmentResult> {
    return this.stage('image', sessionId, input as Record<string, unknown>)
  }

  async attachFile(sessionId: string, input: FileAttachment, _profile?: string): Promise<AttachmentResult> {
    return this.stage('file', sessionId, input as Record<string, unknown>)
  }

  async attachPdf(sessionId: string, input: PdfAttachment, _profile?: string): Promise<AttachmentResult> {
    return this.stage('pdf', sessionId, input as Record<string, unknown>)
  }

  async attachMedia(sessionId: string, input: ByteAttachment, _profile?: string): Promise<AttachmentResult> {
    return this.stage('media', sessionId, input as Record<string, unknown>)
  }

  private stage(kind: AttachCall['kind'], sessionId: string, input: Record<string, unknown>): AttachmentResult {
    this.attaches.push({ kind, sessionId, input })
    if (this.attachFailure) {
      const reason = this.attachFailure
      this.attachFailure = undefined
      throw new Error(reason)
    }
    const name = typeof input.filename === 'string' ? input.filename : typeof input.name === 'string' ? input.name : 'file'
    return { attached: true, path: `/stub/attachments/${this.attaches.length}-${name}`, name }
  }

  async rest(method: 'GET' | 'POST' | 'PUT' | 'DELETE', path: string, body?: unknown): Promise<unknown> {
    this.rpcCalls.push({ method: `rest:${method} ${path}`, params: body as Record<string, unknown> | undefined })
    return {}
  }

  on(handler: (event: HermesEvent) => void): Unsubscribe {
    this.eventHandlers.push(handler)
    return () => {
      const at = this.eventHandlers.indexOf(handler)
      if (at >= 0) this.eventHandlers.splice(at, 1)
    }
  }

  onStatus(handler: (state: ConnState) => void): Unsubscribe {
    this.statusHandlers.push(handler)
    return () => {
      const at = this.statusHandlers.indexOf(handler)
      if (at >= 0) this.statusHandlers.splice(at, 1)
    }
  }

  close(): void {
    this.closed = true
  }

  // ── test controls ──────────────────────────────────────────────────────────────────────────

  /** Deliver a gateway event to the server, as the real connection would. */
  emit(method: string, params: Record<string, unknown> = {}): void {
    // An approval event is also a card `pendingApprovals` would list; keep the two in step.
    if (method === 'approval.request') {
      const requestId = typeof params.request_id === 'string' ? params.request_id : ''
      if (requestId) {
        const raw = Array.isArray(params.choices) ? params.choices : []
        this.approvals.set(requestId, {
          sessionId: typeof params.session_id === 'string' ? params.session_id : '',
          requestId,
          kind:
            params.kind === 'command' || params.kind === 'access' || params.kind === 'network'
              ? params.kind
              : undefined,
          command: typeof params.command === 'string' ? params.command : undefined,
          description: typeof params.description === 'string' ? params.description : undefined,
          path: typeof params.path === 'string' ? params.path : undefined,
          host: typeof params.host === 'string' ? params.host : undefined,
          risk: typeof params.risk === 'string' ? params.risk : undefined,
          choices: raw.map((entry: any) => ({
            id: String(entry?.id ?? entry),
            label: String(entry?.label ?? entry?.id ?? entry)
          }))
        })
      }
    }
    const event: HermesEvent = { method, params }
    for (const handler of [...this.eventHandlers]) handler(event)
  }

  status(state: ConnState): void {
    for (const handler of [...this.statusHandlers]) handler(state)
  }

  setHistory(sessionId: string, messages: unknown[]): void {
    this.histories.set(sessionId, { messages })
  }

  /** Queue an approval card the server has not seen yet. */
  addApproval(approval: Approval): void {
    this.approvals.set(approval.requestId, approval)
  }

  get runningSessions(): string[] {
    return [...this.running]
  }

  get handlerCount(): { events: number; status: number } {
    return { events: this.eventHandlers.length, status: this.statusHandlers.length }
  }
}
