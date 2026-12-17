// The agent and engine for `libvouy/browser`, with their packaged vouy-core.wasm.
import { createDurableAgentFactory, memory } from "./durable.js";
import { createVouyEngine as createEngine } from "./engine.js";
import { vouyHarness } from "./vouy-harness.js";
import { wasmRuntimeFactory } from "./wasm-runtime.js";

export const libvouyApiVersion = 3;

/** One vouy session on WebAssembly, with no durability of its own. */
export function createVouyEngine(options = {}) {
  // A literal URL, which bundlers rewrite to the vouy-core.wasm they emit.
  return createEngine({ ...options, wasm: options.wasm ?? new URL("./vouy-core.wasm", import.meta.url).href }, wasmRuntimeFactory());
}

/** An agent whose sessions live in this page unless `durability` says otherwise. */
export const createVouyAgent = /* @__PURE__ */ createDurableAgentFactory({
  name: "createVouyAgent",
  label: "vouy agent",
  defaultDurability: async () => memory(),
  harness: /* @__PURE__ */ vouyHarness({ createEngine: createVouyEngine }),
});
