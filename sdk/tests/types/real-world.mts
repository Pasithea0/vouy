// Workflow's real World types fit `world()`. Checked only when the Worlds
// libvouy bundles are installed (`npm ci --prefix sdk/durable`).
import type { World as WorkflowWorld } from "@workflow/world";
import { createWorld as createLocalWorld } from "@workflow/world-local";
import { createWorld as createWoozlitWorld } from "@workflow/world-woozlit";
import { createVouyAgent } from "libvouy";
import { world, type World } from "libvouy/durable-world";

declare const any: WorkflowWorld;
export const structural: World = any;

export async function run(): Promise<void> {
  const sessions = createLocalWorld({ dataDir: ".vouy/sessions" });
  await sessions.start?.();
  const agent = createVouyAgent({ durability: world(sessions) });
  await agent.close();
  await sessions.close?.();

  createVouyAgent({ durability: world(() => createWoozlitWorld(), { name: "woozlit", queueDurable: true }) });
  createVouyAgent({ durability: world(async () => createLocalWorld(), { livenessKnown: true, alive: () => null }) });
}
