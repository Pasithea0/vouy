// `libvouy/wasm`: the vouy engine and terminal on WebAssembly. It names no
// packaged asset, so every factory takes its `wasm` explicitly.
import { createVouyEngine as createEngine } from "./engine.js";
import { wasmRuntimeFactory } from "./wasm-runtime.js";

export {
  checkPromptInput,
  coreAnswered,
  createMemoryPersistence,
  engineInternals,
  VouyFencedError,
  VouyJournalVersionError,
  vouySdkApiVersion,
  journalMarksWanted,
  listModels,
  normalizeAgentOptions,
  normalizeInstructions,
  normalizeModelChoice,
  persistenceImages,
  resumeOutputShown,
  supportsJspi,
} from "./engine.js";
export { encodeXtermKeyEvent, xtermAdapter } from "./xterm.js";
export { createVouyTerminal } from "./wasm-terminal.js";

export function createVouyEngine(options = {}) {
  return createEngine(options, wasmRuntimeFactory());
}
