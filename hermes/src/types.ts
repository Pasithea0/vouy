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

/** A gateway event, verbatim. `method` is Hermes's own name; `params` is its payload. */
export type HermesEvent = { method: string; params: Record<string, unknown> }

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

  /** Every gateway event, in arrival order. */
  on(handler: (event: HermesEvent) => void): Unsubscribe
  /** Connection state changes, including reconnects. */
  onStatus(handler: (state: ConnState) => void): Unsubscribe

  close(): void
}
