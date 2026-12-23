// The local settings page: one HTML document, and the JSON endpoints its forms talk to.
//
// It is a tool for the person at the machine that runs Vouy, so it listens on loopback and nowhere
// else. It holds no copy of anything: the config file, Hermes itself, and this server's memory of a
// pairing still in flight are the whole state. Every answer is `{ok:true,data}` or
// `{ok:false,error}`, every value that comes from outside is escaped on the way into the document,
// and a credential is only ever reported as set or not set.

import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http'
import { configPath, loadConfig, patchConfig, resolveConnection, type Auth, type Config } from './config.ts'
import { connect as openConnection, localMinter, probe, type ProbeReport } from './connect.ts'
import { entries as memoryEntries, edit as editMemory, forget as forgetMemory, type Entries } from './memory.ts'
import {
  approve as decideSender,
  enable as enablePlatform,
  platforms as platformList,
  senders as senderList,
  type Platform,
  type Senders,
} from './messaging.ts'
import {
  cancel as cancelPairing,
  poll as pollPairing,
  start as startPairing,
  type PairingStatus,
  type PairingStep,
} from './pairing.ts'
import { models as modelCatalog, priceLabel, visionLabel, type ModelCatalog, type ModelProvider } from './profiles.ts'
import { effectivePricePerMtok } from './gateway.ts'
import type { Minter } from './tickets.ts'
import type { Agent, Chat, HermesApi, Inbox, ModelSpendRow, SessionSearchRow } from './types.ts'

/** A request this page refuses, worded for the person who typed it. */
class RequestError extends Error {}

/** Big enough for a memory entry, small enough that a hostile local page cannot fill memory. */
const MAX_BODY = 64 * 1024

/** How many recent chats the page lists, and how many memory entries it shows at once. */
const CHATS = 12
const MEMORY = 50
const MESSAGES = 20
/** Search hits per page, inbox items, and the days a spend rollup covers. */
const HITS = 10
const INBOX = 10
const DAYS = 7

export type PageDeps = {
  probe: (url: string) => Promise<ProbeReport>
  connect: (options: {
    url?: string
    auth?: Auth
    profile?: string
    minter?: () => Promise<Minter | null>
  }) => Promise<HermesApi>
  loadConfig: () => Config
  patchConfig: (patch: Partial<Config>) => Config
}

export type SettingsOptions = { port?: number; host?: string } & Partial<PageDeps>

export type SettingsServer = {
  /** Ready to paste into a browser. */
  url: string
  port: number
  /** Stop listening, and close the connection the page opened. */
  close: () => Promise<void>
}

/** What the page knows about a pairing it started; the gateway keeps the pairing itself. */
type InFlight = { platform: string; handle: string; step: PairingStep; status?: PairingStatus }

export async function startSettings(options: SettingsOptions = {}): Promise<SettingsServer> {
  const deps: PageDeps = {
    probe: options.probe ?? probe,
    connect: options.connect ?? ((config) => openConnection({ ...config, minter: config.minter ?? localMinter })),
    loadConfig: options.loadConfig ?? loadConfig,
    patchConfig: options.patchConfig ?? patchConfig,
  }
  const host = options.host ?? '127.0.0.1'

  // One connection for the whole page, opened on first use: the page is what a person opens when
  // the connection is broken, so starting the server must never require one.
  let pending: Promise<HermesApi> | undefined
  let live: HermesApi | undefined
  let socket = 'not connected'
  let unwatch: (() => void) | undefined

  const session = (): Promise<HermesApi> => {
    if (!pending) {
      const attempt = deps.connect({ profile: deps.loadConfig().agent }).then(
        (api) => {
          live = api
          socket = 'ready'
          unwatch = api.onStatus((state) => {
            socket = state
          })
          return api
        },
        (error: unknown) => {
          // Nothing is cached on failure: the form that fixes the connection is on this page.
          pending = undefined
          socket = 'not connected'
          throw new Error(plain(error))
        },
      )
      pending = attempt
    }
    return pending
  }

  const reset = (): void => {
    unwatch?.()
    unwatch = undefined
    try {
      live?.close()
    } catch {
      // Already gone; the next request opens a fresh one either way.
    }
    live = undefined
    pending = undefined
    socket = 'not connected'
  }

  const pairings = new Map<string, InFlight>()

  // ── Requests ───────────────────────────────────────────────────────────────

  const send = (res: ServerResponse, status: number, body: string, type: string): void => {
    res.writeHead(status, {
      'content-type': type,
      'content-length': Buffer.byteLength(body),
      'cache-control': 'no-store',
      // One document with its own style and script, and no way to reach anything else.
      'content-security-policy':
        "default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; connect-src 'self'; img-src 'self' data:; form-action 'self'; base-uri 'none'",
      'x-frame-options': 'DENY',
      'referrer-policy': 'no-referrer',
    })
    res.end(body)
  }
  const ok = (res: ServerResponse, data: unknown): void => send(res, 200, JSON.stringify({ ok: true, data }), 'application/json; charset=utf-8')
  const no = (res: ServerResponse, status: number, error: string): void =>
    send(res, status, JSON.stringify({ ok: false, error }), 'application/json; charset=utf-8')

  const handle = async (req: IncomingMessage, res: ServerResponse): Promise<void> => {
    const base = `http://${host}`
    const url = new URL(req.url ?? '/', base)
    const method = req.method ?? 'GET'
    const route = `${method} ${url.pathname}`

    try {
      switch (route) {
        case 'GET /':
          return send(res, 200, renderPage(await viewOf(url, deps, session, socket, pairings)), 'text/html; charset=utf-8')

        case 'GET /api/connection':
          return ok(res, await connectionView(deps, session, socket))
        case 'POST /api/connection':
          return ok(res, await saveConnection(await body(req), deps, session, reset))
        case 'POST /api/connection/test':
          return ok(res, await testConnection(await body(req), deps))

        case 'GET /api/agents':
          return ok(res, await agentsView(await session(), url, deps))
        case 'GET /api/chats':
          return ok(res, await chatsView(await session(), url, deps))
        case 'GET /api/chat':
          return ok(res, await chatView(await session(), url))

        case 'GET /api/memory':
          return ok(res, await memoryView(await session(), url))
        case 'POST /api/memory/edit':
          return ok(res, await memoryEdit(await session(), await body(req)))
        case 'POST /api/memory/forget':
          return ok(res, await memoryForget(await session(), await body(req)))

        case 'GET /api/search':
          return ok(res, await searchView(await session(), url, deps))
        case 'GET /api/usage':
          return ok(res, await usageView(await session(), url, deps))
        case 'GET /api/inbox':
          return ok(res, await inboxView(await session(), url, deps))
        case 'GET /api/models':
          return ok(res, await modelsView(await session(), url, deps))

        case 'GET /api/messaging':
          return ok(res, await messagingView(await session(), url, deps))
        case 'POST /api/messaging/enable':
          return ok(res, await messagingEnable(await session(), await body(req)))
        case 'POST /api/messaging/pair':
          return ok(res, await pairingStart(await session(), await body(req), pairings))
        case 'POST /api/messaging/cancel':
          return ok(res, await pairingCancel(await session(), await body(req), pairings))
        case 'GET /api/messaging/pairing':
          return ok(res, await pairingPoll(await session(), url, pairings))
        case 'POST /api/messaging/sender':
          return ok(res, await senderDecision(await session(), await body(req)))
        default:
          if (KNOWN.has(url.pathname)) return no(res, 405, `${method} is not how this page uses ${url.pathname}.`)
          return no(res, 404, `There is no ${url.pathname} on this page.`)
      }
    } catch (error) {
      const status = error instanceof RequestError ? 400 : 500
      no(res, status, plain(error))
    }
  }

  const server: Server = createServer((req, res) => {
    handle(req, res).catch((error: unknown) => {
      // A failure this late can only be the socket already going away.
      if (!res.headersSent) no(res, 500, plain(error))
      else res.end()
    })
  })

  await new Promise<void>((resolve, reject) => {
    server.once('error', reject)
    server.listen(options.port ?? 8787, host, () => {
      server.off('error', reject)
      resolve()
    })
  })

  const address = server.address()
  const port = typeof address === 'object' && address ? address.port : (options.port ?? 8787)

  return {
    url: `http://${host}:${port}/`,
    port,
    close: () =>
      new Promise<void>((resolve) => {
        reset()
        server.close(() => resolve())
        // A browser holding a keep-alive connection would otherwise keep the process alive.
        server.closeAllConnections()
      }),
  }
}

const KNOWN = new Set([
  '/api/connection',
  '/api/connection/test',
  '/api/agents',
  '/api/chats',
  '/api/chat',
  '/api/memory',
  '/api/memory/edit',
  '/api/memory/forget',
  '/api/search',
  '/api/usage',
  '/api/inbox',
  '/api/models',
  '/api/messaging',
  '/api/messaging/enable',
  '/api/messaging/pair',
  '/api/messaging/cancel',
  '/api/messaging/pairing',
  '/api/messaging/sender',
])

// ── Endpoints ───────────────────────────────────────────────────────────────

type Session = () => Promise<HermesApi>

async function body(req: IncomingMessage): Promise<Record<string, unknown>> {
  // JSON only. A form on some other site can post text/plain without a preflight, so refusing
  // anything else is what stops a stray page from switching this machine's messaging on.
  if (!String(req.headers['content-type'] ?? '').startsWith('application/json')) {
    throw new RequestError('This page sends JSON to its own endpoints. Reload it and try again.')
  }
  const chunks: Buffer[] = []
  let size = 0
  for await (const chunk of req) {
    const part = chunk as Buffer
    size += part.length
    if (size > MAX_BODY) throw new RequestError('That was too much to send at once.')
    chunks.push(part)
  }
  if (!chunks.length) return {}
  try {
    const parsed: unknown = JSON.parse(Buffer.concat(chunks).toString('utf8'))
    return isRecord(parsed) ? parsed : {}
  } catch {
    throw new RequestError('That request was not JSON.')
  }
}

async function connectionView(deps: PageDeps, session: Session, socket: string): Promise<Record<string, unknown>> {
  const saved = deps.loadConfig()
  const effective = resolveConnection()
  const auth = effective.auth ?? { mode: 'local' as const }

  const data: Record<string, unknown> = {
    saved: {
      url: saved.url ?? null,
      auth: saved.auth?.mode ?? 'local',
      username: saved.auth?.mode === 'password' ? saved.auth.username : null,
      // Not the token: whether one is written down is all this page ever needs.
      tokenSaved: saved.auth?.mode === 'token',
      passwordSaved: saved.auth?.mode === 'password',
    },
    address: effective.url ?? null,
    auth: auth.mode,
    socket,
    config: configPath(),
  }

  if (effective.url) {
    try {
      data.probe = probeDoc(await deps.probe(effective.url))
    } catch (error) {
      data.probeError = plain(error)
    }
  }
  return data
}

async function testConnection(input: Record<string, unknown>, deps: PageDeps): Promise<Record<string, unknown>> {
  const target = await targetOf(input, deps)
  const report = await deps.probe(target.url)
  const answer: Record<string, unknown> = {
    reachable: true,
    url: report.url,
    version: report.version,
    needed: report.needed,
    authRequired: report.authRequired,
    gatewayRunning: report.gatewayRunning ?? null,
    healthy: report.healthy,
    components: report.components,
    summary: `${report.url} answers as Hermes ${report.version}. ${probeLine(report)}`,
  }

  // With a credential in the form, the test goes further: a wrong password is worth knowing now.
  if (target.auth) {
    try {
      const api = await deps.connect({ url: target.url, auth: target.auth })
      try {
        answer.socket = 'ready'
        answer.liveAuth = api.connection.auth
      } finally {
        api.close()
      }
    } catch (error) {
      answer.socket = plain(error)
      throw new RequestError(`${report.url} answers, but signing in failed: ${plain(error)}`)
    }
  }
  return answer
}

async function saveConnection(
  input: Record<string, unknown>,
  deps: PageDeps,
  session: Session,
  reset: () => void,
): Promise<Record<string, unknown>> {
  const target = await targetOf(input, deps)
  const verify = input.verify !== 'false' && input.verify !== false

  let report: ProbeReport | undefined
  if (verify) {
    report = await deps.probe(target.url)
    // Probing proves the address; dialling proves the credential, so a wrong one is not saved.
    const api = await deps.connect({ url: target.url, auth: target.auth })
    api.close()
  }

  // A local connection follows `hermes gateway attach`, whose port can move: the address is not
  // pinned. Everything else is saved exactly as it probed, so the app and the page agree.
  const saved = deps.patchConfig({ url: target.auth.mode === 'local' ? undefined : target.url, auth: target.auth })
  reset()
  // Open again with what is now saved, so the page that reloads shows the new connection at once.
  await session().catch(() => undefined)
  return {
    saved: true,
    url: target.auth.mode === 'local' ? null : target.url,
    auth: target.auth.mode,
    verified: verify,
    probe: report ? probeDoc(report) : null,
    config: configPath(),
    configUrl: saved.url ?? null,
  }
}

type Target = { url: string; auth: Auth }

/**
 * The connection the form describes: local, a token, or a dashboard account. Anything else is
 * refused here rather than saved as something half-entered.
 */
async function targetOf(input: Record<string, unknown>, deps: PageDeps): Promise<Target> {
  const saved = deps.loadConfig()
  const typed = str(input.url)?.trim() ?? ''
  const url = typed || saved.url || ''
  const local = input.local === 'true' || input.local === true

  if (local) {
    if (!url) throw new RequestError('A local connection still needs the address of this machine\'s Hermes, or the gateway it offers.')
    return { url, auth: { mode: 'local' } }
  }
  if (!url) throw new RequestError('Give the address of your Hermes, such as http://umbrel.local:9120.')

  const token = str(input.token)?.trim()
  if (token) return { url, auth: { mode: 'token', token } }

  const username = str(input.username)?.trim()
  const password = str(input.password)
  if (username && password) return { url, auth: { mode: 'password', username, password } }
  if (username || password) throw new RequestError('A dashboard sign-in needs both a username and a password.')

  // Nothing typed: keep the credential already saved, so changing only the address is not a
  // reason to ask for the password again.
  if (saved.auth) return { url, auth: saved.auth }
  throw new RequestError('Give a dashboard token, or a username and a password. A local gateway takes neither.')
}

async function agentsView(api: HermesApi, url: URL, deps: PageDeps): Promise<Record<string, unknown>> {
  const agents = await profileListOf(api)
  return { agents, agent: chosenAgent(url, agents, deps.loadConfig().agent) }
}

async function chatsView(api: HermesApi, url: URL, deps: PageDeps): Promise<Record<string, unknown>> {
  const agent = chosenAgent(url, await profileListOf(api), deps.loadConfig().agent)
  return { agent, chats: await api.chats(agent, limitOf(url)) }
}

async function chatView(api: HermesApi, url: URL): Promise<Record<string, unknown>> {
  const agent = url.searchParams.get('agent') ?? chosenAgent(url, [], loadConfig().agent)
  const id = url.searchParams.get('id')
  if (!id) throw new RequestError('Name the chat to read with ?id=.')
  const history = await api.history(id, agent)
  return { id, agent, messages: messagesOf(history) }
}

async function memoryView(api: HermesApi, url: URL): Promise<Record<string, unknown>> {
  const agent = url.searchParams.get('agent')?.trim()
  if (!agent) throw new RequestError('Name the agent whose memory to read with ?agent=.')
  const query = url.searchParams.get('q')?.trim() || undefined
  return { agent, query: query ?? null, ...(await memoryEntries(api, { agent, query, limit: MEMORY })) }
}

async function memoryEdit(api: HermesApi, input: Record<string, unknown>): Promise<Record<string, unknown>> {
  const agent = required(input, 'agent')
  const id = required(input, 'id')
  const text = str(input.text) ?? ''
  return { agent, ...(await editMemory(api, { agent, id, text })) }
}

async function memoryForget(api: HermesApi, input: Record<string, unknown>): Promise<Record<string, unknown>> {
  const agent = required(input, 'agent')
  const id = required(input, 'id')
  return { agent, ...(await forgetMemory(api, { agent, id })) }
}

async function searchView(api: HermesApi, url: URL, deps: PageDeps): Promise<Record<string, unknown>> {
  const q = url.searchParams.get('q')?.trim() ?? ''
  if (!q) throw new RequestError('Say what to search for with ?q=.')
  const agent = chosenAgent(url, await profileListOf(api), deps.loadConfig().agent)
  const results = await api.searchSessions(q, { profile: agent, limit: HITS })
  return { q, agent, count: results.length, results }
}

async function usageView(api: HermesApi, url: URL, deps: PageDeps): Promise<Record<string, unknown>> {
  const agent = chosenAgent(url, await profileListOf(api), deps.loadConfig().agent)
  const days = daysOf(url)
  const spend = await api.spend(days, agent)
  const daily = dayRows(spend.daily)
  // Per model is a second route and may be missing on an older dashboard; the totals still answer.
  const rows = await perModelSpend(api, days, agent)
  return {
    agent,
    days,
    period: numOf(spend.period_days) ?? days,
    daily,
    totals: totalsOf(spend.totals),
    models: rows.map((row) => {
      const measured = effectivePricePerMtok(row)
      return {
        model: row.model,
        provider: row.provider,
        tokensIn: row.inputTokens,
        tokensOut: row.outputTokens,
        cacheRead: row.cacheReadTokens,
        reasoning: row.reasoningTokens,
        cost: row.costUsd,
        billed: row.billed,
        chats: row.sessions,
        // A measured rate, or nothing: a gateway that priced nothing has no price to report.
        measuredPerMtok: measured,
        price: priceLabel({ measuredPerMtok: measured }),
      }
    }),
  }
}

async function inboxView(api: HermesApi, url: URL, deps: PageDeps): Promise<Record<string, unknown>> {
  const agent = chosenAgent(url, await profileListOf(api), deps.loadConfig().agent)
  const inbox = await api.inbox({ profile: agent, limit: INBOX })
  return { agent, ...inbox }
}

async function modelsView(api: HermesApi, url: URL, deps: PageDeps): Promise<Record<string, unknown>> {
  const agent = chosenAgent(url, await profileListOf(api), deps.loadConfig().agent)
  const catalog = await modelCatalog(api, { agent })
  return { agent, ...catalog }
}

async function messagingView(api: HermesApi, url: URL, deps: PageDeps): Promise<Record<string, unknown>> {
  const agent = chosenAgent(url, await profileListOf(api), deps.loadConfig().agent)
  const options = { profile: agent }
  const platforms = await platformList(api, options)
  const selected = platforms.find((row) => row.id === url.searchParams.get('platform')) ?? null
  return {
    agent,
    platforms,
    selected: selected ? { platform: selected, senders: await senderList(api, selected.id, options) } : null,
  }
}

async function messagingEnable(api: HermesApi, input: Record<string, unknown>): Promise<Record<string, unknown>> {
  const platform = required(input, 'platform')
  const enabled = input.enabled === 'true' || input.enabled === true
  const profile = str(input.agent)?.trim()
  return { platform, enabled, ...(await enablePlatform(api, platform, { enabled }, profile ? { profile } : {})) }
}

async function senderDecision(api: HermesApi, input: Record<string, unknown>): Promise<Record<string, unknown>> {
  const platform = required(input, 'platform')
  const action = str(input.action)
  if (action !== 'allow' && action !== 'block') throw new RequestError('A sender answer is either allow or block.')
  const id = str(input.id)?.trim()
  const requestId = str(input.requestId)?.trim()
  if (!id && !requestId) throw new RequestError('Name the sender to answer.')
  const profile = str(input.agent)?.trim()
  const senders = await decideSender(api, platform, { id, requestId }, action, profile ? { profile } : {})
  return { platform, senders }
}

async function pairingStart(api: HermesApi, input: Record<string, unknown>, pairings: Map<string, InFlight>): Promise<Record<string, unknown>> {
  const platform = required(input, 'platform')
  const profile = str(input.agent)?.trim()
  const step = await startPairing(api, platform, profile ? { profile } : {})
  pairings.set(platform, { platform, handle: step.handle, step })
  return { pairing: pairingDoc(pairings.get(platform)) }
}

async function pairingPoll(api: HermesApi, url: URL, pairings: Map<string, InFlight>): Promise<Record<string, unknown>> {
  const platform = url.searchParams.get('platform')?.trim()
  if (!platform) throw new RequestError('Say which platform to check with ?platform=.')
  const flight = pairings.get(platform)
  if (!flight) return { pairing: null }
  const profile = url.searchParams.get('agent')?.trim()
  await refresh(api, flight, profile ? { profile } : {})
  return { pairing: pairingDoc(flight) }
}

async function pairingCancel(api: HermesApi, input: Record<string, unknown>, pairings: Map<string, InFlight>): Promise<Record<string, unknown>> {
  const platform = required(input, 'platform')
  const flight = pairings.get(platform)
  const handle = flight?.handle ?? str(input.handle)?.trim()
  if (handle) await cancelPairing(api, platform, handle, profileOf(input))
  pairings.delete(platform)
  return { cancelled: Boolean(handle) }
}

/** One poll, kept in the map so the page and the endpoint describe the same pairing. */
async function refresh(api: HermesApi, flight: InFlight, options: { profile?: string }): Promise<void> {
  if (flight.status && flight.status.state !== 'waiting') return
  const status = await pollPairing(api, flight.platform, flight.handle, options)
  flight.status = status
  if (status.step && status.step.kind !== 'waiting') flight.step = status.step
}

function pairingDoc(flight: InFlight | undefined): Record<string, unknown> | null {
  if (!flight) return null
  return { platform: flight.platform, handle: flight.handle, step: flight.step, status: flight.status ?? null }
}

// ── The document ────────────────────────────────────────────────────────────

type View = {
  config: { url?: string; agent?: string; auth: Auth['mode']; username?: string; tokenSaved: boolean }
  override?: string
  probe?: ProbeReport
  probeError?: string
  live?: { url: string; auth: string; version?: string }
  connectionError?: string
  socket: string
  agents: Agent[]
  agentsError?: string
  agent: string
  chats: Chat[]
  chatsError?: string
  chat?: Chat
  messages: { role: string; text: string }[]
  chatError?: string
  memory?: Entries
  memoryError?: string
  query?: string
  search?: { q: string; results: SessionSearchRow[] }
  searchError?: string
  spend?: { days: number; period: number; daily: DaySpend[]; totals: DaySpend }
  spendError?: string
  /** Per-model spend, from the analytics route's model rows; absent on an older dashboard. */
  modelSpend?: ModelSpendRow[]
  inbox?: Inbox
  inboxError?: string
  models?: ModelCatalog
  modelsError?: string
  context?: ContextInfo
  contextError?: string
  platforms: Platform[]
  platformsError?: string
  selected?: Platform
  senders?: Senders
  sendersError?: string
  pairing?: PairingStatus
  pairStep?: PairingStep
  handle?: string
}

async function viewOf(
  url: URL,
  deps: PageDeps,
  session: Session,
  socket: string,
  pairings: Map<string, InFlight>,
): Promise<View> {
  const config = deps.loadConfig()
  const effective = resolveConnection()
  const view: View = {
    config: {
      url: config.url,
      agent: config.agent,
      auth: config.auth?.mode ?? 'local',
      username: config.auth?.mode === 'password' ? config.auth.username : undefined,
      tokenSaved: config.auth?.mode === 'token',
    },
    override: envOverride(),
    socket,
    agents: [],
    agent: '',
    chats: [],
    messages: [],
    platforms: [],
  }

  if (effective.url) {
    try {
      view.probe = await deps.probe(effective.url)
    } catch (error) {
      view.probeError = plain(error)
    }
  }

  let api: HermesApi | undefined
  try {
    api = await session()
  } catch (error) {
    view.connectionError = plain(error)
  }
  if (!api) return view
  view.live = { url: api.connection.url, auth: api.connection.auth, version: api.connection.version }

  try {
    view.agents = await profileListOf(api)
  } catch (error) {
    view.agentsError = plain(error)
  }
  view.agent = chosenAgent(url, view.agents, view.config.agent)

  try {
    view.chats = await api.chats(view.agent, limitOf(url))
  } catch (error) {
    view.chatsError = plain(error)
  }

  // The chat the person clicked, or the newest one, so the section is never empty for no reason.
  const wanted = url.searchParams.get('chat')
  view.chat = view.chats.find((chat) => chat.id === wanted) ?? view.chats[0]
  if (view.chat) {
    try {
      view.messages = messagesOf(await api.history(view.chat.id, view.agent))
    } catch (error) {
      view.chatError = plain(error)
    }
  }

  view.query = url.searchParams.get('q')?.trim() || undefined
  try {
    view.memory = await memoryEntries(api, { agent: view.agent, query: view.query, limit: MEMORY })
  } catch (error) {
    view.memoryError = plain(error)
  }

  // Search, spend, the inbox and the model list are one call each, and each can be missing on an
  // older gateway: a section that cannot answer says why instead of stopping the page.
  if (view.query) {
    try {
      view.search = {
        q: view.query,
        results: await api.searchSessions(view.query, { profile: view.agent, limit: HITS }),
      }
    } catch (error) {
      view.searchError = plain(error)
    }
  }

  try {
    const spend = await api.spend(DAYS, view.agent)
    view.spend = {
      days: DAYS,
      period: numOf(spend.period_days) ?? DAYS,
      daily: dayRows(spend.daily),
      totals: totalsOf(spend.totals),
    }
  } catch (error) {
    view.spendError = plain(error)
  }

  // The per-model route, when this gateway has it: the only measured price there is.
  view.modelSpend = await perModelSpend(api, DAYS, view.agent)

  try {
    view.inbox = await api.inbox({ profile: view.agent, limit: INBOX })
  } catch (error) {
    view.inboxError = plain(error)
  }

  try {
    view.models = await modelCatalog(api, { agent: view.agent })
  } catch (error) {
    view.modelsError = plain(error)
  }

  if (view.chat) {
    try {
      view.context = contextOf(await api.contextBreakdown(view.chat.id, view.agent))
    } catch (error) {
      view.contextError = plain(error)
    }
  }

  try {
    const options = { profile: view.agent }
    view.platforms = await platformList(api, options)
    view.selected = view.platforms.find((row) => row.id === url.searchParams.get('platform'))
    if (view.selected) {
      try {
        view.senders = await senderList(api, view.selected.id, options)
      } catch (error) {
        view.sendersError = plain(error)
      }
      const flight = pairings.get(view.selected.id)
      if (flight) {
        // A reading poll, so a page left open shows the step the pairing is at now.
        await refresh(api, flight, options).catch(() => undefined)
        view.pairing = flight.status
        view.pairStep = flight.step
        view.handle = flight.handle
      }
    }
  } catch (error) {
    view.platformsError = plain(error)
  }

  return view
}

function renderPage(view: View): string {
  return `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Vouy — Hermes settings</title>
<style>
${STYLE}
</style>
</head>
<body>
<header>
  <h1>Vouy · Hermes settings</h1>
  <p class="muted">A local tool for this machine: it talks to the Hermes you point it at and saves
  only the address and the way in, in ${esc(configPath())}. Nothing is sent anywhere else.</p>
  <p id="notice" class="notice" role="status" aria-live="polite"></p>
</header>
<main>
${renderConnection(view)}
${renderAgents(view)}
${renderChats(view)}
${renderSearch(view)}
${renderUsage(view)}
${renderInbox(view)}
${renderModels(view)}
${renderMemory(view)}
${renderMessaging(view)}
</main>
<script>
${SCRIPT}
</script>
</body>
</html>
`
}

function renderConnection(view: View): string {
  const address = view.config.url ?? view.live?.url
  const facts: [string, string][] = [
    ['Address', address ?? 'not set'],
    ['Saved sign-in', describeAuth(view.config.auth, view.config.username)],
    ['Token', view.config.tokenSaved ? 'saved' : 'not saved'],
    ['Version', view.live?.version ?? view.probe?.version ?? 'not reported'],
    ['Socket', view.socket],
    ['Dashboard', view.probeError ? `answers with a problem: ${view.probeError}` : view.probe ? probeLine(view.probe) : 'not checked'],
    ['Gateway', view.probe ? gatewayLine(view.probe) : 'not checked'],
  ]
  if (view.connectionError) facts.push(['Connection', view.connectionError])

  return `<section id="connection">
  <h2>Connection</h2>
  <p class="muted">Point Vouy at the Hermes you already run. The address and the way in are saved;
  the credential itself is never shown again, only whether one is saved.</p>
  ${view.override ? `<p class="warn">${esc(view.override)} is set in the environment and overrides what is saved here.</p>` : ''}
  <dl class="facts">
${facts.map(([name, value]) => `    <dt>${esc(name)}</dt><dd>${esc(value)}</dd>`).join('\n')}
  </dl>
  <form data-api="/api/connection" data-done="Saved. Reloading with the new connection.">
    <div class="field">
      <label for="url">Address</label>
      <input id="url" name="url" value="${esc(view.config.url ?? '')}" placeholder="http://umbrel.local:9120" autocomplete="off" spellcheck="false">
    </div>
    <div class="field">
      <label for="token">Dashboard token</label>
      <input id="token" name="token" type="password" value="" placeholder="${view.config.tokenSaved ? 'a token is saved; leave empty to keep it' : 'none saved'}" autocomplete="off">
    </div>
    <div class="field">
      <label for="username">or dashboard user</label>
      <input id="username" name="username" value="" placeholder="${esc(view.config.username ?? '')}" autocomplete="username">
    </div>
    <div class="field">
      <label for="password">Password</label>
      <input id="password" name="password" type="password" value="" placeholder="" autocomplete="current-password">
    </div>
    <label class="check"><input type="checkbox" name="local" value="true"> This machine's gateway, found with <code>hermes gateway attach</code></label>
    <label class="check"><input type="checkbox" name="verify" value="true" checked> Test it before saving</label>
    <div class="actions">
      <button type="submit">Save</button>
      <button type="submit" data-api="/api/connection/test" data-reload="false">Test</button>
    </div>
  </form>
</section>`
}

function renderAgents(view: View): string {
  const rows = view.agents.map((agent) => {
    const selected = agent.name === view.agent ? ' aria-current="true"' : ''
    const last = agent.lastChat ? `${agent.lastChat.title || agent.lastChat.id} · ${when(agent.lastChat.startedAt)}` : 'no chats yet'
    return `      <tr${selected}>
        <td><a href="/?agent=${encodeURIComponent(agent.name)}">${esc(agent.name)}</a>${agent.isDefault ? ' <span class="tag">default</span>' : ''}</td>
        <td>${esc(agent.model || '—')}</td>
        <td>${esc(last)}</td>
      </tr>`
  })

  return `<section id="agents">
  <h2>Agents</h2>
  ${view.agentsError ? `<p class="bad">${esc(view.agentsError)}</p>` : ''}
  ${view.agents.length ? `<div class="scroll"><table>
    <thead><tr><th>Agent</th><th>Model</th><th>Last chat</th></tr></thead>
    <tbody>
${rows.join('\n')}
    </tbody>
  </table></div>` : view.agentsError ? '' : '<p class="muted">No agents yet. Create one in Hermes, then reload.</p>'}
</section>`
}

function renderChats(view: View): string {
  const list = view.chats.map((chat) => {
    const href = `/?agent=${encodeURIComponent(view.agent)}&chat=${encodeURIComponent(chat.id)}`
    const selected = view.chat?.id === chat.id
    return `      <li${selected ? ' class="on"' : ''}><a href="${esc(href)}">${esc(chat.title || '(untitled)')}</a>
        <span class="muted small">${esc(chat.source)} · ${esc(String(chat.messageCount))} messages · ${esc(when(chat.startedAt))}</span></li>`
  })

  const transcript = view.messages.length
    ? view.messages
        .map((message) => `      <div class="message"><div class="muted small">${esc(message.role)}</div><div>${esc(clip(message.text, 2000))}</div></div>`)
        .join('\n')
    : `<p class="muted">${view.chatError ? esc(view.chatError) : 'This chat has no readable messages yet.'}</p>`

  return `<section id="chats">
  <h2>Chats</h2>
  <p class="muted">Read-only: chats are conversations in Hermes, and Vouy writes to them by talking
  to an agent, not by editing this page.</p>
  <form method="get" action="/#search" class="inline">
    <input type="hidden" name="agent" value="${esc(view.agent)}">
    <input type="search" name="q" value="${esc(view.query ?? '')}" placeholder="Search what was said" aria-label="Search chats">
    <button type="submit">Search</button>
  </form>
  ${view.chatsError ? `<p class="bad">${esc(view.chatsError)}</p>` : ''}
  <div class="split">
    <ul class="list">
${list.length ? list.join('\n') : '      <li class="muted">No chats for this agent yet.</li>'}
    </ul>
    <div class="transcript">
      <h3>${view.chat ? esc(view.chat.title || '(untitled)') : 'No chat chosen'}</h3>
${renderContext(view)}
${transcript}
    </div>
  </div>
</section>`
}

function renderContext(view: View): string {
  if (!view.chat) return ''
  if (view.contextError) return `      <p class="muted small">Context: ${esc(view.contextError)}</p>`
  const context = view.context
  if (!context) return ''

  const measured = context.parts.some((part) => part.tokens > 0)
  if (!measured && context.used === undefined) {
    return `      <p class="muted small">Context: Hermes reports no figures for this chat. It answers an
      all-zero breakdown for a chat it has not measured, so nothing here is a measurement of zero.</p>`
  }

  const summary = context.used !== undefined
    ? context.max !== undefined
      ? `${spaced(context.used)} of ${spaced(context.max)} tokens (${percentOf(context.used, context.max)})`
      : `${spaced(context.used)} tokens`
    : 'window not reported'
  const rows = context.parts
    .map(
      (part) =>
        `        <tr><td>${esc(part.label)}</td><td>${esc(part.tokens ? spaced(part.tokens) : 'nothing yet')}</td></tr>`,
    )
    .join('\n')
  const missing = CONTEXT_PARTS.filter((id) => !context.parts.some((part) => part.id === id)).map((id) =>
    id.replace(/_/g, ' '),
  )

  return `      <details class="context">
        <summary>Context: ${esc(summary)}${context.estimated ? ', estimated' : ', measured'}${
          context.source ? ` (${esc(context.source)})` : ''
        }</summary>
        <div class="scroll"><table class="settings">
          <thead><tr><th>Part</th><th>Tokens</th></tr></thead>
          <tbody>
${rows}
          </tbody>
        </table></div>
        ${
          missing.length
            ? `<p class="muted small">Hermes did not report: ${esc(missing.join(', '))}. It leaves a part
        out when it found nothing in it, so those are either empty or unmeasured, and it does not say which.</p>`
            : ''
        }
      </details>`
}

function renderSearch(view: View): string {
  const form = `  <form method="get" action="/#search" class="inline">
    <input type="hidden" name="agent" value="${esc(view.agent)}">
    <input type="search" name="q" value="${esc(view.query ?? '')}" placeholder="Words from a chat" aria-label="Search chats">
    <button type="submit">Search</button>
  </form>`

  if (!view.query) {
    return `<section id="search">
  <h2>Search</h2>
  <p class="muted">Hermes keeps every chat it has written, and can find a word in any of them.</p>
${form}
</section>`
  }

  if (view.searchError) {
    return `<section id="search">
  <h2>Search</h2>
${form}
  <p class="bad">${esc(view.searchError)}</p>
  <p class="muted">Searching is the dashboard's own route, so it needs a dashboard sign-in, and a
  Hermes older than this feature has no route to search at all.</p>
</section>`
  }

  const results = view.search?.results ?? []
  const items = results.map((hit) => {
    // Only link a hit the chat list already has: a stored id it does not know would open the wrong chat.
    const known = view.chats.some((chat) => chat.id === hit.sessionId)
    const name = esc(hit.title || '(untitled)')
    const title = known
      ? `<a href="/?agent=${encodeURIComponent(view.agent)}&chat=${encodeURIComponent(hit.sessionId)}">${name}</a>`
      : name
    return `      <li>${title}${hit.archived ? ' <span class="tag">archived</span>' : ''}
        <span class="muted small">${esc(hit.profile ?? 'agent not reported')} · ${esc(String(hit.messageCount))} messages · ${esc(when(hit.lastActive))}</span>
        <div class="small">${markedHtml(clip(hit.snippet, 400))}</div></li>`
  })

  return `<section id="search">
  <h2>Search</h2>
${form}
  <p class="muted">${results.length ? `${results.length} chats with "${esc(view.query)}".` : `Nothing found for "${esc(view.query)}".`}</p>
  ${results.length ? `<ul class="list">\n${items.join('\n')}\n  </ul>` : ''}
</section>`
}

function renderUsage(view: View): string {
  if (view.spendError) {
    return `<section id="usage">
  <h2>Usage</h2>
  <p class="bad">${esc(view.spendError)}</p>
  <p class="muted">Spend comes from the dashboard's analytics route; a gateway older than this
  feature has none.</p>
</section>`
  }

  const spend = view.spend
  if (!spend) return ''
  if (!spend.daily.length) {
    return `<section id="usage">
  <h2>Usage</h2>
  <p class="muted">Hermes has recorded no usage in the last ${spend.days} days.</p>
</section>`
  }

  const rows = [...spend.daily, spend.totals].map(
    (day) => `      <tr><td>${esc(day.day === 'total' ? 'Total' : day.day)}</td>
        <td>${esc(spaced(day.tokensIn))}</td><td>${esc(spaced(day.tokensOut))}</td>
        <td>${esc(spaced(day.cacheRead))}</td><td>${esc(spaced(day.reasoning))}</td>
        <td>${esc(money(day.estimatedCost))}</td><td>${esc(String(day.sessions))}</td></tr>`,
  )
  const unpriced = spend.totals.estimatedCost <= 0 && spend.totals.tokensIn + spend.totals.tokensOut > 0
  const models = renderModelSpend(view.modelSpend ?? [])

  return `<section id="usage">
  <h2>Usage</h2>
  <p class="muted">Tokens and cost over ${spend.days} days, as Hermes counts them for
  <strong>${esc(view.agent || 'this agent')}</strong>.</p>
  <div class="scroll"><table>
    <thead><tr><th>Day</th><th>In</th><th>Out</th><th>Cached</th><th>Reasoning</th><th>Est. cost</th><th>Chats</th></tr></thead>
    <tbody>
${rows.join('\n')}
    </tbody>
  </table></div>
  <p class="muted small">${
    unpriced
      ? 'Hermes has put no price on these tokens, so no cost is shown rather than a false zero.'
      : "Cost is Hermes's estimate from published prices, not a bill."
  }</p>
${models}
</section>`
}

/**
 * The per-model half of the usage section: what each model cost, and the rate that spend works out
 * to. A rate is only ever printed as measured, because that is what it is: our division of one by
 * the other, not a price any provider published.
 */
function renderModelSpend(rows: ModelSpendRow[]): string {
  if (!rows.length) return ''
  const rates = rows.map((row) => priceLabel({ measuredPerMtok: effectivePricePerMtok(row) }))
  const priced = rates.some((rate) => rate !== '')
  const cells = rows.map((row, index) => {
    const rate = priced ? `<td>${esc(rates[index] || '—')}</td>` : ''
    return `      <tr><td>${esc(row.model)}</td><td>${esc(spaced(row.inputTokens))}</td>
        <td>${esc(spaced(row.outputTokens))}</td><td>${esc(spaced(row.cacheReadTokens))}</td>
        <td>${esc(money(row.costUsd))}${row.billed ? '' : ' est.'}</td>${rate}<td>${esc(String(row.sessions))}</td></tr>`
  })
  return `  <h3>By model</h3>
  <div class="scroll"><table>
    <thead><tr><th>Model</th><th>In</th><th>Out</th><th>Cached</th><th>Cost</th>${
      priced ? '<th>Rate</th>' : ''
    }<th>Chats</th></tr></thead>
    <tbody>
${cells.join('\n')}
    </tbody>
  </table></div>
  <p class="muted small">${
    priced
      ? '≈ marks a rate measured from this spend, not a price from the provider.'
      : 'Hermes reports no cost for these tokens, so no rate is shown.'
  }</p>`
}

function renderInbox(view: View): string {
  if (view.inboxError) {
    return `<section id="inbox">
  <h2>Inbox</h2>
  <p class="bad">${esc(view.inboxError)}</p>
  <p class="muted">The inbox is a socket call, so this Hermes either has no inbox or is not
  answering yet.</p>
</section>`
  }

  const inbox = view.inbox
  if (!inbox) return ''
  const items = inbox.items.map(
    (item) => `      <li>${item.unread ? '<span class="tag">unread</span> ' : ''}${esc(item.jobName || '(no name)')}
        <span class="muted small">${esc(when(item.deliveredAt))}${item.running ? ' · running' : ''}</span>
        <div class="small">${esc(clip(item.preview, 400))}</div></li>`,
  )

  return `<section id="inbox">
  <h2>Inbox</h2>
  <p class="muted">${esc(String(inbox.unreadCount))} unread${
    items.length ? ` · the newest ${items.length}` : ''
  }. These are finished jobs and digests, not chats; opening one is done in Hermes.</p>
  ${items.length ? `<ul class="list">\n${items.join('\n')}\n  </ul>` : '<p class="muted">Nothing has arrived yet.</p>'}
</section>`
}

/** How many models of one provider the page spells out before it starts counting. */
const MODELS_SHOWN = 12

/** Per-model spend, when this Hermes has the route and this build has the call. */
async function perModelSpend(api: HermesApi, days: number, agent: string): Promise<ModelSpendRow[]> {
  if (typeof api.analyticsModels !== 'function') return []
  try {
    return await api.analyticsModels(days, agent)
  } catch {
    return []
  }
}

/** The measured rate for one model id: matched exactly, else by the name after a provider slash. */
function measuredPriceOf(rows: ModelSpendRow[] | undefined, id: string): number | null {
  if (!rows?.length) return null
  const row = rows.find((item) => item.model === id) ?? rows.find((item) => item.model.split('/').pop() === id)
  return row ? effectivePricePerMtok(row) : null
}

function renderModels(view: View): string {
  if (view.modelsError) {
    return `<section id="models">
  <h2>Models</h2>
  <p class="bad">${esc(view.modelsError)}</p>
</section>`
  }

  const catalog = view.models
  if (!catalog) return ''
  const blocks = catalog.providers.map((provider) => {
    const shortlist = provider.featuredModels.length ? provider.featuredModels : provider.models
    const shown = shortlist.slice(0, MODELS_SHOWN)
    const rest = provider.models.length - shown.length
    const rows = shown.map((id) => {
      // A list price is Hermes's, printed as it sent it; failing that, the rate this model's own
      // spend works out to, said out loud as measured. With neither, the row says nothing about money.
      const measured = measuredPriceOf(view.modelSpend, id)
      const price = priceLabel({ list: provider.pricing[id], measuredPerMtok: measured })
      const capability = provider.capabilities[id]
      const facts = [price, visionLabel(capability)]
      if (capability?.contextWindow) facts.push(`${spaced(capability.contextWindow)} tokens`)
      return `        <tr><td>${esc(id)}</td><td class="muted small">${esc(facts.filter(Boolean).join(' · '))}</td></tr>`
    })

    const state = [
      provider.isCurrent ? 'in use' : '',
      provider.authenticated ? 'signed in' : 'not signed in',
      provider.authType ?? '',
      provider.freeTier === true ? 'free tier' : provider.freeTierPending ? 'free tier not fetched yet' : '',
    ].filter(Boolean)

    return `    <div class="detail">
      <h3>${esc(provider.name)}${provider.isCurrent ? ' <span class="tag">current</span>' : ''}</h3>
      <p class="muted small">${esc(state.join(' · '))}${provider.warning ? ` · ${esc(provider.warning)}` : ''}</p>
      ${
        provider.pricingPending
          ? "<p class=\"muted small\">prices not fetched yet \u2014 unless this model's own spend measures a rate, the row shows no price rather than a guess.</p>"
          : ''
      }
      ${
        rows.length
          ? `<div class="scroll"><table class="settings">
        <thead><tr><th>Model</th><th>Price per Mtok · images</th></tr></thead>
        <tbody>
${rows.join('\n')}
        </tbody>
      </table></div>`
          : '<p class="muted">This provider reports no models.</p>'
      }
      ${rest > 0 ? `<p class="muted small">and ${rest} more.</p>` : ''}
      ${provider.aliases.length ? `<p class="muted small">Also answers to: ${esc(provider.aliases.join(', '))}.</p>` : ''}
      ${
        provider.unavailableModels.length
          ? `<p class="muted small">Not available here: ${esc(provider.unavailableModels.slice(0, 20).join(', '))}.</p>`
          : ''
      }
    </div>`
  })

  return `<section id="models">
  <h2>Models</h2>
  <p class="muted">What Hermes offers, with its own prices and capabilities. A price Hermes has not
  fetched is shown as unknown; only a model Hermes calls free is free.</p>
  ${blocks.length ? blocks.join('\n') : '<p class="muted">This Hermes reports no providers.</p>'}
</section>`
}

function renderMemory(view: View): string {
  if (view.memoryError) {
    return `<section id="memory">
  <h2>Memory</h2>
  <p class="bad">${esc(view.memoryError)}</p>
  <p class="muted">Memory is read and written through the dashboard's own routes, so it needs a
  dashboard sign-in; a local gateway ticket is not enough.</p>
</section>`
  }

  const entries = view.memory?.entries ?? []
  const forms = entries
    .map(
      (entry) => `    <form class="entry" data-api="/api/memory/edit" data-done="Saved.">
      <div class="muted small">${esc(entry.source === 'profile' ? 'about you' : 'memory')} · <code>${esc(entry.id)}</code></div>
      <textarea name="text" rows="3" aria-label="The entry">${esc(entry.text)}</textarea>
      <input type="hidden" name="agent" value="${esc(view.agent)}">
      <input type="hidden" name="id" value="${esc(entry.id)}">
      <div class="actions">
        <button type="submit">Save</button>
        <button type="submit" class="quiet" data-api="/api/memory/forget" data-done="Forgotten.">Forget</button>
      </div>
    </form>`,
    )
    .join('\n')

  return `<section id="memory">
  <h2>Memory</h2>
  <p class="muted">What <strong>${esc(view.agent || 'this agent')}</strong> remembers. An edit replaces
  the entry; forgetting deletes it.</p>
  <form method="get" action="/" class="inline">
    <input type="hidden" name="agent" value="${esc(view.agent)}">
    <input type="search" name="q" value="${esc(view.query ?? '')}" placeholder="Filter entries" aria-label="Filter memory entries">
    <button type="submit">Filter</button>
  </form>
  ${entries.length ? forms : `<p class="muted">${view.query ? `Nothing matches ${esc(view.query)}.` : 'This agent remembers nothing yet.'}</p>`}
  ${view.memory?.hasMore ? '<p class="muted">Only the first entries are shown; filter to narrow it down.</p>' : ''}
</section>`
}

function renderMessaging(view: View): string {
  if (view.platformsError) {
    return `<section id="messaging">
  <h2>Messaging</h2>
  <p class="bad">${esc(view.platformsError)}</p>
  <p class="muted">Messaging is set up through the dashboard's own routes, so it needs a dashboard
  sign-in; a local gateway ticket is not enough.</p>
</section>`
  }

  const rows = view.platforms.map((platform) => {
    const href = `/?agent=${encodeURIComponent(view.agent)}&platform=${encodeURIComponent(platform.id)}`
    return `      <tr>
        <td><a href="${esc(href)}">${esc(platform.label)}</a>${platform.description ? `<div class="muted small">${esc(platform.description)}</div>` : ''}
          <div class="muted small">${esc(platform.summary)}</div></td>
        <td>
          <form data-api="/api/messaging/enable" data-done="Saved.">
            <input type="hidden" name="platform" value="${esc(platform.id)}">
            <input type="hidden" name="agent" value="${esc(view.agent)}">
            <label class="switch"><input type="checkbox" name="enabled" value="true"${platform.enabled ? ' checked' : ''} data-submit-on-change><span>${platform.enabled ? 'on' : 'off'}</span></label>
          </form>
        </td>
        <td>${platform.needs.length ? esc(platform.needs.join(', ')) : '<span class="muted">nothing</span>'}</td>
      </tr>`
  })

  return `<section id="messaging">
  <h2>Messaging</h2>
  <p class="muted">Hermes does the sending. Switching a platform on saves the setting; a gateway
  restart may be needed before it answers.</p>
  ${view.platforms.length ? `<div class="scroll"><table>
    <thead><tr><th>Platform</th><th>On</th><th>Needs</th></tr></thead>
    <tbody>
${rows.join('\n')}
    </tbody>
  </table></div>` : '<p class="muted">This Hermes reports no messaging platforms.</p>'}
${view.selected ? renderPlatform(view) : '<p class="muted">Choose a platform for its setup and who may talk to the agent.</p>'}
</section>`
}

function renderPlatform(view: View): string {
  const platform = view.selected as Platform
  const fields = platform.fields
    .map(
      (field) =>
        `      <tr><td>${esc(field.label)}</td><td>${field.set ? 'set' : 'not set'}</td><td class="muted small">${esc(
          [field.required ? 'required' : 'optional', field.secret ? 'write-only' : '', field.list ? 'a list' : ''].filter(Boolean).join(', '),
        )}</td></tr>`,
    )
    .join('\n')

  const pairing = view.pairStep
    ? `    <div class="pairing" data-pairing="${esc(platform.id)}">
      <p>${esc(pairingLine(view.pairing?.state ?? 'waiting'))}</p>
      ${pairing.link ? `<p>Open <a href="${esc(href(pairing.link) ?? '#')}">${esc(pairing.link)}</a></p>` : ''}
      ${pairing.code ? `<p>Code <code>${esc(pairing.code)}</code></p>` : ''}
      ${pairing.kind === 'qr' && pairing.qr ? `<pre class="qr">${esc(pairing.qr)}</pre>` : ''}
      <form data-api="/api/messaging/cancel" data-done="Stopped waiting.">
        <input type="hidden" name="platform" value="${esc(platform.id)}">
        <input type="hidden" name="agent" value="${esc(view.agent)}">
        <input type="hidden" name="handle" value="${esc(view.handle ?? '')}">
        <button type="submit" class="quiet">Stop waiting</button>
      </form>
    </div>`
    : `    <form data-api="/api/messaging/pair" data-done="Setup started.">
      <input type="hidden" name="platform" value="${esc(platform.id)}">
      <input type="hidden" name="agent" value="${esc(view.agent)}">
      <button type="submit">Set up ${esc(platform.label)}</button>
    </form>`

  return `  <div class="detail">
    <h3>${esc(platform.label)}</h3>
    <dl class="facts">
      <dt>State</dt><dd>${esc(platform.summary)}</dd>
      <dt>Needs</dt><dd>${platform.needs.length ? esc(platform.needs.join(', ')) : 'nothing'}</dd>
    </dl>
${fields ? `    <div class="scroll"><table class="settings"><thead><tr><th>Setting</th><th>Value</th><th></th></tr></thead><tbody>\n${fields}\n    </tbody></table></div>` : ''}
${pairing}
${renderSenders(view)}
  </div>`
}

function renderSenders(view: View): string {
  const senders = view.senders
  if (view.sendersError) return `    <p class="bad">${esc(view.sendersError)}</p>`
  if (!senders) return ''

  const form = (kind: 'allow' | 'block', id: string, requestId: string, label: string): string => `        <form data-api="/api/messaging/sender" data-done="Saved.">
          <input type="hidden" name="platform" value="${esc(senders.platform)}">
          <input type="hidden" name="agent" value="${esc(view.agent)}">
          <input type="hidden" name="action" value="${kind}">
          <input type="hidden" name="id" value="${esc(id)}">
          <input type="hidden" name="requestId" value="${esc(requestId)}">
          <button type="submit"${kind === 'block' ? ' class="quiet"' : ''}>${esc(label)}</button>
        </form>`

  const approved = senders.approved
    .map(
      (person) => `      <li>${esc(person.name || '(no name)')} <span class="muted small">${esc(person.id)}</span>
${form('block', person.id, '', 'Revoke')}
      </li>`,
    )
    .join('\n')
  const pending = senders.pending
    .map(
      (person) => `      <li>${esc(person.name || '(no name)')} <span class="muted small">${esc(person.id)}${
        person.waitingMinutes === undefined ? '' : ` · waiting ${esc(String(person.waitingMinutes))}m`
      }</span>
${form('allow', person.id, person.requestId, 'Approve')}
      </li>`,
    )
    .join('\n')

  return `    <div class="senders">
      <h4>Who may talk to the agent</h4>
      ${senders.approved.length || senders.pending.length ? `<ul class="list">\n${approved}\n${pending}\n      </ul>` : '<p class="muted">Nobody yet. Approving a waiting request lets that person in.</p>'}
    </div>`
}

// ── Small readers ───────────────────────────────────────────────────────────

async function profileListOf(api: HermesApi): Promise<Agent[]> {
  // The socket roster, not the richer `profiles.list` view: this page shows names, models and the
  // last chat, and the plain roster is the one every gateway carries.
  return api.agents()
}

function chosenAgent(url: URL, agents: Agent[], saved?: string): string {
  const typed = url.searchParams.get('agent')?.trim()
  if (typed) return typed
  if (saved) return saved
  const preferred = agents.find((agent) => agent.isDefault) ?? agents[0]
  return preferred?.name ?? 'default'
}

function limitOf(url: URL): number {
  const raw = Number(url.searchParams.get('limit'))
  return Number.isInteger(raw) && raw > 0 && raw <= 100 ? raw : CHATS
}

function daysOf(url: URL): number {
  const raw = Number(url.searchParams.get('days'))
  return Number.isInteger(raw) && raw > 0 && raw <= 365 ? raw : DAYS
}

/** One day of spend, read from the row Hermes sends without trusting its shape. */
type DaySpend = {
  day: string
  tokensIn: number
  tokensOut: number
  cacheRead: number
  reasoning: number
  estimatedCost: number
  actualCost: number
  sessions: number
  apiCalls: number
}

function dayRows(value: unknown): DaySpend[] {
  const rows = Array.isArray(value) ? value.filter(isRecord) : []
  return rows.map((row) => ({
    day: str(row.day) ?? '',
    tokensIn: numOf(row.input_tokens) ?? 0,
    tokensOut: numOf(row.output_tokens) ?? 0,
    cacheRead: numOf(row.cache_read_tokens) ?? 0,
    reasoning: numOf(row.reasoning_tokens) ?? 0,
    estimatedCost: numOf(row.estimated_cost) ?? 0,
    actualCost: numOf(row.actual_cost) ?? 0,
    sessions: numOf(row.sessions) ?? 0,
    apiCalls: numOf(row.api_calls) ?? 0,
  }))
}

function totalsOf(value: unknown): DaySpend & { total: true } {
  const row = isRecord(value) ? value : {}
  return {
    total: true,
    day: 'total',
    tokensIn: numOf(row.total_input) ?? 0,
    tokensOut: numOf(row.total_output) ?? 0,
    cacheRead: numOf(row.total_cache_read) ?? 0,
    reasoning: numOf(row.total_reasoning) ?? 0,
    estimatedCost: numOf(row.total_estimated_cost) ?? 0,
    actualCost: numOf(row.total_actual_cost) ?? 0,
    sessions: numOf(row.total_sessions) ?? 0,
    apiCalls: numOf(row.total_api_calls) ?? 0,
  }
}

function numOf(value: unknown): number | undefined {
  return typeof value === 'number' && Number.isFinite(value) ? value : undefined
}

/**
 * What a chat's prompt is made of, as Hermes measures it. Hermes drops a category it found nothing
 * in, and answers an all-zero breakdown for a chat it never measured, so both a missing part and a
 * zero are reported as "not measured" rather than drawn as an empty slice of the window.
 */
type ContextInfo = {
  parts: { id: string; label: string; tokens: number }[]
  used?: number
  max?: number
  estimated: boolean
  source?: string
}

function contextOf(value: Record<string, unknown>): ContextInfo {
  const rows = Array.isArray(value.categories) ? value.categories.filter(isRecord) : []
  const parts = rows
    .map((row) => ({
      id: str(row.id) ?? '',
      label: str(row.label) ?? str(row.id) ?? 'part',
      tokens: numOf(row.tokens) ?? 0,
    }))
    // A zero row is something every chat has and Hermes measured as empty; the rest are left out.
    .filter((part) => part.tokens > 0 || part.id === 'conversation')

  const used = numOf(value.context_used)
  const max = numOf(value.context_max)
  return {
    parts,
    used: used && used > 0 ? used : undefined,
    max: max && max > 0 ? max : undefined,
    estimated: value.context_estimated === true,
    source: str(value.context_source),
  }
}

/** The parts Hermes sends, in its display order, so a missing one can be named. */
const CONTEXT_PARTS = [
  'system_prompt',
  'tool_definitions',
  'rules',
  'skills',
  'mcp',
  'subagent_definitions',
  'memory',
  'conversation',
]

function messagesOf(history: { messages?: unknown[] }): { role: string; text: string }[] {
  const rows = Array.isArray(history.messages) ? history.messages : []
  const out: { role: string; text: string }[] = []
  for (const row of rows) {
    if (!isRecord(row)) continue
    const text = contentOf(row.content)
    if (!text) continue
    out.push({ role: typeof row.role === 'string' ? row.role : 'message', text })
  }
  return out.slice(-MESSAGES)
}

/** A message body is a string, or the parts Hermes stores for a multimodal turn. */
function contentOf(value: unknown): string {
  if (typeof value === 'string') return value.trim()
  if (!Array.isArray(value)) return ''
  return value
    .filter(isRecord)
    .map((part) => (typeof part.text === 'string' ? part.text : ''))
    .join('\n')
    .trim()
}

function required(input: Record<string, unknown>, name: string): string {
  const value = str(input[name])?.trim()
  if (!value) throw new RequestError(`That request needs ${name}.`)
  return value
}

function profileOf(input: Record<string, unknown>): { profile?: string } {
  const profile = str(input.agent)?.trim()
  return profile ? { profile } : {}
}

function describeAuth(auth: Auth['mode'], username?: string): string {
  if (auth === 'token') return 'a dashboard session token'
  if (auth === 'password') return `the dashboard account ${username ?? '(unnamed)'}`
  return "this machine's gateway (a local ticket)"
}

function probeLine(report: ProbeReport): string {
  const signIn =
    report.needed === 'none'
      ? 'no sign-in needed'
      : report.needed === 'sso'
        ? 'browser SSO only, which this build does not do'
        : `asks for ${report.needed === 'token' ? 'a session token' : report.needed === 'password' ? 'a dashboard account' : report.needed}`
  return `Hermes ${report.version}, ${signIn}, ${healthLine(report)}`
}

function gatewayLine(report: ProbeReport): string {
  if (report.gatewayRunning === true) return 'running'
  if (report.gatewayRunning === false) return 'not running'
  return 'not reported'
}

function healthLine(report: ProbeReport): string {
  if (!report.components.length) return 'nothing reported about its components'
  const bad = report.components.filter((component) => !component.ok)
  if (!bad.length) return `all ${report.components.length} parts healthy`
  return bad.map((component) => `${component.name}: ${component.detail ?? 'not healthy'}`).join(', ')
}

function pairingLine(state: string): string {
  if (state === 'connected') return 'Connected. Hermes has saved the account.'
  if (state === 'expired') return 'This setup ran out of time. Start it again.'
  if (state === 'failed') return 'This setup did not finish. Start it again.'
  return 'Waiting for you to finish on the platform. This page checks every few seconds.'
}

function envOverride(): string | undefined {
  const env = process.env
  if (env.VOUY_HERMES_URL) return 'VOUY_HERMES_URL'
  if (env.VOUY_HERMES_TOKEN) return 'VOUY_HERMES_TOKEN'
  if (env.VOUY_HERMES_USERNAME) return 'VOUY_HERMES_USERNAME'
  return undefined
}

function probeDoc(report: ProbeReport): Record<string, unknown> {
  return {
    url: report.url,
    version: report.version,
    authRequired: report.authRequired,
    needed: report.needed,
    authProviders: report.authProviders,
    gatewayRunning: report.gatewayRunning ?? null,
    healthy: report.healthy,
    components: report.components,
  }
}

function when(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds <= 0) return '—'
  const iso = new Date(seconds * 1000).toISOString()
  return `${iso.slice(0, 10)} ${iso.slice(11, 16)}`
}

function clip(text: string, width: number): string {
  return text.length > width ? `${text.slice(0, width - 1)}…` : text
}

/** Thousands separated, because a token count is read by its digits. */
function spaced(value: number): string {
  return String(Math.round(value)).replace(/\B(?=(\d{3})+(?!\d))/g, ',')
}

/** Dollars, with enough places to show a small day's cost as something other than zero. */
function money(value: number): string {
  if (!Number.isFinite(value) || value <= 0) return '—'
  return value >= 0.01 ? `$${value.toFixed(2)}` : `$${value.toFixed(4)}`
}

function percentOf(part: number, whole: number): string {
  if (whole <= 0) return 'not known'
  const share = (part / whole) * 100
  return `${share >= 10 ? Math.round(share) : share.toFixed(1)}%`
}

/** Hermes wraps each hit in `>>>like this<<<`; in a document that is emphasis, escaped as always. */
function markedHtml(text: string): string {
  let out = ''
  let at = 0
  const marks = />>>([\s\S]*?)<<</g
  for (let match = marks.exec(text); match; match = marks.exec(text)) {
    out += esc(text.slice(at, match.index)) + `<b>${esc(match[1])}</b>`
    at = match.index + match[0].length
  }
  return out + esc(text.slice(at))
}

/** Only links the platforms actually hand out, so a payload cannot become a script: URL. */
function href(value: string): string | undefined {
  return /^(https?:\/\/|tg:\/\/|whatsapp:\/\/)/i.test(value.trim()) ? value.trim() : undefined
}

function plain(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null
}

function str(value: unknown): string | undefined {
  return typeof value === 'string' ? value : undefined
}

/** Escape everything that came from outside: Hermes, the config file, or the person typing. */
function esc(value: unknown): string {
  return String(value ?? '')
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;')
}

// ── The page's own style and script ─────────────────────────────────────────

// One document, so the style and the script travel with it: no asset requests, no fonts, no
// framework. Dark and light follow the browser, and every block stacks on a narrow window.
const STYLE = `:root {
  color-scheme: light dark;
  --bg: #fbfbfc; --panel: #ffffff; --ink: #15171c; --muted: #5c6470; --line: #dfe3e9;
  --accent: #2450c8; --bad: #a02118; --good: #1a6b3c; --warn: #8a5a00;
}
@media (prefers-color-scheme: dark) {
  :root {
    --bg: #101216; --panel: #171a20; --ink: #e7eaf0; --muted: #9aa3b1; --line: #272d37;
    --accent: #8bacff; --bad: #ff9a8f; --good: #86d7a4; --warn: #f0c274;
  }
}
* { box-sizing: border-box; }
body {
  margin: 0; background: var(--bg); color: var(--ink);
  font: 15px/1.55 -apple-system, BlinkMacSystemFont, "Segoe UI", system-ui, sans-serif;
}
header, main { max-width: 62rem; margin: 0 auto; padding: 0 1rem; }
header { padding-top: 1.5rem; }
h1 { font-size: 1.35rem; margin: 0 0 .35rem; }
h2 { font-size: 1.05rem; margin: 0 0 .5rem; }
h3 { font-size: .95rem; margin: 0 0 .5rem; }
h4 { font-size: .85rem; margin: .9rem 0 .35rem; text-transform: uppercase; letter-spacing: .04em; color: var(--muted); }
section { background: var(--panel); border: 1px solid var(--line); border-radius: 10px; padding: 1rem 1.1rem; margin: 1rem 0; }
p { margin: .35rem 0 .6rem; }
.muted { color: var(--muted); }
.small { font-size: .82rem; }
.bad { color: var(--bad); }
.warn { color: var(--warn); }
.notice { min-height: 1.4em; font-weight: 600; }
.facts { display: grid; grid-template-columns: max-content 1fr; gap: .25rem 1rem; margin: .4rem 0 .8rem; }
.facts dt { color: var(--muted); }
.facts dd { margin: 0; overflow-wrap: anywhere; }
.field { margin: .5rem 0; }
.field label { display: block; font-size: .85rem; color: var(--muted); margin-bottom: .15rem; }
input[type=text], input[type=password], input[type=search], input:not([type]), textarea {
  width: 100%; padding: .45rem .55rem; border: 1px solid var(--line); border-radius: 7px;
  background: var(--bg); color: var(--ink); font: inherit;
}
textarea { font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: .85rem; }
.check { display: flex; gap: .45rem; align-items: center; margin: .35rem 0; font-size: .9rem; }
.actions { display: flex; gap: .5rem; flex-wrap: wrap; margin-top: .6rem; }
button {
  padding: .4rem .8rem; border: 1px solid transparent; border-radius: 7px; cursor: pointer;
  background: var(--accent); color: #fff; font: inherit; font-size: .9rem;
}
button.quiet { background: transparent; color: var(--accent); border-color: var(--line); }
@media (prefers-color-scheme: dark) { button { color: #10121a; } }
table { width: 100%; border-collapse: collapse; font-size: .9rem; }
th, td { text-align: left; padding: .4rem .5rem; border-bottom: 1px solid var(--line); vertical-align: top; }
th { color: var(--muted); font-weight: 600; font-size: .8rem; text-transform: uppercase; letter-spacing: .03em; }
.scroll { overflow-x: auto; }
.tag { font-size: .7rem; text-transform: uppercase; letter-spacing: .04em; color: var(--muted); border: 1px solid var(--line); border-radius: 999px; padding: 0 .4rem; }
.list { list-style: none; margin: 0; padding: 0; }
.list li { padding: .45rem .5rem; border-bottom: 1px solid var(--line); }
.list li.on { background: color-mix(in srgb, var(--accent) 12%, transparent); border-radius: 7px; }
.list li a { color: var(--accent); text-decoration: none; }
.split { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 1.3fr); gap: 1rem; }
.transcript .message { border-left: 2px solid var(--line); padding: 0 0 .6rem .7rem; margin-bottom: .6rem; overflow-wrap: anywhere; }
.entry { border: 1px solid var(--line); border-radius: 8px; padding: .6rem; margin: .6rem 0; }
.inline { display: flex; gap: .5rem; margin: .4rem 0 .8rem; }
.inline input { flex: 1 1 auto; }
.detail { border-top: 1px solid var(--line); margin-top: 1rem; padding-top: .8rem; }
.pairing { border: 1px solid var(--line); border-radius: 8px; padding: .6rem; margin: .6rem 0; }
.qr { white-space: pre-wrap; overflow-wrap: anywhere; font-size: .8rem; background: var(--bg); padding: .5rem; border-radius: 6px; }
.switch { display: inline-flex; align-items: center; gap: .4rem; font-size: .85rem; }
code { font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: .82rem; overflow-wrap: anywhere; }
a { color: var(--accent); }
@media (max-width: 40rem) {
  .split { grid-template-columns: minmax(0, 1fr); }
  .facts { grid-template-columns: minmax(0, 1fr); gap: .1rem 0; }
  .facts dt { margin-top: .4rem; }
  section { padding: .85rem; }
}`

const SCRIPT = `const notice = document.getElementById('notice')
const show = (text, bad) => {
  notice.textContent = text
  notice.className = bad ? 'notice bad' : 'notice'
}
document.addEventListener('submit', async (event) => {
  const form = event.target
  if (!form || !form.dataset || !form.dataset.api) return
  const submitter = event.submitter
  event.preventDefault()
  const endpoint = (submitter && submitter.dataset.api) || form.dataset.api
  const reload = !(submitter && submitter.dataset.reload === 'false') && form.dataset.reload !== 'false'
  const payload = Object.fromEntries(new FormData(form).entries())
  try {
    const answer = await fetch(endpoint, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(payload)
    }).then((response) => response.json())
    if (!answer.ok) {
      show(answer.error, true)
      return
    }
    const detail = answer.data && answer.data.summary ? answer.data.summary : form.dataset.done || 'Done.'
    show(detail)
    if (reload) setTimeout(() => location.reload(), 450)
  } catch (error) {
    show('The page could not reach its own server. Is \`vouy-hermes settings\` still running?', true)
  }
})
document.addEventListener('change', (event) => {
  const box = event.target
  if (box && box.matches && box.matches('[data-submit-on-change]') && box.form) box.form.requestSubmit()
})
const pairing = document.querySelector('[data-pairing]')
if (pairing) {
  const timer = setInterval(async () => {
    try {
      const url = '/api/messaging/pairing?platform=' + encodeURIComponent(pairing.dataset.pairing)
      const answer = await fetch(url).then((response) => response.json())
      if (!answer.ok || !answer.data.pairing) return
      const status = answer.data.pairing.status
      if (status && status.state !== 'waiting') {
        clearInterval(timer)
        location.reload()
      }
    } catch (error) {
      clearInterval(timer)
    }
  }, 3000)
}`
