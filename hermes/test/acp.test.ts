// Drives the ACP server by writing frames to stdin and reading the frames it writes to stdout.
// The Hermes side is the in-memory stub, so nothing here opens a socket.

import { test } from 'node:test'
import assert from 'node:assert/strict'
import { PassThrough } from 'node:stream'
import { AcpServer } from '../src/acp.ts'
import { StubHermes } from './stub-hermes.ts'

type Frame = Record<string, any>

const INITIALIZE: Frame = {
  protocolVersion: 1,
  clientCapabilities: {
    fs: { readTextFile: false, writeTextFile: false },
    terminal: false,
    session: { notices: {} },
    _meta: { vouy: { configOptionUpdates: true } }
  },
  clientInfo: { name: 'vouy-app', title: 'Vouy', version: '0.1.38' }
}

class Harness {
  readonly api = new StubHermes()
  readonly server: AcpServer
  private readonly input = new PassThrough()
  private readonly output = new PassThrough()
  private buffer = ''
  private readonly frames: Frame[] = []
  private readonly waiters: ((frame: Frame) => void)[] = []
  private seq = 0

  constructor(profile = 'default') {
    this.server = new AcpServer({ input: this.input, output: this.output, api: this.api, profile })
    this.output.setEncoding('utf8')
    this.output.on('data', (chunk: string) => this.read(chunk))
    this.server.start()
  }

  private read(chunk: string): void {
    this.buffer += chunk
    let cut = this.buffer.indexOf('\n')
    while (cut >= 0) {
      const line = this.buffer.slice(0, cut)
      this.buffer = this.buffer.slice(cut + 1)
      if (line.trim()) {
        // Every byte on stdout must be a frame; a stray log line breaks the test here.
        const frame = JSON.parse(line) as Frame
        const waiter = this.waiters.shift()
        if (waiter) waiter(frame)
        else this.frames.push(frame)
      }
      cut = this.buffer.indexOf('\n')
    }
  }

  next(timeoutMs = 3000): Promise<Frame> {
    const queued = this.frames.shift()
    if (queued) return Promise.resolve(queued)
    return new Promise<Frame>((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error('timed out waiting for a frame')), timeoutMs)
      this.waiters.push(frame => {
        clearTimeout(timer)
        resolve(frame)
      })
    })
  }

  send(frame: Frame): void {
    this.input.write(`${JSON.stringify(frame)}\n`)
  }

  sendRaw(text: string): void {
    this.input.write(text)
  }

  /** Send a request and read until its reply, returning the notifications seen first. */
  async request(method: string, params: Frame = {}): Promise<{ reply: Frame; seen: Frame[] }> {
    const id = `c${++this.seq}`
    this.send({ jsonrpc: '2.0', id, method, params })
    return this.untilReply(id)
  }

  async untilReply(id: string, timeoutMs = 3000): Promise<{ reply: Frame; seen: Frame[] }> {
    const seen: Frame[] = []
    for (;;) {
      const frame = await this.next(timeoutMs)
      if (frame.id === id && frame.method === undefined) return { reply: frame, seen }
      seen.push(frame)
    }
  }

  async initialize(): Promise<Frame> {
    const { reply } = await this.request('initialize', INITIALIZE)
    assert.equal(reply.error, undefined)
    return reply
  }

  async open(cwd = '/work'): Promise<string> {
    await this.initialize()
    const { reply } = await this.request('session/new', { cwd, mcpServers: [], _meta: { vouy: { profileMcpServers: true } } })
    assert.equal(reply.error, undefined)
    // The advertised config push follows the reply; consume it so turn tests start with a clean queue.
    const follow = await this.next()
    assert.equal(follow.params.update.sessionUpdate, 'config_option_update')
    return reply.result.sessionId as string
  }

  idle(): boolean {
    return this.frames.length === 0
  }

  close(): void {
    this.server.stop()
    this.input.end()
  }
}

async function waitFor(what: string, predicate: () => boolean): Promise<void> {
  for (let i = 0; i < 500; i++) {
    if (predicate()) return
    await new Promise(resolve => setImmediate(resolve))
  }
  throw new Error(`timed out waiting for ${what}`)
}

function kinds(frames: Frame[]): string[] {
  return frames.map(frame => frame.params?.update?.sessionUpdate).filter(Boolean)
}

test('initialize must come first, and advertises protocol 1', async () => {
  const h = new Harness()
  try {
    const early = await h.request('session/new', { cwd: '/work' })
    assert.equal(early.reply.error.code, -32600)
    assert.match(early.reply.error.message, /Not initialized/)

    const result = await h.initialize()
    assert.equal(result.result.protocolVersion, 1)
    assert.equal(result.result.agentInfo.name, 'vouy-hermes')
    assert.equal(result.result.agentCapabilities.loadSession, true)
    assert.deepEqual(result.result.agentCapabilities.promptCapabilities, {
      image: true,
      audio: false,
      embeddedContext: true
    })
    assert.ok(result.result.agentCapabilities.sessionCapabilities.list)
    assert.equal(result.result.agentCapabilities._meta.vouy.steering, true)
    assert.deepEqual(result.result.authMethods, [])

    const auth = await h.request('authenticate', { methodId: 'anything' })
    assert.deepEqual(auth.reply.result, {})
  } finally {
    h.close()
  }
})

test('session/new creates a Hermes chat and answers before notifying', async () => {
  const h = new Harness()
  try {
    await h.initialize()
    const { reply, seen } = await h.request('session/new', {
      cwd: '/work',
      mcpServers: [],
      _meta: { vouy: { profileMcpServers: true } }
    })
    assert.equal(reply.error, undefined)
    const result = reply.result as Frame
    assert.equal(result.sessionId, 'chat-1')
    assert.equal(result._meta.vouy.hooksVersion, 1)
    assert.equal(result.modes.currentModeId, 'default')
    assert.equal(result.modes.availableModes.length, 2)

    const ids = (result.configOptions as Frame[]).map(option => option.id)
    assert.deepEqual(ids, ['model', 'mode', 'effort'])
    const model = (result.configOptions as Frame[]).find(option => option.id === 'model')!
    assert.equal(model.currentValue, 'Stub/stub-model')
    assert.equal(model.options[0].group, 'Stub')

    // The reply is written before any session update, because the app registers on the reply.
    assert.deepEqual(seen, [])
    // The client advertised configOptionUpdates, so a config update follows the reply.
    const follow = await h.next()
    assert.equal(follow.method, 'session/update')
    assert.equal(follow.params.update.sessionUpdate, 'config_option_update')
    assert.equal(follow.params.sessionId, 'chat-1')

    assert.deepEqual(h.api.newChatCalls, [{ profile: 'default', cwd: '/work' }])
  } finally {
    h.close()
  }
})

test('session/load replays history before replying, with no sessionId in the result', async () => {
  const h = new Harness()
  try {
    h.api.setHistory('thread-9', [
      { role: 'user', text: 'hello there' },
      { role: 'assistant', reasoning: 'pondering', text: 'general kenobi' }
    ])
    await h.initialize()
    const { reply, seen } = await h.request('session/load', {
      sessionId: 'thread-9',
      cwd: '/work',
      mcpServers: []
    })
    assert.equal(reply.error, undefined)
    assert.deepEqual(kinds(seen), ['user_message_chunk', 'agent_thought_chunk', 'agent_message_chunk'])
    assert.equal(seen[0].params.update.content.text, 'hello there')
    assert.equal(seen[2].params.update.content.text, 'general kenobi')
    assert.equal(seen[1].params.update.content.text, 'pondering')
    const result = reply.result as Frame
    assert.equal(result.sessionId, undefined)
    assert.ok(Array.isArray(result.configOptions))
    assert.equal(result.modes.currentModeId, 'default')
    assert.deepEqual(h.api.historyCalls, ['thread-9'])
  } finally {
    h.close()
  }
})

test('a load Hermes cannot serve is an error reply, so the app keeps its read-only copy', async () => {
  const h = new Harness()
  try {
    h.api.failHistory = true
    await h.initialize()
    const { reply } = await h.request('session/load', { sessionId: 'gone', cwd: '/work' })
    assert.equal(reply.error.code, -32603)
    assert.match(reply.error.message, /Could not reopen that chat/)
  } finally {
    h.close()
  }
})

test('a full prompt turn maps message, thinking, tool and plan events', async () => {
  const h = new Harness()
  try {
    const session = await h.open()
    const promptId = 'p1'
    h.send({ jsonrpc: '2.0', id: promptId, method: 'session/prompt', params: { sessionId: session, prompt: [{ type: 'text', text: 'do the thing' }] } })
    await waitFor('the prompt to reach Hermes', () => h.api.submits.length === 1)
    assert.equal(h.api.submits[0].text, 'do the thing')

    h.api.emit('message.start', { session_id: session })
    h.api.emit('message.delta', { session_id: session, text: 'Hello ' })
    h.api.emit('thinking.delta', { text: 'considering' })
    h.api.emit('tool.start', { session_id: session, tool_id: 't1', name: 'edit_file', args: { path: 'src/a.ts' }, preview: 'Edit src/a.ts' })
    h.api.emit('tool.complete', {
      session_id: session,
      tool_id: 't1',
      name: 'edit_file',
      args: { path: 'src/a.ts', old_string: 'old line', new_string: 'new line' },
      result_text: '1 replacement',
      summary: 'ok'
    })
    h.api.emit('todo.updated', { session_id: session, todos: [{ content: 'write the test', status: 'in_progress' }, { content: 'run it', status: 'pending' }] })
    // The final body repeats what was streamed; it must not be emitted twice.
    h.api.emit('message.complete', {
      session_id: session,
      status: 'complete',
      text: 'Hello ',
      usage: { input: 10, output: 5, reasoning: 2, context_used: 1000, context_max: 128000 }
    })

    const chunk = await h.next()
    assert.equal(chunk.method, 'session/update')
    assert.equal(chunk.params.sessionId, session)
    assert.equal(chunk.params.update.sessionUpdate, 'agent_message_chunk')
    assert.equal(chunk.params.update.messageId, 'message-1')
    assert.deepEqual(chunk.params.update.content, { type: 'text', text: 'Hello ' })

    const thought = await h.next()
    assert.equal(thought.params.update.sessionUpdate, 'agent_thought_chunk')
    assert.equal(thought.params.update.content.text, 'considering')

    const call = await h.next()
    assert.equal(call.params.update.sessionUpdate, 'tool_call')
    assert.equal(call.params.update.toolCallId, 't1')
    assert.equal(call.params.update.kind, 'edit')
    assert.equal(call.params.update.status, 'in_progress')
    assert.deepEqual(call.params.update.locations, [{ path: 'src/a.ts' }])

    const done = await h.next()
    assert.equal(done.params.update.sessionUpdate, 'tool_call_update')
    assert.equal(done.params.update.status, 'completed')
    assert.equal(done.params.update.content[0].content.text, '1 replacement')
    const diff = done.params.update.content[1]
    assert.equal(diff.type, 'diff')
    assert.equal(diff.path, 'src/a.ts')
    assert.equal(diff.oldText, 'old line')
    assert.equal(diff.newText, 'new line')

    const plan = await h.next()
    assert.equal(plan.params.update.sessionUpdate, 'plan')
    assert.deepEqual(plan.params.update.entries, [
      { content: 'write the test', status: 'in_progress' },
      { content: 'run it', status: 'pending' }
    ])

    const usage = await h.next()
    assert.deepEqual(usage.params.update, { sessionUpdate: 'usage_update', used: 1000, size: 128000 })

    const { reply, seen } = await h.untilReply(promptId)
    // Nothing was streamed after the reported usage; the turn ends with the prompt response.
    assert.deepEqual(seen, [])
    assert.equal(reply.result.stopReason, 'end_turn')
    assert.deepEqual(reply.result.usage, { inputTokens: 10, outputTokens: 5, reasoningTokens: 2 })
  } finally {
    h.close()
  }
})

test('an approval round trip answers Hermes with the chosen option id', async () => {
  const h = new Harness()
  try {
    const session = await h.open()
    const promptId = 'p1'
    h.send({ jsonrpc: '2.0', id: promptId, method: 'session/prompt', params: { sessionId: session, prompt: [{ type: 'text', text: 'clean up' }] } })
    await waitFor('the prompt to reach Hermes', () => h.api.submits.length === 1)

    h.api.emit('approval.request', {
      session_id: session,
      request_id: 'req-9',
      kind: 'command',
      command: 'rm -rf build',
      description: 'Remove the build folder',
      choices: [
        { id: 'once', label: 'Once' },
        { id: 'always', label: 'Always' },
        { id: 'deny', label: 'Deny' }
      ]
    })

    const ask = await h.next()
    assert.equal(ask.method, 'session/request_permission')
    assert.equal(typeof ask.id, 'number')
    assert.equal(ask.params.sessionId, session)
    assert.equal(ask.params.toolCall.status, 'pending')
    assert.equal(ask.params.toolCall.kind, 'execute')
    assert.equal(ask.params.toolCall.title, 'Remove the build folder')
    assert.deepEqual(
      (ask.params.options as Frame[]).map(option => option.optionId),
      ['allow_once', 'allow_always', 'reject_once']
    )

    h.send({ jsonrpc: '2.0', id: ask.id, result: { outcome: { outcome: 'selected', optionId: 'allow_once' } } })
    await waitFor('the approval answer', () => h.api.answers.length === 1)
    assert.deepEqual(h.api.answers[0], {
      sessionId: session,
      requestId: 'req-9',
      choice: 'once',
      profile: 'default'
    })

    // A cancelled card means deny, not "no answer".
    h.api.emit('approval.request', {
      session_id: session,
      request_id: 'req-10',
      kind: 'access',
      path: '/etc/hosts',
      choices: [{ id: 'once', label: 'Once' }, { id: 'deny', label: 'Deny' }]
    })
    const second = await h.next()
    assert.equal(second.method, 'session/request_permission')
    assert.equal(second.params.toolCall.kind, 'edit')
    h.send({ jsonrpc: '2.0', id: second.id, result: { outcome: { outcome: 'cancelled' } } })
    await waitFor('the denied answer', () => h.api.answers.length === 2)
    assert.equal(h.api.answers[1].choice, 'deny')

    h.api.emit('message.complete', { session_id: session, status: 'complete' })
    const { reply } = await h.untilReply(promptId)
    assert.equal(reply.result.stopReason, 'end_turn')
  } finally {
    h.close()
  }
})

test('auto mode answers approvals without putting a card up', async () => {
  const h = new Harness()
  try {
    const session = await h.open()
    await h.request('session/set_config_option', { sessionId: session, configId: 'mode', value: 'auto' })
    // The mode change is also pushed as a config update; consume it.
    await h.next()

    h.api.emit('approval.request', {
      session_id: session,
      request_id: 'req-auto',
      kind: 'command',
      command: 'ls',
      choices: [{ id: 'once' }, { id: 'deny' }]
    })
    await waitFor('the automatic answer', () => h.api.answers.length === 1)
    assert.equal(h.api.answers[0].choice, 'once')

    const info = await h.next()
    assert.equal(info.params.update.sessionUpdate, 'notice')
    assert.equal(info.params.update.title, 'Approved automatically')
    // No session/request_permission was sent, so nothing is left waiting on the client.
    assert.equal(h.idle(), true)
  } finally {
    h.close()
  }
})

test('cancel resolves the in-flight prompt and interrupts Hermes', async () => {
  const h = new Harness()
  try {
    const session = await h.open()
    const promptId = 'p1'
    h.send({ jsonrpc: '2.0', id: promptId, method: 'session/prompt', params: { sessionId: session, prompt: [{ type: 'text', text: 'long job' }] } })
    await waitFor('the prompt to reach Hermes', () => h.api.submits.length === 1)

    const cancelId = 'c-cancel'
    h.send({ jsonrpc: '2.0', id: cancelId, method: 'session/cancel', params: { sessionId: session } })

    let promptReply: Frame | undefined
    let cancelReply: Frame | undefined
    while (!promptReply || !cancelReply) {
      const frame = await h.next()
      if (frame.id === promptId) promptReply = frame
      else if (frame.id === cancelId) cancelReply = frame
    }
    assert.equal(cancelReply.result, null)
    assert.equal(promptReply.result.stopReason, 'cancelled')
    assert.deepEqual(h.api.interrupts, [session])

    // The notification form does the same thing and is not answered.
    const second = 'p2'
    h.send({ jsonrpc: '2.0', id: second, method: 'session/prompt', params: { sessionId: session, prompt: [{ type: 'text', text: 'again' }] } })
    await waitFor('the second prompt to reach Hermes', () => h.api.submits.length === 2)
    h.send({ jsonrpc: '2.0', method: 'session/cancel', params: { sessionId: session } })
    const { reply } = await h.untilReply(second)
    assert.equal(reply.result.stopReason, 'cancelled')
    assert.equal(h.api.interrupts.length, 2)
    assert.equal(h.idle(), true)
  } finally {
    h.close()
  }
})

test('a prompt while a turn runs is steering, not a second turn', async () => {
  const h = new Harness()
  try {
    const session = await h.open()
    const first = 'p1'
    h.send({ jsonrpc: '2.0', id: first, method: 'session/prompt', params: { sessionId: session, prompt: [{ type: 'text', text: 'start the work' }] } })
    await waitFor('the first prompt to reach Hermes', () => h.api.submits.length === 1)

    const second = 'p2'
    h.send({ jsonrpc: '2.0', id: second, method: 'session/prompt', params: { sessionId: session, prompt: [{ type: 'text', text: 'also check the tests' }] } })
    await waitFor('the steering prompt to reach Hermes', () => h.api.submits.length === 2)

    const { reply } = await h.untilReply(second)
    assert.equal(reply.result.stopReason, 'end_turn')
    assert.equal(reply.result._meta.vouy.steering, 'absorbed')
    assert.equal(h.api.submits[1].text, 'also check the tests')

    // The original turn is still open: steering must not answer or close it.
    assert.equal(h.idle(), true)
    h.api.emit('message.complete', { session_id: session, status: 'complete' })
    const closed = await h.untilReply(first)
    assert.equal(closed.reply.result.stopReason, 'end_turn')
  } finally {
    h.close()
  }
})

test('a non-mode config change is refused while a turn runs', async () => {
  const h = new Harness()
  try {
    const session = await h.open()
    const promptId = 'p1'
    h.send({ jsonrpc: '2.0', id: promptId, method: 'session/prompt', params: { sessionId: session, prompt: [{ type: 'text', text: 'work' }] } })
    await waitFor('the prompt to reach Hermes', () => h.api.submits.length === 1)

    const refused = await h.request('session/set_config_option', { sessionId: session, configId: 'model', value: 'Stub/stub-large' })
    assert.equal(refused.reply.error.code, -32600)
    assert.equal(refused.reply.error.message, 'Prompt already in progress')

    const mode = await h.request('session/set_config_option', { sessionId: session, configId: 'mode', value: 'auto' })
    assert.equal(mode.reply.error, undefined)
    const modeOption = (mode.reply.result.configOptions as Frame[]).find(option => option.id === 'mode')!
    assert.equal(modeOption.currentValue, 'auto')

    h.api.emit('message.complete', { session_id: session, status: 'complete' })
    await h.untilReply(promptId)
  } finally {
    h.close()
  }
})

test('config options round-trip through set_config_option and set_mode', async () => {
  const h = new Harness()
  try {
    const session = await h.open()

    const model = await h.request('session/set_config_option', { sessionId: session, configId: 'model', value: 'Stub/stub-large' })
    assert.equal(model.reply.error, undefined)
    const modelOption = (model.reply.result.configOptions as Frame[]).find(option => option.id === 'model')!
    assert.equal(modelOption.currentValue, 'Stub/stub-large')
    assert.deepEqual(
      h.api.rpcCalls.find(call => call.method === 'config.set')!.params,
      { profile: 'default', session_id: session, key: 'model', value: 'Stub/stub-large' }
    )

    const effort = await h.request('session/set_config_option', { sessionId: session, configId: 'effort', value: 'high' })
    assert.equal(effort.reply.error, undefined)
    const effortSet = h.api.rpcCalls.filter(call => call.method === 'config.set')[1]
    assert.equal(effortSet?.params?.key, 'reasoning_effort')

    const unknown = await h.request('session/set_config_option', { sessionId: session, configId: 'nope', value: 'x' })
    assert.equal(unknown.reply.error.code, -32602)
    assert.equal(unknown.reply.error.message, 'Unknown config option')

    const mode = await h.request('session/set_config_option', { sessionId: session, configId: 'mode', value: 'auto' })
    assert.equal((mode.reply.result.configOptions as Frame[]).find(option => option.id === 'mode')!.currentValue, 'auto')
    const pushed = await h.next()
    assert.equal(pushed.params.update.sessionUpdate, 'config_option_update')

    const legacy = await h.request('session/set_mode', { sessionId: session, modeId: 'default' })
    assert.deepEqual(legacy.reply.result, {})
    const bad = await h.request('session/set_mode', { sessionId: session, modeId: 'nonsense' })
    assert.equal(bad.reply.error.code, -32602)
    assert.equal(bad.reply.error.message, 'Unknown mode')
  } finally {
    h.close()
  }
})

test('an unknown method is an error, not a crash', async () => {
  const h = new Harness()
  try {
    await h.initialize()
    const missing = await h.request('session/frobnicate', {})
    assert.equal(missing.reply.error.code, -32601)
    assert.equal(missing.reply.error.message, 'Method not found')

    const stillAlive = await h.request('session/new', { cwd: '/work' })
    assert.equal(stillAlive.reply.error, undefined)
    assert.equal(stillAlive.reply.result.sessionId, 'chat-1')
  } finally {
    h.close()
  }
})

test('a malformed line is a parse error, and the server keeps serving', async () => {
  const h = new Harness()
  try {
    await h.initialize()
    h.sendRaw('{ this is not json\n')
    const broken = await h.next()
    assert.equal(broken.error.code, -32700)
    assert.equal(broken.id, null)

    const stillAlive = await h.request('session/new', { cwd: '/work' })
    assert.equal(stillAlive.reply.error, undefined)
  } finally {
    h.close()
  }
})

test('prompt content blocks become Hermes text and attachments', async () => {
  const h = new Harness()
  try {
    const session = await h.open()
    const promptId = 'p1'
    h.send({
      jsonrpc: '2.0',
      id: promptId,
      method: 'session/prompt',
      params: {
        sessionId: session,
        prompt: [
          { type: 'text', text: 'look at this' },
          { type: 'resource_link', uri: 'file:///work/notes.md', name: 'notes.md' },
          { type: 'image', mimeType: 'image/png', data: 'aGVsbG8=' },
          { type: 'resource', resource: { uri: 'file:///work/data.csv', text: 'Attached file: data.csv' } }
        ]
      }
    })
    await waitFor('the prompt to reach Hermes', () => h.api.submits.length === 1)
    const submitted = h.api.submits[0]
    assert.equal(submitted.text, 'look at this\nfile:///work/notes.md\nAttached file: data.csv')
    assert.deepEqual(submitted.attachments, [{ type: 'image', mimeType: 'image/png', data: 'aGVsbG8=' }])

    h.api.emit('message.complete', { session_id: session, status: 'complete' })
    const { reply } = await h.untilReply(promptId)
    assert.equal(reply.result.stopReason, 'end_turn')
  } finally {
    h.close()
  }
})

test('a re-delivered delta yields only the unsent tail', async () => {
  const h = new Harness()
  try {
    const session = await h.open()
    h.api.emit('message.delta', { session_id: session, text: 'Hello', offset: 0 })
    h.api.emit('message.delta', { session_id: session, text: 'Hello world', offset: 5 })
    // A full replay of an already-sent segment must not add anything.
    h.api.emit('message.delta', { session_id: session, text: 'Hello world', offset: 11 })

    const first = await h.next()
    const second = await h.next()
    assert.equal(first.params.update.content.text, 'Hello')
    assert.equal(second.params.update.content.text, ' world')
    assert.equal(h.idle(), true)
  } finally {
    h.close()
  }
})

test('Hermes resolving a chat to another id still lands events on the session', async () => {
  const h = new Harness()
  try {
    h.api.resolvedId = 'gateway-abc'
    const session = await h.open()
    assert.equal(session, 'chat-1')

    // Events arrive under the gateway id; the client only knows the id it was given.
    h.api.emit('message.delta', { session_id: 'gateway-abc', text: 'from the gateway' })
    const frame = await h.next()
    assert.equal(frame.params.sessionId, 'chat-1')
    assert.equal(frame.params.update.content.text, 'from the gateway')
  } finally {
    h.close()
  }
})

test('session/list, session/resume and session/close keep the session table honest', async () => {
  const h = new Harness()
  try {
    const session = await h.open()

    const list = await h.request('session/list', {})
    assert.deepEqual(list.reply.result.sessions, [{ sessionId: session, cwd: '/work' }])

    // resume reattaches without replaying anything.
    const resume = await h.request('session/resume', { sessionId: session })
    assert.equal(resume.reply.error, undefined)
    assert.ok(Array.isArray(resume.reply.result.configOptions))
    assert.equal(resume.reply.result.modes.currentModeId, 'default')
    assert.deepEqual(h.api.historyCalls, [])

    const closed = await h.request('session/close', { sessionId: session })
    assert.deepEqual(closed.reply.result, {})
    const after = await h.request('session/prompt', { sessionId: session, prompt: [{ type: 'text', text: 'x' }] })
    assert.equal(after.reply.error.code, -32602)
    assert.equal(after.reply.error.message, 'Unknown session')
  } finally {
    h.close()
  }
})

test('a lost connection resolves an open turn instead of leaving it dangling', async () => {
  const h = new Harness()
  try {
    const session = await h.open()
    const promptId = 'p1'
    h.send({ jsonrpc: '2.0', id: promptId, method: 'session/prompt', params: { sessionId: session, prompt: [{ type: 'text', text: 'work' }] } })
    await waitFor('the prompt to reach Hermes', () => h.api.submits.length === 1)

    h.api.status('error')
    const notice = await h.next()
    assert.equal(notice.params.update.sessionUpdate, 'notice')
    assert.equal(notice.params.update.severity, 'error')
    const { reply } = await h.untilReply(promptId)
    assert.equal(reply.result.stopReason, 'cancelled')
  } finally {
    h.close()
  }
})
