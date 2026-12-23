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
  HermesApi,
  HermesEvent,
  Inbox,
  InboxItem,
  PdfAttachment,
  SessionOperation,
  SessionSearchRow,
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

      ws.addEventListener('close', () => {
        if (!settled) {
          settled = true
          clearTimeout(timer)
          reject(new ConnectError('unreachable', `Hermes closed the socket at ${origin} before it opened.`))
          return
        }
        lost(ws)
      })
    })
  }

  function lost(ws: WebSocket): void {
    if (socket !== ws || closed) return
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
    rejectAll(new ConnectError('unreachable', 'The Hermes connection was lost.'))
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
      if (socket !== ws || !open) throw new ConnectError('unreachable', 'The Hermes connection was lost.')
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
    searchSessions,
    mutateSession,
    inbox,
    inboxRead,
    commands,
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
