// An in-process Hermes for the tests: the unauthenticated `/api/status`, the three sign-in paths,
// and one `/api/ws` speaking JSON-RPC 2.0 with the same envelope the real gateway uses.
//
// Node has no WebSocket server, so this carries just enough of RFC 6455 for single-frame JSON text:
// the handshake, masked client frames, and a close/ping reply. Nothing here is imported by `src/`.

import { createHash, randomUUID } from 'node:crypto'
import { createServer, type IncomingMessage, type Server } from 'node:http'
import type { Socket } from 'node:net'

const GUID = '258EAFA5-E914-47DA-95CA-C5AB0DC85B11'
const WS_PATH = '/api/ws'

export type FakeOptions = {
  version?: string
  /** Gated when true; ignored when `token` or `username` decide the mode. */
  authRequired?: boolean
  authProviders?: string[]
  /** Token mode: the only session token REST and the socket accept. */
  token?: string
  /** Password mode: the only credentials `/api/auth/password-login` accepts. */
  username?: string
  password?: string
  /** Accept any ticket subprotocol. Set for local mode, where tickets come from `attach`. */
  ticketAuth?: boolean
  profiles?: Record<string, unknown>[]
  sessions?: Record<string, unknown>[]
  approvals?: Record<string, unknown>[]
  /** Rows `inbox.list` answers with. */
  inbox?: Record<string, unknown>[]
  /** Rows `/api/analytics/models` answers with, in the route's own snake_case shape. */
  modelSpend?: Record<string, unknown>[]
  /** Rooms `groups.list` answers with, in the gateway's snake_case shape. */
  groups?: Record<string, unknown>[]
  /** A room's log, by room id, exactly as `groups.log` should answer it. */
  groupEvents?: Record<string, Record<string, unknown>[]>
  /** Per-room driver status by room id; `null` is a room whose gateway reports no driver. */
  groupDrivers?: Record<string, Record<string, unknown> | null>
  /** What `runtime.describe` advertises. Empty by default: the pre-1.0.8 shape. */
  capabilities?: string[]
  /** Methods this fake pretends not to have, as an older gateway would. */
  unknownMethods?: string[]
  /** Canned REST answers, consumed in order by the first matching path prefix. */
  faults?: FakeFault[]
  /** How many `session.mutate` calls answer a lost race, whatever the revision says. */
  mutateConflicts?: number
  /** Return a result to answer a call; return undefined to fall through to the built-ins. */
  handle?: (method: string, params: Record<string, unknown>) => unknown
}

/** One scripted REST answer; `path` matches exactly or as a prefix. */
export type FakeFault = { path: string; status: number; body?: unknown }

export type FakeCall = { method: string; params: Record<string, unknown> }
export type FakeRequest = {
  method: string
  path: string
  /** The query string, with its leading `?`, when the request carried one. */
  search: string
  headers: Record<string, string | string[] | undefined>
}

export type FakeGateway = {
  url: string
  /** Every JSON-RPC call received, in order. */
  calls: FakeCall[]
  /** Every HTTP request received, including upgrades and unauthenticated probes. */
  requests: FakeRequest[]
  sockets: () => number
  /** Single-use ws-tickets minted through `/api/auth/ws-ticket`. */
  tickets: () => number
  logins: () => number
  /** Broadcast an event to every open socket; returns how many were written to. */
  emit: (type: string, payload?: Record<string, unknown>, sessionId?: string) => number
  /** Send one raw frame to every socket, for malformed and unexpected frames. */
  sendRaw: (text: string) => void
  /** Drop sockets without a closing handshake, as a crashed gateway would. */
  dropSockets: () => void
  close: () => Promise<void>
}

type Ticket = { expiresAt: number; used: boolean }

export async function startFakeGateway(options: FakeOptions = {}): Promise<FakeGateway> {
  const version = options.version ?? '1.0.8'
  const token = options.token
  const passwordMode = options.username !== undefined && options.password !== undefined
  const mode = token !== undefined ? 'token' : passwordMode ? 'password' : 'open'
  const gated = options.authRequired ?? mode !== 'open'
  const providers =
    options.authProviders ?? (mode === 'token' ? ['session-token'] : mode === 'password' ? ['password'] : [])
  const ticketAuth = options.ticketAuth === true
  const capabilities = options.capabilities ?? []
  const unknownMethods = options.unknownMethods ?? []
  const faults = [...(options.faults ?? [])]
  let mutateConflicts = options.mutateConflicts ?? 0

  const calls: FakeCall[] = []
  const requests: FakeRequest[] = []
  const sockets = new Set<Socket>()
  const tickets = new Map<string, Ticket>()
  const accessTokens = new Set<string>()
  const refreshTokens = new Set<string>()
  const sessions = (options.sessions ?? []).map((row) => ({ ...row }))
  let loginCount = 0
  let ticketCount = 0
  let nextSession = 1

  const profiles = options.profiles ?? [
    { name: 'default', path: '/tmp/hermes/default', is_default: true, model: 'hermes-4', provider: 'nous' },
    { name: 'work', path: '/tmp/hermes/work', is_default: false, model: 'hermes-4', provider: 'nous' },
  ]

  // Two spend rows, one of them with no tokens at all: a measured rate cannot come from zero.
  const modelSpend = options.modelSpend ?? [
    {
      model: 'hermes-4',
      provider: 'nous',
      input_tokens: 7_523_432,
      output_tokens: 1_989_124,
      cache_read_tokens: 242_028_160,
      reasoning_tokens: 0,
      estimated_cost: 4.15,
      actual_cost: 0,
      sessions: 12,
      api_calls: 640,
      tool_calls: 51,
      capabilities: { fast: true },
      last_used_at: 1_766_000_000,
    },
    {
      model: 'unpriced-model',
      provider: 'acme',
      input_tokens: 0,
      output_tokens: 0,
      cache_read_tokens: 0,
      reasoning_tokens: 0,
      estimated_cost: 0,
      actual_cost: 0,
      sessions: 0,
      api_calls: 0,
    },
  ]

  const rooms = (options.groups ?? [
    {
      room_id: 'room-1',
      name: 'Release room',
      members: [{ member_id: 'm1', profile: 'default', display_name: 'Ada' }],
      authority_gateway_id: 'gw-1',
      authority_epoch: 1,
      revision: 1,
      created_at: 1_766_000_000,
      updated_at: 1_766_000_100,
      latest_seq: 2,
      idempotent: false,
    },
  ]).map((room) => ({ ...room }))

  /** The driver's live status. Every room reports this one unless a test scripted its own. */
  const defaultDriver: Record<string, unknown> = {
    running: true,
    working: true,
    blocked: false,
    counts: { member_turns: 4, approved: 1 },
    pending_actions: [
      {
        kind: 'approval',
        member_id: 'm1',
        task_id: 'task-1',
        request_id: 'req-1',
        execution_generation: 2,
        approval: { command: 'npm test', description: 'Run the suite' },
      },
    ],
    member_activity: [{ member_id: 'm1', status: 'running', round_index: 2, tool: 'search' }],
    last_error: null,
    max_rounds: 8,
    routing_modes: ['everyone', 'lead', 'auto'],
    peer_routes: [{ room_id: 'room-1', member_id: 'm1', status: 'connected' }],
  }

  const server = createServer(async (req, res) => {
    const url = new URL(req.url ?? '/', 'http://fake')
    const path = url.pathname
    requests.push({ method: req.method ?? 'GET', path, search: url.search, headers: req.headers })
    const send = (status: number, body?: unknown, headers: Record<string, string | string[]> = {}) => {
      res.writeHead(status, { 'content-type': 'application/json', ...headers })
      res.end(body === undefined ? undefined : JSON.stringify(body))
    }

    if (path === '/api/status' && req.method === 'GET') {
      send(200, {
        version,
        auth_required: gated,
        auth_providers: providers,
        gateway_running: true,
        components: [
          { name: 'gateway', ok: true },
          { name: 'store', ok: true },
        ],
      })
      return
    }

    if (path === '/api/auth/providers' && req.method === 'GET') {
      send(200, {
        providers: mode === 'password' ? [{ name: 'basic', supports_password: true }] : [{ name: 'session-token', supports_password: false }],
      })
      return
    }

    if (passwordMode && (path === '/api/auth/password-login' || path === '/auth/password-login') && req.method === 'POST') {
      const body = (await bodyOf(req)) as { username?: unknown; password?: unknown } | null
      if (body?.username !== options.username || body?.password !== options.password) {
        send(401, { error: 'bad credentials' })
        return
      }
      loginCount += 1
      const access = `at-${randomUUID()}`
      const refresh = `rt-${randomUUID()}`
      accessTokens.add(access)
      refreshTokens.add(refresh)
      send(
        200,
        { ok: true },
        {
          'set-cookie': [
            `__Host-hermes_session_at=${access}; Path=/; HttpOnly; Max-Age=900; SameSite=Lax`,
            `__Host-hermes_session_rt=${refresh}; Path=/; HttpOnly; Max-Age=86400; SameSite=Lax`,
          ],
        },
      )
      return
    }

    if (passwordMode && path === '/api/auth/native/refresh' && req.method === 'POST') {
      const body = (await bodyOf(req)) as { refresh_token?: unknown } | null
      const provided = typeof body?.refresh_token === 'string' ? body.refresh_token : ''
      if (!refreshTokens.has(provided)) {
        send(401, { error: 'expired' })
        return
      }
      refreshTokens.delete(provided)
      const access = `at-${randomUUID()}`
      const refresh = `rt-${randomUUID()}`
      accessTokens.add(access)
      refreshTokens.add(refresh)
      send(200, { access_token: access, refresh_token: refresh, expires_at: Math.floor(Date.now() / 1000) + 900 })
      return
    }

    if (passwordMode && path === '/api/auth/ws-ticket') {
      const auth = req.headers.authorization
      const access = typeof auth === 'string' && auth.startsWith('Bearer ') ? auth.slice(7) : ''
      if (!accessTokens.has(access)) {
        send(401, { error: 'unauthorized' })
        return
      }
      ticketCount += 1
      const ticket = `it-${randomUUID()}`
      tickets.set(ticket, { expiresAt: Date.now() + 30_000, used: false })
      send(200, { ticket })
      return
    }

    if (path.startsWith('/api/')) {
      if (!restAuthorized(req)) {
        send(401, { error: 'unauthorized' })
        return
      }
      // A scripted answer stands in for the refusals a real gateway gives: 403 scope boundaries,
      // an expired token, a 409 race. One entry per matching request.
      const scripted = faults.findIndex((entry) => path === entry.path || path.startsWith(`${entry.path}/`))
      if (scripted >= 0) {
        const [fault] = faults.splice(scripted, 1)
        send(fault.status, fault.body ?? {})
        return
      }
      if (path === '/api/health' && req.method === 'GET') {
        send(200, { ok: true, version })
        return
      }
      if (path === '/api/sessions/search' && req.method === 'GET') {
        const q = (url.searchParams.get('q') ?? '').toLowerCase()
        const limit = Number(url.searchParams.get('limit') ?? '20')
        const results = sessions
          .filter((row) => String(row.title ?? '').toLowerCase().includes(q))
          .slice(0, Number.isFinite(limit) ? limit : 20)
          .map((row) => ({
            session_id: row.id,
            title: row.title ?? '',
            snippet: `${String(row.title ?? '')} …`,
            role: 'user',
            source: row.source ?? 'local',
            model: row.model ?? 'hermes-4',
            profile: row.profile ?? 'default',
            started_at: row.started_at ?? 0,
            last_active: row.last_active ?? row.started_at ?? 0,
            message_count: row.message_count ?? 0,
            archived: row.archived === true,
          }))
        send(200, { results })
        return
      }
      if (path.startsWith('/api/sessions/') && req.method === 'GET') {
        const id = decodeURIComponent(path.slice('/api/sessions/'.length))
        const row = sessions.find((candidate) => candidate.id === id)
        if (!row) {
          send(404, { detail: 'no such session' })
          return
        }
        send(200, { ...row, id, runtime_revision: row.runtime_revision ?? 1, runtime_generation: row.runtime_generation ?? 1 })
        return
      }
      if (path === '/api/analytics/usage' && req.method === 'GET') {
        send(200, { days: Number(url.searchParams.get('days') ?? '7'), daily: [], by_model: { 'hermes-4': { tokens: 12 } } })
        return
      }
      if (path === '/api/analytics/models' && req.method === 'GET') {
        // The per-model route as the live dashboard answers it: rows of tokens and cost.
        send(200, { days: Number(url.searchParams.get('days') ?? '7'), models: modelSpend, totals: {} })
        return
      }
      if (path === '/api/fs/read-data-url' && req.method === 'GET') {
        const wanted = url.searchParams.get('path') ?? ''
        send(200, { dataUrl: `data:application/octet-stream;base64,${Buffer.from(wanted).toString('base64')}` })
        return
      }
      send(404, { error: 'not found' })
      return
    }

    send(404, { error: 'not found' })
  })

  server.on('upgrade', (req, socket, head) => {
    const url = new URL(req.url ?? '/', 'http://fake')
    const offered = String(req.headers['sec-websocket-protocol'] ?? '')
      .split(',')
      .map((part) => part.trim())
      .filter(Boolean)
    requests.push({ method: 'UPGRADE', path: url.pathname, search: url.search, headers: req.headers })

    // The real socket refuses a dial that carries no subprotocol, even with a valid ticket.
    const refusal = upgradeRefusal(url, offered, req, socket, head)
    if (refusal !== null) {
      socket.write(`HTTP/1.1 ${refusal} ${refusal === 401 ? 'Unauthorized' : 'Bad Request'}\r\nConnection: close\r\n\r\n`)
      socket.destroy()
      return
    }

    const accept = createHash('sha1').update(`${req.headers['sec-websocket-key']}${GUID}`).digest('base64')
    socket.write(
      [
        'HTTP/1.1 101 Switching Protocols',
        'Upgrade: websocket',
        'Connection: Upgrade',
        `Sec-WebSocket-Accept: ${accept}`,
        'Sec-WebSocket-Protocol: hermes-gateway-v1',
        '',
        '',
      ].join('\r\n'),
    )

    sockets.add(socket)
    let buffer = Buffer.alloc(0)
    socket.on('data', (chunk: Buffer) => {
      buffer = Buffer.concat([buffer, chunk])
      const read = readFrames(buffer)
      buffer = read.rest
      for (const frame of read.frames) {
        if (frame.opcode === 0x8) {
          socket.write(encodeFrame('', 0x8))
          socket.destroy()
          sockets.delete(socket)
          return
        }
        if (frame.opcode === 0x9) {
          socket.write(encodeFrame(frame.text, 0xa))
          continue
        }
        if (frame.opcode === 0x1) answerFrame(socket, frame.text)
      }
    })
    socket.on('close', () => sockets.delete(socket))
    socket.on('error', () => sockets.delete(socket))

    // The real gateway opens every connection with this frame.
    writeSocket(socket, {
      jsonrpc: '2.0',
      method: 'event',
      params: { type: 'gateway.ready', payload: { session_authority: true, replay_epoch: 'fake-epoch' } },
    })
  })

  function upgradeRefusal(
    url: URL,
    offered: string[],
    req: IncomingMessage,
    socket: Socket,
    _head: Buffer,
  ): number | null {
    if (url.pathname !== WS_PATH) return 404
    if (!req.headers['sec-websocket-key']) return 400
    if (!offered.includes('hermes-gateway-v1')) return 400
    if (mode === 'token' && url.searchParams.get('token') !== token) return 401
    if ((mode === 'password' || ticketAuth) && !url.searchParams.has('ticket')) return 401
    if (mode === 'password') {
      const presented = offered.find((part) => part.startsWith('hermes-gateway-ticket.'))?.slice('hermes-gateway-ticket.'.length)
      const ticket = presented ? tickets.get(presented) : undefined
      if (!ticket || ticket.used || ticket.expiresAt < Date.now()) return 401
      ticket.used = true
    }
    return null
  }

  function restAuthorized(req: IncomingMessage): boolean {
    if (mode === 'token') return req.headers['x-hermes-session-token'] === token
    if (mode === 'password') {
      const auth = req.headers.authorization
      const access = typeof auth === 'string' && auth.startsWith('Bearer ') ? auth.slice(7) : ''
      return accessTokens.has(access)
    }
    return true
  }

  /** One room event, shaped as the contracts declare it; `kind` names what the call wrote. */
  function groupEventOf(params: Record<string, unknown>, kind = 'message'): Record<string, unknown> {
    return {
      room_id: String(params.room_id ?? 'room-1'),
      seq: 3,
      event_id: String(params.event_id ?? 'evt-3'),
      kind,
      actor: { kind: 'member', id: 'm1', profile: 'default', display_name: 'Ada' },
      payload: params.payload && typeof params.payload === 'object' ? params.payload : { text: 'hello room' },
      created_at: 1_766_000_200,
      authority_epoch: 1,
      idempotent: false,
    }
  }

  /** The room a request names, or nothing: an unknown room is refused, not invented. */
  function roomOf(params: Record<string, unknown>): Record<string, unknown> | undefined {
    const id = typeof params.room_id === 'string' ? params.room_id : 'room-1'
    return rooms.find((room) => room.room_id === id)
  }

  /** One room's driver status: scripted per room, or the shared one. `null` means none at all. */
  function driverOf(roomId: string): Record<string, unknown> | undefined {
    const scripted = options.groupDrivers && roomId in options.groupDrivers ? options.groupDrivers[roomId] : undefined
    if (scripted === null) return undefined
    return scripted ?? { ...defaultDriver }
  }

  function noSuchRoom(socket: Socket, id: unknown, roomId: string): void {
    writeSocket(socket, {
      jsonrpc: '2.0',
      id,
      error: { code: 4001, message: `No room ${roomId}`, data: { reason: 'unknown_room' } },
    })
  }

  function answerFrame(socket: Socket, text: string): void {
    let frame: { id?: unknown; method?: unknown; params?: unknown } | null = null
    try {
      frame = JSON.parse(text) as typeof frame
    } catch {
      return
    }
    if (!frame || typeof frame.method !== 'string') return
    const method = frame.method
    const params = frame.params && typeof frame.params === 'object' ? (frame.params as Record<string, unknown>) : {}
    calls.push({ method, params })

    // An older gateway refuses a method it has never heard of; the client must survive that.
    if (unknownMethods.includes(method)) {
      writeSocket(socket, {
        jsonrpc: '2.0',
        id: frame.id,
        error: { code: -32601, message: `Method not found: ${method}` },
      })
      return
    }

    const custom = options.handle?.(method, params)
    if (custom !== undefined) {
      writeSocket(socket, { jsonrpc: '2.0', id: frame.id, result: custom })
      return
    }

    switch (method) {
      case 'profiles.list':
        writeSocket(socket, { jsonrpc: '2.0', id: frame.id, result: { profiles } })
        return
      case 'session.list': {
        // A parameter this gateway does not know is refused, not ignored — the real one answers 4001.
        if (!capabilities.includes('session-list-cursor-v1') && (params.scope !== undefined || params.cursor !== undefined)) {
          writeSocket(socket, {
            jsonrpc: '2.0',
            id: frame.id,
            error: { code: 4001, message: 'invalid params: unknown scope or cursor', data: { reason: 'unknown_parameter' } },
          })
          return
        }
        const limit = typeof params.limit === 'number' ? params.limit : undefined
        // Live is what this process holds now; stored is every session on disk.
        const rows = params.scope === 'live' ? sessions.filter((row) => row.live === true) : sessions
        const asked = typeof params.cursor === 'string' ? Number(params.cursor.replace(/^off:/, '')) : 0
        const start = Number.isFinite(asked) && asked > 0 ? asked : 0
        const page = limit === undefined ? rows.slice(start) : rows.slice(start, start + limit)
        const next = start + page.length
        writeSocket(socket, {
          jsonrpc: '2.0',
          id: frame.id,
          result: {
            sessions: page,
            ...(typeof params.scope === 'string' ? { scope: params.scope } : {}),
            ...(capabilities.includes('session-list-cursor-v1') && next < rows.length ? { next_cursor: `off:${next}` } : {}),
          },
        })
        return
      }
      case 'session.create': {
        const id = `s-${nextSession++}`
        const row = {
          id,
          title: typeof params.title === 'string' ? params.title : '',
          started_at: Math.floor(Date.now() / 1000),
          message_count: 0,
          source: typeof params.source === 'string' ? params.source : 'gui',
        }
        sessions.unshift(row)
        writeSocket(socket, {
          jsonrpc: '2.0',
          id: frame.id,
          result: {
            session_id: id,
            stored_session_id: id,
            message_count: 0,
            messages: [],
            info: { model: 'hermes-4', title: row.title, profile_name: params.profile ?? 'default' },
          },
        })
        return
      }
      case 'session.resume':
        writeSocket(socket, {
          jsonrpc: '2.0',
          id: frame.id,
          result: { session_id: params.session_id, message_count: 0, messages: [], info: {}, running: false },
        })
        return
      case 'prompt.submit':
        writeSocket(socket, {
          jsonrpc: '2.0',
          id: frame.id,
          result: { status: 'streaming', submission_id: params.submission_id ?? randomUUID() },
        })
        return
      case 'session.interrupt':
        writeSocket(socket, { jsonrpc: '2.0', id: frame.id, result: { status: 'interrupted' } })
        return
      case 'approval.pending':
        writeSocket(socket, { jsonrpc: '2.0', id: frame.id, result: { approvals: options.approvals ?? [] } })
        return
      case 'approval.respond':
        writeSocket(socket, { jsonrpc: '2.0', id: frame.id, result: { resolved: 1 } })
        return
      case 'session.history': {
        // A stored session keeps its messages on the row; live ones have none yet.
        const id = typeof params.session_id === 'string' ? params.session_id : ''
        const row = sessions.find((candidate) => candidate.id === id)
        const messages = Array.isArray(row?.messages) ? row.messages : []
        writeSocket(socket, { jsonrpc: '2.0', id: frame.id, result: { count: messages.length, messages } })
        return
      }
      case 'runtime.describe':
        writeSocket(socket, { jsonrpc: '2.0', id: frame.id, result: { version, protocol: 1, capabilities } })
        return
      case 'client.capabilities':
        writeSocket(socket, { jsonrpc: '2.0', id: frame.id, result: { server_requests: ['clarify'], canonical_clarify_batch: true } })
        return
      case 'session.info':
        writeSocket(socket, {
          jsonrpc: '2.0',
          id: frame.id,
          result: {
            session_id: params.session_id,
            model: 'hermes-4',
            tools: { builtin: ['read_file', 'write_file'] },
            skills: { builtin: ['hermes-agent'] },
            mcp_servers: [],
            approval_mode: 'ask',
            context_length: 200_000,
            cwd: '/tmp/hermes',
            yolo: false,
            version,
          },
        })
        return
      case 'session.stats':
        writeSocket(socket, {
          jsonrpc: '2.0',
          id: frame.id,
          result: {
            input_tokens: 1_200,
            output_tokens: 340,
            total_tokens: 1_540,
            reasoning_tokens: 0,
            api_calls: 3,
            context_tokens: 1_540,
            context_length: 200_000,
            compression_count: 0,
          },
        })
        return
      case 'session.context_breakdown':
        writeSocket(socket, {
          jsonrpc: '2.0',
          id: frame.id,
          result: {
            categories: [
              { id: 'system', label: 'System', tokens: 900, color: '#888' },
              { id: 'messages', label: 'Messages', tokens: 640, color: '#48f' },
            ],
            context_used: 1_540,
            context_max: 200_000,
            context_percent: 0.77,
            estimated_total: 1_540,
            model: 'hermes-4',
            context_source: 'reported',
          },
        })
        return
      case 'session.export':
        writeSocket(socket, {
          jsonrpc: '2.0',
          id: frame.id,
          result: { format: params.format ?? 'md', filename: 'chat.md', content: '# Chat\n' },
        })
        return
      case 'session.events.since':
        writeSocket(socket, {
          jsonrpc: '2.0',
          id: frame.id,
          result: { events: [], latest_seq: 0, truncated: false, count: 0, epoch: 'fake-epoch', open_requests: [] },
        })
        return
      case 'session.mutate': {
        const id = typeof params.session_id === 'string' ? params.session_id : ''
        const row = sessions.find((candidate) => candidate.id === id)
        if (!row) {
          writeSocket(socket, {
            jsonrpc: '2.0',
            id: frame.id,
            error: { code: 4001, message: 'no such session', data: { reason: 'unknown_session' } },
          })
          return
        }
        const revision = typeof row.runtime_revision === 'number' ? row.runtime_revision : 1
        const expected = typeof params.expected_revision === 'number' ? params.expected_revision : 0
        const generation = typeof row.runtime_generation === 'number' ? row.runtime_generation : 1
        const wantsGeneration = typeof params.expected_generation === 'number'
        const forced = mutateConflicts > 0
        if (forced) mutateConflicts -= 1
        if (forced || expected !== revision || (wantsGeneration && params.expected_generation !== generation)) {
          // A lost race over the socket is a 4001 with a reason, never HTTP's 409.
          writeSocket(socket, {
            jsonrpc: '2.0',
            id: frame.id,
            error: { code: 4001, message: 'revision conflict', data: { reason: 'revision_conflict' } },
          })
          return
        }
        const payload = params.payload && typeof params.payload === 'object' ? (params.payload as Record<string, unknown>) : {}
        if (params.operation === 'delete') {
          const at = sessions.indexOf(row)
          if (at >= 0) sessions.splice(at, 1)
        } else {
          if (params.operation === 'rename' && typeof payload.title === 'string') row.title = payload.title
          row.runtime_revision = revision + 1
        }
        writeSocket(socket, {
          jsonrpc: '2.0',
          id: frame.id,
          result: { ok: true, operation: params.operation, revision: revision + 1 },
        })
        return
      }
      case 'inbox.list': {
        const items = (options.inbox ?? []).map((item) => ({ ...item }))
        writeSocket(socket, {
          jsonrpc: '2.0',
          id: frame.id,
          result: { items, unread_count: items.filter((item) => item.unread === true).length },
        })
        return
      }
      case 'inbox.read':
        writeSocket(socket, { jsonrpc: '2.0', id: frame.id, result: { ok: true, session_id: params.session_id } })
        return
      case 'commands.catalog':
        writeSocket(socket, {
          jsonrpc: '2.0',
          id: frame.id,
          result: { pairs: [['help', 'List available commands'], ['model', 'Switch model']] },
        })
        return
      case 'command.dispatch':
        writeSocket(socket, {
          jsonrpc: '2.0',
          id: frame.id,
          result: { dispatched: true, name: params.name, arg: params.arg ?? null },
        })
        return
      case 'image.attach_bytes':
      case 'media.attach_bytes':
      case 'pdf.attach':
      case 'file.attach':
        writeSocket(socket, {
          jsonrpc: '2.0',
          id: frame.id,
          result: {
            attached: true,
            path: `/tmp/hermes/uploads/${String(params.filename ?? params.name ?? 'upload')}`,
            name: String(params.filename ?? params.name ?? 'upload'),
            count: 1,
          },
        })
        return

      // ── Hosted group chats: the verbs and the shapes the contracts declare ──
      case 'groups.capabilities':
        writeSocket(socket, {
          jsonrpc: '2.0',
          id: frame.id,
          result: {
            protocol_version: 1,
            driver: true,
            persistent_process: false,
            authority_gateway_id: 'gw-1',
            room_link: { enabled: false, reason: 'no peer profile is linked' },
            features: ['groups.changed', 'groups.peer_relay'],
            methods: [
              'groups.capabilities',
              'groups.list',
              'groups.list_all',
              'groups.create',
              'groups.state',
              'groups.send',
              'groups.rename',
              'groups.members.update',
              'groups.context',
              'groups.log',
              'groups.disband',
              'groups.stop',
              'groups.continue',
              'groups.approve',
            ],
            max_log_limit: 500,
            seatable_profiles: ['default', 'work'],
          },
        })
        return
      case 'groups.list':
        writeSocket(socket, { jsonrpc: '2.0', id: frame.id, result: { rooms, next_offset: null } })
        return
      case 'groups.list_all':
        writeSocket(socket, {
          jsonrpc: '2.0',
          id: frame.id,
          result: { rooms: rooms.map((room) => ({ ...room, profile: 'default' })), next_offset: null },
        })
        return
      case 'groups.create': {
        const made = {
          room_id: String(params.room_id ?? 'room-new'),
          name: String(params.name ?? ''),
          members: params.members ?? [],
          authority_gateway_id: 'gw-1',
          authority_epoch: 1,
          revision: 0,
          created_at: 1_766_000_300,
          updated_at: 1_766_000_300,
          latest_seq: 0,
          idempotent: false,
          adopted: false,
        }
        // A made room is a room: it is in `groups.list` from now on, until it is disbanded.
        rooms.push(made)
        writeSocket(socket, { jsonrpc: '2.0', id: frame.id, result: { room: made } })
        return
      }
      case 'groups.state': {
        const room = roomOf(params)
        const roomId = String(params.room_id ?? 'room-1')
        if (!room) {
          noSuchRoom(socket, frame.id, roomId)
          return
        }
        const driver = driverOf(roomId)
        writeSocket(socket, {
          jsonrpc: '2.0',
          id: frame.id,
          result: {
            room,
            ...(driver ? { driver_status: driver } : {}),
            context: { purpose: 'Ship the release', notes: 'Ask before tagging', routing: 'lead', lead_member_id: 'm1' },
            change_events: true,
          },
        })
        return
      }
      case 'groups.send': {
        const room = roomOf(params)
        if (!room) {
          noSuchRoom(socket, frame.id, String(params.room_id ?? 'room-1'))
          return
        }
        const seq = (Number(room.latest_seq) || 0) + 1
        room.latest_seq = seq
        writeSocket(socket, {
          jsonrpc: '2.0',
          id: frame.id,
          result: {
            event: { ...groupEventOf(params), seq },
            client_event_id: params.event_id ?? null,
            accepted: true,
            driver_started: true,
          },
        })
        return
      }
      case 'groups.rename': {
        const room = roomOf(params)
        if (!room) {
          noSuchRoom(socket, frame.id, String(params.room_id ?? 'room-1'))
          return
        }
        room.name = String(params.name ?? '')
        room.revision = (Number(room.revision) || 0) + 1
        writeSocket(socket, {
          jsonrpc: '2.0',
          id: frame.id,
          result: { room, event: groupEventOf(params, 'renamed') },
        })
        return
      }
      case 'groups.members.update': {
        const room = roomOf(params)
        if (!room) {
          noSuchRoom(socket, frame.id, String(params.room_id ?? 'room-1'))
          return
        }
        room.members = params.members ?? []
        room.revision = (Number(params.expected_revision) || 1) + 1
        writeSocket(socket, { jsonrpc: '2.0', id: frame.id, result: { room } })
        return
      }
      case 'groups.context':
        writeSocket(socket, {
          jsonrpc: '2.0',
          id: frame.id,
          result: {
            context: {
              purpose: String(params.purpose ?? ''),
              notes: String(params.notes ?? ''),
              routing: params.routing ?? 'everyone',
              lead_member_id: params.lead_member_id ?? null,
            },
            event: groupEventOf(params, 'context'),
          },
        })
        return
      case 'groups.log': {
        const room = roomOf(params)
        const roomId = String(params.room_id ?? 'room-1')
        if (!room) {
          noSuchRoom(socket, frame.id, roomId)
          return
        }
        // A scripted log is that room's own; otherwise the default room answers the two events
        // the transport test reads, and any other room answers nothing at all.
        const all =
          options.groupEvents?.[roomId] ??
          (roomId === 'room-1' ? [groupEventOf(params), groupEventOf(params, 'context')] : [])
        const since = Number(params.since_seq ?? 0) || 0
        const limit = Number(params.limit ?? all.length) || all.length
        const after = all.filter((event) => Number(event.seq ?? 0) > since)
        const events = after.slice(0, limit)
        const latestSeq = all.reduce((most, event) => Math.max(most, Number(event.seq ?? 0)), 0)
        writeSocket(socket, {
          jsonrpc: '2.0',
          id: frame.id,
          result: {
            events,
            cursor: Number(events.at(-1)?.seq ?? since),
            latest_seq: latestSeq,
            has_more: after.length > events.length,
            authority: { gateway_id: 'gw-1', epoch: 1 },
          },
        })
        return
      }
      case 'groups.disband': {
        const room = roomOf(params)
        const roomId = String(params.room_id ?? 'room-1')
        if (!room) {
          noSuchRoom(socket, frame.id, roomId)
          return
        }
        // Gone means gone: the next `groups.list` no longer names it.
        rooms.splice(rooms.indexOf(room), 1)
        writeSocket(socket, {
          jsonrpc: '2.0',
          id: frame.id,
          result: {
            tombstone: {
              room_id: roomId,
              disbanded_at: 1_766_000_200,
              idempotent: false,
              history_expired: false,
            },
          },
        })
        return
      }
      case 'groups.stop':
        writeSocket(socket, { jsonrpc: '2.0', id: frame.id, result: { cancelled: 2 } })
        return
      case 'groups.continue':
        writeSocket(socket, {
          jsonrpc: '2.0',
          id: frame.id,
          result: { continued: true, event: groupEventOf(params, 'discussion_continued') },
        })
        return
      case 'groups.approve':
        writeSocket(socket, {
          jsonrpc: '2.0',
          id: frame.id,
          result: { approved: true, result: { choice: params.choice ?? 'allow' } },
        })
        return
      default:
        writeSocket(socket, {
          jsonrpc: '2.0',
          id: frame.id,
          error: { code: -32601, message: `Method not found: ${method}` },
        })
    }
  }

  function writeSocket(socket: Socket, frame: unknown): boolean {
    if (!sockets.has(socket)) return false
    try {
      socket.write(encodeFrame(JSON.stringify(frame)))
      return true
    } catch {
      return false
    }
  }

  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve))
  const address = server.address()
  if (!address || typeof address === 'string') throw new Error('fake gateway did not get a port')

  return {
    url: `http://127.0.0.1:${address.port}`,
    calls,
    requests,
    sockets: () => sockets.size,
    tickets: () => ticketCount,
    logins: () => loginCount,
    emit(type, payload = {}, sessionId) {
      let delivered = 0
      for (const socket of sockets) {
        if (
          writeSocket(socket, {
            jsonrpc: '2.0',
            method: 'event',
            params: { type, ...(sessionId ? { session_id: sessionId } : {}), payload },
          })
        ) {
          delivered += 1
        }
      }
      return delivered
    },
    sendRaw(text) {
      for (const socket of sockets) {
        try {
          socket.write(encodeFrame(text))
        } catch {
          // Dropped between the loop and the write.
        }
      }
    },
    dropSockets() {
      for (const socket of sockets) socket.destroy()
      sockets.clear()
    },
    async close() {
      for (const socket of sockets) socket.destroy()
      sockets.clear()
      await new Promise<void>((resolve, reject) => server.close((error) => (error ? reject(error) : resolve())))
    },
  }
}

async function bodyOf(req: IncomingMessage): Promise<unknown> {
  const chunks: Buffer[] = []
  for await (const chunk of req) chunks.push(chunk as Buffer)
  const text = Buffer.concat(chunks).toString('utf8')
  if (!text) return null
  try {
    return JSON.parse(text)
  } catch {
    return null
  }
}

type Frame = { opcode: number; text: string }

/** Read every complete client frame; the rest stays buffered for the next chunk. */
function readFrames(buffer: Buffer): { frames: Frame[]; rest: Buffer } {
  const frames: Frame[] = []
  let offset = 0
  for (;;) {
    if (buffer.length - offset < 2) break
    const first = buffer[offset]
    const second = buffer[offset + 1]
    const opcode = first & 0x0f
    const masked = (second & 0x80) !== 0
    let length = second & 0x7f
    let header = 2
    if (length === 126) {
      if (buffer.length - offset < 4) break
      length = buffer.readUInt16BE(offset + 2)
      header = 4
    } else if (length === 127) {
      if (buffer.length - offset < 10) break
      length = Number(buffer.readBigUInt64BE(offset + 2))
      header = 10
    }
    const maskLength = masked ? 4 : 0
    if (buffer.length - offset < header + maskLength + length) break
    const mask = masked ? buffer.subarray(offset + header, offset + header + 4) : null
    const start = offset + header + maskLength
    const payload = Buffer.from(buffer.subarray(start, start + length))
    if (mask) for (let i = 0; i < payload.length; i++) payload[i] ^= mask[i % 4]
    frames.push({ opcode, text: payload.toString('utf8') })
    offset = start + length
  }
  return { frames, rest: buffer.subarray(offset) }
}

function encodeFrame(text: string, opcode = 0x1): Buffer {
  const payload = Buffer.from(text, 'utf8')
  let header: Buffer
  if (payload.length < 126) {
    header = Buffer.from([0x80 | opcode, payload.length])
  } else if (payload.length < 65_536) {
    header = Buffer.alloc(4)
    header[0] = 0x80 | opcode
    header[1] = 126
    header.writeUInt16BE(payload.length, 2)
  } else {
    header = Buffer.alloc(10)
    header[0] = 0x80 | opcode
    header[1] = 127
    header.writeBigUInt64BE(BigInt(payload.length), 2)
  }
  return Buffer.concat([header, payload])
}
