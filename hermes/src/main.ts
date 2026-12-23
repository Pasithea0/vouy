// Entry point. The GUI runs exactly one command: `vouy-hermes acp`.
//
// Wiring only: read the saved config, open the Hermes connection, hand the result to the ACP
// server on stdio. Every other command belongs to cli.ts, which owns its own usage text and exit
// codes. The connect layer is imported lazily so this file still loads (and reports a clear error)
// when src/connect.ts has not been written yet.

import { pathToFileURL } from 'node:url'
import { loadConfig, resolveConnection } from './config.ts'
import type { Auth } from './config.ts'
import type { Minter } from './tickets.ts'
import { AcpServer } from './acp.ts'
import { runCli } from './cli.ts'
import type { HermesApi } from './types.ts'

type MinterFn = () => Promise<Minter | null>
type ConnectOptions = { url?: string; auth?: Auth; profile?: string; minter?: MinterFn }
type ConnectFn = ((options: ConnectOptions) => Promise<HermesApi>) & {
  /** `localMinter` from connect.ts: the local ticket issuer, when this machine has one. */
  localMinter?: MinterFn
}
type ConnectModule = { connect: ConnectFn }

function fail(text: string): void {
  process.stderr.write(`[vouy-hermes] ${text}\n`)
}

/**
 * `connect.ts` is owned by the connection layer. Its one required export is
 * `connect({url, auth, profile}) -> HermesApi`; the other names are tolerated so the two layers
 * can land in either order.
 */
async function loadConnect(): Promise<ConnectModule> {
  let module: Record<string, unknown>
  try {
    // `connect.ts` belongs to the connection layer and may not exist in this worktree yet; the
    // import is resolved at runtime and a missing file is turned into a clear message below.
    // @ts-ignore -- a missing module is the expected state until that layer lands.
    module = (await import('./connect.ts')) as Record<string, unknown>
  } catch (err) {
    const code = (err as { code?: string }).code
    if (code === 'ERR_MODULE_NOT_FOUND') {
      throw new Error(
        'the connection layer is missing (src/connect.ts). It must export connect({url, auth, profile}) returning a HermesApi.'
      )
    }
    throw err
  }
  const candidate = module.connect ?? module.connectHermes ?? module.openConnection ?? module.default
  if (typeof candidate !== 'function') {
    throw new Error(
      'src/connect.ts does not export connect(). It must export connect({url, auth, profile}) returning a HermesApi.'
    )
  }
  const minter = module.localMinter
  const fn = candidate as ConnectFn
  // Local connections want REST as well as the socket, and only the minter can give both.
  if (typeof minter === 'function') fn.localMinter = minter as MinterFn
  return { connect: fn }
}

async function acp(): Promise<number> {
  const config = loadConfig()
  const { url, auth } = resolveConnection()
  // No address is not a problem on the machine Hermes runs on: `hermes gateway attach` says where
  // that gateway is, so a local install starts with nothing configured. A remote one needs an
  // address, and connect() says so in one line.

  let layer: ConnectModule
  try {
    layer = await loadConnect()
  } catch (err) {
    fail(err instanceof Error ? err.message : String(err))
    return 1
  }

  let api: HermesApi
  try {
    api = await layer.connect({
      url,
      auth,
      profile: config.agent,
      minter: layer.connect.localMinter,
    } as ConnectOptions)
  } catch (err) {
    const detail = err instanceof Error ? err.message : String(err)
    fail(url ? `could not connect to ${url}: ${detail}` : detail)
    return 1
  }

  const server = new AcpServer({
    input: process.stdin,
    output: process.stdout,
    api,
    profile: config.agent,
    // stdin EOF is the stop signal: close the socket and leave, whatever the event loop thinks.
    onClose: () => {
      api.close()
      process.exit(0)
    }
  })
  server.start()
  return 0
}

async function main(argv: string[]): Promise<number> {
  const [command] = argv
  // No verb at all is not "start the bridge": `acp` reads stdin, so on a terminal it looks like a
  // program that did nothing. Say what this is, and what to run to check a connection.
  if (command === undefined) {
    const code = await runCli(['help'])
    if (code === 0) {
      console.log('\nCheck a connection with `vouy-hermes status`, look for a server with `vouy-hermes discover`,')
      console.log('or run `vouy-hermes acp` — that is what the window speaks to.')
    }
    return code
  }
  if (command === 'acp') return acp()
  // The command line prints its own usage and its own one-line failures, so nothing is duplicated
  // here: an unknown command is its problem to report, with exit code 2.
  return runCli(argv)
}

// Only run when executed; importing this file (a test) must not start a server.
//
// A bundled build has no `import.meta.url` — esbuild replaces it with nothing under the CommonJS
// format a single-executable build needs — and reading it as "not the entry point" turns the binary
// into a program that exits 0 and does nothing. No `import.meta.url` means it was bundled, and a
// bundle is the program.
// A closed pipe is not a failure: `vouy-hermes status | head -3` should stop quietly, the way every
// other command line does, rather than print a stack trace over the answer.
for (const stream of [process.stdout, process.stderr]) {
  stream.on('error', (err: NodeJS.ErrnoException) => {
    if (err.code === 'EPIPE') process.exit(0)
    throw err
  })
}

const entryUrl: string | undefined = typeof import.meta !== 'undefined' ? (import.meta as { url?: string }).url : undefined
if (process.argv[1] && (entryUrl === undefined || entryUrl === pathToFileURL(process.argv[1]).href)) {
  main(process.argv.slice(2))
    .then(code => {
      process.exitCode = code
    })
    .catch(err => {
      fail(err instanceof Error ? err.message : String(err))
      process.exitCode = 1
    })
}

export { main }
