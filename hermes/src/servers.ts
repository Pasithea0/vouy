// The servers a person has saved, and the ones answering on this machine or its network.
//
// Two files, two jobs. `~/.vouy/servers.json` is the list Vouy's server page shows: a name for each
// address and the way in. `~/.vouy/hermes.json` is the single connection the rest of the app starts
// on. `use` is the only place they meet — it copies the chosen address and credential across,
// because that is what `resolveConnection()` already reads, so choosing a server is the whole step
// and nothing is left for the person to do afterwards.
//
// Discovery never guesses and never tries a credential. It asks each address what it is and says
// what a person would need to get in; an address that does not answer is not listed at all. The
// one exception is a fingerprint it can prove without a secret: a dashboard that signs nobody in
// says so in `/api/status`.

import { spawn } from 'node:child_process'
import { createSocket } from 'node:dgram'
import { mkdirSync, readFileSync, renameSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { loadConfig, normalizeUrl, saveConfig, stateDir, type Auth } from './config.ts'
import { localMinter, probe as probeHermes, type ProbeReport } from './connect.ts'

/** A way in. `key` is stored for the person but has no mode of its own in the connection layer. */
export type ServerAuth = Auth | { mode: 'key'; key: string }

/** One saved server: the name a person chose, the address, and the way in. */
export type Server = { name: string; url: string; auth: ServerAuth }

/** The file as it is written: the list, and which of them Vouy starts on. */
export type Store = { servers: Server[]; current: string | null }

/** The way in, as every verb and every page says it: never the credential itself. */
export type AuthWord = 'ticket' | 'password' | 'token' | 'key'

/** One saved server as it is shown: what it is called, where it is, and whether it is in use. */
export type Row = { name: string; url: string; auth: AuthWord; current: boolean; username?: string }

/**
 * Ports worth asking on: Hermes's socket gateway, the dashboard beside it, and the port a bundled
 * front end such as Murmur serves. A person who moved one of them can say so with `--host`.
 */
const PORTS = [9119, 9120, 18789]

/** The whole scan stops here unless `--timeout` says otherwise. */
const SCAN_BUDGET_MS = 3_000

/** One address gets a slice of it: a host that is not there must not hold up the rest. */
const PER_PROBE_MS = 700

/** How long the mDNS browse may take, inside the same budget. */
const AVAHI_MS = 1_200

/** The dashboard that wraps a Hermes is named in its own page; that is all we read it for. */
const MURMUR = /murmur/i

// ── The saved list ───────────────────────────────────────────────────────────

export function storePath(): string {
  return join(stateDir(), 'servers.json')
}

/**
 * Read the store from JSON text. A row missing a name, an address or a known way in is dropped:
 * a list the page cannot render is worse than a shorter one.
 */
export function readStore(text: string | null): Store {
  if (!text) return { servers: [], current: null }
  let parsed: unknown
  try {
    parsed = JSON.parse(text)
  } catch {
    return { servers: [], current: null }
  }
  const body = record(parsed)
  const servers: Server[] = []
  const seen = new Set<string>()
  for (const raw of Array.isArray(body.servers) ? body.servers : []) {
    const row = record(raw)
    const name = str(row.name)
    const address = str(row.url)
    const auth = authOf(row.auth)
    if (!name || !address || !auth || seen.has(name)) continue
    let url: string
    try {
      url = normalizeUrl(address)
    } catch {
      continue
    }
    seen.add(name)
    servers.push({ name, url, auth })
  }
  const current = str(body.current)
  return { servers, current: current && seen.has(current) ? current : null }
}

export function loadStore(): Store {
  try {
    return readStore(readFileSync(storePath(), 'utf8'))
  } catch {
    return { servers: [], current: null }
  }
}

/** Written the way the config is: a temp file, 0600, then a rename, so no credential is readable. */
export function saveStore(store: Store): void {
  const path = storePath()
  mkdirSync(dirname(path), { recursive: true })
  const tmp = `${path}.tmp`
  const body = { servers: store.servers, current: store.current }
  writeFileSync(tmp, `${JSON.stringify(body, null, 2)}\n`, { mode: 0o600 })
  renameSync(tmp, path)
}

/** Add a server, or replace the one with the same name in place: saving a host twice is a fix. */
export function withServer(store: Store, server: Server): Store {
  const at = store.servers.findIndex((row) => row.name === server.name)
  const servers = at >= 0 ? store.servers.map((row, index) => (index === at ? server : row)) : [...store.servers, server]
  return { servers, current: store.current }
}

/** Drop a server; if it was the one in use, nothing is in use. */
export function withoutServer(store: Store, name: string): Store {
  return {
    servers: store.servers.filter((row) => row.name !== name),
    current: store.current === name ? null : store.current,
  }
}

export function find(store: Store, name: string): Server | undefined {
  return store.servers.find((row) => row.name === name)
}

/**
 * Point Vouy at a saved server. The list holds the names; `hermes.json` is what the app actually
 * starts with, so the chosen address and way in are mirrored there as part of the same step.
 */
export function use(name: string): Store {
  const store = loadStore()
  const server = find(store, name)
  if (!server) throw new Error(`No server called "${name}" is saved.`)
  mirror(server)
  const next: Store = { servers: store.servers, current: name }
  saveStore(next)
  return next
}

/**
 * Forget a saved server. Removing the one in use also clears where Vouy starts, so the app cannot
 * open onto an address the person has just taken off the list.
 */
export function remove(name: string): Store {
  const store = loadStore()
  if (!find(store, name)) throw new Error(`No server called "${name}" is saved.`)
  if (store.current === name) saveConfig({ ...loadConfig(), url: undefined, auth: undefined })
  const next = withoutServer(store, name)
  saveStore(next)
  return next
}

/** Add or replace one server and write the list, without touching which one is in use. */
export function save(server: Server): Store {
  const next = withServer(loadStore(), server)
  saveStore(next)
  return next
}

/** The store as the verbs show it: an address, a way in by name, and what is in use. */
export function list(): { servers: Row[]; current: string | null } {
  const store = loadStore()
  return {
    servers: store.servers.map((server) => {
      const row: Row = {
        name: server.name,
        url: server.url,
        auth: authWord(server.auth),
        current: server.name === store.current,
      }
      // A dashboard account is worth naming; its password never is.
      if (server.auth.mode === 'password') row.username = server.auth.username
      return row
    }),
    current: store.current,
  }
}

/**
 * Copy one server into `hermes.json`, the single connection the rest of the app reads. A local
 * server saves no address, for the same reason `connect --local` does not: the gateway's port can
 * move, and its own ticket is what finds it again.
 */
function mirror(server: Server): void {
  saveConfig({
    ...loadConfig(),
    url: server.auth.mode === 'local' ? undefined : server.url,
    auth: configAuth(server.auth),
  })
}

/**
 * The credential in a shape `hermes.json` can hold. A key has no mode of its own in the connection
 * layer: the only credential this build presents by itself is the session-token header, so that is
 * where a key goes. A Hermes that wants something else refuses it, and says so in one line.
 */
function configAuth(auth: ServerAuth): Auth {
  return auth.mode === 'key' ? { mode: 'token', token: auth.key } : auth
}

/** The way in, as a word. A local server is reached with a ticket, so that is what it says. */
export function authWord(auth: ServerAuth): AuthWord {
  if (auth.mode === 'local') return 'ticket'
  return auth.mode
}

function authOf(value: unknown): ServerAuth | null {
  const row = record(value)
  switch (row.mode) {
    case 'local':
      return { mode: 'local' }
    case 'token': {
      const token = str(row.token)
      return token ? { mode: 'token', token } : null
    }
    case 'password': {
      const username = str(row.username)
      const password = str(row.password)
      return username && password ? { mode: 'password', username, password } : null
    }
    case 'key': {
      const key = str(row.key)
      return key ? { mode: 'key', key } : null
    }
    default:
      return null
  }
}

// ── What answered ────────────────────────────────────────────────────────────

/** One address that answered, described the way the server page shows it. */
export type Candidate = {
  url: string
  /** `Hermes 1.0.8`, `Murmur`, or the host that answered. */
  label: string
  kind: 'hermes' | 'murmur' | 'unknown'
  version: string | null
  auth: AuthWord | 'none'
  /** One phrase for what a person would have to hand over. */
  needs: string
}

/** What `probe` answers about one address: whether anything is there, and what it would take. */
export type Target = {
  reachable: boolean
  url: string
  version: string | null
  kind: 'hermes' | 'murmur' | 'unknown'
  auth: AuthWord | 'none'
  error: string | null
}

/** One row of `avahi-browse`: what a service calls itself, and where it is. */
export type MdnsRow = { name: string; host: string; port: number }

/**
 * Everything discovery touches outside its own logic. Every field has a real default, so a test
 * can hand it a table of answers instead of a network, a ticket minter or a clock.
 */
export type DiscoverOptions = {
  /** The whole run's budget in ms (3000). */
  timeout?: number
  /** Extra hosts to ask beside this machine, its LAN address and `umbrel.local`. */
  hosts?: string[]
  probe?: (url: string) => Promise<ProbeReport>
  /** The page at `/`, which is where the one signature a Hermes never gives can be read. */
  root?: (url: string) => Promise<string | null>
  /** This machine's gateway origin, from the same ticket minter a local connection uses. */
  gateway?: () => Promise<string | null>
  /** The saved servers, in the order they were added. */
  saved?: () => Server[]
  /** mDNS rows, from `avahi-browse` when the machine has it. */
  avahi?: () => Promise<MdnsRow[]>
  /** This machine's LAN address. */
  lan?: () => string | null
}

/**
 * Everyone who answers right now: first this machine's own gateway (the one answer that needs no
 * credential at all), then the saved servers, then this machine and its network, then whatever
 * advertised itself over mDNS. Deduped by address, so one Hermes found three ways is one row.
 */
export async function discover(options: DiscoverOptions = {}): Promise<Candidate[]> {
  const budget = options.timeout ?? SCAN_BUDGET_MS
  const perProbe = Math.max(1, Math.min(PER_PROBE_MS, budget))
  const probe = options.probe ?? ((url: string) => probeHermes(url, { timeout: perProbe }))
  const root = options.root ?? ((url: string) => rootPage(url, perProbe))
  const lan = options.lan ?? lanAddress
  const saved = (options.saved ?? (() => loadStore().servers))()
  const stored = new Map(saved.map((server) => [server.url, server]))
  const deadline = Date.now() + budget

  /** One address, asked without a credential. `null` when nothing is there. */
  async function ask(url: string, ticket: boolean, named?: string): Promise<Candidate | null> {
    let base: string
    try {
      base = normalizeUrl(url)
    } catch {
      return null
    }
    try {
      const report = await probe(base)
      const key = stored.get(base)?.auth.mode === 'key'
      return hermesCandidate(report, { ticket, key: key && report.authRequired })
    } catch {
      // Not a Hermes. `/` is the only thing left to read without a credential.
    }
    const page = await root(base).catch(() => null)
    if (page === null) return null
    if (MURMUR.test(page) || (named !== undefined && MURMUR.test(named))) return murmurCandidate(base, named)
    return {
      url: base,
      label: named ?? hostOf(base),
      kind: 'unknown',
      version: null,
      auth: 'none',
      needs: 'answers, but not as Hermes',
    }
  }

  // The ticket minter is a child process and can be the slowest thing in the scan, so it is
  // started here and waited for beside the probes: on a machine where `hermes` starts quickly its
  // answer is the first row, and on a slow one the sweep has usually found the same gateway by
  // address. Either way discovery wants the address it serves, not a credential.
  const ticketWork = within(options.gateway ?? localGateway, budget, null)

  const hosts = unique([
    '127.0.0.1',
    ...(options.hosts ?? []).map(hostOf).filter(Boolean),
    lan() ?? '',
    'umbrel.local',
  ])
  const sweep = addresses(hosts)

  // mDNS costs wall-clock before the probes start, so it only runs when there is room for both.
  const mdns =
    budget - perProbe >= AVAHI_MS
      ? await within(options.avahi ?? (() => browseAvahi(AVAHI_MS)), Math.min(AVAHI_MS + 200, deadline - Date.now()), [] as MdnsRow[])
      : []

  // Everything worth asking, in the order a person would trust it, each address once: a saved
  // server on this machine is the sweep's address under another name.
  const targets: { url: string; named?: string }[] = []
  const queued = new Set<string>()
  const queue = (url: string, named?: string) => {
    let base: string
    try {
      base = normalizeUrl(url)
    } catch {
      return
    }
    if (queued.has(base)) return
    queued.add(base)
    targets.push({ url: base, named })
  }
  for (const server of saved) queue(server.url)
  for (const url of sweep) queue(url)
  for (const row of mdns) queue(`http://${row.host.replace(/\.$/, '')}:${row.port}`, row.name)

  // The budget is hard: an address that has not answered by the deadline is not there, however
  // long its socket would have taken to say so.
  const left = Math.max(1, deadline - Date.now())
  const [ticket, answers] = await Promise.all([
    ticketWork,
    Promise.all(targets.map((target) => within(() => ask(target.url, false, target.named), left, null))),
  ])

  const found: Candidate[] = []
  const seen = new Set<string>()
  for (const candidate of answers) {
    if (!candidate || seen.has(candidate.url)) continue
    seen.add(candidate.url)
    found.push(candidate)
  }

  if (ticket) {
    // This machine's own gateway, and the one row that needs no credential at all. The scan has
    // normally asked the same address already; the ticket says what it is for, so it leads.
    let base: string | null = null
    try {
      base = normalizeUrl(ticket)
    } catch {
      base = null
    }
    if (base) {
      const at = found.findIndex((row) => row.url === base)
      if (at >= 0) found[at] = { ...found[at], auth: 'ticket', needs: 'open, on this machine' }
      else {
        const own = await within(() => ask(base as string, true), Math.max(1, deadline - Date.now()), null)
        if (own) found.unshift(own)
      }
      const first = found.findIndex((row) => row.url === base)
      if (first > 0) found.unshift(...found.splice(first, 1))
    }
  }
  return found
}

/**
 * One address, described without signing in: what a person should expect before they save it.
 * `reachable` is about the address, not about us: an open dashboard, a gated one and a front end
 * that is not Hermes all answer; only silence does not.
 */
export async function probeTarget(url: string, options: { timeout?: number; probe?: (url: string) => Promise<ProbeReport>; root?: (url: string) => Promise<string | null> } = {}): Promise<Target> {
  const perProbe = Math.max(1, Math.min(PER_PROBE_MS, options.timeout ?? SCAN_BUDGET_MS))
  const probe = options.probe ?? ((address: string) => probeHermes(address, { timeout: perProbe }))
  const root = options.root ?? ((address: string) => rootPage(address, perProbe))

  let base: string
  try {
    base = normalizeUrl(url)
  } catch {
    return { reachable: false, url, version: null, kind: 'unknown', auth: 'none', error: `"${url}" is not an address.` }
  }
  try {
    const report = await probe(base)
    return {
      reachable: true,
      url: report.url,
      version: report.version,
      kind: 'hermes',
      auth: authNeeds(report).auth,
      error: null,
    }
  } catch (error) {
    const page = await root(base).catch(() => null)
    if (page !== null) {
      const murmur = MURMUR.test(page)
      return { reachable: true, url: base, version: null, kind: murmur ? 'murmur' : 'unknown', auth: murmur ? 'password' : 'none', error: null }
    }
    return { reachable: false, url: base, version: null, kind: 'unknown', auth: 'none', error: plain(error) }
  }
}

function hermesCandidate(report: ProbeReport, options: { ticket: boolean; key: boolean }): Candidate {
  const way = options.ticket
    ? { auth: 'ticket' as const, needs: 'open, on this machine' }
    : options.key
      ? { auth: 'key' as const, needs: 'needs its key' }
      : authNeeds(report)
  return { url: report.url, label: `Hermes ${report.version}`, kind: 'hermes', version: report.version, ...way }
}

/** What a person has to hand over to get in, in the words the server page shows. */
function authNeeds(report: ProbeReport): { auth: AuthWord | 'none'; needs: string } {
  switch (report.needed) {
    case 'none':
      return { auth: 'none', needs: 'open, no sign-in needed' }
    case 'token':
      return { auth: 'token', needs: 'needs a token' }
    case 'sso':
      return { auth: 'token', needs: 'needs a token from its dashboard (browser SSO)' }
    default:
      return { auth: 'password', needs: 'needs the dashboard password' }
  }
}

/** A dashboard in front of a Hermes. Its sign-in is the password its owner gave it. */
function murmurCandidate(url: string, named?: string): Candidate {
  return {
    url,
    label: named ?? 'Murmur',
    kind: 'murmur',
    version: null,
    auth: 'password',
    needs: 'needs the dashboard password',
  }
}

/** The page at `/`, without following into an app's JavaScript: the first frame says who it is. */
async function rootPage(url: string, timeout: number): Promise<string | null> {
  try {
    const res = await fetch(`${url}/`, { redirect: 'follow', signal: AbortSignal.timeout(timeout) })
    return (await res.text()).slice(0, 64_000)
  } catch {
    return null
  }
}

// ── This machine, and the network it is on ──────────────────────────────────

/**
 * This machine's gateway, through the same minter a local connection uses: `hermes gateway
 * tickets --serve` names the origin it serves, so there is no second way of finding it to drift.
 * The minter is closed at once; discovery wants the address, not a ticket.
 */
export async function localGateway(): Promise<string | null> {
  const minter = await localMinter()
  if (!minter) return null
  const origin = minter.origin
  try {
    minter.close()
  } catch {
    // Already gone: the address is all we came for.
  }
  return origin
}

/**
 * This machine's LAN address, with no dependency and no shelling out: a UDP socket connected to a
 * public address is never sent anything, but the kernel has to pick a route for it, and the source
 * address it picked is this machine's on that route.
 */
export function lanAddress(): string | null {
  let socket: ReturnType<typeof createSocket> | undefined
  try {
    socket = createSocket('udp4')
    socket.connect(53, '8.8.8.8')
    const address = socket.address()
    if (!address || typeof address.address !== 'string') return null
    // A route that loops back says nothing about the network this machine is on.
    if (address.address === '0.0.0.0' || address.address.startsWith('127.')) return null
    return address.address
  } catch {
    return null
  } finally {
    try {
      socket?.close()
    } catch {
      // Never opened.
    }
  }
}

/**
 * mDNS, when this machine has the tool for it: `avahi-browse -rtp _http._tcp` lists what is
 * advertising a web page on the local network, one `=` line per resolved service. A machine
 * without avahi discovers nothing this way, which is fewer candidates and never an error.
 */
export function browseAvahi(timeout = AVAHI_MS): Promise<MdnsRow[]> {
  return new Promise((resolve) => {
    let child: ReturnType<typeof spawn>
    try {
      child = spawn('avahi-browse', ['-rtp', '_http._tcp'], { stdio: ['ignore', 'pipe', 'ignore'], windowsHide: true })
    } catch {
      resolve([])
      return
    }
    let text = ''
    let settled = false
    const finish = () => {
      if (settled) return
      settled = true
      clearTimeout(timer)
      try {
        child.kill()
      } catch {
        // It had already exited, which is the usual case: `-t` dumps the cache and leaves.
      }
      resolve(mdnsRows(text))
    }
    const timer = setTimeout(finish, timeout)
    timer.unref?.()
    child.stdout?.on('data', (chunk: Buffer) => {
      text += chunk.toString('utf8')
    })
    child.on('error', () => {
      settled = true
      clearTimeout(timer)
      resolve([])
    })
    child.on('close', finish)
  })
}

/**
 * `=;iface;IPv4;Name;_http._tcp;local;host.local;192.168.1.9;9120;txt…`, one per resolved service.
 * Only the four fields worth asking are read; a block or a comment line says nothing.
 */
export function mdnsRows(text: string): MdnsRow[] {
  const rows: MdnsRow[] = []
  for (const line of text.split('\n')) {
    if (!line.startsWith('=')) continue
    const fields = line.split(';')
    const name = fields[3]?.replace(/\\032/g, ' ').trim()
    const host = fields[6]?.trim()
    const port = Number(fields[8])
    if (!name || !host || !Number.isInteger(port) || port <= 0) continue
    rows.push({ name, host, port })
  }
  return rows
}

/** Every address worth asking: each host on each port, or only the port it was given with. */
function addresses(hosts: string[]): string[] {
  const out: string[] = []
  for (const host of unique(hosts.filter((entry) => entry !== ''))) {
    if (/:\d+$/.test(host)) out.push(`http://${host}`)
    else for (const port of PORTS) out.push(`http://${host}:${port}`)
  }
  return out
}

/** `http://umbrel.local:9120/` and `umbrel.local` both mean the host, with its port if it had one. */
function hostOf(value: string): string {
  return value
    .trim()
    .replace(/^https?:\/\//i, '')
    .replace(/\/.*$/, '')
    .replace(/\/$/, '')
}

// ── Small helpers ────────────────────────────────────────────────────────────

/**
 * A promise with a deadline. Discovery is worth doing quickly or not at all: an answer that
 * arrives after the budget is the same as an address that is not there.
 */
function within<T>(work: () => Promise<T>, ms: number, fallback: T): Promise<T> {
  return new Promise((resolve) => {
    let settled = false
    const done = (value: T) => {
      if (settled) return
      settled = true
      clearTimeout(timer)
      resolve(value)
    }
    const timer = setTimeout(() => done(fallback), Math.max(1, ms))
    timer.unref?.()
    work().then(done, () => done(fallback))
  })
}

function unique(values: string[]): string[] {
  const seen = new Set<string>()
  const out: string[] = []
  for (const value of values) {
    if (seen.has(value)) continue
    seen.add(value)
    out.push(value)
  }
  return out
}

function plain(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}

function record(value: unknown): Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value) ? (value as Record<string, unknown>) : {}
}

function str(value: unknown): string | undefined {
  return typeof value === 'string' && value.trim() !== '' ? value : undefined
}
