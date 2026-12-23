import assert from 'node:assert/strict'
import test from 'node:test'
import { hintFor, palette, parseCatalog, resolveCommand, runsWhileBusy } from '../src/commands.ts'

// The shape a live gateway (Hermes 1.0.8) publishes, trimmed to the parts that decide behaviour.
const raw = {
  pairs: [
    ['/title', 'Rename this chat'],
    ['/status', 'Show session status'],
    ['/backup', 'Snapshots and exports'],
    ['/new', 'Start a new chat'],
    ['/stop', 'Stop the running turn'],
    ['/undo', 'Drop the last turn']
  ],
  sub: { '/backup': ['snapshot', 'export', 'import'] },
  canon: { '/reset': '/new', '/clear': '/clear' },
  retired: { '/set-home': '`/set-home` is now `/sethome`.' },
  commands: {
    '/title': { argument_mode: 'text', desktop: null, slash_exec: null },
    '/status': { argument_mode: null, desktop: 'terminal', slash_exec: true },
    '/backup': { argument_mode: 'options', desktop: 'terminal', slash_exec: false },
    '/new': { argument_mode: 'text', desktop: null, slash_exec: false },
    '/stop': { argument_mode: null, desktop: 'terminal', slash_exec: false },
    '/undo': { argument_mode: null, desktop: 'terminal', slash_exec: false },
    '/plug': { argument_mode: 'mixed', desktop: null, slash_exec: true }
  },
  plugin_busy_commands: ['plug'],
  categories: [{ name: 'chat', pairs: [] }, { name: 'maintenance', pairs: [] }]
}

test('the catalogue keeps the parts that decide what happens, not just names', () => {
  const catalog = parseCatalog(raw)
  assert.equal(catalog.entries.size, 7)
  assert.equal(catalog.entries.get('/title')?.description, 'Rename this chat')
  assert.deepEqual(catalog.entries.get('/backup')?.choices, ['snapshot', 'export', 'import'])
  assert.equal(catalog.entries.get('/new')?.slashExec, false)
  assert.equal(catalog.entries.get('/status')?.slashExec, true)
  assert.equal(catalog.entries.get('/plug')?.argumentMode, 'mixed')
  assert.equal(catalog.entries.get('/status')?.argumentMode, null)
  assert.deepEqual(catalog.categories, ['chat', 'maintenance'])
  assert.equal(catalog.canon.get('/reset'), '/new')
  assert.equal(catalog.retired.get('/set-home'), '`/set-home` is now `/sethome`.')
  assert.ok(catalog.busy.has('/plug'))
})

test('a command the gateway runs is dispatched with its arguments intact', () => {
  const catalog = parseCatalog(raw)
  const out = resolveCommand(catalog, '/title  Deep water maps ')
  assert.equal(out.kind, 'dispatch')
  if (out.kind !== 'dispatch') return
  assert.equal(out.name, '/title')
  assert.equal(out.args, 'Deep water maps')
})

test('an alias resolves to the command it names, and its answer stays honest', () => {
  const catalog = parseCatalog(raw)
  const out = resolveCommand(catalog, '/reset')
  assert.equal(out.kind, 'local')
  if (out.kind !== 'local') return
  assert.equal(out.name, '/new')
  assert.match(out.plan.call === 'none' ? out.plan.notice : '', /sidebar/)
})

test('a retired name answers with its notice instead of being sent', () => {
  const catalog = parseCatalog(raw)
  const out = resolveCommand(catalog, '/set-home')
  assert.equal(out.kind, 'retired')
  if (out.kind !== 'retired') return
  assert.match(out.notice, /now `\/sethome`/)
})

test('a name nobody knows stays unknown: a typo is not a command', () => {
  const catalog = parseCatalog(raw)
  assert.equal(resolveCommand(catalog, '/nope').kind, 'unknown')
  assert.equal(resolveCommand(catalog, 'hello').kind, 'unknown')
})

test('client-local names map onto the gateway methods that do the same thing', () => {
  const catalog = parseCatalog(raw)
  const stop = resolveCommand(catalog, '/stop')
  assert.equal(stop.kind, 'local')
  if (stop.kind === 'local' && stop.plan.call === 'session.interrupt') assert.ok(true)
  else assert.fail('stop should interrupt the turn')

  const undo = resolveCommand(catalog, '/undo')
  assert.equal(undo.kind, 'local')
  if (undo.kind === 'local' && undo.plan.call === 'session.undo') assert.equal(undo.plan.intent, 'undo')
  else assert.fail('undo should undo a turn')
})

test('a client-local name with no gateway equivalent says where it does run', () => {
  const catalog = parseCatalog(raw)
  const out = resolveCommand(catalog, '/backup snapshot')
  assert.equal(out.kind, 'local')
  if (out.kind !== 'local' || out.plan.call !== 'none') return assert.fail('backup has no gateway call')
  assert.match(out.plan.notice, /Hermes terminal/)
})

test('the palette hint shows the choices a command actually takes', () => {
  const catalog = parseCatalog(raw)
  const entries = [...catalog.entries.values()]
  assert.equal(hintFor(catalog.entries.get('/backup')!), 'snapshot|export|import')
  assert.equal(hintFor(catalog.entries.get('/title')!), '<text>')
  assert.equal(hintFor(catalog.entries.get('/status')!), '')
  const rows = palette(entries)
  assert.ok(rows.every(row => !row.name.startsWith('/')))
  assert.equal(rows.find(row => row.name === 'backup')?.hint, 'snapshot|export|import')
})

test('mid-turn, only /stop and the gateway’s own busy list get through', () => {
  const catalog = parseCatalog(raw)
  assert.equal(runsWhileBusy(catalog, '/stop'), true)
  assert.equal(runsWhileBusy(catalog, '/plug'), true)
  assert.equal(runsWhileBusy(catalog, '/title'), false)
})

test('a catalogue that answers badly still yields what could be read', () => {
  const catalog = parseCatalog({ commands: { '/title': { argument_mode: 'text' } } })
  assert.equal(catalog.entries.size, 1)
  assert.equal(resolveCommand(catalog, '/title x').kind, 'dispatch')
  assert.equal(parseCatalog(null).entries.size, 0)
})
