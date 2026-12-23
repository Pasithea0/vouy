// How Vouy finds and opens its Hermes: probe the public status, pick a way in, dial.
//
// A local connection is the only one that needs help from this machine: `hermes gateway attach
// --json` mints a single-use ticket for its own gateway, immediately before the dial. A token or a
// password works from anywhere, so neither needs the CLI to exist.

import { spawn } from 'node:child_process'
import { normalizeUrl, resolveConnection, type Auth } from './config.ts'
import { ConnectError, startGateway, type AttachResult, type ConnectErrorCode } from './gateway.ts'
import { openTicketMinter } from './tickets.ts'
import type { Minter } from './tickets.ts'
import type { HermesApi } from './types.ts'

export { ConnectError }
export type { AttachResult, ConnectErrorCode }

export type ProbeComponent = { name: string; ok: boolean; detail?: string }

/** What `/api/status` says before anyone signs in. */
export type ProbeReport = {
  url: string
  version: string
  authRequired: boolean
  /** `session-token`, `umbrel`, `password`, `oidc`, … as the dashboard lists them. */
  authProviders: string[]
  /** Which of our ways in this dashboard is asking for. */
  needed: NeededAuth
  gatewayRunning?: boolean
  components: ProbeComponent[]
  /** Every reported component is healthy; true when it reports none. */
  healthy: boolean
}

/** The sign-in a gated dashboard is asking for. */
export type NeededAuth = 'none' | 'token' | 'password' | 'sso' | 'unknown'

const PROBE_TIMEOUT_MS = 5_000
const ATTACH_TIMEOUT_MS = 10_000

/**
 * Ask a dashboard what it is, without authenticating. The only call Hermes answers unauthenticated,
 * which is why the auth decision is made from it. A scan asks many addresses at once, so it passes
 * its own slice of the budget instead of the generous default.
 */
export async function probe(url: string, options: { timeout?: number } = {}): Promise<ProbeReport> {
  const base = normalizeUrl(url)
  const timeout = options.timeout ?? PROBE_TIMEOUT_MS
  let res: Response
  try {
    res = await fetch(`${base}/api/status`, { redirect: 'manual', signal: AbortSignal.timeout(timeout) })
  } catch {
    throw new ConnectError('unreachable', `Could not reach ${base}. Check that Hermes is running and the address is right.`)
  }
  const body = (await res.json().catch(() => null)) as Record<string, unknown> | null
  if (!res.ok || !body || typeof body.version !== 'string' || typeof body.auth_required !== 'boolean') {
    throw new ConnectError('not-hermes', `${base} did not answer like a Hermes dashboard.`)
  }
  const components = componentsOf(body.components)
  const authProviders = stringsOf(body.auth_providers)
  return {
    url: base,
    version: body.version,
    authRequired: body.auth_required,
    authProviders,
    needed: authModeNeeded({ authRequired: body.auth_required, authProviders }),
    gatewayRunning: typeof body.gateway_running === 'boolean' ? body.gateway_running : undefined,
    components,
    healthy: components.every((component) => component.ok),
  }
}

/** Which of our three ways in a dashboard is offering. SSO is reported, never attempted. */
export function authModeNeeded(report: Pick<ProbeReport, 'authRequired' | 'authProviders'>): NeededAuth {
  if (!report.authRequired) return 'none'
  const providers = report.authProviders
  if (providers.includes('password') || providers.includes('basic')) return 'password'
  if (providers.includes('session-token') || providers.includes('token')) return 'token'
  if (providers.includes('oidc') || providers.includes('sso') || providers.includes('native_pkce')) return 'sso'
  // Gated with no list: Hermes's default sign-in is the password.
  return providers.length ? 'unknown' : 'password'
}

/**
 * `hermes gateway attach --json` prints `{url, ticket, protocol, state, endpoint}`. The ticket is
 * single-use and expires in 30 s, so the caller mints it and dials at once.
 */
export function attachViaCli(): Promise<AttachResult> {
  return new Promise((resolve, reject) => {
    let child: ReturnType<typeof spawn>
    try {
      child = spawn('hermes', ['gateway', 'attach', '--json'], {
        stdio: ['ignore', 'pipe', 'pipe'],
        windowsHide: true,
      })
    } catch {
      reject(noCli())
      return
    }
    let stdout = ''
    let settled = false
    const fail = (error: ConnectError) => {
      if (settled) return
      settled = true
      clearTimeout(timer)
      try {
        child.kill()
      } catch {
        // Already gone.
      }
      reject(error)
    }
    const timer = setTimeout(() => {
      fail(new ConnectError('no-local-hermes', 'hermes gateway attach did not answer. Set VOUY_HERMES_URL and VOUY_HERMES_TOKEN instead.'))
    }, ATTACH_TIMEOUT_MS)
    child.on('error', () => fail(noCli()))
    child.stdout?.on('data', (chunk: Buffer) => {
      stdout += chunk.toString('utf8')
    })
    // Never read stderr: a failing CLI can be noisy and its output is not ours to log.
    child.on('close', (code: number | null) => {
      if (settled) return
      if (code !== 0) {
        fail(
          new ConnectError(
            'no-local-hermes',
            'hermes gateway attach failed. Start Hermes on this machine, or set VOUY_HERMES_URL and VOUY_HERMES_TOKEN.',
          ),
        )
        return
      }
      settled = true
      clearTimeout(timer)
      const parsed = parseAttach(stdout)
      if (!parsed) {
        reject(new ConnectError('no-local-hermes', 'hermes gateway attach printed no gateway ticket. Set VOUY_HERMES_URL and VOUY_HERMES_TOKEN instead.'))
        return
      }
      resolve(parsed)
    })
  })
}

export type ConnectOptions = {
  url?: string
  auth?: Auth
  /** Test seam for the local ticket, and for a launcher that already holds one. */
  attach?: () => Promise<AttachResult>
  /** Test seam for `hermes gateway tickets --serve`; `null` pretends the machine has no minter. */
  minter?: (() => Promise<Minter | null>) | null
}

/**
 * The local ticket minter, or `null` when this machine cannot serve one. Entry points pass this as
 * `connect({minter: localMinter})`; it is not the library default, so a caller is never quietly
 * given a credential for whatever gateway happens to be running here.
 */
export async function localMinter(): Promise<Minter | null> {
  try {
    return await openTicketMinter()
  } catch {
    return null
  }
}

/**
 * Resolve an address and a way in, then return a connected HermesApi. Precedence is the argument
 * (an explicit connect), then the environment, then the saved config.
 */
export async function connect(options: ConnectOptions = {}): Promise<HermesApi> {
  const saved = resolveConnection()
  const url = options.url ? normalizeUrl(options.url) : saved.url
  const auth: Auth = options.auth ?? saved.auth ?? { mode: 'local' }
  const attach = options.attach ?? attachViaCli

  let target = url
  let firstTicket: AttachResult | undefined
  let minter: Minter | undefined

  if (auth.mode === 'local') {
    // `hermes gateway tickets --serve` mints both credentials this needs: `interactive` for the
    // socket and `native-http` for the dashboard API. A gated dashboard refuses REST to anything
    // else, so it is the difference between agents working and the whole app working.
    minter = options.minter ? await options.minter() : undefined
    if (minter) {
      const offered = normalizeUrl(minter.origin)
      if (target && normalizeUrl(target) !== offered) {
        throw new ConnectError('needs-auth', `hermes gateway tickets offered ${offered}, not ${target}.`)
      }
      target = target ?? offered
    } else {
      // An older Hermes, or no `hermes` on PATH: the socket still opens through `attach`.
      firstTicket = await attach()
      const offered = httpOriginOf(firstTicket.url)
      if (target && normalizeUrl(target) !== normalizeUrl(offered)) {
        throw new ConnectError('needs-auth', `hermes gateway attach offered ${offered}, not ${target}.`)
      }
      target = target ?? offered
    }
  }

  if (!target) {
    throw new ConnectError(
      'needs-auth',
      'No Hermes address is saved. Set VOUY_HERMES_URL, or pass the address to connect().',
    )
  }

  const report = await probe(target)
  validateAuth(auth, report)

  try {
    return await startGateway({
      url: report.url,
      auth,
      version: report.version,
      sameMachine: auth.mode === 'local',
      attach,
      firstTicket,
      minter,
    })
  } catch (error) {
    if (error instanceof ConnectError) throw error
    throw new ConnectError('unreachable', error instanceof Error ? error.message : 'Could not connect to Hermes.')
  }
}

/** Fail before dialling when the chosen way in cannot work, with one line naming the fix. */
function validateAuth(auth: Auth, report: ProbeReport): void {
  if (auth.mode === 'token') {
    if (!auth.token) throw new ConnectError('needs-auth', 'No token was given. Set VOUY_HERMES_TOKEN.')
    return
  }
  if (auth.mode === 'password') {
    if (!auth.username || !auth.password) {
      throw new ConnectError('needs-auth', 'No username or password was given. Set VOUY_HERMES_USERNAME and VOUY_HERMES_PASSWORD.')
    }
    const providers = report.authProviders
    if (report.authRequired && providers.length && !providers.includes('password') && !providers.includes('basic')) {
      throw new ConnectError(
        'unsupported',
        `This Hermes does not offer password sign-in (it offers ${providers.join(', ')}). Set VOUY_HERMES_TOKEN instead.`,
      )
    }
    return
  }
  // Local: the attach ticket is the credential. A gated dashboard still refuses REST, and the
  // gateway says so with its own message when that happens.
}

/** The dashboard origin behind an `attach` socket URL: ws(s) becomes http(s), path dropped. */
export function httpOriginOf(value: string): string {
  const url = new URL(value)
  url.protocol = url.protocol === 'wss:' || url.protocol === 'https:' ? 'https:' : 'http:'
  return url.origin
}

function parseAttach(text: string): AttachResult | null {
  try {
    const parsed = JSON.parse(text) as { url?: unknown; ticket?: unknown }
    if (typeof parsed?.url !== 'string' || typeof parsed.ticket !== 'string') return null
    if (!parsed.url || !parsed.ticket) return null
    return { url: parsed.url, ticket: parsed.ticket }
  } catch {
    return null
  }
}

function noCli(): ConnectError {
  return new ConnectError(
    'no-local-hermes',
    '`hermes` was not found on PATH. Set VOUY_HERMES_URL and VOUY_HERMES_TOKEN (or VOUY_HERMES_USERNAME and VOUY_HERMES_PASSWORD) instead.',
  )
}

function componentsOf(value: unknown): ProbeComponent[] {
  const out: ProbeComponent[] = []
  if (Array.isArray(value)) {
    for (const item of value) {
      if (!isRecord(item) || typeof item.name !== 'string') continue
      out.push({
        name: item.name,
        ok: item.ok !== false,
        ...(typeof item.detail === 'string' ? { detail: item.detail } : {}),
      })
    }
    return out
  }
  if (isRecord(value)) {
    for (const [name, item] of Object.entries(value)) {
      out.push({
        name,
        ok: item === false ? false : isRecord(item) ? item.ok !== false : true,
        ...(isRecord(item) && typeof item.detail === 'string' ? { detail: item.detail } : {}),
      })
    }
  }
  return out
}

function stringsOf(value: unknown): string[] {
  return Array.isArray(value) ? value.filter((item): item is string => typeof item === 'string') : []
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null
}
