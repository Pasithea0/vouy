// The vouy terminal for `libvouy/browser`, with its packaged vouy-term.wasm.
import { createVouyTerminal as createWasmTerminal } from "./wasm-terminal.js";

export function createVouyTerminal(options = {}) {
  // A literal URL, which bundlers rewrite to the vouy-term.wasm they emit.
  return createWasmTerminal({ ...options, wasm: options.wasm ?? new URL("./vouy-term.wasm", import.meta.url).href });
}
