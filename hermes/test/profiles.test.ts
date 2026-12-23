// Drives profiles.ts against a scripted gateway: `rpc` answers from a table and records every
// call, so nothing here opens a socket, reaches the network or reads a real Hermes state file.

import { test } from 'node:test'
import assert from 'node:assert/strict'
import type { HermesApi } from '../src/types.ts'
import { RpcError } from '../src/gateway.ts'
import { avatar, checkName, configure, create, describe, list, models, priceLabel, setAvatar, visionLabel } from '../src/profiles.ts'

type Call = { method: string; params: Record<string, unknown> }
type Answer = unknown | ((params: Record<string, unknown>) => unknown)

class FakeGateway {
  readonly calls: Call[] = []
  readonly restCalls: string[] = []
  private readonly answers = new Map<string, Answer>()

  answer(method: string, value: Answer): this {
    this.answers.set(method, value)
    return this
  }

  async rpc(method: string, params: Record<string, unknown> = {}): Promise<unknown> {
    this.calls.push({ method, params })
    if (!this.answers.has(method)) throw new RpcError(-32601, `no such method: ${method}`)
    const value = this.answers.get(method)
    if (typeof value === 'function') return (value as (p: Record<string, unknown>) => unknown)(params)
    if (value instanceof Error) throw value
    return value
  }

  async rest(method: string, path: string): Promise<unknown> {
    this.restCalls.push(`${method} ${path}`)
    throw new Error('profiles.ts should not need REST')
  }

  /** Everything asked of one method, in order. */
  callsTo(method: string): Call[] {
    return this.calls.filter((call) => call.method === method)
  }

  api(): HermesApi {
    // The modules only use rpc/rest; the rest of the interface belongs to L1 and is not under test.
    return this as unknown as HermesApi
  }
}

// ── The roster ─────────────────────────────────────────────────────────────

test('list puts the default agent first and keeps the roster order after it', async () => {
  const fake = new FakeGateway().answer('profiles.list', {
    profiles: [
      {
        name: 'work',
        path: '/opt/data/profiles/work',
        model: 'claude-x',
        provider: 'anthropic',
        skill_count: 3,
        has_avatar: true,
        last_session: { id: 's-1', title: 'Deploy notes', started_at: 1700000000, message_count: 4 },
      },
      { name: 'default', path: '/opt/data', is_default: true, model: 'gpt-y', provider: 'openai' },
      { name: 'research', path: '/opt/data/profiles/research', description: 'Reads papers' },
    ],
  })

  const agents = await list(fake.api())

  assert.deepEqual(
    agents.map((agent) => agent.name),
    ['default', 'work', 'research'],
    'default first, the rest as Hermes listed them',
  )
  assert.equal(agents[0].isDefault, true)
  assert.equal(agents[0].model, 'gpt-y')
  assert.equal(agents[0].provider, 'openai')
  assert.equal(agents[1].skillCount, 3)
  assert.equal(agents[1].hasAvatar, true)
  assert.deepEqual(agents[1].lastChat, {
    id: 's-1',
    profile: 'work',
    title: 'Deploy notes',
    source: 'local',
    startedAt: 1700000000,
    messageCount: 4,
    running: false,
  })
  assert.equal(agents[2].lastChat, undefined, 'no session reported, no chat invented')
  assert.deepEqual(fake.callsTo('profiles.list')[0].params, { include_sessions: true })
  assert.deepEqual(fake.restCalls, [])
})

test('list names the missing feature when the backend has no profiles', async () => {
  const fake = new FakeGateway()
  await assert.rejects(list(fake.api()), (error: unknown) => {
    assert.ok(error instanceof RpcError)
    assert.equal(error.code, -32601)
    assert.match(error.message, /The agent roster is not available from this Hermes/)
    assert.match(error.message, /profiles\.list/)
    return true
  })
})

// ── Names ──────────────────────────────────────────────────────────────────

test('checkName accepts what Hermes accepts and refuses the rest before any call', async () => {
  for (const name of ['work', 'work-2', 'my_agent', 'a', 'x'.repeat(64)]) {
    assert.equal(checkName(name), name)
  }
  for (const name of ['', '   ', 'Work', 'my agent', 'a/b', 'x'.repeat(65), '-lead', 'default', 'hermes']) {
    assert.throws(() => checkName(name), /name|reserved|built-in/, `should refuse ${JSON.stringify(name)}`)
  }

  const fake = new FakeGateway()
  await assert.rejects(create(fake.api(), { name: 'My Agent' }), /lowercase letters, digits, dashes or underscores/)
  assert.deepEqual(fake.calls, [], 'a refused name never reaches Hermes')
})

// ── Create ─────────────────────────────────────────────────────────────────

test('create sends only the fields it was given and answers with the roster row', async () => {
  const fake = new FakeGateway()
    .answer('profiles.create', { ok: true, name: 'work', path: '/opt/data/profiles/work' })
    .answer('profiles.list', {
      profiles: [{ name: 'work', path: '/opt/data/profiles/work', model: 'claude-x', provider: 'anthropic' }],
    })

  const agent = await create(fake.api(), {
    name: 'work',
    description: 'Builds things',
    model: 'claude-x',
    provider: 'anthropic',
    copyFrom: 'default',
  })

  assert.deepEqual(fake.callsTo('profiles.create')[0].params, {
    name: 'work',
    description: 'Builds things',
    model: 'claude-x',
    provider: 'anthropic',
    clone_from: 'default',
  })
  assert.deepEqual(agent, {
    name: 'work',
    path: '/opt/data/profiles/work',
    isDefault: false,
    model: 'claude-x',
    provider: 'anthropic',
    displayName: undefined,
    description: undefined,
    skillCount: undefined,
    hasAvatar: false,
    lastChat: undefined,
  })
  assert.equal(fake.callsTo('profiles.list').length, 1, 'the create is followed by a fresh roster read')
})

test('create still answers when the roster read is unavailable', async () => {
  const fake = new FakeGateway().answer('profiles.create', {
    ok: true,
    name: 'work',
    path: '/opt/data/profiles/work',
  })

  const agent = await create(fake.api(), { name: 'work', model: 'claude-x' })
  assert.equal(agent.name, 'work')
  assert.equal(agent.path, '/opt/data/profiles/work')
  assert.equal(agent.model, 'claude-x')
})

test('create passes Hermes own refusal through', async () => {
  const refusal = new RpcError(4062, "a profile named 'work' already exists")
  const fake = new FakeGateway().answer('profiles.create', refusal)
  await assert.rejects(create(fake.api(), { name: 'work' }), (error: unknown) => error === refusal)
})

// ── Describe ───────────────────────────────────────────────────────────────

test('describe maps the editor snapshot and the config facts behind it', async () => {
  const fake = new FakeGateway()
    .answer('profiles.describe', {
      name: 'work',
      description: 'Builds things',
      soul: 'You are terse.',
      model: { provider: 'anthropic', default: 'claude-x' },
      skills: [
        { name: 'deploy', enabled: true },
        { name: 'review', enabled: false },
      ],
      toolsets: [{ name: 'shell', enabled: true, label: 'Shell', tool_count: 4 }],
      toolsets_pinned: true,
      mcp_servers: [],
    })
    .answer('config.get', (params: Record<string, unknown>) =>
      params.key === 'full'
        ? { config: { memory: { memory_enabled: true, user_profile_enabled: false } } }
        : { home: '/opt/data/profiles/work' },
    )

  const profile = await describe(fake.api(), 'work')

  assert.equal(profile.name, 'work')
  assert.equal(profile.description, 'Builds things')
  assert.equal(profile.persona, 'You are terse.')
  assert.equal(profile.model, 'claude-x')
  assert.equal(profile.provider, 'anthropic')
  assert.equal(profile.skillCount, 2)
  assert.deepEqual(profile.toolsets, [
    { name: 'shell', enabled: true, label: 'Shell', description: undefined, toolCount: 4 },
  ])
  assert.equal(profile.toolsetsPinned, true)
  assert.equal(profile.memoryEnabled, true)
  assert.equal(profile.userProfileEnabled, false)
  assert.equal(profile.path, '/opt/data/profiles/work')
  assert.deepEqual(fake.callsTo('profiles.describe')[0].params, { name: 'work' })
})

test('describe leaves memory unknown when the config getter is absent', async () => {
  const fake = new FakeGateway().answer('profiles.describe', {
    name: 'work',
    soul: 'You are terse.',
    model: { provider: 'anthropic', default: 'claude-x' },
    skills: [],
    toolsets: [],
  })

  const profile = await describe(fake.api(), 'work')

  assert.equal(profile.persona, 'You are terse.')
  assert.equal(profile.model, 'claude-x')
  assert.equal(profile.memoryEnabled, undefined, 'unknown is not "off"')
  assert.equal(profile.userProfileEnabled, undefined)
  assert.equal(profile.path, undefined)
  assert.equal(profile.toolsetsPinned, false)
})

test('describe treats a config without a memory section as Hermes defaults, which are on', async () => {
  const fake = new FakeGateway()
    .answer('profiles.describe', { name: 'work', model: {}, skills: [], toolsets: [] })
    .answer('config.get', (params: Record<string, unknown>) => (params.key === 'full' ? { config: {} } : {}))

  const profile = await describe(fake.api(), 'work')
  assert.equal(profile.memoryEnabled, true)
  assert.equal(profile.userProfileEnabled, true)
})

// ── Configure ──────────────────────────────────────────────────────────────

test('configure sends only the changed keys', async () => {
  const fake = new FakeGateway().answer('profiles.configure', {
    ok: true,
    applied: { model: true, soul: true },
  })

  const result = await configure(fake.api(), 'work', { model: 'claude-x', persona: 'Be brief.' })

  assert.deepEqual(fake.callsTo('profiles.configure')[0].params, {
    name: 'work',
    model: 'claude-x',
    soul: 'Be brief.',
  })
  assert.deepEqual(result.applied, { model: true, persona: true })
  assert.equal(result.confirmRequired, undefined)
})

test('configure reports a guarded model pick without claiming it was applied', async () => {
  const fake = new FakeGateway().answer('profiles.configure', {
    ok: false,
    applied: { model: false },
    confirm_required: true,
    confirm_message: 'This model costs more per token than the current one.',
  })

  const result = await configure(fake.api(), 'work', { model: 'expensive-x', provider: 'anthropic' })
  assert.deepEqual(result.applied, { model: false })
  assert.equal(result.confirmRequired, true)
  assert.match(result.confirmMessage ?? '', /costs more/)
})

test('configure with nothing to change makes no call', async () => {
  const fake = new FakeGateway()
  assert.deepEqual(await configure(fake.api(), 'work', {}), { applied: {} })
  assert.deepEqual(fake.calls, [])
})

// ── Avatars ────────────────────────────────────────────────────────────────

test('avatar reads the stored image and setAvatar writes or clears it', async () => {
  const fake = new FakeGateway()
    .answer('profiles.get_asset', { found: true, mime: 'image/png', size: 12, data: 'data:image/png;base64,AAAA' })
    .answer('profiles.set_asset', { ok: true, asset: 'avatar', size: 12 })

  const api = fake.api()
  const stored = await avatar(api, 'work')
  assert.deepEqual(stored, { found: true, mime: 'image/png', size: 12, data: 'data:image/png;base64,AAAA' })
  assert.deepEqual(fake.callsTo('profiles.get_asset')[0].params, { name: 'work', asset: 'avatar' })

  assert.deepEqual(await setAvatar(api, 'work', 'data:image/png;base64,AAAA'), { size: 12, removed: undefined })
  assert.deepEqual(fake.callsTo('profiles.set_asset')[0].params, {
    name: 'work',
    asset: 'avatar',
    data: 'data:image/png;base64,AAAA',
  })

  await setAvatar(api, 'work', null)
  assert.deepEqual(fake.callsTo('profiles.set_asset')[1].params, { name: 'work', asset: 'avatar', clear: true })
})

test('avatar reports that Hermes owns avatars when the asset methods are absent', async () => {
  const fake = new FakeGateway()
  await assert.rejects(avatar(fake.api(), 'work'), (error: unknown) => {
    assert.ok(error instanceof RpcError)
    assert.equal(error.code, -32601)
    assert.match(error.message, /managed in Hermes itself/)
    return true
  })
})

// ── Models ─────────────────────────────────────────────────────────────────

test('models lists providers, including ones that still need a sign-in', async () => {
  const fake = new FakeGateway().answer('model.options', {
    model: 'claude-x',
    provider: 'anthropic',
    providers: [
      { slug: 'anthropic', name: 'Anthropic', authenticated: true, is_current: true, models: ['claude-x', 'claude-y'] },
      {
        slug: 'openai',
        name: 'OpenAI',
        authenticated: false,
        auth_type: 'api_key',
        warning: 'paste OPENAI_API_KEY to activate',
        models: [],
      },
    ],
  })

  const catalog = await models(fake.api(), { agent: 'work' })

  assert.equal(catalog.model, 'claude-x')
  assert.equal(catalog.provider, 'anthropic')
  assert.deepEqual(
    catalog.providers.map((provider) => [provider.slug, provider.authenticated, provider.isCurrent, provider.models.length]),
    [
      ['anthropic', true, true, 2],
      ['openai', false, false, 0],
    ],
  )
  assert.equal(catalog.providers[1].warning, 'paste OPENAI_API_KEY to activate')
  assert.equal(catalog.providers[1].authType, 'api_key')
  assert.deepEqual(fake.callsTo('model.options')[0].params, { include_unconfigured: true, profile: 'work' })
})

test('models keeps the price, capability and catalogue rows Hermes sent', async () => {
  const fake = new FakeGateway().answer('model.options', {
    model: 'claude-x',
    provider: 'anthropic',
    providers: [
      {
        slug: 'anthropic',
        name: 'Anthropic',
        authenticated: true,
        is_current: true,
        models: ['claude-x', 'claude-y', 'claude-old'],
        aliases: ['anthropic-legacy'],
        featured_models: ['claude-x'],
        unavailable_models: ['claude-old'],
        free_tier: false,
        pricing: {
          'claude-x': { input: '$3.00', output: '$15.00', cache: '$0.30' },
          'claude-y': { input: 'free', output: 'free' },
        },
        capabilities: {
          'claude-x': { fast: true, reasoning: true, context_window: 200000, reasoning_efforts: ['low', 'high'] },
          'claude-y': { fast: false, reasoning: true },
        },
      },
    ],
  })

  const provider = (await models(fake.api())).providers[0]

  assert.deepEqual(provider.aliases, ['anthropic-legacy'])
  assert.deepEqual(provider.featuredModels, ['claude-x'])
  assert.deepEqual(provider.unavailableModels, ['claude-old'])
  assert.equal(provider.freeTier, false)
  assert.equal(provider.pricingPending, false)
  assert.deepEqual(provider.pricing['claude-x'], { free: false, input: '$3.00', output: '$15.00', cache: '$0.30' })
  assert.deepEqual(provider.pricing['claude-y'], { free: true })
  assert.deepEqual(provider.capabilities['claude-x'], {
    fast: true,
    reasoning: true,
    contextWindow: 200000,
    reasoningEfforts: ['low', 'high'],
  })
  // Hermes sent no vision flag, so the answer is "not reported" rather than "cannot see images".
  assert.equal(provider.capabilities['claude-x'].vision, undefined)
})

test('pending prices and a pending free tier read as unknown, which is not free', async () => {
  const fake = new FakeGateway().answer('model.options', {
    providers: [
      {
        slug: 'acme',
        name: 'Acme',
        models: ['model-a'],
        pricing_pending: true,
        pricing: { 'model-a': { input: 'free', output: 'free' } },
        free_tier_pending: true,
      },
    ],
  })

  const provider = (await models(fake.api())).providers[0]

  // The cached catalogue ships prices it has not fetched: keeping them would show every model free.
  assert.deepEqual(provider.pricing, {})
  assert.equal(provider.pricingPending, true)
  // Nothing priced and nothing measured is nothing to print: the row says nothing about money.
  assert.equal(priceLabel({ list: provider.pricing['model-a'] }), '')
  // Hermes did not say whether there is a free tier, which is not the same as there being none.
  assert.equal(provider.freeTier, undefined)
  assert.equal(provider.freeTierPending, true)
})

test('a model with no price on either side is left out of the price map', async () => {
  const fake = new FakeGateway().answer('model.options', {
    providers: [
      {
        slug: 'acme',
        name: 'Acme',
        models: ['model-a', 'model-b'],
        pricing: { 'model-a': { input: '', output: '' }, 'model-b': { input: '$1.00', output: '' } },
      },
    ],
  })

  const provider = (await models(fake.api())).providers[0]

  assert.deepEqual(Object.keys(provider.pricing), ['model-b'])
  assert.equal(priceLabel({ list: provider.pricing['model-a'] }), '')
})

test('the price and vision labels say what is known and never guess the rest', () => {
  assert.equal(
    priceLabel({ list: { free: false, input: '$3.00', output: '$15.00' } }),
    '$3.00/Mtok in \u00b7 $15.00/Mtok out',
  )
  assert.equal(priceLabel({ list: { free: false, input: '$1.00' } }), '$1.00/Mtok in')
  assert.equal(priceLabel({ list: { free: true } }), 'free')
  // A rate we measured is said to be measured; it is never dressed up as a provider's price.
  assert.equal(priceLabel({ measuredPerMtok: 0.0165 }), '\u2248$0.02/Mtok measured')
  // No list price and no measurement: nothing about money, and never the word unknown.
  assert.equal(priceLabel({}), '')
  assert.equal(priceLabel(undefined), '')
  assert.equal(priceLabel({ measuredPerMtok: 0 }), '')

  assert.equal(visionLabel({ fast: true, reasoning: false, vision: true }), 'vision')
  assert.equal(visionLabel({ fast: true, reasoning: false, vision: false }), 'no vision')
  assert.equal(visionLabel({ fast: true, reasoning: false }), 'vision not reported')
  assert.equal(visionLabel(undefined), 'vision not reported')
})
