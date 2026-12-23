// Drives the ACP server by writing frames to stdin and reading the frames it writes to stdout.
// The Hermes side is the in-memory stub, so nothing here opens a socket.

import { test } from 'node:test'
import assert from 'node:assert/strict'
import { PassThrough } from 'node:stream'
import { AcpServer } from '../src/acp.ts'
import { noteRestart, restartInFlight, restartSettled } from '../src/messaging.ts'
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
    h.api.emit('tool.start', { session_id: session, tool_id: 't1', name: 'edit_file', args: { path: 'src/a.ts' }, context: 'Edit src/a.ts' })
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
    // The title is the gateway's own preview (`context`), not the raw path.
    assert.equal(call.params.update.title, 'Edit src/a.ts')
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
    // The image is staged first and named by the path Hermes stored it at: the inline block shape
    // is what `prompt.submit` refuses, so nothing of it may appear on the wire.
    assert.deepEqual(h.api.attaches.map(call => call.kind), ['image'])
    assert.equal(h.api.attaches[0].input.dataBase64, 'aGVsbG8=')
    const submitted = h.api.submits[0]
    assert.equal(submitted.text, 'look at this\nfile:///work/notes.md\nAttached file: data.csv')
    assert.deepEqual(submitted.attachments, [{ path: '/stub/attachments/1-pasted-1.png', mime: 'image/png' }])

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

// ── attachments ───────────────────────────────────────────────────────────────────────────────

test('a prompt with a PDF and a binary resource stages both before it submits', async () => {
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
          { type: 'text', text: 'read these' },
          { type: 'resource', resource: { uri: 'file:///work/paper.pdf', mimeType: 'application/pdf', blob: 'JVBERi0=' } },
          { type: 'resource', resource: { uri: 'file:///work/blob.bin', mimeType: 'application/octet-stream', blob: 'AAEC' } }
        ]
      }
    })
    await waitFor('the prompt to reach Hermes', () => h.api.submits.length === 1)
    assert.deepEqual(h.api.attaches.map(call => call.kind), ['pdf', 'file'])
    // The text carries no bytes: the staged paths do.
    const submitted = h.api.submits[0]
    assert.equal(submitted.text, 'read these\nfile:///work/paper.pdf\nfile:///work/blob.bin')
    assert.deepEqual(
      submitted.attachments?.map(entry => entry.path),
      ['/stub/attachments/1-pasted-1.pdf', '/stub/attachments/2-blob.bin']
    )

    h.api.emit('message.complete', { session_id: session, status: 'complete' })
    const { reply } = await h.untilReply(promptId)
    assert.equal(reply.result.stopReason, 'end_turn')
  } finally {
    h.close()
  }
})

test('an attachment Hermes refuses fails the turn with a notice and no submit', async () => {
  const h = new Harness()
  try {
    const session = await h.open()
    h.api.attachFailure = 'disk full'
    const promptId = 'p1'
    h.send({
      jsonrpc: '2.0',
      id: promptId,
      method: 'session/prompt',
      params: { sessionId: session, prompt: [{ type: 'text', text: 'see' }, { type: 'image', mimeType: 'image/png', data: 'aGVsbG8=' }] }
    })

    const notice = await h.next()
    assert.equal(notice.params.update.sessionUpdate, 'notice')
    assert.equal(notice.params.update.severity, 'error')
    assert.equal(notice.params.update.title, 'Could not attach that file')
    assert.match(notice.params.update.detail, /disk full/)

    const { reply } = await h.untilReply(promptId)
    assert.equal(reply.result?.stopReason, 'refusal')
    // Nothing went to the model, and the turn is not left open.
    assert.equal(h.api.submits.length, 0)
    assert.equal(h.idle(), true)
  } finally {
    h.close()
  }
})

test('a gateway that does not know the attachments key still gets the text', async () => {
  const h = new Harness()
  try {
    const session = await h.open()
    h.api.refuseAttachments = true
    const promptId = 'p1'
    h.send({
      jsonrpc: '2.0',
      id: promptId,
      method: 'session/prompt',
      params: { sessionId: session, prompt: [{ type: 'text', text: 'look' }, { type: 'image', mimeType: 'image/png', data: 'aGVsbG8=' }] }
    })
    await waitFor('the text to reach Hermes', () => h.api.submits.length === 2)

    // The bytes went through the staging call, so the retry only drops the key it refused.
    assert.equal(h.api.attaches.length, 1)
    assert.equal(h.api.submits[0].attachments?.length, 1)
    assert.equal(h.api.submits[1].attachments, undefined)
    assert.equal(h.api.submits[1].text, 'look')

    h.api.emit('message.complete', { session_id: session, status: 'complete' })
    const { reply } = await h.untilReply(promptId)
    assert.equal(reply.result.stopReason, 'end_turn')
  } finally {
    h.close()
  }
})

// ── questions ─────────────────────────────────────────────────────────────────────────────────

test('a clarify question becomes a permission card and the parked frame gets the answer', async () => {
  const h = new Harness()
  try {
    const session = await h.open()
    const promptId = 'p1'
    h.send({ jsonrpc: '2.0', id: promptId, method: 'session/prompt', params: { sessionId: session, prompt: [{ type: 'text', text: 'deploy' }] } })
    await waitFor('the prompt to reach Hermes', () => h.api.submits.length === 1)

    h.api.emit('clarify.request', {
      session_id: session,
      prompt_id: 'prompt-77',
      execution_generation: 4,
      question: 'Which colour?',
      choices: ['Red', 'Blue']
    })

    const ask = await h.next()
    assert.equal(ask.method, 'session/request_permission')
    assert.equal(ask.params.sessionId, session)
    // The GUI draws a question card, not an approval, from this flag.
    assert.equal(ask.params.toolCall._meta.vouy.question, true)
    assert.equal(ask.params.toolCall.title, 'Which colour?')
    assert.deepEqual(
      (ask.params.options as Frame[]).map(option => [option.optionId, option.name]),
      [
        ['q0', 'Red'],
        ['q1', 'Blue']
      ]
    )

    h.send({ jsonrpc: '2.0', id: ask.id, result: { outcome: { outcome: 'selected', optionId: 'q1' } } })
    await waitFor('the answer', () => h.api.rpcCalls.some(call => call.method === 'clarify.respond'))
    const answered = h.api.rpcCalls.find(call => call.method === 'clarify.respond')!
    assert.deepEqual(answered.params, {
      session_id: session,
      prompt_id: 'prompt-77',
      execution_generation: 4,
      answer: 'Blue'
    })

    // A dismissed card answers nothing, which Hermes reads as the question being skipped.
    h.api.emit('clarify.request', { session_id: session, prompt_id: 'prompt-78', question: 'Which one?', choices: ['A'] })
    const second = await h.next()
    h.send({ jsonrpc: '2.0', id: second.id, result: { outcome: { outcome: 'cancelled' } } })
    await waitFor('the skipped answer', () => h.api.rpcCalls.filter(call => call.method === 'clarify.respond').length === 2)
    const skipped = h.api.rpcCalls.filter(call => call.method === 'clarify.respond')[1]
    assert.equal(skipped.params?.answer, '')

    h.api.emit('message.complete', { session_id: session, status: 'complete' })
    await h.untilReply(promptId)
  } finally {
    h.close()
  }
})

test('a question answered as free text sends the text, not the option id', async () => {
  const h = new Harness()
  try {
    const session = await h.open()
    h.api.emit('clarify.request', { session_id: session, prompt_id: 'prompt-90', question: 'Name it', choices: ['keep'] })
    const ask = await h.next()
    h.send({ jsonrpc: '2.0', id: ask.id, result: { outcome: { outcome: 'selected', optionId: '__text__:my own answer' } } })
    await waitFor('the answer', () => h.api.rpcCalls.some(call => call.method === 'clarify.respond'))
    assert.equal(h.api.rpcCalls.find(call => call.method === 'clarify.respond')!.params?.answer, 'my own answer')
  } finally {
    h.close()
  }
})

// ── commands and titles ───────────────────────────────────────────────────────────────────────

test('the command catalogue is announced once the session exists', async () => {
  const h = new Harness()
  try {
    h.api.commandList = [
      { name: '/title', description: 'Set a title for the current session', hint: '[name]' },
      { name: '/model', description: 'Switch the model' }
    ]
    await h.open()
    const announced = await h.next()
    assert.equal(announced.params.update.sessionUpdate, 'available_commands_update')
    assert.deepEqual(
      announced.params.update.availableCommands.map((command: Frame) => command.name),
      ['title', 'model']
    )
    assert.deepEqual(announced.params.update.availableCommands[0].input, { hint: '[name]' })
    assert.equal(h.api.commandsCalls.length, 1)
  } finally {
    h.close()
  }
})

test('/title renames the session through Hermes instead of prompting the model', async () => {
  const h = new Harness()
  try {
    h.api.commandList = [{ name: '/title', description: 'Set a title for the current session', hint: '[name]' }]
    const session = await h.open()
    await h.next() // the catalogue announcement
    h.api.sessionInfoValue = { title: 'Quarterly numbers' }
    h.api.commandAnswer = { type: 'exec', output: 'Title set.' }

    const promptId = 'p1'
    h.send({ jsonrpc: '2.0', id: promptId, method: 'session/prompt', params: { sessionId: session, prompt: [{ type: 'text', text: '/title Quarterly numbers' }] } })
    await waitFor('the command to run', () => h.api.dispatched.length === 1)
    assert.equal(h.api.dispatched[0].text, '/title Quarterly numbers')
    assert.equal(h.api.submits.length, 0)

    const output = await h.next()
    assert.equal(output.params.update.sessionUpdate, 'agent_message_chunk')
    assert.equal(output.params.update.content.text, 'Title set.')
    const { reply, seen } = await h.untilReply(promptId)
    assert.equal(reply.result.stopReason, 'end_turn')

    // The rename is in the session record, so it is re-read rather than guessed from the output.
    await waitFor('the info re-read', () => h.api.infoCalls.length === 1)
    const update =
      seen.find(frame => frame.params?.update?.sessionUpdate === 'session_info_update') ?? (await h.next())
    assert.equal(update.params.update.sessionUpdate, 'session_info_update')
    assert.equal(update.params.update.title, 'Quarterly numbers')
  } finally {
    h.close()
  }
})

// A catalogue as the gateway really publishes one: the parts that decide behaviour, not just names.
const LIVE_CATALOG = {
  pairs: [
    ['/undo', 'Drop the last turn'],
    ['/backup', 'Snapshots and exports'],
    ['/new', 'Start a new chat'],
    ['/title', 'Rename this chat']
  ],
  sub: { '/backup': ['snapshot', 'export'] },
  canon: { '/reset': '/new' },
  retired: { '/set-home': '`/set-home` is now `/sethome`.' },
  commands: {
    '/undo': { slash_exec: false },
    '/backup': { slash_exec: false, argument_mode: 'options' },
    '/new': { slash_exec: false },
    '/stop': { slash_exec: false },
    '/title': { argument_mode: 'text' }
  }
}

test('a client-local command calls the gateway method that does the same thing', async () => {
  const h = new Harness()
  try {
    h.api.catalogValue = LIVE_CATALOG
    const session = await h.open()
    await h.next() // the catalogue announcement

    const promptId = 'p1'
    h.send({ jsonrpc: '2.0', id: promptId, method: 'session/prompt', params: { sessionId: session, prompt: [{ type: 'text', text: '/undo' }] } })
    const output = await h.next()
    assert.equal(output.params.update.sessionUpdate, 'agent_message_chunk')
    assert.match(output.params.update.content.text, /Removed the last turn/)

    // Undo is not dispatchable for a shared session, so nothing may be sent as a command or a turn.
    const undo = h.api.rpcCalls.find(call => call.method === 'session.undo')
    assert.equal(undo?.params?.intent, 'undo')
    assert.equal(undo?.params?.session_id, session)
    assert.equal(h.api.dispatched.length, 0)
    assert.equal(h.api.submits.length, 0)
    const { reply } = await h.untilReply(promptId)
    assert.equal(reply.result.stopReason, 'end_turn')
  } finally {
    h.close()
  }
})

test('a backend with no method behind the command says so in the transcript', async () => {
  const h = new Harness()
  try {
    h.api.catalogValue = LIVE_CATALOG
    h.api.undoUnsupported = true
    const session = await h.open()
    await h.next()

    const promptId = 'p1'
    h.send({ jsonrpc: '2.0', id: promptId, method: 'session/prompt', params: { sessionId: session, prompt: [{ type: 'text', text: '/undo' }] } })
    const output = await h.next()
    assert.match(output.params.update.content.text, /no backend for that command/)
    const { reply } = await h.untilReply(promptId)
    // The turn is a refusal — nothing ran — but the transcript says why, in a sentence.
    assert.equal(reply.result.stopReason, 'refusal')
  } finally {
    h.close()
  }
})

test('a retired name answers with its notice instead of being sent anywhere', async () => {
  const h = new Harness()
  try {
    h.api.catalogValue = LIVE_CATALOG
    const session = await h.open()
    await h.next()

    const promptId = 'p1'
    h.send({ jsonrpc: '2.0', id: promptId, method: 'session/prompt', params: { sessionId: session, prompt: [{ type: 'text', text: '/set-home' }] } })
    const output = await h.next()
    assert.match(output.params.update.content.text, /now `\/sethome`/)
    assert.equal(h.api.dispatched.length, 0)
    assert.equal(h.api.submits.length, 0)
    await h.untilReply(promptId)
  } finally {
    h.close()
  }
})

test('an alias resolves to the command it names, and a command only a terminal has says so', async () => {
  const h = new Harness()
  try {
    h.api.catalogValue = LIVE_CATALOG
    const session = await h.open()
    await h.next()

    const promptId = 'p1'
    h.send({ jsonrpc: '2.0', id: promptId, method: 'session/prompt', params: { sessionId: session, prompt: [{ type: 'text', text: '/reset' }] } })
    const output = await h.next()
    // `/reset` is `/new`, and starting a chat belongs to the window, not the backend.
    assert.match(output.params.update.content.text, /sidebar/)
    assert.equal(h.api.dispatched.length, 0)
    assert.equal(h.api.submits.length, 0)
    await h.untilReply(promptId)
  } finally {
    h.close()
  }
})

test('mid-turn, /stop ends the turn and anything else still steers', async () => {
  const h = new Harness()
  try {
    h.api.catalogValue = LIVE_CATALOG
    const session = await h.open()
    await h.next()

    const first = 'p1'
    h.send({ jsonrpc: '2.0', id: first, method: 'session/prompt', params: { sessionId: session, prompt: [{ type: 'text', text: 'start the work' }] } })
    await waitFor('the first prompt to reach Hermes', () => h.api.submits.length === 1)

    const second = 'p2'
    h.send({ jsonrpc: '2.0', id: second, method: 'session/prompt', params: { sessionId: session, prompt: [{ type: 'text', text: '/stop' }] } })
    await waitFor('the interrupt to reach Hermes', () => h.api.interrupts.length === 1)
    assert.equal(h.api.submits.length, 1, 'stopping must not be sent as a turn')
    const { reply } = await h.untilReply(second)
    assert.equal(reply.result.stopReason, 'end_turn')

    h.api.emit('message.complete', { session_id: session, status: 'cancelled' })
    await h.untilReply(first)
  } finally {
    h.close()
  }
})

test('an unknown slash command is an ordinary prompt', async () => {
  const h = new Harness()
  try {
    const session = await h.open()
    const promptId = 'p1'
    h.send({ jsonrpc: '2.0', id: promptId, method: 'session/prompt', params: { sessionId: session, prompt: [{ type: 'text', text: '/nonsense now' }] } })
    await waitFor('the prompt to reach Hermes', () => h.api.submits.length === 1)
    assert.equal(h.api.submits[0].text, '/nonsense now')
    assert.equal(h.api.dispatched.length, 0)
    h.api.emit('message.complete', { session_id: session, status: 'complete' })
    await h.untilReply(promptId)
  } finally {
    h.close()
  }
})

test('session.info drives the title, and a placeholder is not a title', async () => {
  const h = new Harness()
  try {
    const session = await h.open()
    h.api.emit('session.info', { session_id: session, title: 'New chat' })
    assert.equal(h.idle(), true)

    h.api.emit('session.info', { session_id: session, title: 'Ledger reconciliation' })
    const update = await h.next()
    assert.equal(update.params.update.sessionUpdate, 'session_info_update')
    assert.equal(update.params.update.title, 'Ledger reconciliation')

    // The same title again would only redraw the header.
    h.api.emit('session.info', { session_id: session, title: 'Ledger reconciliation' })
    assert.equal(h.idle(), true)

    // A rename that arrives as a session operation carries its title in the payload.
    h.api.emit('session.updated', { session_id: session, operation: 'rename', payload: { title: 'Ledger, v2' } })
    const viaOp = await h.next()
    assert.equal(viaOp.params.update.sessionUpdate, 'session_info_update')
    assert.equal(viaOp.params.update.title, 'Ledger, v2')
  } finally {
    h.close()
  }
})

test('the fast chip appears only when Hermes reports a service tier', async () => {
  const h = new Harness()
  try {
    const session = await h.open()
    const before = await h.request('session/set_config_option', { sessionId: session, configId: 'fast', value: 'fast' })
    assert.equal(before.reply.error.code, -32602)

    h.api.emit('session.info', { session_id: session, service_tier: 'fast' })
    const update = await h.next()
    assert.equal(update.params.update.sessionUpdate, 'config_option_update')
    const fast = (update.params.update.configOptions as Frame[]).find(option => option.id === 'fast')!
    assert.equal(fast.currentValue, 'fast')
    assert.deepEqual(
      (fast.options as Frame[]).map(option => option.value),
      ['normal', 'fast']
    )

    // A route with no tier of its own takes the chip away again.
    h.api.emit('session.info', { session_id: session, service_tier: '' })
    const gone = await h.next()
    assert.equal(
      (gone.params.update.configOptions as Frame[]).some(option => option.id === 'fast'),
      false
    )
  } finally {
    h.close()
  }
})

// ── tool shapes ───────────────────────────────────────────────────────────────────────────────

test('a tool update for a call nobody started opens the row instead of vanishing', async () => {
  const h = new Harness()
  try {
    const session = await h.open()
    h.api.emit('tool.progress', { session_id: session, tool_id: 't-orphan', name: 'bash', message: 'still running' })
    const opened = await h.next()
    assert.equal(opened.params.update.sessionUpdate, 'tool_call')
    assert.equal(opened.params.update.toolCallId, 't-orphan')
    assert.equal(opened.params.update.status, 'in_progress')
    assert.equal(opened.params.update.content[0].content.text, 'still running')

    h.api.emit('tool.complete', { session_id: session, tool_id: 't-late', name: 'bash', summary: 'done', is_error: true })
    const closed = await h.next()
    assert.equal(closed.params.update.sessionUpdate, 'tool_call')
    assert.equal(closed.params.update.status, 'failed')
    assert.equal(closed.params.update.content[0].content.text, 'done')
  } finally {
    h.close()
  }
})

test('the context meter carries the breakdown once, from a cached read', async () => {
  const h = new Harness()
  try {
    const session = await h.open()
    h.api.breakdown = { categories: [{ name: 'system', tokens: 900 }], total: 900 }
    const promptId = 'p1'
    h.send({ jsonrpc: '2.0', id: promptId, method: 'session/prompt', params: { sessionId: session, prompt: [{ type: 'text', text: 'work' }] } })
    await waitFor('the prompt to reach Hermes', () => h.api.submits.length === 1)

    h.api.emit('session.usage', { session_id: session, context_used: 1000, context_max: 128000 })
    const first = await h.next()
    assert.equal(first.params.update.sessionUpdate, 'usage_update')
    // The fetch is in flight on the first delta; the meter is never held up waiting for it.
    await waitFor('the breakdown read', () => h.api.breakdownCalls.length === 1)
    const second = await h.next()
    assert.equal(second.params.update.sessionUpdate, 'usage_update')
    assert.deepEqual(second.params.update._meta.vouy.context, h.api.breakdown)

    // A second delta reuses the cached breakdown rather than fetching again.
    h.api.emit('session.usage', { session_id: session, context_used: 1100, context_max: 128000 })
    const third = await h.next()
    assert.deepEqual(third.params.update._meta.vouy.context, h.api.breakdown)
    assert.equal(h.api.breakdownCalls.length, 1)

    h.api.emit('message.complete', { session_id: session, status: 'complete' })
    await h.untilReply(promptId)
  } finally {
    h.close()
  }
})

// ── restarts ──────────────────────────────────────────────────────────────────────────────────

test('a restart this window asked for is announced as a restart, not a crash', async () => {
  const h = new Harness()
  try {
    restartSettled()
    const session = await h.open()
    const promptId = 'p1'
    h.send({ jsonrpc: '2.0', id: promptId, method: 'session/prompt', params: { sessionId: session, prompt: [{ type: 'text', text: 'work' }] } })
    await waitFor('the prompt to reach Hermes', () => h.api.submits.length === 1)

    noteRestart()
    h.api.status('reconnecting')
    const restarted = await h.next()
    assert.equal(restarted.params.update.sessionUpdate, 'notice')
    assert.equal(restarted.params.update.severity, 'info')
    assert.equal(restarted.params.update.title, 'Restarting Hermes…')
    const { reply } = await h.untilReply(promptId)
    assert.equal(reply.result.stopReason, 'cancelled')

    h.api.status('ready')
    const back = await h.next()
    assert.equal(back.params.update.severity, 'info')
    assert.equal(back.params.update.title, 'Hermes is back')

    // Once it is back, the marker is spent: the next drop is an outage and says so.
    assert.equal(restartInFlight(), false)
  } finally {
    restartSettled()
    h.close()
  }
})

// ── subagents ────────────────────────────────────────────────────────────────────────────────

test('the panel lists a child of a running turn, keyed by the child session id', async () => {
  const h = new Harness()
  try {
    const session = await h.open()
    const promptId = 'p1'
    h.send({ jsonrpc: '2.0', id: promptId, method: 'session/prompt', params: { sessionId: session, prompt: [{ type: 'text', text: 'delegate this' }] } })
    await waitFor('the prompt to reach Hermes', () => h.api.submits.length === 1)

    // Identity fields the events carry, as captured from a real delegation.
    h.api.emit('subagent.start', {
      session_id: session,
      parent_id: session,
      subagent_id: 'sub-1',
      child_session_id: 'child-1',
      delegation_id: 'del-1',
      depth: 1,
      goal: 'Review the diff',
      model: 'stub-model',
      task_count: 1,
      task_index: 0
    })

    const goal = await h.next()
    assert.equal(goal.method, 'session/update')
    assert.equal(goal.params.sessionId, 'child-1')
    assert.equal(goal.params.update.sessionUpdate, 'agent_message_chunk')
    assert.equal(goal.params.update.content.text, 'Review the diff')

    const started = await h.next()
    assert.equal(started.method, '_vouy/subagent/changed')
    assert.deepEqual(started.params, { childId: 'child-1', sessionId: session, turn: 'started' })

    // The panel is asked mid-turn: it must be answered, not refused as a busy session.
    const { reply } = await h.request('_vouy/subagent', { sessionId: session, action: 'list' })
    assert.equal(reply.error, undefined)
    assert.deepEqual(reply.result.agents, [
      { id: 'child-1', name: '', purpose: 'Review the diff', activity: '', approval: '', state: 'working', lastOutcome: '' }
    ])

    h.api.emit('message.complete', { session_id: session, status: 'complete' })
    await h.untilReply(promptId)
  } finally {
    h.close()
  }
})

test("a child's thinking and tools land in its own pane, and complete closes them", async () => {
  const h = new Harness()
  try {
    const session = await h.open()
    const payload = (extra: Frame): Frame => ({
      session_id: session,
      parent_id: session,
      subagent_id: 'sub-1',
      child_session_id: 'child-1',
      goal: 'Do the work',
      ...extra
    })
    h.api.emit('subagent.start', payload({}))
    await h.next()
    await h.next()

    h.api.emit('subagent.thinking', payload({ text: 'Considering the tests\nand more' }))
    const thought = await h.next()
    assert.equal(thought.params.sessionId, 'child-1')
    assert.equal(thought.params.update.sessionUpdate, 'agent_thought_chunk')
    assert.equal(thought.params.update.content.text, 'Considering the tests\nand more')

    h.api.emit('subagent.tool', payload({ tool_name: 'read_file', tool_count: 2, tool_preview: 'Read a.ts' }))
    const call = await h.next()
    assert.equal(call.params.update.sessionUpdate, 'tool_call')
    assert.equal(call.params.update.name, 'read_file')
    assert.equal(call.params.update.kind, 'read')
    assert.equal(call.params.update.title, 'Read a.ts')
    const opened = await h.next()
    assert.equal(opened.params.update.sessionUpdate, 'tool_call_update')
    assert.equal(opened.params.update.toolCallId, call.params.update.toolCallId)
    assert.equal(opened.params.update.content[0].content.text, 'read_file')

    h.api.emit('subagent.progress', payload({ tool_name: 'shell', tool_count: 3 }))
    const progress = await h.next()
    assert.equal(progress.params.update.sessionUpdate, 'tool_call_update')
    assert.equal(progress.params.update.toolCallId, call.params.update.toolCallId)
    assert.equal(progress.params.update.content[0].content.text, 'shell · 3 tools')

    h.api.emit('subagent.complete', payload({ status: 'completed', tool_count: 3, output_tail: [{ tool: 'shell', preview: 'ok', is_error: false }] }))
    const closed = await h.next()
    assert.equal(closed.params.update.toolCallId, call.params.update.toolCallId)
    assert.equal(closed.params.update.status, 'completed')
    const ended = await h.next()
    assert.equal(ended.method, '_vouy/subagent/changed')
    assert.deepEqual(ended.params, { childId: 'child-1', sessionId: session, turn: 'ended', status: 'completed' })

    const { reply } = await h.request('_vouy/subagent', { sessionId: session, action: 'list' })
    assert.deepEqual(reply.result.agents, [
      { id: 'child-1', name: '', purpose: 'Do the work', activity: 'shell', approval: '', state: '', lastOutcome: 'completed' }
    ])
  } finally {
    h.close()
  }
})

test('a child frame with no child id is dropped, never shown in the parent', async () => {
  const h = new Harness()
  try {
    const session = await h.open()
    // Older emitters omit the identity fields; there is no pane to put these in.
    h.api.emit('subagent.start', { session_id: session, subagent_id: 'sub-1', goal: 'orphan' })
    h.api.emit('subagent.thinking', { session_id: session, text: 'hi' })
    h.api.emit('subagent.complete', { session_id: session, status: 'completed' })
    assert.equal(h.idle(), true)

    const { reply } = await h.request('_vouy/subagent', { sessionId: session, action: 'list' })
    assert.deepEqual(reply.result.agents, [])
  } finally {
    h.close()
  }
})

test("a child's saved turn comes back in the history reply, closed once it settles", async () => {
  const h = new Harness()
  try {
    const session = await h.open()
    h.api.setHistory('child-1', [
      { role: 'user', text: 'check the tests' },
      { role: 'assistant', reasoning: 'pondering', text: 'They pass.' }
    ])
    h.api.emit('subagent.start', { session_id: session, parent_id: session, subagent_id: 'sub-1', child_session_id: 'child-1', goal: 'Run the tests' })
    await h.next()
    await h.next()

    const { reply, seen } = await h.request('_vouy/subagent', { sessionId: session, action: 'history', childId: 'child-1' })
    assert.equal(reply.error, undefined)
    assert.deepEqual(seen, [])
    // The GUI applies these itself, through the same reducer a session/load replay uses.
    assert.deepEqual(reply.result.updates.map((entry: Frame) => entry.update.sessionUpdate), [
      'user_message_chunk',
      'agent_thought_chunk',
      'agent_message_chunk'
    ])
    assert.equal(reply.result.updates[2].update.content.text, 'They pass.')
    assert.equal(reply.result.earlier, false)
    assert.equal(reply.result.agent.id, 'child-1')
    assert.deepEqual(h.api.historyCalls, ['child-1'])

    // A settled child takes no more messages, and the panel says so with a null agent.
    h.api.emit('subagent.complete', { session_id: session, parent_id: session, subagent_id: 'sub-1', child_session_id: 'child-1', status: 'completed' })
    // No tool was open, so the completion is only the turn end.
    const ended = await h.next()
    assert.equal(ended.params.turn, 'ended')
    const settled = await h.request('_vouy/subagent', { sessionId: session, action: 'history', childId: 'child-1' })
    assert.equal(settled.reply.result.agent, null)
  } finally {
    h.close()
  }
})

test('a message to a child is steered through the parent session', async () => {
  const h = new Harness()
  try {
    const session = await h.open()
    h.api.emit('subagent.start', { session_id: session, parent_id: session, subagent_id: 'sub-1', child_session_id: 'child-1', goal: 'Work' })
    await h.next()
    await h.next()

    const sent = await h.request('_vouy/subagent', {
      sessionId: session,
      action: 'send',
      childId: 'child-1',
      message: 'also check main.ts'
    })
    assert.deepEqual(sent.reply.result, { taken: true })
    const steer = h.api.rpcCalls.find(call => call.method === 'subagent.steer')!
    assert.deepEqual(steer.params, { session_id: session, subagent_id: 'sub-1', text: 'also check main.ts' })

    h.api.steer = { status: 'rejected' }
    const refused = await h.request('_vouy/subagent', { sessionId: session, action: 'send', childId: 'child-1', message: 'hello' })
    assert.equal(refused.reply.result.taken, false)
    assert.match(refused.reply.result.note, /rejected/)

    // An unknown child never reaches the gateway.
    const unknown = await h.request('_vouy/subagent', { sessionId: session, action: 'send', childId: 'nobody', message: 'hi' })
    assert.equal(unknown.reply.result.taken, false)
    assert.equal(h.api.rpcCalls.filter(call => call.method === 'subagent.steer').length, 2)
  } finally {
    h.close()
  }
})

test('stopping a child interrupts its own session, and an unknown child is not an error', async () => {
  const h = new Harness()
  try {
    const session = await h.open()
    h.api.emit('subagent.start', { session_id: session, parent_id: session, subagent_id: 'sub-1', child_session_id: 'child-1', goal: 'Work' })
    await h.next()
    await h.next()

    const stopped = await h.request('_vouy/subagent', { sessionId: session, action: 'stop', childId: 'child-1' })
    assert.deepEqual(stopped.reply.result, { stopped: true })
    assert.deepEqual(h.api.interrupts, ['child-1'])

    const unknown = await h.request('_vouy/subagent', { sessionId: session, action: 'stop', childId: 'nobody' })
    assert.equal(unknown.reply.error, undefined)
    assert.equal(unknown.reply.result.stopped, false)
    assert.deepEqual(h.api.interrupts, ['child-1'])
  } finally {
    h.close()
  }
})

test("a child's approval is parked for the panel, answered by the child session id", async () => {
  const h = new Harness()
  try {
    const session = await h.open()
    h.api.emit('subagent.start', { session_id: session, parent_id: session, subagent_id: 'sub-1', child_session_id: 'child-1', goal: 'Work' })
    await h.next()
    await h.next()

    h.api.emit('approval.request', {
      session_id: 'child-1',
      request_id: 'req-1',
      kind: 'command',
      command: 'npm test',
      choices: [
        { id: 'once', label: 'Allow once' },
        { id: 'deny', label: 'Deny' }
      ]
    })
    // No card for a session the client never opened: the panel is the only place to answer.
    const changed = await h.next()
    assert.equal(changed.method, '_vouy/subagent/changed')
    assert.equal(changed.params.turn, 'approval')
    assert.equal(h.idle(), true)

    const listed = await h.request('_vouy/subagent', { sessionId: session, action: 'list' })
    assert.equal(listed.reply.result.agents[0].state, 'awaiting_approval')
    assert.equal(listed.reply.result.agents[0].approval, 'npm test')

    const answered = await h.request('_vouy/subagent', { sessionId: session, action: 'answer', childId: 'child-1', allow: true })
    assert.deepEqual(answered.reply.result, { answered: true })
    assert.deepEqual(h.api.answers[0], { sessionId: 'child-1', requestId: 'req-1', choice: 'once', profile: 'default' })

    // Nothing is pending now: the reply says so and does not throw.
    const again = await h.request('_vouy/subagent', { sessionId: session, action: 'answer', childId: 'child-1', allow: false })
    assert.equal(again.reply.error, undefined)
    assert.equal(again.reply.result.answered, false)
  } finally {
    h.close()
  }
})

test('the delegation roster lists a child this process never saw start', async () => {
  const h = new Harness()
  try {
    const session = await h.open()
    h.api.delegation = {
      active: [
        {
          subagent_id: 'sub-9',
          parent_id: session,
          depth: 1,
          goal: 'Audit the repo',
          delegation_id: 'del-9',
          model: 'stub-model',
          started_at: 1,
          status: 'running',
          tool_count: 4,
          owner_agent_session_id: session
        },
        { subagent_id: 'other', parent_id: 'some-other-chat', goal: 'Not ours', status: 'running' }
      ],
      paused: false,
      max_spawn_depth: 2,
      max_concurrent_children: 4
    }

    const { reply } = await h.request('_vouy/subagent', { sessionId: session, action: 'list' })
    assert.equal(reply.error, undefined)
    assert.deepEqual(reply.result.agents, [
      { id: 'sub-9', name: '', purpose: 'Audit the repo', activity: '', approval: '', state: 'working', lastOutcome: '' }
    ])
    assert.deepEqual(h.api.rpcCalls.find(call => call.method === 'delegation.status')?.params, { profile: 'default' })

    // Events take over the row once they arrive, and the roster must not duplicate it.
    h.api.emit('subagent.start', { session_id: session, parent_id: session, subagent_id: 'sub-9', child_session_id: 'child-9', goal: 'Audit the repo' })
    await h.next()
    await h.next()
    h.api.emit('subagent.complete', { session_id: session, subagent_id: 'sub-9', child_session_id: 'child-9', status: 'failed' })
    // No tool was open, so the completion only reports the turn end.
    const ended = await h.next()
    assert.equal(ended.params.status, 'failed')

    const after = await h.request('_vouy/subagent', { sessionId: session, action: 'list' })
    assert.deepEqual(after.reply.result.agents.map((agent: Frame) => agent.id), ['child-9'])
    assert.equal(after.reply.result.agents[0].lastOutcome, 'failed')
    assert.equal(after.reply.result.agents[0].state, '')
  } finally {
    h.close()
  }
})

test('an unknown subagent action is an error reply, not a hung request', async () => {
  const h = new Harness()
  try {
    const session = await h.open()
    const { reply } = await h.request('_vouy/subagent', { sessionId: session, action: 'transmogrify' })
    assert.equal(reply.error.code, -32602)
    assert.match(reply.error.message, /Unknown subagent action: transmogrify/)
  } finally {
    h.close()
  }
})

// ── The crew panel: rooms as teams ──────────────────────────────────────────

test('_vouy/crew lists the rooms with their seats and how far each log has got', async () => {
  const h = new Harness()
  try {
    await h.open()
    const { reply } = await h.request('_vouy/crew', { action: 'list' })
    assert.equal(reply.error, undefined)
    assert.equal(reply.result.ok, true)
    const teams = reply.result.teams as Frame[]
    assert.equal(teams.length, 1)
    assert.equal(teams[0].roomId, 'room-1')
    assert.equal(teams[0].name, 'Release room')
    assert.equal(teams[0].seats, 1)
    assert.equal(teams[0].latestSeq, 2)
    assert.equal(teams[0].run, 'running')
    assert.deepEqual(teams[0].members, [{ memberId: 'm1', profile: 'default', handle: 'ada', name: 'Ada' }])
  } finally {
    h.close()
  }
})

test('_vouy/crew sends one message and answers with where it landed', async () => {
  const h = new Harness()
  try {
    await h.open()
    const { reply } = await h.request('_vouy/crew', { action: 'send', roomId: 'room-1', text: 'hello room' })
    assert.equal(reply.result.ok, true)
    assert.equal(reply.result.seq, 3)
    assert.match(String(reply.result.eventId), /^vouy-evt-/)
    const sent = h.api.groups.called('groups.send')
    assert.equal(sent?.roomId, 'room-1')
    assert.deepEqual(sent?.payload, { text: 'hello room', thread_id: 'main' })
  } finally {
    h.close()
  }
})

test('_vouy/crew reads a log, and says nothing has happened in an empty room', async () => {
  const h = new Harness()
  try {
    await h.open()
    h.api.groups.events.set('room-1', [
      {
        roomId: 'room-1',
        seq: 1,
        eventId: 'evt-1',
        kind: 'message.member',
        actor: { kind: 'member', id: 'm1', profile: 'default', displayName: 'Ada' },
        payload: { text: 'Ship it' },
        createdAt: 1_766_000_010,
        idempotent: false,
      },
    ])
    const read = await h.request('_vouy/crew', { action: 'log', roomId: 'room-1', sinceSeq: 0, limit: 10 })
    assert.deepEqual(read.reply.result.messages, [
      { seq: 1, at: 1_766_000_010, from: 'Ada', handle: 'default', text: 'Ship it', kind: 'message.member' },
    ])
    h.api.groups.rooms.push({ ...h.api.groups.rooms[0], roomId: 'room-2', name: 'Quiet room', members: [], latestSeq: 0 })
    const empty = await h.request('_vouy/crew', { action: 'log', roomId: 'room-2' })
    assert.deepEqual(empty.reply.result.messages, [])
    assert.equal(empty.reply.result.latestSeq, 0)
  } finally {
    h.close()
  }
})

test('_vouy/crew creates, renames, reseats, stops, continues and disbands', async () => {
  const h = new Harness()
  try {
    await h.open()
    const made = await h.request('_vouy/crew', { action: 'create', name: 'Plan room', profiles: ['default', 'work'] })
    assert.equal(made.reply.result.team.name, 'Plan room')
    assert.equal(made.reply.result.team.seats, 2)
    const roomId = made.reply.result.team.roomId as string
    assert.match(roomId, /^vouy-/)

    const renamed = await h.request('_vouy/crew', { action: 'rename', roomId, name: 'Plan room two' })
    assert.equal(renamed.reply.result.team.name, 'Plan room two')

    const seated = await h.request('_vouy/crew', { action: 'members', roomId, profiles: ['work'] })
    assert.equal(seated.reply.result.ok, false)
    assert.match(seated.reply.result.error, /between 2 and 6 seats/)

    const stopped = await h.request('_vouy/crew', { action: 'stop', roomId })
    assert.equal(stopped.reply.result.cancelled, 2)

    const disbanded = await h.request('_vouy/crew', { action: 'disband', roomId })
    assert.equal(disbanded.reply.result.roomId, roomId)
    const gone = await h.request('_vouy/crew', { action: 'log', roomId })
    assert.equal(gone.reply.result.ok, false)
    assert.match(gone.reply.result.error, new RegExp(`No team "${roomId}"`))
  } finally {
    h.close()
  }
})

test('_vouy/crew surfaces a paused discussion and picks it up again', async () => {
  const h = new Harness()
  try {
    await h.open()
    h.api.groups.events.set('room-1', [
      {
        roomId: 'room-1',
        seq: 4,
        eventId: 'evt-4',
        kind: 'room.activity',
        actor: { kind: 'gateway', id: 'gw-1' },
        payload: { status: 'bounded', reason_code: 'max_rounds', discussion_event_id: 'evt-1' },
        createdAt: 1_766_000_040,
        idempotent: false,
      },
    ])
    const state = await h.request('_vouy/crew', { action: 'state', roomId: 'room-1' })
    assert.deepEqual(state.reply.result.state.paused, { discussionEventId: 'evt-1', reason: 'max_rounds', seq: 4 })
    const carried = await h.request('_vouy/crew', { action: 'continue', roomId: 'room-1' })
    assert.equal(carried.reply.result.continued, true)
    assert.equal(h.api.groups.called('groups.continue')?.discussionEventId, 'evt-1')
  } finally {
    h.close()
  }
})

test('_vouy/crew approves a waiting action by its id', async () => {
  const h = new Harness()
  try {
    await h.open()
    h.api.groups.drivers.set('room-1', {
      running: true,
      working: false,
      blocked: true,
      counts: {},
      pendingActions: [
        {
          kind: 'approval',
          member_id: 'm1',
          task_id: 'task-1',
          request_id: 'req-1',
          execution_generation: 2,
          approval: { command: 'npm test' },
        },
      ],
      memberActivity: [],
      peerRoutes: [],
    })
    const { reply } = await h.request('_vouy/crew', { action: 'approve', roomId: 'room-1', actionId: 'req-1', choice: 'deny' })
    assert.equal(reply.result.ok, true)
    assert.equal(reply.result.approved, true)
    assert.equal(reply.result.choice, 'deny')
    const approveCall = h.api.groups.called('groups.approve')
    assert.equal(approveCall?.memberId, 'm1')
    assert.equal(approveCall?.taskId, 'task-1')
    assert.equal(approveCall?.executionGeneration, 2)
    assert.equal(approveCall?.choice, 'deny')
    assert.equal(approveCall?.requestId, 'req-1')
  } finally {
    h.close()
  }
})

test('an unknown crew action is an error reply, not a hung request', async () => {
  const h = new Harness()
  try {
    await h.open()
    const { reply } = await h.request('_vouy/crew', { action: 'transmogrify' })
    assert.equal(reply.error.code, -32602)
    assert.match(reply.error.message, /Unknown crew action: transmogrify/)

    const noRoom = await h.request('_vouy/crew', { action: 'log' })
    assert.equal(noRoom.reply.error.code, -32602)
    assert.match(noRoom.reply.error.message, /roomId is required/)
  } finally {
    h.close()
  }
})

test('a room that does not exist is a refusal the pane can show', async () => {
  const h = new Harness()
  try {
    await h.open()
    const { reply } = await h.request('_vouy/crew', { action: 'send', roomId: 'room-404', text: 'hello' })
    assert.equal(reply.error, undefined)
    assert.equal(reply.result.ok, false)
    assert.match(reply.result.error, /No team "room-404"/)
  } finally {
    h.close()
  }
})

test('groups.changed becomes _vouy/crew/changed, never a session frame', async () => {
  const h = new Harness()
  try {
    await h.open()
    h.api.emit('groups.changed', { room_ids: ['room-1'], broadcast_id: 'b-7', revision: 3 })
    const notice = await h.next()
    assert.equal(notice.method, '_vouy/crew/changed')
    assert.deepEqual(notice.params, { roomIds: ['room-1'], roomId: 'room-1', broadcastId: 'b-7', revision: 3 })
    assert.equal(h.idle(), true)

    // A change with no room named moves the whole roster: every open room re-reads.
    h.api.emit('groups.changed', { room_ids: [], latest_seq: 9 })
    const wholesale = await h.next()
    assert.deepEqual(wholesale.params, { roomIds: [], latestSeq: 9, refresh: true })
  } finally {
    h.close()
  }
})
