// What a test reads from vouy's trace about a busy terminal, and the one way a
// test stops a busy terminal's reader (its own tmux server). vouy's tty writer
// traces its state toward the terminal in one line each time it changes:
// `terminal_state owed_bytes=N blocked=true|false` (`OwedBytes.noteState` in
// `src/ui/transcript/io.zig`), for a cut frame's tail, a cleanup, every
// control report, and a write that took no byte alike. These read only that
// line, so a new kind of owed write needs no change here.

/// A perl program that sets `O_NONBLOCK` on the terminal vouy writes to, then
/// runs its arguments, as a program that shares the terminal can leave it.
/// Writes then refuse with `EAGAIN` while the terminal's reader is stopped.
export const NONBLOCKING_TTY = "use Fcntl; my $f = fcntl(STDOUT, F_GETFL, 0) or die; fcntl(STDOUT, F_SETFL, $f | O_NONBLOCK) or die; exec @ARGV or die";

/// The trace scope of vouy's tty writer, whose `terminal_state` lines these read.
export const TERMINAL_SCOPE = "terminal";

const TERMINAL_STATE = /terminal_state owed_bytes=(\d+) blocked=(true|false)/g;

/// Whether one `terminal_state` line says vouy owes the terminal bytes or is
/// blocked on it, so vouy writes no frame until the terminal takes bytes again.
function stateOwes(owedBytes: string, blocked: string): boolean {
  return owedBytes !== "0" || blocked === "true";
}

/// Whether vouy owes the terminal bytes or is blocked on it, from the last
/// `terminal_state` line in `trace`. A trace with no such line never owed
/// any, but only when the run traced the `terminal` scope
/// (`requireTerminalScope`).
export function owesTerminal(trace: string): boolean {
  const states = [...trace.matchAll(TERMINAL_STATE)];
  const last = states.at(-1);
  return last !== undefined && stateOwes(last[1]!, last[2]!);
}

/// Whether any `terminal_state` line in `trace` says vouy owed the terminal
/// bytes or was blocked on it: a frame cut while a read of tmux ran.
export function owedAnywhere(trace: string): boolean {
  return [...trace.matchAll(TERMINAL_STATE)].some((state) => stateOwes(state[1]!, state[2]!));
}

/// Throws unless `scopes`, a run's `VOUY_TRACE_SCOPES`, traces the `terminal`
/// scope: without it no `terminal_state` line is traced, and `owesTerminal`
/// would say vouy owes nothing while it owes bytes.
export function requireTerminalScope(scopes: string): void {
  if (scopes.split(",").map((scope) => scope.trim()).includes(TERMINAL_SCOPE)) return;
  throw new Error(`VOUY_TRACE_SCOPES=${scopes} does not trace vouy's "${TERMINAL_SCOPE}" scope, so the trace cannot tell whether vouy owes the terminal bytes.`);
}

/// Where the commit of the frame a stopped terminal refused begins in `trace`:
/// the last `transcript_transition_commit` after a refused write
/// (`err=WouldBlock`), both traced after `stoppedAt`, or null while there is
/// none. A refused write or a commit from before the stop never counts.
export function refusalAfterStop(trace: string, stoppedAt: number): number | null {
  const sinceStop = trace.slice(stoppedAt);
  const refused = sinceStop.indexOf("err=WouldBlock");
  if (refused === -1) return null;
  const commit = sinceStop.lastIndexOf("transcript_transition_commit state=");
  if (commit < refused) return null;
  return stoppedAt + commit;
}

/// How often the stop helper reads the trace while vouy owes the terminal bytes.
const STOP_POLL_MS = 25;

/// Stops a busy terminal's reader, the test's own tmux server `serverPid`,
/// at a trace where vouy owes the terminal nothing and is not blocked on it,
/// and returns that trace and its length. Nothing runs between that read of
/// the trace and the stop, so the write the stopped terminal refuses is
/// traced after `stoppedAt`. Stopped while vouy owed bytes or was blocked, vouy
/// would rightly write nothing more until the terminal reads, and no refusal
/// would follow.
export async function stopBusyReader(serverPid: number, trace: () => string, scopes: string, timeoutMs = 30_000): Promise<{ stoppedAt: number; atStop: string }> {
  requireTerminalScope(scopes);
  const deadline = Date.now() + timeoutMs;
  for (;;) {
    const atStop = trace();
    if (!owesTerminal(atStop)) {
      process.kill(serverPid, "SIGSTOP");
      return { stoppedAt: atStop.length, atStop };
    }
    if (Date.now() > deadline) throw new Error("Timed out waiting for a moment vouy owes the terminal nothing, to stop its reader.");
    await Bun.sleep(STOP_POLL_MS);
  }
}

/// Waits until the stopped terminal refuses a write vouy traces after
/// `stoppedAt`, and returns where the commit of that frame begins. A row of
/// an open reply (`more`) makes vouy paint again: each time vouy has committed
/// a frame since the last row, one more row goes out, so the refusal never
/// rests on how many bytes a row or a frame takes. With no open reply, what
/// vouy still owes the terminal (the history) must fill it.
export async function refusalOfStoppedTerminal(trace: () => string, stoppedAt: number, more?: () => void, timeoutMs = 30_000, pollMs = 25): Promise<number> {
  const deadline = Date.now() + timeoutMs;
  let paintedFrom = stoppedAt;
  for (;;) {
    const now = trace();
    const refusedAt = refusalAfterStop(now, stoppedAt);
    if (refusedAt !== null) return refusedAt;
    if (Date.now() > deadline) throw new Error("Timed out waiting for a write the stopped terminal refused.");
    if (more !== undefined && now.indexOf("transcript_transition_commit state=", paintedFrom) !== -1) {
      paintedFrom = now.length;
      more();
    }
    await Bun.sleep(pollMs);
  }
}
