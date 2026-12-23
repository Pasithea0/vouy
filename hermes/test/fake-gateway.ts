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
  /** Return a result to answer a call; return undefined to fall through to the built-ins. */
  handle?: (method: string, params: Record<string, unknown>) => unknown
}

export type FakeCall = { method: string; params: Record<string, unknown> }
export type FakeRequest = {
  method: string
  path: string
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

  const server = createServer(async (req, res) => {
    const url = new URL(req.url ?? '/', 'http://fake')
    const path = url.pathname
    requests.push({ method: req.method ?? 'GET', path, headers: req.headers })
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
      if (path === '/api/health' && req.method === 'GET') {
        send(200, { ok: true, version })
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
    requests.push({ method: 'UPGRADE', path: url.pathname, headers: req.headers })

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
        const limit = typeof params.limit === 'number' ? params.limit : undefined
        const rows = limit === undefined ? sessions : sessions.slice(0, limit)
        writeSocket(socket, { jsonrpc: '2.0', id: frame.id, result: { sessions: rows } })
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
      case 'session.history':
        writeSocket(socket, { jsonrpc: '2.0', id: frame.id, result: { count: 0, messages: [] } })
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
