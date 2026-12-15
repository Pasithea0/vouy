import { existsSync, readFileSync, rmSync } from "node:fs";
import { join } from "node:path";

/// The file a launch line writes vouy's exit status to. It deletes the file an
/// earlier launch under the same label left, which already holds a status:
/// a wait on it would end at once while this vouy still runs.
export function freshVouyExitPath(artifactDir: string, label: string): string {
  const exitPath = join(artifactDir, `vouy-exit-${label}.txt`);
  rmSync(exitPath, { force: true });
  return exitPath;
}

/// Whether the shell has written the exit status of the vouy it launched, which
/// it does only once vouy has exited.
export function vouyExitWritten(exitPath: string): boolean {
  return existsSync(exitPath) && readFileSync(exitPath, "utf8").trim() !== "";
}
