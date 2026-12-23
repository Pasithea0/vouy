// A complete in-memory HermesApi. No sockets, no files, no timers: the ACP tests script events
// through `emit` and inspect the calls the server made.

import type {
  Agent,
  Approval,
  Chat,
  ConnState,
  ConnectionInfo,
  HermesApi,
  HermesEvent,
  Unsubscribe
} from '../src/types.ts'

type SubmitInput = { sessionId: string; profile?: string; text: string; attachments?: Record<string, unknown>[] }
type AnswerInput = { sessionId: string; requestId: string; choice: string; profile?: string }

export class StubHermes implements HermesApi {
  readonly connection: ConnectionInfo = {
    url: 'http://stub.local:9120',
    auth: 'local',
    version: 'stub',
    sameMachine: true
  }

  readonly newChatCalls: { profile?: string; cwd?: string; model?: string }[] = []
  readonly submits: SubmitInput[] = []
  readonly interrupts: string[] = []
  readonly answers: AnswerInput[] = []
  readonly rpcCalls: { method: string; params?: Record<string, unknown> }[] = []
  readonly historyCalls: string[] = []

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
    if (method === 'config.set') return { key: params?.key, value: params?.value }
    return {}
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
