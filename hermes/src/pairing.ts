// Starting a platform pairing and following it to the end, without keeping its state ourselves.
//
// The gateway holds the pairing in flight under an id it hands back at the start (Telegram's
// onboarding is the reference: a bot is made in a chat, and Hermes is told once the person is done).
// That id is all a window has to keep, which is how a restart of the app resumes with poll(); a
// restart of Hermes itself loses the pairing, and poll() says so instead of pretending it is live.
// The bot token stays inside Hermes: we never see it, write it down, or log it.

import type { HermesApi } from './types.ts'

/** What a person does next. Telegram hands out a link, WhatsApp a code to scan. */
export type PairingKind = 'link' | 'qr' | 'code' | 'waiting'

export type PairingStep = {
  platform: string
  /** Hermes's id for this pairing: what `poll` and `cancel` take. */
  handle: string
  kind: PairingKind
  /** A deep link to open, which is also what a QR holds when the platform uses one. */
  link?: string
  /** The payload to draw as a QR code. Regenerated per scan, so it is read fresh on every poll. */
  qr?: string
  /** Something the person types into their phone, for a platform that works that way. */
  code?: string
  /** ms since the epoch; past it the gateway has let the pairing go. */
  expiresAt?: number
}

export type PairingState = 'waiting' | 'connected' | 'expired' | 'failed'

/** Who paired, as the platform named them: an id and a display name, never a credential. */
export type PairingAccount = { id?: string; username?: string; name?: string }

export type PairingStatus = {
  platform: string
  handle: string
  state: PairingState
  /** While it is waiting: what to show. A link started in another window is only in `start`'s answer. */
  step?: PairingStep
  /** Once connected: the account Hermes saved. */
  account?: PairingAccount
  /** Why it ended, in words the owner can act on. */
  message?: string
  /** Hermes saved the account and started its gateway on it. */
  saved?: boolean
}

export type StartOptions = {
  profile?: string
  /** The bot's display name, for Telegram only; ignored by platforms that do not ask. */
  name?: string
}

export type Options = { profile?: string }

/**
 * The platforms Hermes has a pairing flow for, and where it lives. Matrix and the rest are
 * configured with an account and credentials instead, so they are refused rather than faked.
 */
const FLOWS: Record<string, string> = {
  telegram: '/api/messaging/telegram/onboarding',
  whatsapp: '/api/messaging/whatsapp/onboarding',
}

const LABELS: Record<string, string> = { telegram: 'Telegram', whatsapp: 'WhatsApp' }

/** Begin a pairing. Nothing waits: either a step is ready to show, or there is nothing to show yet. */
export async function start(api: HermesApi, id: string, options: StartOptions = {}): Promise<PairingStep> {
  const path = FLOWS[id]
  if (!path) throw new Error(noFlow(id))
  const body = id === 'telegram' ? { bot_name: options.name?.trim() || 'Hermes Agent' } : { mode: 'bot' }
  const out = await refusing(`Could not start ${name(id)} setup`, () =>
    api.rest('POST', `${path}/start${query(options)}`, body),
  )
  const payload = isRecord(out) ? out : {}
  const handle = str(payload.pairing_id)
  if (!handle) throw new Error(`${name(id)} did not hand back a pairing to follow, so nothing was started.`)
  return stepOf(id, handle, payload)
}

/** One look at a pairing. Returns at once, whatever it finds. */
export async function poll(api: HermesApi, id: string, handle: string, options: Options = {}): Promise<PairingStatus> {
  const path = FLOWS[id]
  if (!path) throw new Error(noFlow(id))
  const target = `${path}/${encodeURIComponent(handle)}${query(options)}`
  let out: unknown
  try {
    out = await api.rest('GET', target)
  } catch (error) {
    const status = statusOf(error)
    if (status === 404) {
      return {
        platform: id,
        handle,
        state: 'failed',
        message: `Hermes no longer has this ${name(id)} setup, because it restarted or the bot was already saved. Start again.`,
      }
    }
    if (status === 410) {
      return { platform: id, handle, state: 'expired', message: `${name(id)} setup has run out of time. Start again.` }
    }
    throw new Error(explain(error, `Could not check ${name(id)} setup`))
  }
  const payload = isRecord(out) ? out : {}
  return id === 'telegram'
    ? await telegramStatus(api, handle, payload, options)
    : await whatsappStatus(api, handle, payload, options)
}

/** Stop waiting. The gateway drops the pairing; the account was never saved. */
export async function cancel(api: HermesApi, id: string, handle: string, options: Options = {}): Promise<void> {
  const path = FLOWS[id]
  if (!path) throw new Error(noFlow(id))
  await refusing(`Could not cancel ${name(id)} setup`, () =>
    api.rest('DELETE', `${path}/${encodeURIComponent(handle)}${query(options)}`),
  )
}

// ── Telegram ─────────────────────────────────────────────────────────────────

async function telegramStatus(
  api: HermesApi,
  handle: string,
  payload: Record<string, unknown>,
  options: Options,
): Promise<PairingStatus> {
  const status = str(payload.status)
  const base = { platform: 'telegram', handle }
  if (status === 'waiting') {
    const expiresAt = expiryOf(payload.expires_at)
    return {
      ...base,
      state: 'waiting',
      step: { ...base, kind: 'waiting', ...(expiresAt !== undefined ? { expiresAt } : {}) },
    }
  }
  if (status !== 'ready') return unrecognised('telegram', handle)

  const owner = str(payload.owner_user_id)
  const username = str(payload.bot_username)
  if (!owner) {
    // Hermes refuses to apply without one, and a bot nobody owns is worse than no bot.
    return { ...base, state: 'failed', message: 'Telegram did not say who paired, so the bot was not saved. Start again.' }
  }
  const saved = await applyTelegram(api, handle, owner, options)
  return {
    ...base,
    state: 'connected',
    account: { id: owner, ...(username ? { username } : {}) },
    saved: true,
    ...(saved ? {} : { message: 'The bot is saved. The gateway still has to restart before it answers.' }),
  }
}

/** Save the bot for the person who paired, and let only them talk to it. */
async function applyTelegram(api: HermesApi, handle: string, owner: string, options: Options): Promise<boolean> {
  const out = await refusing('The bot was paired but Hermes could not save it', () =>
    api.rest('POST', `${FLOWS.telegram}/${encodeURIComponent(handle)}/apply${query(options)}`, {
      allowed_user_ids: [owner],
      ...(options.profile ? { profile: options.profile } : {}),
    }),
  )
  const row = isRecord(out) ? out : {}
  // Hermes restarts messaging itself when it can; when it could not, the bot is saved and silent.
  return row.restart_started === true && row.needs_restart !== true
}

// ── WhatsApp ─────────────────────────────────────────────────────────────────

async function whatsappStatus(
  api: HermesApi,
  handle: string,
  payload: Record<string, unknown>,
  options: Options,
): Promise<PairingStatus> {
  const status = str(payload.status)
  const base = { platform: 'whatsapp', handle }
  const qr = str(payload.qr_payload)
  if (status === 'waiting' || status === 'starting') {
    const expiresAt = expiryOf(payload.expires_at)
    return {
      ...base,
      state: 'waiting',
      // The QR rotates as the bridge refreshes it, so it is read fresh rather than remembered.
      step: { ...base, kind: qr ? 'qr' : 'waiting', ...(qr ? { qr } : {}), ...(expiresAt !== undefined ? { expiresAt } : {}) },
    }
  }
  if (status === 'expired' || status === 'cancelled') {
    return { ...base, state: 'expired', message: 'WhatsApp setup has run out of time. Start again.' }
  }
  if (status === 'error') {
    return { ...base, state: 'failed', message: str(payload.error) || 'WhatsApp could not finish pairing. Try again.' }
  }
  if (status !== 'connected') return unrecognised('whatsapp', handle)

  const phone = str(payload.account_phone) ?? ''
  const accountId = str(payload.account_id)
  const accountName = str(payload.account_name)
  const saved = await applyWhatsapp(api, handle, phone, options)
  return {
    ...base,
    state: 'connected',
    account: { ...(accountId ? { id: accountId } : {}), ...(accountName ? { name: accountName } : {}) },
    saved: true,
    ...(saved ? {} : { message: 'WhatsApp is linked. The gateway still has to restart before it answers.' }),
  }
}

/**
 * Save the linked device. `bot` mode answers from the agent's own WhatsApp identity, and the phone
 * that scanned the code is the only sender allowed through; a blank allowlist keeps whatever the
 * profile already had, which is the safer of the two when the phone is unknown.
 */
async function applyWhatsapp(api: HermesApi, handle: string, phone: string, options: Options): Promise<boolean> {
  const out = await refusing('WhatsApp is linked but Hermes could not save it', () =>
    api.rest('POST', `${FLOWS.whatsapp}/${encodeURIComponent(handle)}/apply${query(options)}`, {
      mode: 'bot',
      ...(phone ? { allowed_users: phone } : {}),
      ...(options.profile ? { profile: options.profile } : {}),
    }),
  )
  const row = isRecord(out) ? out : {}
  return row.restart_started === true && row.needs_restart !== true
}

// ── Shared reading ───────────────────────────────────────────────────────────

function stepOf(platform: string, handle: string, payload: Record<string, unknown>): PairingStep {
  const link = str(payload.deep_link) || str(payload.link) || undefined
  const qr = str(payload.qr_payload) || link
  // None of the bundled flows hands out a code to type; a plugin that does sends one under `code`.
  const code = str(payload.pairing_code) || str(payload.code) || undefined
  const expiresAt = expiryOf(payload.expires_at)
  const kind: PairingKind = code ? 'code' : link ? 'link' : qr ? 'qr' : 'waiting'
  return {
    platform,
    handle,
    kind,
    ...(link ? { link } : {}),
    ...(qr ? { qr } : {}),
    ...(code ? { code } : {}),
    ...(expiresAt !== undefined ? { expiresAt } : {}),
  }
}

function expiryOf(value: unknown): number | undefined {
  if (typeof value === 'number' && Number.isFinite(value)) return value
  if (typeof value !== 'string' || !value.trim()) return undefined
  const at = Date.parse(value)
  return Number.isFinite(at) ? at : undefined
}

function unrecognised(id: string, handle: string): PairingStatus {
  return {
    platform: id,
    handle,
    state: 'failed',
    message: `${name(id)} answered in a way Hermes did not recognise. Start again.`,
  }
}

function noFlow(id: string): string {
  return `${name(id)} does not pair through Hermes's API. Set it up with its own account details instead.`
}

function name(id: string): string {
  const known = LABELS[id]
  if (known) return known
  return id ? id.charAt(0).toUpperCase() + id.slice(1) : 'That platform'
}

function query(options: Options): string {
  const profile = options.profile?.trim()
  return profile ? `?profile=${encodeURIComponent(profile)}` : ''
}

/** Hermes's refusals carry a status; this turns one into something the owner can act on. */
async function refusing<T>(what: string, call: () => Promise<T>): Promise<T> {
  try {
    return await call()
  } catch (error) {
    throw new Error(explain(error, what))
  }
}

function explain(error: unknown, what: string): string {
  const message = error instanceof Error ? error.message : String(error)
  const status = statusOf(error)
  if (status === 404) return `${what}: the setup is gone. Start again.`
  if (status === 410) return `${what}: it ran out of time. Start again.`
  if (status === 403) return `${what}: this Hermes does not allow that from here.`
  return `${what}: ${message}`
}

/** The status out of a `rest()` refusal, or undefined when the failure was something else. */
function statusOf(error: unknown): number | undefined {
  const message = error instanceof Error ? error.message : String(error)
  const found = /answered (\d{3})/.exec(message)?.[1]
  return found ? Number(found) : undefined
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null
}

function str(value: unknown): string | undefined {
  return typeof value === 'string' ? value : undefined
}
