// The one interface the ACP layer knows about.
//
// Everything Hermes-shaped lives behind `HermesApi`: L2 (ACP) is written and tested against this
// type, and `connect.ts` + `gateway.ts` are the only files that implement it. Nothing above this
// layer knows whether the backend is a gateway over a socket, a stub in a test, or something we
// add later.

/** One agent: a Hermes profile. */
export type Agent = {
  /** The profile's name, the only stable id Hermes gives it. */
  name: string
  /** The profile's home, which is also where its sessions and memory live. */
  path?: string
  isDefault?: boolean
  model?: string
  provider?: string
  displayName?: string
  description?: string
  skillCount?: number
  hasAvatar?: boolean
  lastChat?: Chat
}

/** One chat: a Hermes session. */
export type Chat = {
  id: string
  /** What Hermes answers to for this id, when it differs from `id`. */
  resolvedId?: string
  profile: string
  title: string
  /** `local`, `telegram`, `matrix`, … — where the conversation is happening. */
  source: string
  /** Seconds since the epoch, as Hermes reports it. */
  startedAt: number
  messageCount: number
  model?: string
  running: boolean
}

/** One page of chats, as the sidebar asks for them. */
export type ChatPage = {
  chats: Chat[]
  /** Where the next page starts, when Hermes has more. */
  nextCursor?: string
  /** `stored` reads the session store; `live` is only what the gateway process holds right now. */
  scope: 'stored' | 'live'
}

export type ChatQuery = {
  profile?: string
  limit?: number
  cursor?: string
  /** `stored` (the default) for every chat the profile ever had. */
  scope?: 'stored' | 'live'
  /** Keep rows the sidebar marks hidden. Cron digests are kept either way. */
  includeHidden?: boolean
}

/** One hit from the dashboard's full-text search over stored chats. */
export type SessionSearchRow = {
  sessionId: string
  title: string
  snippet: string
  role: string
  source: string
  model?: string
  profile?: string
  startedAt: number
  lastActive: number
  messageCount: number
  archived: boolean
}

/** One item in Hermes's inbox: usually a cron job's finished digest. */
export type InboxItem = {
  sessionId: string
  jobId?: string
  jobName: string
  preview: string
  unread: boolean
  deliveredAt: number
  running: boolean
}

export type Inbox = { items: InboxItem[]; unreadCount: number }

/** A slash command the composer offers. `hint` is the argument placeholder. */
export type Command = { name: string; description: string; hint?: string }

/** What an attachment call answers. Hermes owns the stored path; the caller keeps the name. */
export type AttachmentResult = {
  attached?: boolean
  path?: string
  name?: string
  count?: number
  [key: string]: unknown
}

/** Bytes for `image.attach_bytes` / `media.attach_bytes`; magic bytes decide the real format. */
export type ByteAttachment = { dataBase64: string; mime?: string; filename?: string }

/** A file Hermes can already read, or bytes to upload under a label. */
export type FileAttachment = { path?: string; dataUrl?: string; name?: string }

export type PdfAttachment = { dataBase64: string; filename: string }

/** Changes a chat may be asked for. `prune` is deliberately not among them. */
export type SessionOperation =
  | 'rename'
  | 'archive'
  | 'sidebar'
  | 'compress'
  | 'delete'
  | 'reset'
  | 'model'
  | 'rewind'
  | 'branch'

/** One answer the user can give to an approval card. */
export type ApprovalChoice = { id: string; label: string; kind?: string }

/** A question Hermes is waiting on before it may touch the user's machine. */
export type Approval = {
  sessionId: string
  requestId: string
  kind?: 'command' | 'access' | 'network'
  command?: string
  description?: string
  path?: string
  host?: string
  risk?: string
  choices: ApprovalChoice[]
}

/**
 * One model's measured spend, from the dashboard's `/api/analytics/models`. These are the fields the
 * live route answers with: tokens it counted, and what they cost.
 */
export type ModelSpendRow = {
  model: string
  provider?: string
  inputTokens: number
  outputTokens: number
  /** Prompt tokens served from the provider's cache, which are the bulk of a long chat's count. */
  cacheReadTokens: number
  reasoningTokens: number
  /** What those tokens cost: the provider's bill when one was recorded, else Hermes's estimate. */
  costUsd: number
  /** True when `costUsd` is billed rather than priced from published rates. */
  billed: boolean
  sessions: number
  apiCalls: number
  toolCalls?: number
  /** Seconds since the epoch, as Hermes reports it. */
  lastUsedAt?: number
}

/**
 * One `session.usage` frame: Hermes's session-cumulative counters, published after every API call.
 * The payload carries them at the top level and again under `usage`, so a reader can use either.
 */
export type SessionUsage = {
  sessionId: string
  model?: string
  provider?: string
  inputTokens: number
  outputTokens: number
  cacheReadTokens: number
  cacheWriteTokens: number
  reasoningTokens: number
  totalTokens: number
  apiCalls: number
  /** Context occupancy, when the gateway reported one. */
  contextUsed?: number
  contextMax?: number
  /** The payload exactly as it arrived, for the fields this type does not name. */
  raw: Record<string, unknown>
}

/** A gateway event, verbatim. `method` is Hermes's own name; `params` is its payload. */
export type HermesEvent = { method: string; params: Record<string, unknown> }

// ── Hosted group chats (`groups.*`) ────────────────────────────────────────
//
// Transport only: these are the shapes `tui_gateway/contracts/groups_bot_relay.py` and
// `canonical.py` declare, mapped to our camelCase. Nothing here decides anything.

/** One roster row of a hosted room. */
export type GroupMember = {
  memberId?: string
  profile?: string
  handle?: string
  displayName?: string
  target?: Record<string, unknown>
}

/** A roster row as a caller proposes it; the gateway validates it. */
export type GroupMemberInput = GroupMember & { [key: string]: unknown }

/** Who wrote one room event. Member replies carry the profile and, when known, its peer. */
export type GroupActor = {
  kind: string
  id: string
  profile?: string
  displayName?: string
  connectionId?: string
}

/** One entry of a room's log: an inert, sequenced, idempotent event. */
export type GroupEvent = {
  roomId: string
  seq: number
  eventId: string
  kind: string
  actor: GroupActor
  payload: Record<string, unknown>
  createdAt: number
  authorityEpoch?: number
  idempotent: boolean
}

/** One hosted room, as `groups.list` / `create` / `state` report it. */
export type GroupRoom = {
  roomId: string
  name: string
  members: GroupMember[]
  authorityGatewayId: string
  authorityEpoch: number
  revision: number
  createdAt: number
  updatedAt: number
  disbandedAt?: number
  latestSeq?: number
  /** `groups.list_all` only: the profile whose store holds the room. */
  profile?: string
  /** `groups.create` only: the room was adopted from a legacy row rather than made now. */
  adopted?: boolean
  idempotent: boolean
  /** `rename` answers the event it wrote; `create` answers the claim it took. */
  event?: GroupEvent
  claimEvent?: GroupEvent
  authorityClaim?: GroupEvent
}

/** A room's purpose and shared notes: what every member's turn prompt carries. */
export type GroupContext = {
  purpose: string
  notes: string
  /** `everyone`, `lead` or `auto`; absent on gateways that predate routing modes. */
  routing?: 'everyone' | 'lead' | 'auto'
  leadMemberId?: string
}

/** One live room task. `status` is `queued`, `running` or `stopping`. */
export type GroupMemberActivity = {
  memberId: string
  status: string
  threadId?: string
  roundIndex?: number
  startedAt?: number
  tool?: string
  progressAt?: number
}

/** Where one peer member's route stands. */
export type GroupPeerRoute = { roomId: string; memberId: string; status: string }

/** The room driver's live state, from `groups.state`. */
export type GroupDriverStatus = {
  running: boolean
  working: boolean
  blocked: boolean
  counts: Record<string, number>
  /** The exact attempts a person can act on: an approval, a retry, a stalled preparation. */
  pendingActions: Record<string, unknown>[]
  memberActivity: GroupMemberActivity[]
  lastError?: string | null
  maxRounds?: number
  maxContinues?: number
  routingModes?: string[]
  peerRoutes: GroupPeerRoute[]
}

export type GroupState = {
  room: GroupRoom
  driverStatus?: GroupDriverStatus
  context?: GroupContext
  /** True when this backend broadcasts `groups.changed`, so a client's poll is only a backstop. */
  changeEvents?: boolean
}

/** The peer-link catalog a room may lend to, when that is configured. */
export type GroupRoomLink = {
  enabled: boolean
  profile?: string
  reason?: string
  catalog?: Record<string, unknown>
  endpoint?: Record<string, unknown>
}

/** What this gateway's hosted-room protocol offers. */
export type GroupCapabilities = {
  protocolVersion: number
  /** A running driver is what owning a room with peer members needs. */
  driver: boolean
  persistentProcess: boolean
  authorityGatewayId: string
  roomLink?: GroupRoomLink
  features: string[]
  methods: string[]
  maxLogLimit: number
  /** Profiles this caller may seat in a new room; absent on gateways that predate it. */
  seatableProfiles?: string[]
}

export type GroupList = {
  rooms: GroupRoom[]
  nextOffset?: number | null
  /** `groups.list_all` only: served profiles whose rooms could not be read this time. */
  unreadProfiles?: string[]
}

/** The window `groups.list` and `groups.list_all` accept. */
export type GroupListOptions = {
  profile?: string
  includeDisbanded?: boolean
  limit?: number
  offset?: number
}

export type GroupLog = {
  events: GroupEvent[]
  cursor: number
  latestSeq: number
  hasMore: boolean
  authority?: { gatewayId: string; epoch: number }
}

export type GroupTombstone = {
  roomId: string
  disbandedAt: number
  idempotent: boolean
  historyExpired?: boolean
  event?: GroupEvent
}

/** The hosted-group surface, one method per gateway verb and nothing else. */
export type GroupsApi = {
  capabilities(profile?: string): Promise<GroupCapabilities>
  list(options?: GroupListOptions): Promise<GroupList>
  listAll(options?: GroupListOptions): Promise<GroupList>
  create(input: {
    roomId: string
    name: string
    members: GroupMemberInput[]
    profile?: string
  }): Promise<GroupRoom>
  state(roomId: string, options?: { profile?: string; includeDisbanded?: boolean }): Promise<GroupState>
  send(
    roomId: string,
    payload: Record<string, unknown>,
    options?: { profile?: string; eventId?: string },
  ): Promise<{ event: GroupEvent; clientEventId?: string; accepted: boolean; driverStarted: boolean }>
  rename(roomId: string, name: string, options: { profile?: string; eventId: string }): Promise<GroupRoom>
  membersUpdate(
    roomId: string,
    input: { eventId: string; expectedRevision: number; members: GroupMemberInput[]; profile?: string },
  ): Promise<GroupRoom>
  context(
    roomId: string,
    input: {
      eventId: string
      purpose: string
      notes: string
      routing?: 'everyone' | 'lead' | 'auto'
      leadMemberId?: string
      profile?: string
    },
  ): Promise<{ context: GroupContext; event: GroupEvent }>
  log(roomId: string, options?: { profile?: string; sinceSeq?: number; limit?: number; includeDisbanded?: boolean }): Promise<GroupLog>
  disband(roomId: string, options?: { profile?: string; cancelId?: string }): Promise<GroupTombstone>
  stop(roomId: string, options?: { profile?: string; cancelId?: string }): Promise<{ cancelled: number }>
  continue(
    roomId: string,
    discussionEventId: string,
    options?: { profile?: string },
  ): Promise<{ continued: boolean; event: GroupEvent }>
  approve(
    roomId: string,
    input: {
      memberId: string
      taskId: string
      executionGeneration: number
      choice: string
      requestId: string
      profile?: string
    },
  ): Promise<{ approved: boolean; result: Record<string, unknown> }>
}

/** Where a connection is, as last reported. */
export type ConnState = 'connecting' | 'ready' | 'reconnecting' | 'closed' | 'error'

export type Unsubscribe = () => void

/** What we know about the Hermes we are connected to. */
export type ConnectionInfo = {
  /** As the user typed it, without a trailing slash. */
  url: string
  /** `local` when we mint our own ticket on the same machine, otherwise how we signed in. */
  auth: 'local' | 'token' | 'password'
  version?: string
  /** The address came from `hermes gateway attach`, so it is this machine's own gateway. */
  sameMachine: boolean
}

export interface HermesApi {
  readonly connection: ConnectionInfo

  /** Agents, default profile first. */
  agents(): Promise<Agent[]>
  /** Chats, newest first. No profile means the default one. */
  chats(profile?: string, limit?: number): Promise<Chat[]>
  /** Create a chat, optionally in a folder, optionally on a given model. */
  newChat(input: { profile?: string; cwd?: string; model?: string }): Promise<Chat>
  /** Send a turn. Resolves when Hermes has admitted it; the answer arrives as events. */
  submit(input: {
    sessionId: string
    profile?: string
    text: string
    attachments?: Record<string, unknown>[]
  }): Promise<{ status?: string }>
  /** Stop a running turn, leaving the chat usable. */
  interrupt(sessionId: string, profile?: string): Promise<void>
  /** Answer an approval card. `choice` is one of the ids from `pendingApprovals`. */
  answer(input: { sessionId: string; requestId: string; choice: string; profile?: string }): Promise<void>
  /** Cards still waiting, for a window that has just opened. */
  pendingApprovals(sessionId: string, profile?: string): Promise<Approval[]>
  /** The transcript so far, in Hermes's own shape. */
  history(sessionId: string, profile?: string): Promise<{ messages?: unknown[]; [key: string]: unknown }>
  /** One page of chats from the store, newest first. `chats()` is this with no paging. */
  chatPage(query?: ChatQuery): Promise<ChatPage>

  /** Tools, skills, MCP servers, model, approval mode and context size for one chat. */
  sessionInfo(sessionId: string): Promise<Record<string, unknown>>
  /** Token and turn counters for one chat. */
  stats(sessionId: string): Promise<Record<string, unknown>>
  /** Where this chat's context window went, category by category. */
  contextBreakdown(sessionId: string, profile?: string): Promise<Record<string, unknown>>
  /** Daily and per-model spend, as the dashboard's analytics route reports it. */
  spend(days: number, profile?: string): Promise<Record<string, unknown>>
  /**
   * Per-model spend, which is the only measured price money this backend offers: `model.options`
   * carries none. Rows with no tokens are still rows; their price is simply not computable.
   */
  analyticsModels(days: number, profile?: string): Promise<ModelSpendRow[]>
  /**
   * The newest `session.usage` frame for a chat, as it arrived on the socket, so a pane can show
   * live cost without a REST round trip. Undefined until a turn has reported usage.
   */
  lastUsage(sessionId: string): SessionUsage | undefined
  /** Full-text search over stored chats. */
  searchSessions(q: string, options?: { profile?: string; limit?: number }): Promise<SessionSearchRow[]>
  /**
   * One change to a stored chat, fenced on the revision the caller last saw. A chat that moved on
   * is re-read and retried once, then reported as changed elsewhere.
   */
  mutateSession(
    sessionId: string,
    operation: SessionOperation,
    payload?: Record<string, unknown>,
    options?: { profile?: string; expectedRevision?: number; expectedGeneration?: number },
  ): Promise<Record<string, unknown>>

  /** Finished cron digests, newest first. */
  inbox(options?: { profile?: string; limit?: number }): Promise<Inbox>
  /** Mark inbox items read. Hermes reads one item per call, so this loops. */
  inboxRead(ids: string[], profile?: string): Promise<{ read: number }>
  /** The slash commands Hermes offers, gateway catalog first and a built-in list behind it. */
  commands(options?: { profile?: string; sessionId?: string }): Promise<Command[]>
  /**
   * The same catalogue before it is flattened to names: argument modes, aliases, retired names,
   * the choices each command takes, and which ones only a client can run.
   */
  commandCatalog(options?: { profile?: string; sessionId?: string }): Promise<Record<string, unknown>>
  /** Run one slash command, given as it was typed (`/model hermes-4`). */
  dispatchCommand(sessionId: string, text: string, profile?: string): Promise<Record<string, unknown>>

  /** Replay a chat's events after the last sequence number this window saw. */
  eventsSince(sessionId: string, lastSeen?: number, profile?: string): Promise<Record<string, unknown>>
  /** A file the dashboard may read, as a data URL. Refused outside the profile's read boundary. */
  readDataUrl(path: string, profile?: string): Promise<string>
  /** The chat as a document; Hermes renders it, the caller writes it. */
  exportSession(sessionId: string, format?: string, profile?: string): Promise<Record<string, unknown>>

  /** Queue an image for the next turn. Answers the path Hermes stored it at. */
  attachImage(sessionId: string, input: ByteAttachment, profile?: string): Promise<AttachmentResult>
  /** Queue a file for the next turn, either a gateway-visible path or bytes. */
  attachFile(sessionId: string, input: FileAttachment, profile?: string): Promise<AttachmentResult>
  /** Queue a PDF (as page images) for the next turn. */
  attachPdf(sessionId: string, input: PdfAttachment, profile?: string): Promise<AttachmentResult>
  /** Queue an audio or video file for the next turn. */
  attachMedia(sessionId: string, input: ByteAttachment, profile?: string): Promise<AttachmentResult>

  /** Any gateway method, for the capability files (profiles, memory, messaging). */
  rpc(method: string, params?: Record<string, unknown>): Promise<unknown>
  /** Any dashboard REST call, likewise. `path` starts with `/api/`. */
  rest(method: 'GET' | 'POST' | 'PUT' | 'DELETE', path: string, body?: unknown): Promise<unknown>

  /**
   * The hosted group-chat verbs, one method per gateway call. Transport only: rooms live on the
   * gateway, and every decision about what a room means is made there.
   */
  readonly groups: GroupsApi

  /** Every gateway event, in arrival order. */
  on(handler: (event: HermesEvent) => void): Unsubscribe
  /** Connection state changes, including reconnects. */
  onStatus(handler: (state: ConnState) => void): Unsubscribe

  close(): void
}
