// Messaging: the platforms Hermes already ships, read and driven through its own dashboard API.
//
// Hermes owns the adapters, the credentials and the allow-lists; nothing here is stored or cached,
// so a change made in another window or in Hermes's own dashboard is what the next call returns.
// The one thing Hermes cannot notice by itself is a saved setting: that is a gateway restart, and
// it is reported as an operation the caller settles, never as a call that waits for it.

import { randomUUID } from 'node:crypto'
import type { HermesApi } from './types.ts'

/** Coarse kind, for a window to pick an icon with. `summary` is what a person reads. */
export type PlatformPhase =
  | 'off'
  | 'needs-setup'
  | 'pending-restart'
  | 'starting'
  | 'running'
  | 'stopped'
  | 'failed'
  | 'waiting'

/** One setting Hermes says this platform takes. The value itself is never handed back. */
export type PlatformField = {
  /** Hermes's variable name; the key `configure` takes. */
  key: string
  /** What a person reads above the box. */
  label: string
  help?: string
  required: boolean
  /** Hermes already has a value (its own, a secret source's, or one we wrote earlier). */
  set: boolean
  /** Write-only: a saved secret comes back masked, so the only way to change it is to type a new one. */
  secret: boolean
  /** Comma-separated ids, which a form shows one per row. */
  list: boolean
  /** Where the value comes from, when Hermes knows. */
  url?: string
}

export type Platform = {
  id: string
  /** Hermes's name for it, such as `Telegram`. */
  label: string
  description?: string
  enabled: boolean
  configured: boolean
  /** The gateway serving this profile is up, so a saved change is a live one. */
  gatewayRunning: boolean
  phase: PlatformPhase
  /** One line, ready to render as it stands. */
  summary: string
  /** What still has to be supplied before it can run, in words: 'a bot token'. */
  needs: string[]
  /** What `configure` accepts for this platform, in Hermes's own labels. */
  fields: PlatformField[]
}

/** What Hermes did with a saved change. */
export type Change = {
  platform: string
  /** The running gateway took the change without a restart. */
  live: boolean
  /** A restart is needed before it takes effect, so call `apply`. */
  needsRestart: boolean
  /** What Hermes said about a change it could not apply live. */
  message?: string
}

/** A restart in flight. Only the caller's handle on it; the restart belongs to the gateway. */
export type Restart = {
  /** Ours, not Hermes's: names this one restart across polls. */
  id: string
  /** ms since the epoch. Used to give up on a gateway that never comes back. */
  startedAt: number
  profile?: string
}

export type RestartState = 'restarting' | 'settled' | 'failed'

export type RestartProgress = {
  state: RestartState
  /** True once there is nothing left to wait for, either way. */
  done: boolean
  /** One line for the window while it waits. */
  message: string
}

/** Somebody Hermes has let through to the agent. */
export type Sender = { id: string; name: string; approvedAt?: number }

/** Somebody waiting for the owner's answer. The code went to them, never to us. */
export type PendingSender = { id: string; name: string; requestId: string; waitingMinutes?: number }

/** The allow-list Hermes itself keeps, per platform and per profile. */
export type Senders = { platform: string; approved: Sender[]; pending: PendingSender[] }

/** `allow` lets a waiting sender in; `block` takes an approval away. */
export type SenderDecision = 'allow' | 'block'

export type Options = { profile?: string }

/** Past this the gateway is not coming back from a restart and the caller should be told so. */
const RESTART_GIVE_UP_MS = 90_000

/** Without an action log to read, the status is only believed once the restart has had time to bite. */
const RESTART_GRACE_MS = 5_000

// ── Reading the list ─────────────────────────────────────────────────────────

/**
 * Every platform the gateway reports, in the order it reports them. No profile means the
 * dashboard's own, which is what a single-agent install has.
 */
export async function platforms(api: HermesApi, options: Options = {}): Promise<Platform[]> {
  const out = await api.rest('GET', `/api/messaging/platforms${query(options)}`)
  const rows = isRecord(out) && Array.isArray(out.platforms) ? out.platforms : []
  return rows.filter(isRecord).map(platformOf)
}

function platformOf(row: Record<string, unknown>): Platform {
  const id = str(row.id) ?? ''
  const fields = fieldsOf(row.env_vars)
  const phase = phaseOf(row)
  const needs = configuredNeeds(
    phase,
    fields.filter((field) => field.required && !field.set).map((field) => needOf(field.label)),
  )
  return {
    id,
    label: str(row.name) ?? labelOf(row),
    description: str(row.description) || undefined,
    enabled: row.enabled === true,
    configured: row.configured === true,
    gatewayRunning: row.gateway_running === true,
    phase,
    summary: summaryOf(phase, row, needs),
    needs,
    fields,
  }
}

function fieldsOf(value: unknown): PlatformField[] {
  if (!Array.isArray(value)) return []
  return value.filter(isRecord).map((field) => {
    const key = str(field.key) ?? ''
    return {
      key,
      label: str(field.prompt) || str(field.description) || humanKey(key),
      ...(str(field.description) && str(field.prompt) ? { help: str(field.description) } : {}),
      required: field.required === true,
      // A value supplied by a secret source has no line in the profile's own file, so `is_set`
      // is the only honest answer and the preview is never read.
      set: field.is_set === true,
      secret: field.is_password === true,
      list: field.is_list === true,
      ...(str(field.url) ? { url: str(field.url) } : {}),
    }
  })
}

function labelOf(row: Record<string, unknown>): string {
  const id = str(row.id) ?? ''
  return id ? id.charAt(0).toUpperCase() + id.slice(1) : 'Messaging platform'
}

function phaseOf(row: Record<string, unknown>): PlatformPhase {
  if (row.enabled !== true) return 'off'
  if (row.configured !== true) return 'needs-setup'
  switch (str(row.state)) {
    case 'pending_restart':
      return 'pending-restart'
    case 'startup_failed':
    case 'unavailable':
      return 'failed'
    case 'connected':
    case 'shared':
      return 'running'
    case 'connecting':
    case 'retrying':
    case 'starting':
      return 'starting'
    default:
      return row.gateway_running === true ? 'waiting' : 'stopped'
  }
}

/** What the platform still lacks, phrased as the things a person would go and fetch. */
function configuredNeeds(phase: PlatformPhase, needs: string[]): string[] {
  if (needs.length) return needs
  // Enabled and unconfigured with no named field: the credential is one Hermes keeps for itself
  // (a bundled adapter with its own account), so the honest answer is its account.
  if (phase === 'needs-setup') return ['its account']
  return []
}

function summaryOf(phase: PlatformPhase, row: Record<string, unknown>, needs: string[]): string {
  switch (phase) {
    case 'off':
      return needs.length ? `Off. Still needs ${listOf(needs)}.` : 'Off.'
    case 'needs-setup':
      return `Not set up yet: still needs ${listOf(needs)}.`
    case 'pending-restart':
      return 'Saved. The gateway needs a restart before this starts.'
    case 'starting':
      return 'Starting.'
    case 'running':
      return 'On and listening.'
    case 'stopped':
      return 'Saved, but the gateway is stopped.'
    case 'failed': {
      const reason = str(row.error_message)
      return reason ? `Could not start: ${reason}` : 'Could not start.'
    }
    default:
      return 'Saved. Waiting for the gateway to say it is up.'
  }
}

/** `Bot token` -> `a bot token`; plural labels take no article, and brands keep their capitals. */
function needOf(label: string): string {
  const words = lowerFirst(label.trim())
  if (!words) return 'a setting only Hermes knows'
  if (/(?:s|ids)$/i.test(words)) return words
  return `${/^[aeiou]/i.test(words) ? 'an' : 'a'} ${words}`
}

function lowerFirst(value: string): string {
  // `ID` and `QR` are acronyms: lowering their first letter alone would read as a typo.
  if (value.length < 2 || value[1] === value[1].toUpperCase()) return value
  return value.charAt(0).toLowerCase() + value.slice(1)
}

function listOf(items: string[]): string {
  if (items.length <= 1) return items[0] ?? ''
  return `${items.slice(0, -1).join(', ')} and ${items[items.length - 1]}`
}

function humanKey(key: string): string {
  const words = key.toLowerCase().split(/[_\s]+/).filter(Boolean)
  if (!words.length) return 'A setting'
  return words.map((word, at) => (at === 0 ? word.charAt(0).toUpperCase() + word.slice(1) : word)).join(' ')
}

// ── Changing one ─────────────────────────────────────────────────────────────

/** Switch a platform on or off. Hermes applies it to the running gateway when it can. */
export async function enable(
  api: HermesApi,
  id: string,
  input: { enabled: boolean },
  options: Options = {},
): Promise<Change> {
  return change(api, id, { enabled: input.enabled }, options)
}

/**
 * Write settings for a platform. An empty value clears that setting: Hermes treats a blank as
 * "remove", which is also how a form's cleared box should read.
 */
export async function configure(
  api: HermesApi,
  id: string,
  values: Record<string, string>,
  options: Options = {},
): Promise<Change> {
  const env: Record<string, string> = {}
  const clear: string[] = []
  for (const [key, value] of Object.entries(values)) {
    const trimmed = String(value ?? '').trim()
    if (trimmed) env[key] = trimmed
    else clear.push(key)
  }
  const body: Record<string, unknown> = {}
  if (Object.keys(env).length) body.env = env
  if (clear.length) body.clear_env = clear
  return change(api, id, body, options)
}

async function change(
  api: HermesApi,
  id: string,
  body: Record<string, unknown>,
  options: Options,
): Promise<Change> {
  const path = `/api/messaging/platforms/${encodeURIComponent(id)}${query(options)}`
  const out = await refusing(`Could not save ${id}`, () => api.rest('PUT', path, body))
  const row = isRecord(out) ? out : {}
  const live = isRecord(row.live) ? row.live : {}
  // `hot_served` is the gateway's verdict on the save it just took; `live.applied` is the same
  // answer in its newer shape, and either one saying yes means no restart is owed.
  const applied = row.hot_served === true || live.applied === true
  const detail = str(live.detail)
  return {
    platform: str(row.platform) ?? id,
    live: applied,
    needsRestart: !applied,
    ...(detail ? { message: detail } : {}),
  }
}

// ── Applying it ──────────────────────────────────────────────────────────────

/** How long a restart we asked for is allowed to explain a dropped connection. */
const RESTART_WINDOW_MS = 120_000

let deliberateRestartAt: number | null = null

/**
 * Remember that this process asked for a restart. The socket drops either way, so without this the
 * ACP layer cannot tell the restart it caused from a crash it should report as one.
 */
export function noteRestart(at: number = Date.now()): void {
  deliberateRestartAt = at
}

/** True while a restart we asked for is recent enough to explain a lost connection. */
export function restartInFlight(now: number = Date.now()): boolean {
  return deliberateRestartAt !== null && now - deliberateRestartAt < RESTART_WINDOW_MS
}

/** The redial landed (or gave up): a later drop is an outage again, not this restart. */
export function restartSettled(): void {
  deliberateRestartAt = null
}

/**
 * Ask the gateway to restart once, so everything saved since it started takes effect. Hermes runs
 * the restart in the background, so this returns as soon as the request is admitted; `settle`
 * reports how it is going. Restarting drops live sessions, which is why it is never automatic.
 */
export async function apply(api: HermesApi, options: Options = {}): Promise<Restart> {
  await refusing('Could not restart the gateway', () =>
    api.rest('POST', `/api/gateway/restart${query(options)}`),
  )
  noteRestart()
  return { id: randomUUID(), startedAt: Date.now(), ...(options.profile ? { profile: options.profile } : {}) }
}

/** One look at a restart. The caller polls; nothing here waits. */
export async function settle(api: HermesApi, restart: Restart): Promise<RestartProgress> {
  const late = Date.now() - restart.startedAt
  const action = await actionOf(api)
  if (action?.running) return { state: 'restarting', done: false, message: 'Restarting.' }

  const running = await gatewayUp(api)
  if (action && typeof action.exitCode === 'number' && action.exitCode !== 0) {
    // A restart that ended on an error leaves the old process (if any) on the old settings, so the
    // change never took effect whatever /api/status answers.
    return {
      state: 'failed',
      done: true,
      message: `The gateway restart stopped with code ${action.exitCode}. The saved settings are not in effect yet.`,
    }
  }
  if (!action && late < RESTART_GRACE_MS) {
    // No action log on this gateway: the old process still answers until the restart bites, so a
    // "running" this early says nothing about the new one.
    return { state: 'restarting', done: false, message: 'Restarting.' }
  }
  if (running === true) {
    return { state: 'settled', done: true, message: 'The gateway is back.' }
  }
  if (late > RESTART_GIVE_UP_MS) {
    return {
      state: 'failed',
      done: true,
      message: 'The gateway has not come back. Check that Hermes is running on that machine.',
    }
  }
  return { state: 'restarting', done: false, message: 'Waiting for the gateway to come back.' }
}

/** The restart action's own log, when this gateway keeps one. */
async function actionOf(api: HermesApi): Promise<{ running: boolean; exitCode?: number } | null> {
  try {
    const out = await api.rest('GET', '/api/actions/gateway-restart/status')
    if (!isRecord(out)) return null
    return { running: out.running === true, exitCode: num(out.exit_code) }
  } catch {
    // An older dashboard has no action log; `settle` falls back to the status probe.
    return null
  }
}

/** Whether the gateway answers as running, or undefined when it could not say. */
async function gatewayUp(api: HermesApi): Promise<boolean | undefined> {
  try {
    const out = await api.rest('GET', '/api/status')
    if (!isRecord(out)) return undefined
    if (out.gateway_running === true) return true
    if (typeof str(out.gateway_state) === 'string' && str(out.gateway_state) !== 'running') return false
    return out.gateway_running === false ? false : undefined
  } catch {
    // Down, restarting, or the dashboard itself is on its way up.
    return undefined
  }
}

// ── Who may talk to the agent ────────────────────────────────────────────────

/**
 * The platform's allow-list as Hermes holds it: approved senders, and requests still waiting for
 * the owner. Read fresh every time, because the gateway approves from its own side too.
 */
export async function senders(api: HermesApi, id: string, options: Options = {}): Promise<Senders> {
  const out = await refusing(`Could not read who may talk on ${id}`, () =>
    api.rest('GET', `/api/pairing${query(options)}`),
  )
  const record = isRecord(out) ? out : {}
  return {
    platform: id,
    approved: rowsOf(record.approved).filter((row) => str(row.platform) === id).map(senderOf),
    pending: rowsOf(record.pending).filter((row) => str(row.platform) === id).map(pendingOf),
  }
}

function senderOf(row: Record<string, unknown>): Sender {
  const approvedAt = num(row.approved_at)
  return {
    id: str(row.user_id) ?? '',
    name: str(row.user_name) ?? '',
    ...(approvedAt !== undefined ? { approvedAt } : {}),
  }
}

function pendingOf(row: Record<string, unknown>): PendingSender {
  const waitingMinutes = num(row.age_minutes)
  return {
    id: str(row.user_id) ?? '',
    name: str(row.user_name) ?? '',
    requestId: str(row.request_id) ?? '',
    ...(waitingMinutes !== undefined ? { waitingMinutes } : {}),
  }
}

/**
 * The owner's answer about one sender. A request only Hermes has is approved by its request id;
 * a sender already through is blocked by their id. Neither kind is ever guessed from the other,
 * so a stale row cannot grant access to somebody else.
 */
export async function approve(
  api: HermesApi,
  id: string,
  sender: { id?: string; requestId?: string },
  decision: SenderDecision,
  options: Options = {},
): Promise<Senders> {
  const before = await senders(api, id, options)
  const body: Record<string, unknown> = { platform: id, ...(options.profile ? { profile: options.profile } : {}) }

  if (decision === 'allow') {
    const waiting = before.pending.find((row) => matches(row, sender))
    if (waiting) {
      await refusing(
        `Could not let ${waiting.name || waiting.id} in`,
        () => api.rest('POST', '/api/pairing/approve', { ...body, request_id: waiting.requestId }),
        'that request is no longer waiting. Ask them to message the agent again for a new one.',
      )
    } else if (!before.approved.some((row) => matches(row, sender))) {
      throw new Error(
        `Nobody on ${id} is waiting under that name any more. Ask them to message the agent again for a new request.`,
      )
    }
  } else {
    const approved = before.approved.find((row) => matches(row, sender))
    if (!approved) {
      if (before.pending.some((row) => matches(row, sender))) {
        // Hermes has no per-request refusal: a waiting request lapses on its own, and pretending
        // otherwise would leave the owner thinking it was answered.
        throw new Error('Hermes can only take access away from someone it has let in; a waiting request lapses by itself.')
      }
      return before
    }
    await refusing(
      `Could not block ${approved.name || approved.id}`,
      () => api.rest('POST', '/api/pairing/revoke', { ...body, user_id: approved.id }),
      'they are no longer on the list. Reload it and try again.',
    )
  }
  return senders(api, id, options)
}

function matches(row: { id: string; requestId?: string }, sender: { id?: string; requestId?: string }): boolean {
  if (sender.requestId && row.requestId) return row.requestId === sender.requestId
  if (sender.id && row.id) return row.id === sender.id
  return false
}

// ── Small readers, so a shape surprise becomes a plain answer rather than a throw ─

function query(options: Options): string {
  const profile = options.profile?.trim()
  return profile ? `?profile=${encodeURIComponent(profile)}` : ''
}

/** Hermes's refusals carry a status, not a readable reason; this puts the useful part back. */
async function refusing<T>(what: string, call: () => Promise<T>, missing?: string): Promise<T> {
  try {
    return await call()
  } catch (error) {
    throw new Error(explain(error, what, missing))
  }
}

function explain(error: unknown, what: string, missing = 'Hermes does not know that platform. Reload the list and try again.'): string {
  const message = error instanceof Error ? error.message : String(error)
  const status = /answered (\d{3})/.exec(message)?.[1]
  if (status === '404') return `${what}: ${missing}`
  if (status === '400') {
    return `${what}: Hermes refused one of the values. It takes a real value, never the masked one it shows back.`
  }
  if (status === '403') return `${what}: this Hermes does not allow its settings to be changed from here.`
  if (status === '429') return `${what}: Hermes has locked that platform after too many failed approvals. Wait, then try again.`
  return `${what}: ${message}`
}

function rowsOf(value: unknown): Record<string, unknown>[] {
  return Array.isArray(value) ? value.filter(isRecord) : []
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null
}

function str(value: unknown): string | undefined {
  return typeof value === 'string' ? value : undefined
}

function num(value: unknown): number | undefined {
  return typeof value === 'number' && Number.isFinite(value) ? value : undefined
}
