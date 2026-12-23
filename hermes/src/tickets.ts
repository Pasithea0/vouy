// Hermes mints ticket credentials for programs on its own machine:
//
//   $ hermes gateway tickets --serve
//   {"type":"hello","protocol":1,"endpoint":{"api_origin":"http://127.0.0.1:9120", ...}}
//   > {"id":1,"purpose":"native-http"}
//   {"id":1,"ok":true,"ticket":"…","expires_in":30}
//
// Two things make this the right way in for a local connection. Each ticket is single-use, so the
// dashboard's cookie gate cannot be replayed later by anything that reads it off disk. And the
// purposes are separate: `interactive` opens the socket, `native-http` authorises one REST call,
// which is what a gated dashboard refuses to a socket ticket.
//
// The child process stays open for the life of the connection; it is the only thing that can mint.
import { spawn as nodeSpawn } from 'node:child_process'
import type { ChildProcess } from 'node:child_process'

export type TicketPurpose = 'native-http' | 'interactive' | 'native-profile-create' | 'native-profile-registry'

export type Minter = {
  /** The gateway's HTTP origin, as the minter reported it. */
  origin: string
  /** The home directory of the profile behind that origin, when reported. */
  profileId: string | null
  /**
   * A ticket for one call. `profile` asks for another profile the same gateway serves: the ticket
   * is scoped to it, so a REST call naming a different profile is refused rather than honoured.
   */
  mint(purpose?: TicketPurpose, profile?: string): Promise<string>
  close(): void
}

type SpawnFn = (command: string, args: string[], options: { stdio: ['pipe', 'pipe', 'pipe'] }) => ChildProcess

const MINT_TIMEOUT_MS = 5_000

/** A refusal is a string on old minters and `{code, message}` on 1.0.8; keep whichever came. */
function refusalOf(value: unknown): string | undefined {
  if (typeof value === 'string' && value) return value
  if (typeof value !== 'object' || value === null) return undefined
  const record = value as Record<string, unknown>
  const message = typeof record.message === 'string' ? record.message : undefined
  const code = typeof record.code === 'string' ? record.code : undefined
  if (message && code) return `${message} (${code})`
  return message ?? code
}

/**
 * Start `hermes gateway tickets --serve` and keep it for the life of the connection.
 *
 * Rejects with a one-line reason when the machine has no `hermes`, no running gateway, or a Hermes
 * too old to serve tickets — the caller then falls back to `hermes gateway attach`, which opens the
 * socket but not the dashboard API.
 */
export function openTicketMinter(options: { command?: string; spawn?: SpawnFn } = {}): Promise<Minter> {
  const spawnFn = options.spawn ?? (nodeSpawn as SpawnFn)
  const command = options.command ?? 'hermes'
  return new Promise((resolve, reject) => {
    let child: ChildProcess
    try {
      child = spawnFn(command, ['gateway', 'tickets', '--serve', '--json'], { stdio: ['pipe', 'pipe', 'pipe'] })
    } catch (err) {
      reject(new Error(`could not run ${command}: ${(err as Error).message}`))
      return
    }

    const waiting = new Map<number, { resolve: (ticket: string) => void; reject: (err: Error) => void; timer: NodeJS.Timeout }>()
    let nextId = 0
    let origin: string | null = null
    let profileId: string | null = null
    let stderr = ''
    let settled = false
    let closed = false

    const fail = (err: Error) => {
      for (const [, entry] of waiting) {
        clearTimeout(entry.timer)
        entry.reject(err)
      }
      waiting.clear()
      if (!settled) {
        settled = true
        reject(err)
      }
    }

    const onLine = (line: string) => {
      const text = line.trim()
      if (!text) return
      let frame: Record<string, unknown>
      try {
        frame = JSON.parse(text) as Record<string, unknown>
      } catch {
        return
      }
      if (frame.type === 'hello') {
        const endpoint = (frame.endpoint ?? {}) as Record<string, unknown>
        if (typeof endpoint.api_origin === 'string') origin = endpoint.api_origin
        if (typeof endpoint.profile_id === 'string') profileId = endpoint.profile_id
        if (settled) return
        if (!origin) {
          fail(new Error('hermes gateway tickets printed no gateway address'))
          return
        }
        settled = true
        // Ours, but not a reason for the process to stay alive: a caller that forgets close() should
        // still exit. The child keeps working while the connection is open.
        child.unref()
        child.stdin?.unref?.()
        resolve({
          origin,
          profileId,
          mint: (purpose: TicketPurpose = 'native-http', profile?: string) => {
            if (closed) return Promise.reject(new Error('the ticket minter is closed'))
            const id = ++nextId
            return new Promise<string>((res, rej) => {
              const timer = setTimeout(() => {
                waiting.delete(id)
                rej(new Error('Hermes did not mint a ticket in time.'))
              }, MINT_TIMEOUT_MS)
              waiting.set(id, { resolve: res, reject: rej, timer })
              // A minter that died between calls would otherwise hang until the timeout.
              if (!child.stdin || child.stdin.destroyed) {
                clearTimeout(timer)
                waiting.delete(id)
                rej(new Error('the ticket minter stopped'))
                return
              }
              // The profile rides in the request line, so the gateway scopes the ticket to it.
              const request = profile === undefined ? { id, purpose } : { id, purpose, profile }
              child.stdin.write(`${JSON.stringify(request)}\n`)
            })
          },
          close: () => {
            closed = true
            fail(new Error('the ticket minter is closed'))
            try {
              child.stdin?.end()
            } catch {
              // Already gone.
            }
            child.kill()
          },
        })
        return
      }
      const id = typeof frame.id === 'number' ? frame.id : null
      if (id === null) return
      const entry = waiting.get(id)
      if (!entry) return
      waiting.delete(id)
      clearTimeout(entry.timer)
      if (typeof frame.ticket === 'string' && frame.ticket && frame.ok !== false) {
        entry.resolve(frame.ticket)
      } else {
        entry.reject(new Error(refusalOf(frame.error) ?? 'Hermes refused to mint a ticket'))
      }
    }

    let buffer = ''
    child.stdout?.setEncoding('utf8')
    child.stdout?.on('data', (chunk: string) => {
      buffer += chunk
      let index: number
      while ((index = buffer.indexOf('\n')) >= 0) {
        const line = buffer.slice(0, index)
        buffer = buffer.slice(index + 1)
        onLine(line)
      }
    })
    child.stderr?.setEncoding('utf8')
    child.stderr?.on('data', (chunk: string) => {
      stderr = (stderr + chunk).slice(-2000)
    })
    child.on('error', (err: Error) => {
      // ENOENT: `hermes` is not on PATH here. That is a normal answer, not a crash.
      fail(new Error(err.message.includes('ENOENT') ? 'hermes is not on PATH' : err.message))
    })
    child.on('exit', (code) => {
      closed = true
      const detail = stderr.trim().split('\n').pop() ?? ''
      const reason = detail || (code === 0 ? 'the gateway is not running' : `hermes gateway tickets exited with ${code}`)
      fail(new Error(reason))
    })
    const safety = setTimeout(() => {
      if (!settled) fail(new Error(stderr.trim().split('\n').pop() || 'hermes gateway tickets did not answer'))
    }, MINT_TIMEOUT_MS)
    safety.unref?.()
  })
}
