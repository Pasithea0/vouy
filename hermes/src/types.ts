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
