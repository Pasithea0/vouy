// What the backend keeps on disk, and where everything comes from.
//
// One small file under the user's Vouy folder: which Hermes to talk to and the credential that gets
// us in. Nothing else is ours to keep — agents, chats, memory and messaging all live in Hermes.

import { mkdirSync, readFileSync, renameSync, writeFileSync } from 'node:fs'
import { homedir } from 'node:os'
import { dirname, join } from 'node:path'

export type Auth =
  | { mode: 'local' }
  | { mode: 'token'; token: string }
  | { mode: 'password'; username: string; password: string }

export type Config = {
  /** Where the Hermes dashboard/gateway answers, such as `http://umbrel.local:9120`. */
  url?: string
  auth?: Auth
  /** The agent a new chat starts on. Hermes's default profile when unset. */
  agent?: string
  /** Extra Hermes instances the user added, in the order they were added. */
  servers?: { id: string; url: string; auth: Auth }[]
}

/** `VOUY_HERMES_STATE` first, so tests never write into the real home. */
export function stateDir(): string {
  const override = process.env.VOUY_HERMES_STATE
  if (override) return override
  const home = process.env.VOUY_HOME ?? join(homedir(), '.vouy')
  return home
}

export function configPath(): string {
  return join(stateDir(), 'hermes.json')
}

export function loadConfig(): Config {
  try {
    const raw = readFileSync(configPath(), 'utf8')
    const parsed = JSON.parse(raw)
    return parsed && typeof parsed === 'object' ? (parsed as Config) : {}
  } catch {
    return {}
  }
}

/** Write through a temp file, so a crash mid-write cannot leave a half a config behind. */
export function saveConfig(next: Config): void {
  const path = configPath()
  mkdirSync(dirname(path), { recursive: true })
  const tmp = `${path}.tmp`
  writeFileSync(tmp, `${JSON.stringify(next, null, 2)}\n`, { mode: 0o600 })
  renameSync(tmp, path)
}

/** Merge one patch into the saved config and return the whole thing. */
export function patchConfig(patch: Partial<Config>): Config {
  const next = { ...loadConfig(), ...patch }
  saveConfig(next)
  return next
}

/**
 * Environment first (a launcher or a CI run can set these), then the file.
 * `VOUY_HERMES_URL` with no credential means the local `hermes gateway attach` path.
 */
export function resolveConnection(): { url?: string; auth?: Auth } {
  const env = process.env
  const auth: Auth | undefined = env.VOUY_HERMES_TOKEN
    ? { mode: 'token', token: env.VOUY_HERMES_TOKEN }
    : env.VOUY_HERMES_USERNAME && env.VOUY_HERMES_PASSWORD
      ? { mode: 'password', username: env.VOUY_HERMES_USERNAME, password: env.VOUY_HERMES_PASSWORD }
      : env.VOUY_HERMES_URL
        ? { mode: 'local' }
        : undefined

  if (env.VOUY_HERMES_URL) return { url: normalizeUrl(env.VOUY_HERMES_URL), auth }

  const saved = loadConfig()
  return { url: saved.url, auth: saved.auth }
}

/** Strip a trailing slash and any path, so `http://host:9120/` and `http://host:9120/x` agree. */
export function normalizeUrl(value: string): string {
  const trimmed = value.trim()
  const withScheme = /^https?:\/\//i.test(trimmed) ? trimmed : `http://${trimmed}`
  const url = new URL(withScheme)
  return `${url.protocol}//${url.host}`
}
