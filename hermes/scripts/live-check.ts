// Runs the backend against a Hermes that is really there.
//
// The unit gate proves the pieces agree with each other; this proves the whole thing reaches an
// agent and comes back with its answer. It spawns `vouy-hermes acp` exactly as the GUI does, with
// the same stdio protocol, and needs a Hermes on this machine (`hermes gateway attach`) or
// VOUY_HERMES_URL / VOUY_HERMES_TOKEN for one that is not.
//
//   node hermes/scripts/live-check.ts [prompt]
//
// Exits 0 when the agent answered, 1 with the reason when it did not.

import { spawn } from 'node:child_process'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const here = dirname(fileURLToPath(import.meta.url))
const entry = join(here, '..', 'src', 'main.ts')
const prompt = process.argv[2] ?? 'Reply with exactly this and nothing else: HERMES-BACKEND-OK'

const child = spawn(process.execPath, [entry, 'acp'], {
  stdio: ['pipe', 'pipe', 'pipe'],
  env: { ...process.env, VOUY_HERMES_DEBUG: '1' },
})

let nextId = 0
const pending = new Map()
const text = []
const events = []
let done
const finished = new Promise((resolve) => (done = resolve))

child.stderr.on('data', (b) => {
  if (process.env.VOUY_HERMES_DEBUG) process.stderr.write(`[backend] ${b}`)
})
child.on('exit', (code) => done({ error: `backend exited with ${code}` }))

let buffer = ''
child.stdout.on('data', (chunk) => {
  buffer += chunk
  let cut
  while ((cut = buffer.indexOf('\n')) >= 0) {
    const line = buffer.slice(0, cut).trim()
    buffer = buffer.slice(cut + 1)
    if (!line) continue
    let frame
    try {
      frame = JSON.parse(line)
    } catch {
      return done({ error: `backend wrote a non-JSON line: ${line.slice(0, 200)}` })
    }
    if (frame.id !== undefined && pending.has(frame.id)) {
      const { resolve, reject } = pending.get(frame.id)
      pending.delete(frame.id)
      frame.error ? reject(new Error(`${frame.error.message ?? 'error'}`)) : resolve(frame.result)
      continue
    }
    if (frame.method === 'session/update') {
      const update = frame.params?.update ?? {}
      events.push(update.sessionUpdate)
      if (update.sessionUpdate === 'agent_message_chunk') {
        for (const block of update.content ? [update.content] : []) {
          if (block?.type === 'text' && block.text) text.push(block.text)
        }
      }
    }
    if (frame.method === 'session/request_permission') {
      // The agent stopped to ask. Answer the first "allow" option so the turn can continue.
      const options = frame.params?.options ?? []
      const allow = options.find((o) => `${o.kind ?? o.optionId ?? ''}`.includes('allow')) ?? options[0]
      write({ jsonrpc: '2.0', id: frame.id, result: { outcome: { outcome: 'selected', optionId: allow?.optionId } } })
    }
  }
})

function write(frame) {
  child.stdin.write(`${JSON.stringify(frame)}\n`)
}

function request(method, params = {}) {
  const id = ++nextId
  return new Promise((resolve, reject) => {
    pending.set(id, { resolve, reject })
    write({ jsonrpc: '2.0', id, method, params })
    setTimeout(() => {
      if (pending.delete(id)) reject(new Error(`${method} timed out`))
    }, 180_000)
  })
}

try {
  const init = await request('initialize', {
    protocolVersion: 1,
    clientCapabilities: { fs: { readTextFile: false, writeTextFile: false }, terminal: false },
  })
  console.log(`connected: ${init?.agentInfo?.name ?? 'agent'} ${init?.agentInfo?.version ?? ''}`.trim())

  const session = await request('session/new', { cwd: process.cwd(), mcpServers: [] })
  console.log(`session: ${session.sessionId}`)

  const turn = request('session/prompt', {
    sessionId: session.sessionId,
    prompt: [{ type: 'text', text: prompt }],
  })
  const result = await turn
  const answer = text.join('').trim()
  console.log(`answer: ${answer.slice(0, 400)}`)
  console.log(`events: ${[...new Set(events)].join(', ')}`)
  if (!answer) throw new Error('the agent produced no text')
  console.log(`stop: ${result?.stopReason ?? 'end_turn'}`)
  console.log('LIVE CHECK PASSED')
  child.kill()
  process.exit(0)
} catch (error) {
  const reason = (await Promise.race([finished, Promise.resolve(null)]))?.error
  console.error(`LIVE CHECK FAILED: ${error.message}${reason ? ` (${reason})` : ''}`)
  child.kill()
  process.exit(1)
}
