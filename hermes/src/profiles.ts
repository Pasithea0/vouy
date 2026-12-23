// Agents are Hermes profiles, so this file is the app's whole view of them: the roster, create,
// the editor snapshot, the fields we let the user change, and the avatar.
//
// Everything goes through the `HermesApi` we were handed. Nothing here opens a connection, and
// nothing is written to disk: Hermes owns the profiles, and a settings page owns no copy of them.
// Reads are cheap and are never cached, so a change made in Hermes shows up on the next call.

import type { Agent, Chat, HermesApi } from './types.ts'
import { RpcError, isMissingMethod } from './gateway.ts'

/** JSON-RPC "method not found": the backend predates the feature. */
const ABSENT = -32601

/** Hermes's own profile id rule (`PROFILE_ID_RE`): the underscore is allowed there too. */
const NAME = /^[a-z0-9][a-z0-9_-]{0,63}$/

/** `_RESERVED_NAMES` in Hermes: these collide with Hermes itself or a common system binary. */
const RESERVED = new Set(['hermes', 'test', 'tmp', 'root', 'sudo'])

/** A feature this backend does not carry. `code` stays -32601 so callers can tell it from a failure. */
function absent(feature: string, method: string, hint?: string): RpcError {
  return new RpcError(ABSENT, `${feature} is not available from this Hermes: it has no ${method}.${hint ? ` ${hint}` : ''}`)
}

/**
 * One gateway call, with a missing method turned into a sentence naming the feature.
 * Anything else (a refusal, a lost connection) is the caller's to see unchanged.
 */
async function callRpc(
  api: HermesApi,
  method: string,
  params: Record<string, unknown>,
  feature: string,
  hint?: string,
): Promise<unknown> {
  try {
    return await api.rpc(method, params)
  } catch (error) {
    if (isMissingMethod(error)) throw absent(feature, method, hint)
    throw error
  }
}

/** The name Hermes would accept, or a message that says what is wrong with it. */
export function checkName(raw: string): string {
  const name = raw.trim()
  if (!name) throw new Error('An agent needs a name.')
  if (name === 'default') throw new Error("'default' is the built-in agent. Give the new agent another name.")
  if (RESERVED.has(name)) throw new Error(`'${name}' is reserved by Hermes. Give the agent another name.`)
  if (!NAME.test(name)) {
    throw new Error(
      `'${raw.trim()}' is not a name Hermes accepts. Use lowercase letters, digits, dashes or ` +
        'underscores, starting with a letter or digit, at most 64 characters.',
    )
  }
  return name
}

// ── The roster ─────────────────────────────────────────────────────────────

/** Agents, default first, then the roster's own order. */
export async function list(api: HermesApi): Promise<Agent[]> {
  // `include_sessions` is what carries `last_session`, which is the only way the roster knows
  // which chat an agent was last used in.
  const out = await callRpc(api, 'profiles.list', { include_sessions: true }, 'The agent roster')
  const rows = records(isRecord(out) ? out.profiles : undefined)
  const agents = rows.map(agentOf).filter((agent): agent is Agent => agent !== null)
  // Hermes's default first; `sort` is stable, so the rest keep the roster's order.
  return agents.sort((a, b) => Number(b.isDefault === true) - Number(a.isDefault === true))
}

export type CreateInput = {
  name: string
  description?: string
  model?: string
  provider?: string
  /** Copy an existing profile's config and skills instead of starting fresh. */
  copyFrom?: string
}

/** Create an agent and answer with the row the roster now has for it. */
export async function create(api: HermesApi, input: CreateInput): Promise<Agent> {
  const name = checkName(input.name)
  const params: Record<string, unknown> = { name }
  if (input.description !== undefined) params.description = input.description
  if (input.model) params.model = input.model
  if (input.provider) params.provider = input.provider
  // Omitting clone_from makes a fresh profile; naming a source copies its config and skills.
  if (input.copyFrom) params.clone_from = input.copyFrom

  const out = await callRpc(api, 'profiles.create', params, 'Creating an agent')
  const created = isRecord(out) ? out : {}
  const createdName = text(created.name) ?? name

  // The task is the roster row, not the create receipt, so read it back. A roster read that
  // fails must not turn a create that worked into an error.
  try {
    const found = (await list(api)).find((agent) => agent.name === createdName)
    if (found) return found
  } catch {
    // Fall through to what the create itself told us.
  }
  return {
    name: createdName,
    path: text(created.path),
    isDefault: false,
    model: input.model,
    provider: input.provider,
    description: input.description,
  }
}

// ── One agent ──────────────────────────────────────────────────────────────

export type Toolset = {
  name: string
  enabled: boolean
  label?: string
  description?: string
  toolCount?: number
}

/** The editor snapshot: what the settings page shows for one agent. */
export type AgentProfile = {
  name: string
  description?: string
  /** SOUL.md: the persona, which is the system prompt Hermes keeps for this profile. */
  persona?: string
  model?: string
  provider?: string
  toolsets: Toolset[]
  /** True when `tools.enabled_toolsets` is explicit, so the list is a pin rather than a default. */
  toolsetsPinned: boolean
  skillCount: number
  /**
   * The built-in memory store. Left undefined when Hermes does not report its config: false
   * would read as "memory is off", which is a fact we would have invented.
   */
  memoryEnabled?: boolean
  /** The user-profile store (USER.md), same caveat. */
  userProfileEnabled?: boolean
  /** The profile's home on the machine Hermes runs on, when it reports one. */
  path?: string
}

export async function describe(api: HermesApi, name: string): Promise<AgentProfile> {
  const target = name.trim()
  if (!target) throw new Error('describe needs an agent name.')
  const out = await callRpc(api, 'profiles.describe', { name: target }, 'Agent details')
  if (!isRecord(out)) throw new Error(`Hermes returned no details for '${target}'.`)

  const model: Record<string, unknown> = isRecord(out.model) ? out.model : {}
  const skills = records(out.skills)
  // Config is where the memory flags and the profile home live; both are best-effort, because
  // the editor snapshot is still worth showing on a backend whose config terrain differs.
  const config = await configOf(api, target)

  return {
    name: text(out.name) ?? target,
    description: text(out.description),
    persona: text(out.soul),
    model: text(model.default),
    provider: text(model.provider),
    toolsets: records(out.toolsets).map((row) => ({
      name: text(row.name) ?? '',
      enabled: row.enabled !== false,
      label: text(row.label),
      description: text(row.description),
      toolCount: count(row.tool_count),
    })),
    toolsetsPinned: out.toolsets_pinned === true,
    skillCount: skills.length,
    memoryEnabled: config.memoryEnabled,
    userProfileEnabled: config.userProfileEnabled,
    path: config.path,
  }
}

export type ConfigurePatch = {
  description?: string
  model?: string
  provider?: string
  /** SOUL.md, the persona / system prompt. */
  persona?: string
  /** Retry a model pick Hermes asked to confirm, such as an expensive one. */
  confirmExpensiveModel?: boolean
}

export type ConfigureResult = {
  /** Only the sections the request carried, as Hermes reports each one. */
  applied: { description?: boolean; model?: boolean; persona?: boolean }
  /** A guarded model pick wrote nothing yet; retry with `confirmExpensiveModel` to apply it. */
  confirmRequired?: boolean
  confirmMessage?: string
}

/** Change the fields this app exposes, and nothing else. */
export async function configure(api: HermesApi, name: string, patch: ConfigurePatch): Promise<ConfigureResult> {
  const target = name.trim()
  if (!target) throw new Error('configure needs an agent name.')
  const params: Record<string, unknown> = { name: target }
  if (patch.description !== undefined) params.description = patch.description
  if (patch.model !== undefined) params.model = patch.model
  if (patch.provider !== undefined) params.provider = patch.provider
  if (patch.persona !== undefined) params.soul = patch.persona
  if (patch.confirmExpensiveModel === true) params.confirm_expensive_model = true

  // Only the keys the caller named go out. Sending the whole profile back would overwrite edits
  // made in Hermes since this window read it, which is the kind of write nobody notices in time.
  if (Object.keys(params).length === 1) return { applied: {} }

  const out = await callRpc(api, 'profiles.configure', params, 'Changing agents')
  const row = isRecord(out) ? out : {}
  const sent: Record<string, unknown> = isRecord(row.applied) ? row.applied : {}
  const applied: ConfigureResult['applied'] = {}
  if (params.description !== undefined) applied.description = sent.description === true
  if (params.model !== undefined || params.provider !== undefined) applied.model = sent.model === true
  if (params.soul !== undefined) applied.persona = sent.soul === true

  const result: ConfigureResult = { applied }
  if (row.confirm_required === true) {
    result.confirmRequired = true
    result.confirmMessage = text(row.confirm_message)
  }
  return result
}

// ── The avatar ─────────────────────────────────────────────────────────────

export type Avatar = {
  found: boolean
  mime?: string
  size?: number
  /** A `data:` URL, ready for an `<img>`. */
  data?: string
}

const AVATAR_HINT = 'Avatars for agents are managed in Hermes itself.'

/** The avatar Hermes stores for the profile, as a data URL. */
export async function avatar(api: HermesApi, name: string): Promise<Avatar> {
  const target = name.trim()
  if (!target) throw new Error('avatar needs an agent name.')
  const out = await callRpc(api, 'profiles.get_asset', { name: target, asset: 'avatar' }, 'Agent avatars', AVATAR_HINT)
  const row = isRecord(out) ? out : {}
  // Hermes answers `found: false` for a profile without one; that is not an error.
  return {
    found: row.found === true,
    mime: text(row.mime),
    size: count(row.size),
    data: text(row.data),
  }
}

export type AvatarWrite = { size?: number; removed?: number }

/**
 * Store one avatar (a data URL or bare base64, PNG/JPEG/WebP) or clear it with `null`.
 * Hermes sniffs the format and refuses anything else, so the bytes are passed through untested.
 */
export async function setAvatar(api: HermesApi, name: string, data: string | null): Promise<AvatarWrite> {
  const target = name.trim()
  if (!target) throw new Error('setAvatar needs an agent name.')
  const params: Record<string, unknown> = { name: target, asset: 'avatar' }
  if (data === null) params.clear = true
  else if (data) params.data = data
  else throw new Error('setAvatar needs image data, or null to clear the avatar.')

  const out = await callRpc(api, 'profiles.set_asset', params, 'Agent avatars', AVATAR_HINT)
  const row = isRecord(out) ? out : {}
  return { size: count(row.size), removed: count(row.removed) }
}

// ── Models ─────────────────────────────────────────────────────────────────

/** One model's price, in the dollars-per-million-tokens strings Hermes formats. */
export type ModelPrice = {
  /** Undefined when Hermes has not priced that side; never zero, which is a real price. */
  input?: string
  output?: string
  cache?: string
  /** Hermes's own flag for a model that costs nothing to run. */
  free: boolean
  /** A sale: the percentage off and the list price it came from. */
  discountPercent?: number
  wasInput?: string
  wasOutput?: string
}

export type ModelCapability = {
  fast: boolean
  reasoning: boolean
  contextWindow?: number
  reasoningEfforts?: string[]
  /**
   * Hermes's capability row carries no vision flag today, so this stays undefined unless a
   * gateway reports one: a missing flag is "not reported", never "cannot see images".
   */
  vision?: boolean
}

export type ModelProvider = {
  slug: string
  name: string
  authenticated?: boolean
  /** How the provider is signed in, when Hermes says: `api_key`, `oauth`, and so on. */
  authType?: string
  /** Hermes's own sentence for why a provider is not usable yet, shown as-is. */
  warning?: string
  isCurrent?: boolean
  models: string[]
  /** Other ids that resolve to this provider, such as old names Hermes still accepts. */
  aliases: string[]
  /** The models the provider puts forward, which is a shorter list than `models`. */
  featuredModels: string[]
  /** Models Hermes knows of but cannot serve here: out of date, withdrawn, or not on this plan. */
  unavailableModels: string[]
  /** Price per model id. Empty while `pricingPending`, because an unpriced model is unknown. */
  pricing: Record<string, ModelPrice>
  /**
   * Hermes serves its cached catalogue before it has fetched prices, and marks that with
   * `pricing_pending`. Prices are then unknown rather than absent, and certainly not free.
   */
  pricingPending: boolean
  capabilities: Record<string, ModelCapability>
  /** The welcome host's free tier. Undefined when Hermes does not say, which is not "off". */
  freeTier?: boolean
  freeTierPending: boolean
}

/** What we can honestly say about a model's price, and where each fact came from. */
export type PriceFacts = {
  /** The gateway's own list price for this model, when it reports one. */
  list?: ModelPrice
  /**
   * Dollars per Mtok measured from Hermes's own spend. A measured rate is our arithmetic over
   * tokens and cost, never the provider's list price, so it is labelled as measured.
   */
  measuredPerMtok?: number | null
}

/**
 * One line about what a model costs. A list price is printed as Hermes reported it; measured spend
 * is printed with `≈` and the word `measured`; with neither there is nothing true to print, so the
 * line is empty rather than the word unknown.
 */
export function priceLabel(facts: PriceFacts = {}): string {
  const { list, measuredPerMtok } = facts
  if (list?.free) return 'free'
  const parts: string[] = []
  if (list?.input) parts.push(`${list.input}/Mtok in`)
  if (list?.output) parts.push(`${list.output}/Mtok out`)
  if (list?.cache) parts.push(`${list.cache}/Mtok cached`)
  if (parts.length) return parts.join(' · ')
  if (typeof measuredPerMtok === 'number' && Number.isFinite(measuredPerMtok) && measuredPerMtok > 0) {
    return `≈${usd(measuredPerMtok)}/Mtok measured`
  }
  return ''
}

/** Dollars at a width a person reads: two places, and four below a cent so a cheap model is not zero. */
export function usd(value: number): string {
  if (!Number.isFinite(value) || value <= 0) return '$0.00'
  return value >= 0.01 ? `$${value.toFixed(2)}` : `$${value.toFixed(4)}`
}

/** Whether a model reads images, from the flag Hermes sends when it sends one. */
export function visionLabel(capability: ModelCapability | undefined): string {
  if (capability?.vision === true) return 'vision'
  if (capability?.vision === false) return 'no vision'
  return 'vision not reported'
}

/** What the model picker offers, and what the agent is on now. */
export type ModelCatalog = {
  model?: string
  provider?: string
  providers: ModelProvider[]
}

/**
 * The providers and models Hermes knows about. Unconfigured providers are included on purpose:
 * the picker shows them greyed with a sign-in prompt rather than pretending they do not exist.
 */
export async function models(api: HermesApi, input: { agent?: string } = {}): Promise<ModelCatalog> {
  const params: Record<string, unknown> = { include_unconfigured: true }
  if (input.agent) params.profile = input.agent
  const out = await callRpc(api, 'model.options', params, 'The model list')
  const row = isRecord(out) ? out : {}
  return {
    model: text(row.model),
    provider: text(row.provider),
    providers: records(row.providers)
      .filter((entry) => typeof entry.slug === 'string')
      .map((entry) => providerOf(entry)),
  }
}

function providerOf(entry: Record<string, unknown>): ModelProvider {
  const slug = String(entry.slug)
  const pricingPending = entry.pricing_pending === true
  return {
    slug,
    name: text(entry.name) ?? slug,
    authenticated: entry.authenticated === true,
    authType: text(entry.auth_type),
    warning: text(entry.warning),
    isCurrent: entry.is_current === true,
    models: strings(entry.models),
    aliases: strings(entry.aliases),
    featuredModels: strings(entry.featured_models),
    unavailableModels: strings(entry.unavailable_models),
    pricing: pricingOf(entry.pricing, pricingPending),
    pricingPending,
    capabilities: capabilitiesOf(entry.capabilities),
    freeTier: typeof entry.free_tier === 'boolean' ? entry.free_tier : undefined,
    freeTierPending: entry.free_tier_pending === true,
  }
}

function pricingOf(value: unknown, pending: boolean): Record<string, ModelPrice> {
  // The cached-only answer has prices it has not fetched yet. Reading that as "no price" would
  // make every model look free, so the pending flag empties the map and the page says unknown.
  if (pending || !isRecord(value)) return {}
  const out: Record<string, ModelPrice> = {}
  for (const [model, row] of Object.entries(value)) {
    if (!isRecord(row)) continue
    const price = priceOf(row)
    if (price) out[model] = price
  }
  return out
}

function priceOf(row: Record<string, unknown>): ModelPrice | undefined {
  // Hermes sends formatted dollars; an empty string is "not known" and "free" is a real price.
  const free = row.free === true || word(row.input) === 'free' || word(row.output) === 'free'
  if (free) return { free: true }
  const price: ModelPrice = { free: false }
  const input = dollars(row.input)
  const output = dollars(row.output)
  const cache = dollars(row.cache)
  if (input) price.input = input
  if (output) price.output = output
  if (cache) price.cache = cache
  const discount = count(row.discount_percent)
  if (discount !== undefined) price.discountPercent = discount
  const wasInput = dollars(row.was_input)
  const wasOutput = dollars(row.was_output)
  if (wasInput) price.wasInput = wasInput
  if (wasOutput) price.wasOutput = wasOutput
  // Nothing to say about this model's price: leave it out rather than show a blank row.
  if (!input && !output && !cache) return undefined
  return price
}

function capabilitiesOf(value: unknown): Record<string, ModelCapability> {
  if (!isRecord(value)) return {}
  const out: Record<string, ModelCapability> = {}
  for (const [model, row] of Object.entries(value)) {
    if (!isRecord(row)) continue
    const capability: ModelCapability = { fast: row.fast === true, reasoning: row.reasoning === true }
    const window = count(row.context_window)
    if (window !== undefined && window > 0) capability.contextWindow = window
    const efforts = strings(row.reasoning_efforts)
    if (efforts.length) capability.reasoningEfforts = efforts
    if (typeof row.vision === 'boolean') capability.vision = row.vision
    out[model] = capability
  }
  return out
}

/** `""` means Hermes does not know this price; a price of zero would have been a number. */
function dollars(value: unknown): string | undefined {
  const text = word(value)
  if (!text || text === 'free') return undefined
  return text
}

function word(value: unknown): string | undefined {
  return typeof value === 'string' ? value.trim().toLowerCase() || undefined : undefined
}

// ── Mapping ────────────────────────────────────────────────────────────────

function agentOf(row: Record<string, unknown>): Agent | null {
  const name = text(row.name)
  if (!name) return null
  return {
    name,
    path: text(row.path),
    isDefault: row.is_default === true,
    model: text(row.model),
    provider: text(row.provider),
    displayName: text(row.display_name),
    description: text(row.description),
    skillCount: count(row.skill_count),
    hasAvatar: row.has_avatar === true,
    lastChat: lastChatOf(row.last_session, name),
  }
}

function lastChatOf(value: unknown, agent: string): Chat | undefined {
  if (!isRecord(value)) return undefined
  const id = text(value.id)
  if (!id) return undefined
  return {
    id,
    profile: agent,
    title: text(value.title) ?? '',
    // The preview row carries no source; a session Hermes previews for the roster is local.
    source: text(value.source) ?? 'local',
    startedAt: count(value.started_at) ?? count(value.last_active) ?? 0,
    messageCount: count(value.message_count) ?? 0,
    running: false,
  }
}

type ConfigFacts = { path?: string; memoryEnabled?: boolean; userProfileEnabled?: boolean }

/**
 * The profile's home and memory flags. `config.get` is profile-scoped, which is why the agent
 * name is sent rather than read from whatever home the gateway happens to be on.
 */
async function configOf(api: HermesApi, agent: string): Promise<ConfigFacts> {
  const read = async (key: string): Promise<Record<string, unknown> | undefined> => {
    try {
      const out = await api.rpc('config.get', { profile: agent, key })
      return isRecord(out) ? out : undefined
    } catch {
      // A backend without this getter still gets an editor snapshot; the facts stay unknown.
      return undefined
    }
  }
  const [full, home] = await Promise.all([read('full'), read('profile')])

  const facts: ConfigFacts = {}
  const path = text(home?.home)
  if (path) facts.path = path

  // A config that came back is what Hermes would act on; no `memory` section at all means the
  // shipped defaults, which are both stores on. A failed read leaves the facts unknown instead.
  const config = full && isRecord(full.config) ? full.config : undefined
  if (config) {
    const memory: Record<string, unknown> = isRecord(config.memory) ? config.memory : {}
    facts.memoryEnabled = truthy(memory.memory_enabled, true)
    facts.userProfileEnabled = truthy(memory.user_profile_enabled, true)
  }
  return facts
}

// ── Small readers, so a shape surprise becomes undefined rather than a throw ─

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null
}

function records(value: unknown): Record<string, unknown>[] {
  if (!Array.isArray(value)) return []
  return value.filter(isRecord)
}

/** A list of ids; anything that is not a non-empty string is dropped rather than shown. */
function strings(value: unknown): string[] {
  if (!Array.isArray(value)) return []
  return value.filter((item): item is string => typeof item === 'string' && item.trim() !== '').map((item) => item.trim())
}

function text(value: unknown): string | undefined {
  if (typeof value !== 'string') return undefined
  const trimmed = value.trim()
  return trimmed ? trimmed : undefined
}

function count(value: unknown): number | undefined {
  return typeof value === 'number' && Number.isFinite(value) ? value : undefined
}

/** Hermes writes booleans as booleans, but config files edited by hand carry words. */
function truthy(value: unknown, fallback: boolean): boolean {
  if (typeof value === 'boolean') return value
  if (typeof value === 'number') return value !== 0
  if (typeof value === 'string') {
    const word = value.trim().toLowerCase()
    if (['true', 'yes', 'on', '1'].includes(word)) return true
    if (['false', 'no', 'off', '0', ''].includes(word)) return false
  }
  return fallback
}
