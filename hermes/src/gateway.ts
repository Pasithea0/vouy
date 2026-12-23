// The HermesApi over Hermes's gateway: one JSON-RPC socket for calls and events, plus the
// dashboard's REST surface for what the socket does not carry.
//
// Every credential is minted per dial and kept in a closure, never on the returned object: a local
// ticket and a password ws-ticket are single-use, and refresh tokens rotate. A lost socket is
// redialled with the same credential scheme, which is why the ticket is minted inside `dial`.

import { randomUUID } from 'node:crypto'
import type { Auth } from './config.ts'
import type {
  Agent,
  Approval,
  ApprovalChoice,
  AttachmentResult,
  ByteAttachment,
  Chat,
  ChatPage,
  ChatQuery,
  Command,
  ConnState,
  ConnectionInfo,
  FileAttachment,
  GroupActor,
  GroupCapabilities,
  GroupContext,
  GroupDriverStatus,
  GroupEvent,
  GroupList,
  GroupListOptions,
  GroupLog,
  GroupMember,
  GroupMemberInput,
  GroupRoom,
  GroupState,
  GroupTombstone,
  GroupsApi,
  HermesApi,
  HermesEvent,
  Inbox,
  InboxItem,
  ModelSpendRow,
  PdfAttachment,
  SessionOperation,
  SessionSearchRow,
  SessionUsage,
  Unsubscribe,
} from './types.ts'
import type { Minter } from './tickets.ts'

const DIAL_TIMEOUT_MS = 10_000
const RPC_TIMEOUT_MS = 30_000
const HTTP_TIMEOUT_MS = 15_000
const HELLO_FALLBACK_MS = 5_000
const PING_MS = 20_000
const MAX_BACKOFF_MS = 30_000
const REFRESH_MARGIN_MS = 60_000
/** How many chats keep a live `session.usage` frame; a window shows a handful, not the store. */
const USAGE_KEPT = 128
/** How many stored-chat pages one query walks before it answers with the cursor it reached. */
const CHAT_PAGE_MAX = 5
/** The gateway refuses a `session.list` limit above this with invalid_params. */
const CHAT_LIMIT_MAX = 200
/** JSON-RPC "method not found": the backend predates this feature. */
export const JSON_RPC_METHOD_NOT_FOUND = -32601
/** Told to the gateway so it may send us the requests we can answer. Mirrors package.json. */
export const CLIENT_NAME = 'vouy-hermes'
export const CLIENT_VERSION = '0.1.0'

export type ConnectErrorCode =
  | 'unreachable'
  | 'not-hermes'
  | 'needs-auth'
  | 'bad-credentials'
  | 'no-local-hermes'
  | 'unsupported'
  /** 403 `profile_scope_mismatch`: the ticket belongs to another profile. */
  | 'scope'
  /** Any other 403: the gateway understood the call and refused it. */
  | 'forbidden'
  /** 409 `stale_revision`: the chat moved on under us. */
  | 'conflict'

/** A connection failure the CLI can print as one line and the settings page can act on. */
export class ConnectError extends Error {
  readonly code: ConnectErrorCode
  /** The REST status that failed, when the refusal came over HTTP. */
  readonly status?: number
  /** Hermes's own reason, verbatim: `profile_scope_mismatch`, `stale_revision`, … */
  readonly detail?: string

  constructor(code: ConnectErrorCode, message: string, info: { status?: number; detail?: string } = {}) {
    super(message)
    this.name = 'ConnectError'
    this.code = code
    if (info.status !== undefined) this.status = info.status
    if (info.detail !== undefined) this.detail = info.detail
  }
}

/** Hermes answered a call with a JSON-RPC error. `-32601` means the method is absent, not broken. */
export class RpcError extends Error {
  readonly code: number
  readonly data: unknown

  constructor(code: number, message: string, data?: unknown) {
    super(message)
    this.name = 'RpcError'
    this.code = code
    this.data = data
  }
}

export function isMissingMethod(error: unknown): boolean {
  return error instanceof RpcError && error.code === JSON_RPC_METHOD_NOT_FOUND
}

/** What `hermes gateway attach --json` prints, as far as we use it. */
export type AttachResult = { url: string; ticket: string }

export type GatewayOptions = {
  /** Dashboard origin, as `normalizeUrl` leaves it. */
  url: string
  auth: Auth
  version?: string
  sameMachine?: boolean
  /** Mints one local ticket per dial. Required for `local`, and supplied by `connect.ts`. */
  attach?: () => Promise<AttachResult>
  /** A ticket minted moments ago by `connect.ts`, so the first dial does not spend another. */
  firstTicket?: AttachResult
  /**
   * `hermes gateway tickets --serve` on this machine. Gives the local connection a REST credential
   * as well as the socket one; without it, a gated dashboard answers 401 to every dashboard call.
   */
  minter?: Minter
}

type Frame = {
  id?: number | string | null
  method?: string
  params?: unknown
  result?: unknown
  error?: { code?: number; message?: string; data?: unknown }
}

type EventEnvelope = { type?: string; session_id?: string; payload?: unknown }

type Pending = {
  resolve: (value: unknown) => void
  reject: (error: Error) => void
  timer: ReturnType<typeof setTimeout>
}

type Session = { access: string; refresh: string | null; expiresAt: number }

export async function startGateway(options: GatewayOptions): Promise<HermesApi> {
  const origin = new URL(options.url).origin
  const auth = options.auth
  const token = auth.mode === 'token' ? auth.token : undefined
  const login = auth.mode === 'password' ? { username: auth.username, password: auth.password } : undefined
  const local = auth.mode === 'local'

  const connection: ConnectionInfo = {
    url: options.url,
    auth: auth.mode,
    version: options.version,
    sameMachine: options.sameMachine ?? local,
  }

  let socket: WebSocket | undefined
  let open = false
  let closed = false
  let attempt = 0
  let state: ConnState = 'connecting'
  let redialTimer: ReturnType<typeof setTimeout> | undefined
  let pingTimer: ReturnType<typeof setInterval> | undefined
  let firstTicket = options.firstTicket
  let nextId = 0
  let helloDone = false
  const helloWaiters: (() => void)[] = []
  const pending = new Map<number, Pending>()
  const eventHandlers = new Set<(event: HermesEvent) => void>()
  const statusHandlers = new Set<(state: ConnState) => void>()

  /** Sessions this window wants events for, so a redial can resume them again. */
  const subscribed = new Map<string, string | undefined>()
  /** Sessions resumed on the current socket; cleared whenever it opens. */
  const resumed = new Set<string>()
  /** `request_id` (or prompt id) to the fence a 1.0 gateway expects back with the answer. */
  const approvalFences = new Map<string, { promptId: string; generation?: number }>()
  /** Legacy server-to-client approval requests, answered by echoing their frame id. */
  const legacyRequests = new Map<string, { frameId: string; method: string; params: Record<string, unknown> }>()
  /** The newest `session.usage` frame per chat: live cost, without a REST round trip. */
  const usageFrames = new Map<string, SessionUsage>()

  let session: Session | null = null
  let provider = 'basic'
  let providerKnown = false
  let signInFlight: Promise<void> | null = null
  let refreshFlight: Promise<void> | null = null
  let defaultProfile: string | undefined
  /** `runtime.describe` answers once per connection: what the gateway can do does not change mid-dial. */
  let capabilitiesFlight: Promise<string[]> | null = null

  // ── HTTP ──────────────────────────────────────────────────────────────────

  async function http(path: string, init: RequestInit = {}, timeout = HTTP_TIMEOUT_MS): Promise<Response> {
    try {
      return await fetch(`${origin}${path}`, { redirect: 'manual', ...init, signal: AbortSignal.timeout(timeout) })
    } catch {
      throw new ConnectError('unreachable', `Could not reach Hermes at ${origin}.`)
    }
  }

  async function jsonOf(res: Response): Promise<unknown> {
    const text = await res.text().catch(() => '')
    if (!text) return null
    try {
      return JSON.parse(text)
    } catch {
      return null
    }
  }

  const postJson = (path: string, body: unknown, headers: Record<string, string> = {}) =>
    http(path, { method: 'POST', headers: { 'content-type': 'application/json', ...headers }, body: JSON.stringify(body) })

  // ── Signing in ────────────────────────────────────────────────────────────

  function cookiesOf(res: Response): Map<string, string> {
    const out = new Map<string, string>()
    for (const line of res.headers.getSetCookie()) {
      const [pair] = line.split(';')
      const eq = pair.indexOf('=')
      if (eq < 0) continue
      // Over HTTPS Hermes prefixes its cookies; the name we read is the same either way.
      const name = pair.slice(0, eq).trim().replace(/^__(Host|Secure)-/, '')
      out.set(name, pair.slice(eq + 1).trim().replace(/^"(.*)"$/, '$1'))
    }
    return out
  }

  function maxAgeOf(res: Response): number {
    for (const line of res.headers.getSetCookie()) {
      const found = line.match(/;\s*max-age=(\d+)/i)
      if (found) return Number(found[1])
    }
    return 900
  }

  async function passwordProvider(): Promise<string> {
    if (providerKnown) return provider
    const res = await http('/api/auth/providers', {}, 5_000).catch(() => null)
    const body = res?.ok ? ((await jsonOf(res)) as { providers?: { name?: unknown; supports_password?: unknown }[] } | null) : null
    const list = Array.isArray(body?.providers) ? body.providers : []
    const found = list.find((entry) => entry?.supports_password === true && typeof entry.name === 'string')
    if (list.length && !found) {
      throw new ConnectError(
        'unsupported',
        'This Hermes does not offer password sign-in. Set VOUY_HERMES_TOKEN, or turn on its password sign-in.',
      )
    }
    provider = typeof found?.name === 'string' ? found.name : 'basic'
    providerKnown = true
    return provider
  }

  function signIn(): Promise<void> {
    if (!login) return Promise.reject(new ConnectError('needs-auth', 'No username or password was given.'))
    if (!signInFlight) {
      signInFlight = (async () => {
        const name = await passwordProvider()
        // 1.0.8 serves this under /api; older dashboards only mount /auth.
        let res = await postJson('/api/auth/password-login', { provider: name, ...login })
        if (res.status === 404) res = await postJson('/auth/password-login', { provider: name, ...login })
        if (res.status === 401) throw new ConnectError('bad-credentials', 'That username or password was not accepted.')
        if (!res.ok) throw new ConnectError('bad-credentials', `Hermes could not sign in (${res.status}).`)
        const cookies = cookiesOf(res)
        const access = cookies.get('hermes_session_at')
        if (access) {
          session = {
            access,
            refresh: cookies.get('hermes_session_rt') ?? null,
            expiresAt: Date.now() + maxAgeOf(res) * 1000,
          }
          return
        }
        const body = (await jsonOf(res)) as { access_token?: unknown; refresh_token?: unknown; expires_at?: unknown } | null
        if (typeof body?.access_token !== 'string') {
          throw new ConnectError('not-hermes', 'Hermes did not hand back a sign-in token.')
        }
        session = {
          access: body.access_token,
          refresh: typeof body.refresh_token === 'string' ? body.refresh_token : null,
          expiresAt: typeof body.expires_at === 'number' ? body.expires_at * 1000 : Date.now() + 900_000,
        }
      })().finally(() => {
        signInFlight = null
      })
    }
    return signInFlight
  }

  function refresh(): Promise<void> {
    if (!session) return signIn()
    if (!refreshFlight) {
      refreshFlight = (async () => {
        const current = session
        if (!current?.refresh) {
          session = null
          await signIn()
          return
        }
        const res = await postJson('/api/auth/native/refresh', { refresh_token: current.refresh, provider })
        if (res.ok) {
          const body = (await jsonOf(res)) as { access_token?: unknown; refresh_token?: unknown; expires_at?: unknown } | null
          if (typeof body?.access_token !== 'string') throw new ConnectError('not-hermes', 'Hermes sent no refreshed token.')
          session = {
            access: body.access_token,
            // The refresh token rotates: keep the old one only when none came back.
            refresh: typeof body.refresh_token === 'string' && body.refresh_token ? body.refresh_token : current.refresh,
            expiresAt: typeof body.expires_at === 'number' ? body.expires_at * 1000 : Date.now() + 900_000,
          }
          return
        }
        if (res.status === 400 || res.status === 401 || res.status === 403) {
          session = null
          await signIn()
          return
        }
        throw new ConnectError('unreachable', `Hermes could not refresh the sign-in (${res.status}).`)
      })().finally(() => {
        refreshFlight = null
      })
    }
    return refreshFlight
  }

  async function bearer(): Promise<string> {
    if (session && session.expiresAt - Date.now() > REFRESH_MARGIN_MS) return session.access
    if (session) await refresh()
    else await signIn()
    if (!session) throw new ConnectError('bad-credentials', 'Hermes ended the sign-in.')
    return session.access
  }

  /** A ticket that admits exactly one socket upgrade. */
  async function wsTicket(access: string): Promise<string> {
    // Live 1.0.8 answers this on POST; the documented path is GET. Try both, print neither.
    const attempts: RequestInit[] = [
      { method: 'POST', headers: { authorization: `Bearer ${access}`, 'content-type': 'application/json' }, body: '{}' },
      { headers: { authorization: `Bearer ${access}` } },
    ]
    for (const init of attempts) {
      const res = await http('/api/auth/ws-ticket', init)
      if (res.status === 404 || res.status === 405) continue
      if (!res.ok) throw new ConnectError('bad-credentials', `Hermes refused a socket credential (${res.status}).`)
      const body = (await jsonOf(res)) as { ticket?: unknown } | null
      if (typeof body?.ticket !== 'string') throw new ConnectError('not-hermes', 'Hermes sent no socket ticket.')
      return body.ticket
    }
    throw new ConnectError('unsupported', 'This Hermes has no ws-ticket endpoint. Set VOUY_HERMES_TOKEN instead.')
  }

  function apiOriginOf(value: string): string {
    const url = new URL(value)
    url.protocol = url.protocol === 'wss:' || url.protocol === 'https:' ? 'https:' : 'http:'
    return url.origin
  }

  async function mintLocal(): Promise<AttachResult> {
    if (firstTicket) {
      const minted = firstTicket
      firstTicket = undefined
      return minted
    }
    if (!options.attach) {
      throw new ConnectError(
        'no-local-hermes',
        'No way to mint a local gateway ticket. Set VOUY_HERMES_URL and VOUY_HERMES_TOKEN instead.',
      )
    }
    const minted = await options.attach()
    // `attach` talks to this machine's gateway; if its address differs, the user pointed us elsewhere.
    if (apiOriginOf(minted.url) !== origin) {
      throw new ConnectError('needs-auth', `hermes gateway attach offered ${apiOriginOf(minted.url)}, not ${origin}.`)
    }
    return minted
  }

  // ── Auth surfaces ─────────────────────────────────────────────────────────

  /** The profile a REST path points at, so its ticket can be minted for the same one. */
  function profileIn(path: string): string | undefined {
    const at = path.indexOf('?')
    if (at < 0) return undefined
    const found = new URLSearchParams(path.slice(at + 1)).get('profile')
    return found ? found : undefined
  }

  async function restHeaders(path: string): Promise<Record<string, string>> {
    if (typeof token === 'string' && token) return { 'x-hermes-session-token': token }
    if (login) return { authorization: `Bearer ${await bearer()}` }
    // Local: tickets are single-use, so one is minted per request. `interactive` opens the socket
    // only; the dashboard takes `native-http` ones. A ticket is scoped to one profile, so a path
    // that names another profile gets a ticket minted for that one instead of a 403.
    if (options.minter) {
      const profile = profileIn(path)
      try {
        return { 'x-hermes-gateway-ticket': await options.minter.mint('native-http', profile) }
      } catch (error) {
        // A profile this host does not have is refused at the ticket, before the call is made.
        if (!profile) throw error
        const said = error instanceof Error ? error.message : String(error)
        throw new ConnectError('scope', `Hermes would not mint a ticket for profile ${profile}: ${said}`)
      }
    }
    // No minter: a dashboard with auth off takes REST as it is.
    return {}
  }

  async function socketCredential(): Promise<{ query: [string, string] | null; protocols: string[] }> {
    if (typeof token === 'string') {
      return { query: token ? ['token', token] : null, protocols: ['hermes-gateway-v1'] }
    }
    if (login) {
      const ticket = await wsTicket(await bearer())
      return {
        query: ['ticket', ticket],
        // The socket wants the ticket as a subprotocol, not only in the query string.
        protocols: ['hermes-gateway-v1', `hermes-gateway-ticket.${ticket}`],
      }
    }
    if (options.minter) {
      const ticket = await options.minter.mint('interactive')
      return {
        query: ['ticket', ticket],
        protocols: ['hermes-gateway-v1', `hermes-gateway-ticket.${ticket}`],
      }
    }
    const minted = await mintLocal()
    return {
      query: ['ticket', minted.ticket],
      protocols: ['hermes-gateway-v1', `hermes-gateway-ticket.${minted.ticket}`],
    }
  }

  function credentialError(): ConnectError {
    if (login) return new ConnectError('bad-credentials', 'Hermes ended the sign-in. Sign in again.')
    if (token !== undefined) return new ConnectError('bad-credentials', 'Hermes did not accept that token.')
    return new ConnectError(
      'needs-auth',
      'This Hermes needs a sign-in for dashboard calls. Set VOUY_HERMES_TOKEN, or a username and password.',
    )
  }

  // ── Status and events ─────────────────────────────────────────────────────

  function setState(next: ConnState): void {
    if (state === next) return
    state = next
    for (const handler of [...statusHandlers]) {
      try {
        handler(next)
      } catch {
        // A listener's mistake must not stop the connection from reporting itself.
      }
    }
  }

  function emit(event: HermesEvent): void {
    // No window is listening most of the time; nothing is queued for later either.
    if (eventHandlers.size === 0) return
    for (const handler of [...eventHandlers]) {
      try {
        handler(event)
      } catch {
        // Keep later handlers and later events in order.
      }
    }
  }

  function noteHello(): void {
    helloDone = true
    for (const finish of helloWaiters.splice(0)) finish()
  }

  function awaitHello(): Promise<void> {
    if (helloDone) return Promise.resolve()
    return new Promise((resolve) => {
      const finish = () => {
        clearTimeout(timer)
        resolve()
      }
      // A backend that never announces itself is still usable; 1.0 dashboards may hold the socket
      // while their gateway boots, which is why the wait is short rather than absent.
      const timer = setTimeout(() => {
        const at = helloWaiters.indexOf(finish)
        if (at >= 0) helloWaiters.splice(at, 1)
        resolve()
      }, HELLO_FALLBACK_MS)
      helloWaiters.push(finish)
    })
  }

  function eventParams(envelope: EventEnvelope): Record<string, unknown> {
    const payload = isRecord(envelope.payload) ? { ...envelope.payload } : {}
    // The envelope carries the session id; renderers should not have to know that.
    if (typeof envelope.session_id === 'string' && payload.session_id === undefined) {
      payload.session_id = envelope.session_id
    }
    return payload
  }

  function rememberFence(payload: Record<string, unknown>): void {
    const promptId = str(payload.prompt_id)
    const requestId = str(payload.request_id)
    const generation = num(payload.execution_generation)
    const key = promptId ?? requestId
    if (key) approvalFences.set(key, { promptId: promptId ?? key, generation })
  }

  /** Keep the newest usage frame for its chat; a pane reads it instead of asking REST again. */
  function rememberUsage(envelope: EventEnvelope): void {
    const usage = usageOf(eventParams(envelope))
    if (!usage) return
    usageFrames.delete(usage.sessionId)
    usageFrames.set(usage.sessionId, usage)
    // A long-lived window can see many chats; only the recent ones need a live frame.
    if (usageFrames.size > USAGE_KEPT) {
      const oldest = usageFrames.keys().next().value
      if (oldest !== undefined) usageFrames.delete(oldest)
    }
  }

  function lastUsage(sessionId: string): SessionUsage | undefined {
    return usageFrames.get(sessionId)
  }

  function onServerRequest(frameId: string, method: string, params: unknown): void {
    // Server-to-client requests are Hermes asking us something; they are never replies to a call.
    if (method !== 'approval' && method !== 'clarify') return
    const payload = isRecord(params) ? params : {}
    const requestId = str(payload.request_id) ?? frameId
    legacyRequests.set(requestId, { frameId, method, params: payload })
    emit({
      method: method === 'approval' ? 'approval.request' : 'clarify.request',
      params: { ...payload, session_id: payload.session_id ?? '', legacy: true },
    })
  }

  function settle(id: number, frame: Frame): void {
    const call = pending.get(id)
    // A late answer after a timeout, or an id this client never sent: nothing to settle.
    if (!call) return
    pending.delete(id)
    clearTimeout(call.timer)
    if (frame.error) {
      const code = typeof frame.error.code === 'number' ? frame.error.code : -32603
      call.reject(new RpcError(code, frame.error.message || 'Hermes refused the call', frame.error.data))
    } else {
      call.resolve(frame.result)
    }
  }

  function onMessage(raw: MessageEvent): void {
    let frame: Frame
    try {
      frame = JSON.parse(String(raw.data)) as Frame
    } catch {
      return
    }
    if (!isRecord(frame)) return

    if (frame.method === 'event') {
      const envelope = isRecord(frame.params) ? (frame.params as EventEnvelope) : null
      if (!envelope || typeof envelope.type !== 'string') return
      if (envelope.type === 'gateway.ready') noteHello()
      if (envelope.type === 'approval.request' && isRecord(envelope.payload)) rememberFence(envelope.payload)
      if (envelope.type === 'session.usage') rememberUsage(envelope)
      emit({ method: envelope.type, params: eventParams(envelope) })
      return
    }

    if (frame.method !== undefined && frame.id !== undefined && frame.id !== null) {
      onServerRequest(frame.id === null ? '' : String(frame.id), frame.method, frame.params)
      return
    }

    if (typeof frame.id !== 'number') return
    settle(frame.id, frame)
  }

  function send(frame: unknown): boolean {
    if (!open || !socket) return false
    try {
      socket.send(JSON.stringify(frame))
      return true
    } catch {
      return false
    }
  }

  // ── Dialling ──────────────────────────────────────────────────────────────

  function rejectAll(error: Error): void {
    for (const call of pending.values()) {
      clearTimeout(call.timer)
      call.reject(error)
    }
    pending.clear()
  }

  async function dial(): Promise<void> {
    const credential = await socketCredential()
    const target = new URL(`${origin.replace(/^http/, 'ws')}/api/ws`)
    if (credential.query) target.searchParams.set(...credential.query)

    await new Promise<void>((resolve, reject) => {
      let settled = false
      let ws: WebSocket
      try {
        ws = new WebSocket(target, credential.protocols)
      } catch {
        reject(new ConnectError('unreachable', `Could not open a socket to ${origin}.`))
        return
      }
      const timer = setTimeout(() => {
        if (settled) return
        settled = true
        try {
          ws.close()
        } catch {
          // Already gone.
        }
        reject(new ConnectError('unreachable', `Hermes did not answer the socket at ${origin}.`))
      }, DIAL_TIMEOUT_MS)

      ws.addEventListener('open', () => {
        if (settled) return
        settled = true
        clearTimeout(timer)
        socket = ws
        open = true
        attempt = 0
        helloDone = false
        resumed.clear()
        setState('ready')
        startPing(ws)
        // A redial has to subscribe again; the first dial has nothing to resume yet.
        void resubscribe()
        // After the socket is up, never before: the gateway reads this as the connection's identity.
        announce()
        resolve()
      })

      ws.addEventListener('message', (event) => {
        if (socket === ws) onMessage(event)
      })

      ws.addEventListener('error', () => {
        if (settled) return
        settled = true
        clearTimeout(timer)
        reject(new ConnectError('bad-credentials', `Hermes refused the socket at ${origin}.`))
      })

      ws.addEventListener('close', (event) => {
        if (!settled) {
          settled = true
          clearTimeout(timer)
          reject(new ConnectError('unreachable', `Hermes closed the socket at ${origin} before it opened${closedBy(event)}.`))
          return
        }
        lost(ws, event)
      })
    })
  }

  /** A close code and reason in the error, so "connection was lost" can be acted on. */
  function closedBy(event: CloseEvent): string {
    const code = typeof event?.code === 'number' ? event.code : 0
    const reason = typeof event?.reason === 'string' ? event.reason.trim() : ''
    if (!code && !reason) return ''
    return ` (${code}${reason ? `: ${reason}` : ''})`
  }

  function lost(ws: WebSocket, event?: CloseEvent): void {
    if (socket !== ws || closed) return
    if (process.env.VOUY_HERMES_DEBUG) console.error('[vouy-hermes] socket closed', closedBy(event ?? ({} as CloseEvent)))
    socket = undefined
    open = false
    clearInterval(pingTimer)
    pingTimer = undefined
    helloDone = false
    for (const finish of helloWaiters.splice(0)) finish()
    resumed.clear()
    // A redial may reach a gateway that was upgraded in between; ask again rather than assume.
    capabilitiesFlight = null
    legacyRequests.clear()
    rejectAll(new ConnectError('unreachable', `The Hermes connection was lost${closedBy(event ?? ({} as CloseEvent))}.`))
    setState('reconnecting')
    scheduleRedial()
  }

  function scheduleRedial(): void {
    if (closed || redialTimer) return
    const delay = Math.min(MAX_BACKOFF_MS, 1000 * 2 ** attempt++) * (0.85 + Math.random() * 0.3)
    redialTimer = setTimeout(() => {
      redialTimer = undefined
      if (closed) return
      // Credentials are minted inside `dial`, so a ticket that expired while we waited is replaced.
      dial().catch(() => scheduleRedial())
    }, delay)
    redialTimer.unref?.()
  }

  function startPing(ws: WebSocket): void {
    clearInterval(pingTimer)
    pingTimer = setInterval(() => {
      if (socket !== ws || !open) return
      // Any answer, even "no such method", says the socket is alive.
      rpc('gateway.ping', {}).catch((error) => {
        if (error instanceof RpcError) return
        lost(ws)
        try {
          ws.close()
        } catch {
          // Already gone.
        }
      })
    }, PING_MS)
    pingTimer.unref?.()
  }

  function resubscribe(): void {
    for (const [sessionId, profile] of subscribed) {
      if (resumed.has(sessionId)) continue
      rpc('session.resume', { session_id: sessionId, ...(profile ? { profile } : {}), omit_messages: true })
        .then(() => {
          resumed.add(sessionId)
        })
        .catch(() => {
          // The next submit resumes it again; nothing here is worth failing the connection over.
        })
    }
  }

  /**
   * Tell the gateway which client this is. `server_requests` is how we say we can answer the
   * requests it sends to a client (`clarify` is the one we implement); the answer names the rest.
   * A gateway that predates the method refuses it, and the refusal is dropped: the dial stands.
   */
  function announce(): void {
    rpc('client.capabilities', {
      server_requests: true,
      desktop_local: true,
      client: { name: CLIENT_NAME, version: CLIENT_VERSION, kind: 'desktop' },
    }).catch(() => {
      // No such method on an older gateway; nothing about the connection depends on this.
    })
  }

  // ── Calls ─────────────────────────────────────────────────────────────────

  function rpc(method: string, params: Record<string, unknown> = {}): Promise<unknown> {
    const ws = socket
    if (!open || !ws) return Promise.reject(new ConnectError('unreachable', 'Not connected to Hermes.'))
    return (async () => {
      await awaitHello()
      // The socket can be replaced while waiting; only the one that is still open may carry the call.
      if (socket !== ws || !open) throw new ConnectError('unreachable', 'The Hermes connection was replaced before this call went out.')
      const id = ++nextId
      return new Promise<unknown>((resolve, reject) => {
        const timer = setTimeout(() => {
          pending.delete(id)
          reject(new ConnectError('unreachable', `${method} timed out.`))
        }, RPC_TIMEOUT_MS)
        pending.set(id, { resolve, reject, timer })
        try {
          ws.send(JSON.stringify({ jsonrpc: '2.0', id, method, params }))
        } catch {
          pending.delete(id)
          clearTimeout(timer)
          reject(new ConnectError('unreachable', 'The Hermes connection was lost.'))
        }
      })
    })()
  }

  function subscribe(sessionId: string, profile?: string): Promise<void> {
    subscribed.set(sessionId, profile)
    if (resumed.has(sessionId)) return Promise.resolve()
    return rpc('session.resume', {
      session_id: sessionId,
      ...(profile ? { profile } : {}),
      omit_messages: true,
    }).then(
      () => {
        resumed.add(sessionId)
      },
      () => {
        // A prompt can still be admitted without the subscription; its events just will not flow.
      },
    )
  }

  // ── Mapping ───────────────────────────────────────────────────────────────

  async function profileOf(given?: string): Promise<string> {
    if (given) return given
    if (defaultProfile !== undefined) return defaultProfile
    try {
      const list = await agents()
      defaultProfile = list.find((agent) => agent.isDefault)?.name ?? list[0]?.name ?? ''
    } catch {
      defaultProfile = ''
    }
    return defaultProfile
  }

  function chatOfRow(row: Record<string, unknown>, profile: string): Chat {
    return {
      id: str(row.id) ?? str(row.session_id) ?? '',
      resolvedId: str(row.resolved_id) ?? undefined,
      profile: str(row.profile) ?? profile,
      title: str(row.title) ?? '',
      source: str(row.source) ?? 'local',
      startedAt: num(row.started_at) ?? 0,
      messageCount: num(row.message_count) ?? 0,
      model: str(row.model) ?? undefined,
      running: row.running === true,
    }
  }

  function chatOfPreview(row: Record<string, unknown>, profile: string): Chat {
    return {
      id: str(row.id) ?? '',
      profile,
      title: str(row.title) ?? '',
      source: str(row.source) ?? 'local',
      startedAt: num(row.started_at) ?? 0,
      messageCount: num(row.message_count) ?? 0,
      model: str(row.model) ?? undefined,
      running: row.running === true,
    }
  }

  function agentOf(row: Record<string, unknown>): Agent | null {
    const name = str(row.name)
    if (!name) return null
    return {
      name,
      path: str(row.path) ?? undefined,
      isDefault: row.is_default === true,
      model: str(row.model) ?? undefined,
      provider: str(row.provider) ?? undefined,
      displayName: str(row.display_name) ?? undefined,
      description: str(row.description) ?? undefined,
      skillCount: num(row.skill_count) ?? undefined,
      hasAvatar: row.has_avatar === true,
      lastChat: isRecord(row.last_session) ? chatOfPreview(row.last_session, name) : undefined,
    }
  }

  function approvalOf(row: Record<string, unknown>, sessionId: string): Approval {
    const requestId = str(row.request_id) ?? str(row.prompt_id) ?? ''
    const promptId = str(row.prompt_id)
    const generation = num(row.execution_generation)
    if (requestId && (promptId || generation !== undefined)) {
      approvalFences.set(requestId, { promptId: promptId ?? requestId, generation })
    }
    const kind = row.kind === 'command' || row.kind === 'access' || row.kind === 'network' ? row.kind : undefined
    return {
      sessionId,
      requestId,
      kind,
      command: str(row.command) ?? undefined,
      description: str(row.description) ?? undefined,
      path: str(row.path) ?? undefined,
      host: str(row.host) ?? undefined,
      risk: str(row.risk) ?? undefined,
      choices: choicesOf(row.choices),
    }
  }

  // ── The interface ─────────────────────────────────────────────────────────

  async function agents(): Promise<Agent[]> {
    const out = await rpc('profiles.list', {})
    const rows = isRecord(out) && Array.isArray(out.profiles) ? out.profiles : []
    const list = rows.filter(isRecord).map(agentOf).filter((agent): agent is Agent => agent !== null)
    // Hermes's default first; `sort` is stable, so the rest keep the roster's order.
    return list.sort((a, b) => Number(b.isDefault === true) - Number(a.isDefault === true))
  }

  /** What this gateway says it can do; an empty list when it has no `runtime.describe`. */
  function capabilities(): Promise<string[]> {
    if (!capabilitiesFlight) {
      capabilitiesFlight = rpc('runtime.describe', {})
        .then((out) => {
          const list = isRecord(out) && Array.isArray(out.capabilities) ? out.capabilities : []
          return list.filter((item): item is string => typeof item === 'string')
        })
        .catch(() => [])
    }
    return capabilitiesFlight
  }

  /** Rows the sidebar should not show: an untitled chat with nothing in it, and hidden ones. */
  function keepRow(row: Record<string, unknown>, includeHidden: boolean): boolean {
    if (!str(row.title) && (num(row.message_count) ?? 0) === 0) return false
    // Cron digests are filed in the inbox with the hidden flag set; they are real chats.
    if (!includeHidden && row.hidden === true && str(row.source) !== 'cron') return false
    return true
  }

  async function chatPage(query: ChatQuery = {}): Promise<ChatPage> {
    const scope = query.scope ?? 'stored'
    // `scope` and `cursor` are unknown parameters to a gateway older than this capability, and an
    // unknown parameter is refused (4001), not ignored. The old call answers live sessions only.
    const paged = (await capabilities()).includes('session-list-cursor-v1')
    const fallback = await profileOf(query.profile)
    // A bigger ask than the gateway accepts would be refused outright, so it is trimmed, not sent.
    const limit = query.limit === undefined
      ? undefined
      : Math.min(CHAT_LIMIT_MAX, Math.max(1, Math.round(query.limit)))
    const chats: Chat[] = []
    let cursor = query.cursor
    let nextCursor: string | undefined
    for (let page = 0; page < CHAT_PAGE_MAX; page++) {
      const params: Record<string, unknown> = {}
      if (query.profile) params.profile = query.profile
      if (typeof limit === 'number') params.limit = limit
      if (query.includeHidden === true) params.include_hidden = true
      if (paged) {
        params.scope = scope
        if (cursor) params.cursor = cursor
      }
      const out = await rpc('session.list', params)
      const rows = isRecord(out) && Array.isArray(out.sessions) ? out.sessions : []
      for (const row of rows) {
        if (!isRecord(row) || !keepRow(row, query.includeHidden === true)) continue
        chats.push(chatOfRow(row, fallback))
      }
      nextCursor = paged && isRecord(out) ? str(out.next_cursor) : undefined
      if (!nextCursor) break
      // Enough rows for the caller: the cursor goes back so a "more" query can ask for the rest.
      if (typeof limit === 'number' && chats.length >= limit) break
      cursor = nextCursor
    }
    const seen = new Set<string>()
    const unique: Chat[] = []
    for (const chat of chats) {
      if (chat.id === '' || seen.has(chat.id)) continue
      seen.add(chat.id)
      unique.push(chat)
    }
    unique.sort((a, b) => b.startedAt - a.startedAt)
    return {
      chats: typeof limit === 'number' ? unique.slice(0, limit) : unique,
      ...(nextCursor ? { nextCursor } : {}),
      // Without the capability the gateway answered its live sessions, so say that rather than lie.
      scope: paged ? scope : 'live',
    }
  }

  async function chats(profile?: string, limit?: number): Promise<Chat[]> {
    return (await chatPage({ profile, limit })).chats
  }

  async function newChat(input: { profile?: string; cwd?: string; model?: string }): Promise<Chat> {
    const params: Record<string, unknown> = { source: 'gui' }
    if (input.profile) params.profile = input.profile
    if (input.cwd) params.cwd = input.cwd
    if (input.model) params.model = input.model
    const out = await rpc('session.create', params)
    const record = isRecord(out) ? out : {}
    const info = isRecord(record.info) ? record.info : {}
    const id = str(record.session_id) ?? str(record.stored_session_id) ?? ''
    if (!id) throw new Error('Hermes did not return a session id.')
    return {
      id,
      resolvedId: str(record.stored_session_id) ?? undefined,
      profile: str(info.profile_name) ?? input.profile ?? (await profileOf()),
      title: str(info.title) ?? '',
      source: 'gui',
      // `session.create` does not report a start time; the chat starts now.
      startedAt: Math.floor(Date.now() / 1000),
      messageCount: num(record.message_count) ?? 0,
      model: str(info.model) ?? input.model,
      running: false,
    }
  }

  async function submit(input: {
    sessionId: string
    profile?: string
    text: string
    attachments?: Record<string, unknown>[]
  }): Promise<{ status?: string }> {
    const params: Record<string, unknown> = {
      session_id: input.sessionId,
      text: input.text,
      // The idempotency key: a retry under the same id is admitted once.
      submission_id: randomUUID(),
    }
    if (input.profile) params.profile = input.profile
    if (input.attachments?.length) params.attachments = input.attachments
    // Resume subscribes the socket, which is what makes the turn's events arrive here.
    await subscribe(input.sessionId, input.profile)
    const out = await rpc('prompt.submit', params)
    const status = isRecord(out) ? str(out.status) : undefined
    return status ? { status } : {}
  }

  async function interrupt(sessionId: string, profile?: string): Promise<void> {
    await rpc('session.interrupt', { session_id: sessionId, ...(profile ? { profile } : {}) })
  }

  async function answer(input: {
    sessionId: string
    requestId: string
    choice: string
    profile?: string
  }): Promise<void> {
    const legacy = legacyRequests.get(input.requestId)
    if (legacy) {
      // Legacy approvals are server-to-client requests: the answer echoes the frame id.
      if (send({ jsonrpc: '2.0', id: legacy.frameId, result: { choice: input.choice } })) {
        legacyRequests.delete(input.requestId)
        return
      }
      throw new ConnectError('unreachable', 'Not connected to Hermes.')
    }
    const params: Record<string, unknown> = {
      session_id: input.sessionId,
      ...(input.profile ? { profile: input.profile } : {}),
      choice: input.choice,
      request_id: input.requestId,
    }
    const fence = approvalFences.get(input.requestId)
    if (fence) {
      // 1.0 gateways fence the answer on the prompt; older ones only know the request id.
      params.prompt_id = fence.promptId
      if (fence.generation !== undefined) params.execution_generation = fence.generation
    }
    await rpc('approval.respond', params)
    approvalFences.delete(input.requestId)
    legacyRequests.delete(input.requestId)
  }

  async function pendingApprovals(sessionId: string, profile?: string): Promise<Approval[]> {
    const out = await rpc('approval.pending', {
      session_id: sessionId,
      ...(profile ? { profile } : {}),
    })
    const rows = isRecord(out) && Array.isArray(out.approvals) ? out.approvals : []
    const list = rows.filter(isRecord).map((row) => approvalOf(row, sessionId))
    for (const [requestId, entry] of legacyRequests) {
      if (entry.params.session_id !== sessionId) continue
      if (list.some((approval) => approval.requestId === requestId)) continue
      list.push(approvalOf({ ...entry.params, request_id: requestId }, sessionId))
    }
    return list
  }

  async function history(
    sessionId: string,
    profile?: string,
  ): Promise<{ messages?: unknown[]; [key: string]: unknown }> {
    const out = await rpc('session.history', {
      session_id: sessionId,
      ...(profile ? { profile } : {}),
    })
    return isRecord(out) ? out : { messages: [] }
  }

  /** Hermes's own reason for a refusal, out of the body's `detail`, `reason`, `error` or `message`. */
  function reasonOf(body: unknown): string | undefined {
    if (typeof body === 'string') return body.length > 0 && body.length < 200 ? body : undefined
    if (!isRecord(body)) return undefined
    for (const key of ['detail', 'reason', 'error', 'message']) {
      const value = body[key]
      if (typeof value === 'string' && value) return value
      if (isRecord(value)) {
        const nested = reasonOf(value)
        if (nested) return nested
      }
    }
    return undefined
  }

  /** A refused REST answer, keeping the status and Hermes's reason so callers can tell them apart. */
  function httpFailure(status: number, detail: string | undefined, method: string, path: string): ConnectError {
    const said = `Hermes answered ${status} for ${method} ${path}${detail ? `: ${detail}` : ''}.`
    if (status === 403 && detail === 'profile_scope_mismatch') {
      // A ticket belongs to one profile: this one was minted for a different one.
      return new ConnectError('scope', `${said} That ticket belongs to another profile.`, { status, detail })
    }
    if (status === 403) return new ConnectError('forbidden', said, { status, detail })
    if (status === 409) return new ConnectError('conflict', said, { status, detail })
    // A second 401 is a credential problem; the retry above has already spent the first.
    if (status === 401) return credentialError()
    return new ConnectError(status >= 500 ? 'unreachable' : 'unsupported', said, { status, detail })
  }

  async function rest(
    method: 'GET' | 'POST' | 'PUT' | 'DELETE',
    path: string,
    body?: unknown,
  ): Promise<unknown> {
    if (!path.startsWith('/')) throw new Error('REST paths start with a slash.')
    for (let attempt = 0; ; attempt++) {
      // Per attempt: a local ticket is spent by the call that used it.
      const headers = await restHeaders(path)
      const init: RequestInit = { method, headers }
      if (body !== undefined) {
        headers['content-type'] = 'application/json'
        init.body = JSON.stringify(body)
      }
      const res = await http(path, init)
      if (res.status === 401 && attempt === 0) {
        // Only 401 is a credential problem. A 403 is an answer — a profile scope or a boundary —
        // and retrying it as a sign-in failure would throw away the reason Hermes gave.
        if (login) {
          // The access token may have expired between the check and the call.
          session = null
          continue
        }
        throw credentialError()
      }
      if (!res.ok) throw httpFailure(res.status, reasonOf(await jsonOf(res)), method, path)
      const text = await res.text().catch(() => '')
      if (!text) return null
      try {
        return JSON.parse(text)
      } catch {
        return text
      }
    }
  }

  // ── The wider surface ─────────────────────────────────────────────────────

  /** A method the gateway does not have becomes one clear line, not a raw 4001 or a crash. */
  function surfaceFailure(method: string, what: string, error: unknown): Error {
    if (isMissingMethod(error)) {
      return new ConnectError('unsupported', `This Hermes cannot ${what}: its gateway has no ${method}.`)
    }
    return error instanceof Error ? error : new Error(String(error))
  }

  async function surfaceCall(
    method: string,
    what: string,
    params: Record<string, unknown>,
  ): Promise<Record<string, unknown>> {
    try {
      const out = await rpc(method, params)
      return isRecord(out) ? out : {}
    } catch (error) {
      throw surfaceFailure(method, what, error)
    }
  }

  async function sessionInfo(sessionId: string): Promise<Record<string, unknown>> {
    return surfaceCall('session.info', 'describe a chat', { session_id: sessionId })
  }

  async function stats(sessionId: string): Promise<Record<string, unknown>> {
    return surfaceCall('session.stats', 'report token usage', { session_id: sessionId })
  }

  async function contextBreakdown(sessionId: string, profile?: string): Promise<Record<string, unknown>> {
    return surfaceCall('session.context_breakdown', 'break down a chat context', {
      session_id: sessionId,
      ...(profile ? { profile } : {}),
    })
  }

  async function spend(days: number, profile?: string): Promise<Record<string, unknown>> {
    // The dashboard's own analytics route; `days` is a whole number of days back from today.
    const query = new URLSearchParams({ days: String(Math.max(1, Math.round(days))) })
    if (profile) query.set('profile', profile)
    const out = await rest('GET', `/api/analytics/usage?${query.toString()}`)
    return isRecord(out) ? out : {}
  }

  async function analyticsModels(days: number, profile?: string): Promise<ModelSpendRow[]> {
    // The same analytics family, per model. This is the only measured money a gateway reports.
    const query = new URLSearchParams({ days: String(Math.max(1, Math.round(days))) })
    if (profile) query.set('profile', profile)
    const out = await rest('GET', `/api/analytics/models?${query.toString()}`)
    const rows = isRecord(out) && Array.isArray(out.models) ? out.models : []
    return rows.filter(isRecord).map(modelSpendOf).filter((row) => row.model !== '')
  }

  function modelSpendOf(row: Record<string, unknown>): ModelSpendRow {
    const billed = num(row.actual_cost) ?? 0
    return {
      model: str(row.model) ?? '',
      provider: str(row.provider),
      inputTokens: num(row.input_tokens) ?? 0,
      outputTokens: num(row.output_tokens) ?? 0,
      cacheReadTokens: num(row.cache_read_tokens) ?? 0,
      reasoningTokens: num(row.reasoning_tokens) ?? 0,
      // A provider's bill wins; otherwise this is Hermes pricing its own tokens from list rates.
      costUsd: billed > 0 ? billed : (num(row.estimated_cost) ?? 0),
      billed: billed > 0,
      sessions: num(row.sessions) ?? 0,
      apiCalls: num(row.api_calls) ?? 0,
      toolCalls: num(row.tool_calls),
      lastUsedAt: num(row.last_used_at),
    }
  }

  function searchRowOf(row: Record<string, unknown>): SessionSearchRow {
    return {
      sessionId: str(row.session_id) ?? str(row.id) ?? '',
      title: str(row.title) ?? '',
      snippet: str(row.snippet) ?? '',
      role: str(row.role) ?? '',
      source: str(row.source) ?? 'local',
      model: str(row.model),
      profile: str(row.profile),
      startedAt: num(row.started_at) ?? 0,
      lastActive: num(row.last_active) ?? 0,
      messageCount: num(row.message_count) ?? 0,
      archived: row.archived === true,
    }
  }

  async function searchSessions(
    q: string,
    options: { profile?: string; limit?: number } = {},
  ): Promise<SessionSearchRow[]> {
    const query = new URLSearchParams({ q })
    if (options.profile) query.set('profile', options.profile)
    if (typeof options.limit === 'number') query.set('limit', String(options.limit))
    const out = await rest('GET', `/api/sessions/search?${query.toString()}`)
    const rows = isRecord(out) && Array.isArray(out.results) ? out.results : []
    return rows.filter(isRecord).map(searchRowOf).filter((row) => row.sessionId !== '')
  }

  /** The stored row behind a chat: the revision and generation a mutation is fenced on. */
  async function sessionRow(sessionId: string, profile?: string): Promise<Record<string, unknown>> {
    const suffix = profile ? `?profile=${encodeURIComponent(profile)}` : ''
    const out = await rest('GET', `/api/sessions/${encodeURIComponent(sessionId)}${suffix}`)
    return isRecord(out) ? out : {}
  }

  function isRevisionConflict(error: unknown): boolean {
    if (error instanceof ConnectError) return error.code === 'conflict'
    if (!(error instanceof RpcError)) return false
    // A socket answer cannot carry HTTP's 409, so a lost race arrives as 4001 with a reason instead.
    const reason = isRecord(error.data) ? str(error.data.reason) : undefined
    return reason === 'revision_conflict' || reason === 'stale_revision'
  }

  async function mutateSession(
    sessionId: string,
    operation: SessionOperation,
    payload: Record<string, unknown> = {},
    options: { profile?: string; expectedRevision?: number; expectedGeneration?: number } = {},
  ): Promise<Record<string, unknown>> {
    if ((operation as string) === 'prune') {
      // Pruning is host maintenance, never a window's business, so it is refused before it travels.
      throw new ConnectError('unsupported', 'Pruning chats is not something a window may ask for.')
    }
    const read = async (): Promise<{ revision: number; generation?: number }> => {
      const row = await sessionRow(sessionId, options.profile)
      return {
        revision: num(row.runtime_revision) ?? num(row.revision) ?? 0,
        generation: num(row.runtime_generation),
      }
    }
    const send = (fence: { revision: number; generation?: number }) => {
      const params: Record<string, unknown> = {
        session_id: sessionId,
        request_id: randomUUID(),
        expected_revision: fence.revision,
        operation,
        payload,
      }
      const generation = fence.generation ?? options.expectedGeneration
      // Only the operations the gateway fences on a generation get one; the rest would be refused.
      if (generation !== undefined && (GENERATION_OPERATIONS.has(operation) || options.expectedGeneration !== undefined)) {
        params.expected_generation = generation
      }
      return rpc('session.mutate', params)
    }
    const first = options.expectedRevision !== undefined
      ? { revision: options.expectedRevision, generation: options.expectedGeneration }
      : await read()
    try {
      const out = await send(first)
      return isRecord(out) ? out : {}
    } catch (error) {
      if (!isRevisionConflict(error)) throw surfaceFailure('session.mutate', 'change a chat', error)
    }
    // The chat moved on under us: re-read the fence once and try again, then say what happened.
    try {
      const out = await send(await read())
      return isRecord(out) ? out : {}
    } catch (error) {
      if (isRevisionConflict(error)) {
        throw new ConnectError('conflict', 'That chat changed elsewhere. Reload it and try again.', {
          status: 409,
          detail: 'stale_revision',
        })
      }
      throw surfaceFailure('session.mutate', 'change a chat', error)
    }
  }

  function inboxItemOf(row: Record<string, unknown>): InboxItem {
    return {
      sessionId: str(row.session_id) ?? '',
      jobId: str(row.job_id),
      jobName: str(row.job_name) ?? '',
      preview: str(row.preview) ?? '',
      unread: row.unread === true,
      deliveredAt: num(row.delivered_at) ?? 0,
      running: row.running === true,
    }
  }

  async function inbox(options: { profile?: string; limit?: number } = {}): Promise<Inbox> {
    const params: Record<string, unknown> = {}
    if (options.profile) params.profile = options.profile
    if (typeof options.limit === 'number') params.limit = options.limit
    const out = await surfaceCall('inbox.list', 'list its inbox', params)
    const rows = Array.isArray(out.items) ? out.items : []
    return {
      items: rows.filter(isRecord).map(inboxItemOf).filter((item) => item.sessionId !== ''),
      unreadCount: num(out.unread_count) ?? 0,
    }
  }

  async function inboxRead(ids: string[], profile?: string): Promise<{ read: number }> {
    let read = 0
    // Hermes reads one item per call, so a batch is a loop rather than one request.
    for (const sessionId of ids) {
      await surfaceCall('inbox.read', 'mark inbox items read', {
        session_id: sessionId,
        ...(profile ? { profile } : {}),
      })
      read += 1
    }
    return { read }
  }

  /**
   * The catalogue before it is flattened: what each command takes, its aliases, retired names,
   * and whether the gateway will run it at all for a shared session.
   */
  async function commandCatalog(
    options: { profile?: string; sessionId?: string } = {},
  ): Promise<Record<string, unknown>> {
    const params: Record<string, unknown> = {}
    if (options.profile) params.profile = options.profile
    if (options.sessionId) params.session_id = options.sessionId
    try {
      const out = await rpc('commands.catalog', params)
      if (isRecord(out)) return out
    } catch (error) {
      if (!isMissingMethod(error)) throw surfaceFailure('commands.catalog', 'list its commands', error)
    }
    // No catalogue is a state, not a failure: the caller falls back to the names `commands()` has.
    return {}
  }

  async function commands(options: { profile?: string; sessionId?: string } = {}): Promise<Command[]> {
    const params: Record<string, unknown> = {}
    if (options.profile) params.profile = options.profile
    if (options.sessionId) params.session_id = options.sessionId
    try {
      const out = await rpc('commands.catalog', params)
      const pairs = isRecord(out) && Array.isArray(out.pairs) ? out.pairs : []
      const list: Command[] = []
      for (const pair of pairs) {
        if (!Array.isArray(pair)) continue
        const name = str(pair[0])
        if (!name) continue
        list.push({ name, description: str(pair[1]) ?? '' })
      }
      if (list.length) return list
    } catch (error) {
      if (!isMissingMethod(error)) throw surfaceFailure('commands.catalog', 'list its commands', error)
    }
    // A catalog that answers nothing is no list at all; the built-ins still describe this Hermes.
    return BUILT_IN_COMMANDS.map((command) => ({ ...command }))
  }

  async function dispatchCommand(
    sessionId: string,
    text: string,
    profile?: string,
  ): Promise<Record<string, unknown>> {
    // The composer hands us the line as typed; the gateway wants the name and the rest apart.
    const trimmed = text.trim().replace(/^\//, '')
    const at = trimmed.search(/\s/)
    const name = at < 0 ? trimmed : trimmed.slice(0, at)
    const arg = at < 0 ? '' : trimmed.slice(at).trim()
    if (!name) throw new ConnectError('unsupported', 'A slash command needs a name, as in /model or /status.')
    return surfaceCall('command.dispatch', 'run a slash command', {
      name,
      ...(arg ? { arg } : {}),
      session_id: sessionId,
      ...(profile ? { profile } : {}),
    })
  }

  async function eventsSince(
    sessionId: string,
    lastSeen?: number,
    profile?: string,
  ): Promise<Record<string, unknown>> {
    // The wire calls the cursor `last_seen`; `cursor` is refused as an unknown parameter.
    return surfaceCall('session.events.since', 'replay a chat', {
      session_id: sessionId,
      ...(profile ? { profile } : {}),
      ...(typeof lastSeen === 'number' ? { last_seen: lastSeen } : {}),
    })
  }

  async function readDataUrl(path: string, profile?: string): Promise<string> {
    const query = new URLSearchParams({ path })
    if (profile) query.set('profile', profile)
    const out = await rest('GET', `/api/fs/read-data-url?${query.toString()}`)
    const dataUrl = isRecord(out) ? (str(out.dataUrl) ?? str(out.data_url)) : undefined
    if (!dataUrl) throw new ConnectError('not-hermes', 'Hermes answered no data URL for that file.')
    return dataUrl
  }

  async function exportSession(
    sessionId: string,
    format = 'md',
    profile?: string,
  ): Promise<Record<string, unknown>> {
    return surfaceCall('session.export', 'export a chat', {
      session_id: sessionId,
      format,
      ...(profile ? { profile } : {}),
    })
  }

  /** The bytes each attach call carries, in the field it asks for. */
  function attachmentParams(
    sessionId: string,
    profile: string | undefined,
    bytes: ByteAttachment,
  ): Record<string, unknown> {
    const params: Record<string, unknown> = { session_id: sessionId, content_base64: bytes.dataBase64 }
    if (profile) params.profile = profile
    // `filename` and `ext` only hint at the format: magic bytes decide.
    const ext = extOf(bytes.mime, bytes.filename)
    if (ext) params.ext = ext
    if (bytes.filename) params.filename = bytes.filename
    return params
  }

  async function attachImage(
    sessionId: string,
    input: ByteAttachment,
    profile?: string,
  ): Promise<AttachmentResult> {
    const out = await surfaceCall('image.attach_bytes', 'queue an image', attachmentParams(sessionId, profile, input))
    return out as AttachmentResult
  }

  async function attachMedia(
    sessionId: string,
    input: ByteAttachment,
    profile?: string,
  ): Promise<AttachmentResult> {
    const out = await surfaceCall(
      'media.attach_bytes',
      'queue audio or video',
      attachmentParams(sessionId, profile, input),
    )
    return out as AttachmentResult
  }

  async function attachFile(
    sessionId: string,
    input: FileAttachment,
    profile?: string,
  ): Promise<AttachmentResult> {
    const params: Record<string, unknown> = { session_id: sessionId }
    if (profile) params.profile = profile
    // Either a path the gateway can already read, or bytes under a label.
    if (input.path) params.path = input.path
    if (input.dataUrl) params.data_url = input.dataUrl
    if (input.name) params.name = input.name
    const out = await surfaceCall('file.attach', 'queue a file', params)
    return out as AttachmentResult
  }

  async function attachPdf(
    sessionId: string,
    input: PdfAttachment,
    profile?: string,
  ): Promise<AttachmentResult> {
    const params: Record<string, unknown> = {
      session_id: sessionId,
      content_base64: input.dataBase64,
      filename: input.filename,
    }
    if (profile) params.profile = profile
    const out = await surfaceCall('pdf.attach', 'queue a PDF', params)
    return out as AttachmentResult
  }

  // ── Groups (transport only) ───────────────────────────────────────────────
  // One method per verb in `contracts/groups_bot_relay.py`: the contract's parameter names go out,
  // types.ts shapes come back, and nothing here decides what a room means. Teams sit on top.

  /** Every groups call may name a profile; it is sent only when the caller named one. */
  function withProfile(profile?: string): Record<string, unknown> {
    return profile ? { profile } : {}
  }

  function groupStrings(value: unknown): string[] {
    return Array.isArray(value) ? value.filter((item): item is string => typeof item === 'string') : []
  }

  function groupActorOf(value: unknown): GroupActor {
    const row = isRecord(value) ? value : {}
    return {
      kind: str(row.kind) ?? '',
      id: str(row.id) ?? '',
      profile: str(row.profile),
      displayName: str(row.display_name),
      connectionId: str(row.connection_id),
    }
  }

  function groupEventOf(value: unknown): GroupEvent {
    const row = isRecord(value) ? value : {}
    return {
      roomId: str(row.room_id) ?? '',
      seq: num(row.seq) ?? 0,
      eventId: str(row.event_id) ?? '',
      kind: str(row.kind) ?? '',
      actor: groupActorOf(row.actor),
      payload: isRecord(row.payload) ? row.payload : {},
      createdAt: num(row.created_at) ?? 0,
      authorityEpoch: num(row.authority_epoch),
      idempotent: row.idempotent === true,
    }
  }

  function groupMemberOf(value: unknown): GroupMember {
    const row = isRecord(value) ? value : {}
    return {
      memberId: str(row.member_id),
      profile: str(row.profile),
      handle: str(row.handle),
      displayName: str(row.display_name),
      target: isRecord(row.target) ? row.target : undefined,
    }
  }

  /**
   * A roster on the wire. `hosted_room_discussion._validate_member` accepts exactly these keys and
   * refuses unknown ones, so a caller's camelCase cannot be passed through as it stands.
   */
  function wireMembers(members: GroupMemberInput[]): Record<string, unknown>[] {
    return members.map((member) => {
      // Only what the caller set: an absent key must stay absent, or the validator sees a null.
      const wire: Record<string, unknown> = {}
      if (member.memberId !== undefined) wire.member_id = member.memberId
      if (member.profile !== undefined) wire.profile = member.profile
      if (member.handle !== undefined) wire.handle = member.handle
      if (member.displayName !== undefined) wire.display_name = member.displayName
      if (member.target !== undefined) wire.target = member.target
      return wire
    })
  }

  function groupRoomOf(value: unknown): GroupRoom {
    const row = isRecord(value) ? value : {}
    const members = Array.isArray(row.members) ? row.members : []
    return {
      roomId: str(row.room_id) ?? '',
      name: str(row.name) ?? '',
      members: members.filter(isRecord).map(groupMemberOf),
      authorityGatewayId: str(row.authority_gateway_id) ?? '',
      authorityEpoch: num(row.authority_epoch) ?? 0,
      revision: num(row.revision) ?? 0,
      createdAt: num(row.created_at) ?? 0,
      updatedAt: num(row.updated_at) ?? 0,
      disbandedAt: num(row.disbanded_at),
      latestSeq: num(row.latest_seq),
      profile: str(row.profile),
      adopted: row.adopted === true,
      idempotent: row.idempotent === true,
      event: row.event === undefined ? undefined : groupEventOf(row.event),
      claimEvent: row.claim_event === undefined ? undefined : groupEventOf(row.claim_event),
      authorityClaim: row.authority_claim === undefined ? undefined : groupEventOf(row.authority_claim),
    }
  }

  function groupContextOf(value: unknown): GroupContext {
    const row = isRecord(value) ? value : {}
    // Routing modes arrived after the first rooms existed, so an unknown word is left off rather
    // than guessed at.
    const routing = str(row.routing)
    return {
      purpose: str(row.purpose) ?? '',
      notes: str(row.notes) ?? '',
      routing: routing === 'everyone' || routing === 'lead' || routing === 'auto' ? routing : undefined,
      leadMemberId: str(row.lead_member_id),
    }
  }

  function groupDriverOf(row: unknown): GroupDriverStatus | undefined {
    if (!isRecord(row)) return undefined
    const list = (value: unknown): Record<string, unknown>[] => (Array.isArray(value) ? value.filter(isRecord) : [])
    const counts: Record<string, number> = {}
    if (isRecord(row.counts)) {
      for (const [key, count] of Object.entries(row.counts)) {
        const figured = num(count)
        if (figured !== undefined) counts[key] = figured
      }
    }
    return {
      running: row.running === true,
      working: row.working === true,
      blocked: row.blocked === true,
      counts,
      pendingActions: list(row.pending_actions),
      memberActivity: list(row.member_activity).map((item) => ({
        memberId: str(item.member_id) ?? '',
        status: str(item.status) ?? '',
        threadId: str(item.thread_id),
        roundIndex: num(item.round_index),
        startedAt: num(item.started_at),
        tool: str(item.tool),
        progressAt: num(item.progress_at),
      })),
      lastError: typeof row.last_error === 'string' ? row.last_error : undefined,
      maxRounds: num(row.max_rounds),
      maxContinues: num(row.max_continues),
      routingModes: groupStrings(row.routing_modes),
      peerRoutes: list(row.peer_routes).map((item) => ({
        roomId: str(item.room_id) ?? '',
        memberId: str(item.member_id) ?? '',
        status: str(item.status) ?? '',
      })),
    }
  }

  /**
   * The room inside a `{room, event?}` answer, with anything that sat beside it carried onto the
   * room: `create`, `rename` and roster edits all wrap the room they wrote that way.
   */
  function roomOfAnswer(out: unknown): GroupRoom {
    const beside = isRecord(out) ? out : {}
    const room = groupRoomOf(beside.room)
    if (!room.event && beside.event !== undefined) room.event = groupEventOf(beside.event)
    if (!room.claimEvent && beside.claim_event !== undefined) room.claimEvent = groupEventOf(beside.claim_event)
    return room
  }

  function groupListOf(out: unknown): GroupList {
    const row = isRecord(out) ? out : {}
    const rooms = Array.isArray(row.rooms) ? row.rooms : []
    return {
      rooms: rooms.filter(isRecord).map(groupRoomOf),
      nextOffset: num(row.next_offset) ?? null,
      unreadProfiles: row.unread_profiles === undefined ? undefined : groupStrings(row.unread_profiles),
    }
  }

  const groups: GroupsApi = {
    async capabilities(profile?: string): Promise<GroupCapabilities> {
      const out = await surfaceCall('groups.capabilities', 'describe its group chats', withProfile(profile))
      const row = isRecord(out) ? out : {}
      const link = isRecord(row.room_link) ? row.room_link : undefined
      return {
        protocolVersion: num(row.protocol_version) ?? 1,
        driver: row.driver === true,
        persistentProcess: row.persistent_process === true,
        authorityGatewayId: str(row.authority_gateway_id) ?? '',
        roomLink: link
          ? {
              enabled: link.enabled === true,
              profile: str(link.profile),
              reason: str(link.reason),
              catalog: isRecord(link.catalog) ? link.catalog : undefined,
              endpoint: isRecord(link.endpoint) ? link.endpoint : undefined,
            }
          : undefined,
        features: groupStrings(row.features),
        methods: groupStrings(row.methods),
        maxLogLimit: num(row.max_log_limit) ?? 0,
        seatableProfiles: row.seatable_profiles === undefined ? undefined : groupStrings(row.seatable_profiles),
      }
    },

    async list(options: GroupListOptions = {}): Promise<GroupList> {
      const params = { ...withProfile(options.profile), ...groupWindowOf(options) }
      return groupListOf(await surfaceCall('groups.list', 'list its group chats', params))
    },

    async listAll(options: GroupListOptions = {}): Promise<GroupList> {
      // Every profile this gateway serves, for the picker that has no profile chosen yet.
      const params = { ...withProfile(options.profile), ...groupWindowOf(options) }
      return groupListOf(await surfaceCall('groups.list_all', 'list every profile group chats', params))
    },

    async create(input): Promise<GroupRoom> {
      const params: Record<string, unknown> = {
        room_id: input.roomId,
        name: input.name,
        members: wireMembers(input.members),
        ...withProfile(input.profile),
      }
      // `create` answers the room it made, wrapped in `room`, with the claim it took beside it.
      return roomOfAnswer(await surfaceCall('groups.create', 'create a group chat', params))
    },

    async state(roomId: string, options: { profile?: string; includeDisbanded?: boolean } = {}): Promise<GroupState> {
      const params: Record<string, unknown> = { room_id: roomId, ...withProfile(options.profile) }
      if (options.includeDisbanded === true) params.include_disbanded = true
      const out = await surfaceCall('groups.state', 'read a group chat', params)
      const row = isRecord(out) ? out : {}
      return {
        room: groupRoomOf(row.room),
        driverStatus: groupDriverOf(row.driver_status),
        context: row.context === undefined ? undefined : groupContextOf(row.context),
        changeEvents: row.change_events === undefined ? undefined : row.change_events === true,
      }
    },

    async send(roomId: string, payload: Record<string, unknown>, options: { profile?: string; eventId?: string } = {}) {
      const params: Record<string, unknown> = { room_id: roomId, payload, ...withProfile(options.profile) }
      if (options.eventId) params.event_id = options.eventId
      const out = await surfaceCall('groups.send', 'post to a group chat', params)
      const row = isRecord(out) ? out : {}
      return {
        event: groupEventOf(row.event),
        clientEventId: str(row.client_event_id),
        accepted: row.accepted === true,
        driverStarted: row.driver_started === true,
      }
    },

    async rename(roomId: string, name: string, options): Promise<GroupRoom> {
      const params: Record<string, unknown> = {
        room_id: roomId,
        name,
        event_id: options.eventId,
        ...withProfile(options.profile),
      }
      return roomOfAnswer(await surfaceCall('groups.rename', 'rename a group chat', params))
    },

    async membersUpdate(roomId, input): Promise<GroupRoom> {
      const params: Record<string, unknown> = {
        room_id: roomId,
        event_id: input.eventId,
        expected_revision: input.expectedRevision,
        members: wireMembers(input.members),
        ...withProfile(input.profile),
      }
      return roomOfAnswer(await surfaceCall('groups.members.update', 'change a group chat roster', params))
    },

    async context(roomId, input) {
      const params: Record<string, unknown> = {
        room_id: roomId,
        event_id: input.eventId,
        purpose: input.purpose,
        notes: input.notes,
        ...withProfile(input.profile),
      }
      if (input.routing) params.routing = input.routing
      if (input.leadMemberId) params.lead_member_id = input.leadMemberId
      const out = await surfaceCall('groups.context', 'set a group chat context', params)
      const row = isRecord(out) ? out : {}
      return { context: groupContextOf(row.context), event: groupEventOf(row.event) }
    },

    async log(roomId, options = {}): Promise<GroupLog> {
      const params: Record<string, unknown> = { room_id: roomId, ...withProfile(options.profile) }
      if (typeof options.sinceSeq === 'number') params.since_seq = options.sinceSeq
      if (typeof options.limit === 'number') params.limit = options.limit
      if (options.includeDisbanded === true) params.include_disbanded = true
      const out = await surfaceCall('groups.log', 'read a group chat log', params)
      const row = isRecord(out) ? out : {}
      const events = Array.isArray(row.events) ? row.events : []
      const authority = isRecord(row.authority) ? row.authority : undefined
      return {
        events: events.filter(isRecord).map(groupEventOf),
        cursor: num(row.cursor) ?? 0,
        latestSeq: num(row.latest_seq) ?? 0,
        hasMore: row.has_more === true,
        authority: authority
          ? { gatewayId: str(authority.gateway_id) ?? '', epoch: num(authority.epoch) ?? 0 }
          : undefined,
      }
    },

    async disband(roomId: string, options: { profile?: string; cancelId?: string } = {}): Promise<GroupTombstone> {
      const params: Record<string, unknown> = { room_id: roomId, ...withProfile(options.profile) }
      if (options.cancelId) params.cancel_id = options.cancelId
      const out = await surfaceCall('groups.disband', 'disband a group chat', params)
      const row = isRecord(out) ? out : {}
      const tombstone = isRecord(row.tombstone) ? row.tombstone : {}
      return {
        roomId: str(tombstone.room_id) ?? roomId,
        disbandedAt: num(tombstone.disbanded_at) ?? 0,
        idempotent: tombstone.idempotent === true,
        historyExpired: tombstone.history_expired === undefined ? undefined : tombstone.history_expired === true,
        event: tombstone.event === undefined ? undefined : groupEventOf(tombstone.event),
      }
    },

    async stop(roomId: string, options: { profile?: string; cancelId?: string } = {}): Promise<{ cancelled: number }> {
      const params: Record<string, unknown> = { room_id: roomId, ...withProfile(options.profile) }
      if (options.cancelId) params.cancel_id = options.cancelId
      const out = await surfaceCall('groups.stop', 'stop a group chat turn', params)
      return { cancelled: isRecord(out) ? (num(out.cancelled) ?? 0) : 0 }
    },

    async continue(roomId: string, discussionEventId: string, options: { profile?: string } = {}) {
      const params: Record<string, unknown> = {
        room_id: roomId,
        discussion_event_id: discussionEventId,
        ...withProfile(options.profile),
      }
      const out = await surfaceCall('groups.continue', 'continue a group discussion', params)
      const row = isRecord(out) ? out : {}
      return { continued: row.continued === true, event: groupEventOf(row.event) }
    },

    async approve(roomId, input) {
      const params: Record<string, unknown> = {
        room_id: roomId,
        member_id: input.memberId,
        task_id: input.taskId,
        execution_generation: input.executionGeneration,
        choice: input.choice,
        request_id: input.requestId,
        ...withProfile(input.profile),
      }
      const out = await surfaceCall('groups.approve', 'answer a group chat approval', params)
      const row = isRecord(out) ? out : {}
      return { approved: row.approved === true, result: isRecord(row.result) ? row.result : {} }
    },
  }

  function groupWindowOf(options: GroupListOptions): Record<string, unknown> {
    const params: Record<string, unknown> = {}
    if (options.includeDisbanded === true) params.include_disbanded = true
    if (typeof options.limit === 'number') params.limit = options.limit
    if (typeof options.offset === 'number') params.offset = options.offset
    return params
  }

  function close(): void {
    if (closed) return
    closed = true
    clearTimeout(redialTimer)
    clearInterval(pingTimer)
    // The minter is a child process of ours; leaving it behind would keep a ticket issuer running.
    options.minter?.close()
    rejectAll(new Error('Closed'))
    const ws = socket
    socket = undefined
    open = false
    try {
      ws?.close()
    } catch {
      // Already gone.
    }
    setState('closed')
    eventHandlers.clear()
    statusHandlers.clear()
    approvalFences.clear()
    legacyRequests.clear()
    usageFrames.clear()
  }

  await dial()

  return {
    connection,
    agents,
    chats,
    chatPage,
    newChat,
    submit,
    interrupt,
    answer,
    pendingApprovals,
    history,
    sessionInfo,
    stats,
    contextBreakdown,
    spend,
    analyticsModels,
    lastUsage,
    searchSessions,
    mutateSession,
    inbox,
    inboxRead,
    commands,
    commandCatalog,
    dispatchCommand,
    eventsSince,
    readDataUrl,
    exportSession,
    attachImage,
    attachFile,
    attachPdf,
    attachMedia,
    rpc,
    rest,
    groups,
    on(handler: (event: HermesEvent) => void): Unsubscribe {
      eventHandlers.add(handler)
      return () => {
        eventHandlers.delete(handler)
      }
    },
    onStatus(handler: (next: ConnState) => void): Unsubscribe {
      statusHandlers.add(handler)
      return () => {
        statusHandlers.delete(handler)
      }
    },
    close,
  }
}

// ── Small readers, so a shape surprise becomes undefined rather than a throw ─

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null
}

function str(value: unknown): string | undefined {
  return typeof value === 'string' ? value : undefined
}

function num(value: unknown): number | undefined {
  return typeof value === 'number' && Number.isFinite(value) ? value : undefined
}

/**
 * One `session.usage` frame, read where Hermes puts its counters. The payload repeats them under
 * `usage` in the status bar's names (`input`, `output`, `context_used`), so either will do.
 */
function usageOf(payload: Record<string, unknown>): SessionUsage | null {
  const sessionId = str(payload.session_id)
  if (!sessionId) return null
  const counts = isRecord(payload.usage) ? payload.usage : {}
  const pick = (top: string, nested: string): number | undefined => num(payload[top]) ?? num(counts[nested])
  return {
    sessionId,
    model: str(payload.model) ?? str(counts.model),
    provider: str(payload.provider),
    inputTokens: pick('input_tokens', 'input') ?? 0,
    outputTokens: pick('output_tokens', 'output') ?? 0,
    cacheReadTokens: pick('cache_read_tokens', 'cache_read') ?? 0,
    cacheWriteTokens: pick('cache_write_tokens', 'cache_write') ?? 0,
    reasoningTokens: pick('reasoning_tokens', 'reasoning') ?? 0,
    totalTokens: pick('total_tokens', 'total') ?? 0,
    apiCalls: pick('api_calls', 'calls') ?? 0,
    contextUsed: pick('context_tokens', 'context_used'),
    contextMax: pick('context_length', 'context_max'),
    raw: payload,
  }
}

/**
 * Dollars per million tokens, measured from one per-model spend row: what Hermes says the tokens
 * cost, over the tokens it counted. Cache reads are billed at their own rate, so this is the blend
 * that spend actually got, not any provider's list price. Null when either side is missing, which
 * includes a row with no tokens.
 */
export function effectivePricePerMtok(row: ModelSpendRow): number | null {
  const tokens = row.inputTokens + row.outputTokens + row.cacheReadTokens
  if (!(tokens > 0) || !(row.costUsd > 0)) return null
  return (row.costUsd / tokens) * 1_000_000
}

function choicesOf(value: unknown): ApprovalChoice[] {
  if (!Array.isArray(value)) return []
  const out: ApprovalChoice[] = []
  for (const item of value) {
    if (typeof item === 'string') {
      out.push({ id: item, label: item })
    } else if (isRecord(item) && typeof item.id === 'string') {
      out.push({
        id: item.id,
        label: typeof item.label === 'string' ? item.label : item.id,
        ...(typeof item.kind === 'string' ? { kind: item.kind } : {}),
      })
    }
  }
  return out
}

/**
 * The slash commands Hermes has always answered, from `acp_adapter/gateway_session_meta.py`.
 * They are shown when the gateway has no `commands.catalog` to ask, so the composer is never bare.
 */
const BUILT_IN_COMMANDS: Command[] = [
  { name: 'help', description: 'List available commands' },
  { name: 'model', description: 'Show current model and provider, or switch models', hint: 'model name to switch to' },
  { name: 'tools', description: 'List available tools' },
  { name: 'context', description: 'Show conversation context usage' },
  { name: 'reset', description: 'Clear conversation history' },
  { name: 'compress', description: 'Compress conversation context' },
  { name: 'steer', description: 'Inject guidance into the currently running agent turn', hint: 'guidance for the active turn' },
  { name: 'queue', description: 'Queue a prompt to run after the current turn finishes', hint: 'prompt to run next' },
  { name: 'usage', description: 'Show token usage and rate limits' },
  { name: 'status', description: 'Show session, model, token, and context info' },
  { name: 'version', description: 'Show Hermes version' },
  { name: 'title', description: 'Show or set the session title', hint: 'new title' },
  { name: 'undo', description: 'Remove the last N user turns and their replies', hint: 'number of turns' },
  { name: 'retry', description: 'Resend the last user message' },
]

/** Mutations the gateway fences on the execution generation, not just the stored revision. */
const GENERATION_OPERATIONS = new Set<SessionOperation>(['delete', 'reset', 'rewind', 'branch', 'compress'])

/** The extension hint for an attachment: the name's own, else the type's subtype. */
function extOf(mime?: string, filename?: string): string | undefined {
  if (filename && filename.includes('.')) {
    const named = filename.slice(filename.lastIndexOf('.') + 1).toLowerCase()
    if (named) return named
  }
  const subtype = mime?.split(';')[0]?.split('/')[1]?.split('+')[0]
  return subtype ? subtype.toLowerCase() : undefined
}
