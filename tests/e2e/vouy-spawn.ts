// The door through which a test starts vouy outside TmuxSession and runFx.
// Each function starts VOUY_BIN, or a copy of vouy that the test installed, with
// the process API its caller uses, and gives vouy the environment that
// vouyProcessEnv builds. ci-shards.test.ts refuses a file in tests/e2e that
// starts VOUY_BIN or a path to zig-out/bin/vouy another way.
import {
  execFileSync,
  spawn,
  spawnSync,
  type ChildProcess,
  type ExecFileSyncOptions,
  type ExecFileSyncOptionsWithBufferEncoding,
  type ExecFileSyncOptionsWithStringEncoding,
  type SpawnOptions as NodeSpawnOptions,
  type SpawnSyncOptions,
  type SpawnSyncOptionsWithBufferEncoding,
  type SpawnSyncOptionsWithStringEncoding,
  type SpawnSyncReturns,
} from "node:child_process";
import type { SpawnOptions, Subprocess, SyncSubprocess } from "bun";
import { VOUY_BIN, vouyChildEnv, plainEnv, refuseCopiedEnv } from "../evals/eval-helpers";

/// What each door function takes besides its process API's own options.
export type VouyStart = {
  /// The environment vouy gets. Without one, vouy gets `vouyChildEnv()`.
  env?: Record<string, string | undefined>;
  /// Keeps the runner's credentials in the `vouyChildEnv()` that vouy gets
  /// without an `env`, as runFx does.
  keepCredentials?: boolean;
  /// A copy of vouy that the test installed, such as for an upgrade. VOUY_BIN
  /// without one.
  bin?: string;
};

/// The environment `door` gives vouy: `start.env` as the test built it, once
/// refuseCopiedEnv has checked that it is no copy of process.env, or
/// `vouyChildEnv()` without one. It is a plain copy with only the string keys:
/// Bun gives a child an enumerable symbol key, such as vouyChildEnv's mark, as
/// a variable named by the symbol's description (`vouyChildEnv=true`).
export function vouyProcessEnv(
  door: string,
  start: VouyStart,
  inherited: Record<string, string | undefined> = process.env,
): Record<string, string | undefined> {
  if (start.env !== undefined) refuseCopiedEnv(door, start.env, inherited);
  const env = start.env ?? vouyChildEnv({}, { keepCredentials: start.keepCredentials, inherited });
  return plainEnv(env);
}

/// `spawn(VOUY_BIN, args, options)` from node:child_process.
export function spawnFx(args: readonly string[], options: NodeSpawnOptions & VouyStart = {}): ChildProcess {
  const { env, keepCredentials, bin, ...rest } = options;
  return spawn(bin ?? VOUY_BIN, args, { ...rest, env: vouyProcessEnv("spawnFx", { env, keepCredentials }) });
}

/// `spawnSync(VOUY_BIN, args, options)` from node:child_process.
export function spawnVouySync(
  args: readonly string[],
  options: SpawnSyncOptionsWithStringEncoding & VouyStart,
): SpawnSyncReturns<string>;
export function spawnVouySync(
  args: readonly string[],
  options?: SpawnSyncOptionsWithBufferEncoding & VouyStart,
): SpawnSyncReturns<Buffer>;
export function spawnVouySync(
  args: readonly string[],
  options?: SpawnSyncOptions & VouyStart,
): SpawnSyncReturns<string | Buffer>;
export function spawnVouySync(args: readonly string[], options: SpawnSyncOptions & VouyStart = {}) {
  const { env, keepCredentials, bin, ...rest } = options;
  return spawnSync(bin ?? VOUY_BIN, args, { ...rest, env: vouyProcessEnv("spawnVouySync", { env, keepCredentials }) });
}

/// `execFileSync(VOUY_BIN, args, options)` from node:child_process.
export function execVouySync(
  args: readonly string[],
  options: ExecFileSyncOptionsWithStringEncoding & VouyStart,
): string;
export function execVouySync(
  args: readonly string[],
  options?: ExecFileSyncOptionsWithBufferEncoding & VouyStart,
): Buffer;
export function execVouySync(args: readonly string[], options?: ExecFileSyncOptions & VouyStart): string | Buffer;
export function execVouySync(args: readonly string[], options: ExecFileSyncOptions & VouyStart = {}) {
  const { env, keepCredentials, bin, ...rest } = options;
  return execFileSync(bin ?? VOUY_BIN, args, { ...rest, env: vouyProcessEnv("execVouySync", { env, keepCredentials }) });
}

/// `Bun.spawn([VOUY_BIN, ...args], options)`.
export function bunSpawnFx<
  const In extends SpawnOptions.Writable = "ignore",
  const Out extends SpawnOptions.Readable = "pipe",
  const Err extends SpawnOptions.Readable = "inherit",
>(args: readonly string[], options?: SpawnOptions.SpawnOptions<In, Out, Err> & VouyStart): Subprocess<In, Out, Err> {
  const { env, keepCredentials, bin, ...rest } = options ?? {};
  return Bun.spawn([bin ?? VOUY_BIN, ...args], {
    ...rest,
    env: vouyProcessEnv("bunSpawnFx", { env, keepCredentials }),
  } as SpawnOptions.SpawnOptions<In, Out, Err>);
}

/// `Bun.spawnSync([VOUY_BIN, ...args], options)`.
export function bunSpawnVouySync<
  const In extends SpawnOptions.Writable = "ignore",
  const Out extends SpawnOptions.Readable = "pipe",
  const Err extends SpawnOptions.Readable = "pipe",
>(args: readonly string[], options?: SpawnOptions.SpawnSyncOptions<In, Out, Err> & VouyStart): SyncSubprocess<Out, Err> {
  const { env, keepCredentials, bin, ...rest } = options ?? {};
  return Bun.spawnSync([bin ?? VOUY_BIN, ...args], {
    ...rest,
    env: vouyProcessEnv("bunSpawnVouySync", { env, keepCredentials }),
  } as SpawnOptions.SpawnSyncOptions<In, Out, Err>);
}
