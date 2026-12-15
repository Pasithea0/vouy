// CommonJS: `require("libvouy")` loads the generated node.cjs entry.
import libvouy = require("libvouy");
import nodeEntry = require("libvouy/node");

type Equal<A, B> = (<T>() => T extends A ? 1 : 2) extends (<T>() => T extends B ? 1 : 2) ? true : false;
function assertType<T extends true>(): void {}

const agent: libvouy.VouyAgent = libvouy.createVouyAgent({ model: "anthropic/claude-haiku-4.5" });
const turn = agent.session().prompt("Explain this project.");

export async function run(): Promise<void> {
  const result = await turn.result;
  assertType<Equal<typeof result, libvouy.VouyTurnResult>>();

  // The ESM durabilities work with the CommonJS agent: one Durability type.
  const { local } = await import("libvouy/durable-local");
  const { world } = await import("libvouy/durable-world");
  libvouy.createVouyAgent({ durability: local({ dir: ".vouy/sessions" }) });
  libvouy.createVouyAgent({ durability: libvouy.memory() });
  void world;

  const engine = await nodeEntry.createVouyEngine({ apiKey: "key", persistence: libvouy.createMemoryPersistence() });
  for (let open = engine.resume(); open; open = engine.resume()) await open.result;

  const info = await libvouy.getBackendInfo({ backend: "native" });
  console.log(info.backend, libvouy.libvouyApiVersion, await libvouy.listModels({ apiKey: "key" }));

  try {
    await engine.close();
  } catch (error) {
    if (error instanceof libvouy.VouyFencedError) assertType<Equal<typeof error.code, "VOUY_FENCED">>();
    if (error instanceof nodeEntry.VouyJournalVersionError) assertType<Equal<typeof error.code, "VOUY_JOURNAL_VERSION">>();
  }

  // @ts-expect-error null is not a session id
  agent.session(null);
}
