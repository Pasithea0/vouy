// `libvouy/wasm` (vouy-sdk.js): the WebAssembly SDK with no packaged asset paths,
// so every factory takes its `wasm` explicitly.
import type { VouyEngine, VouyEngineOptions, VouyTerminal, VouyTerminalOptions, VouyWasmSource } from "./libvouy.cjs";

export {
  createMemoryPersistence,
  encodeXtermKeyEvent,
  VouyFencedError,
  VouyJournalVersionError,
  vouySdkApiVersion,
  listModels,
  supportsJspi,
  xtermAdapter,
} from "./libvouy.cjs";

export type {
  VouyApiKeyCredentials,
  VouyBytes,
  VouyCheckpointMeta,
  VouyCodexProvider,
  VouyCustomProvider,
  VouyCustomProviderDefinition,
  VouyCustomProviderModel,
  VouyEffort,
  VouyEngine,
  VouyEngineEvent,
  VouyEngineOptions,
  VouyEnginePromptOptions,
  VouyEngineStorage,
  VouyEngineTurn,
  VouyEngineTurnResult,
  VouyErrorSummary,
  VouyFetch,
  VouyFollowUp,
  VouyGatewayProvider,
  VouyGoogleProvider,
  VouyGrokProvider,
  VouyHostTool,
  VouyHooks,
  VouyObserve,
  VouyHookEvent,
  VouyHookMessage,
  VouyHookToolCall,
  VouyImageBlock,
  VouyJsonSchema,
  VouyKeyedTool,
  VouyKeyEventLike,
  VouyListModelsOptions,
  VouyModelCatalogEntry,
  VouyModelChoice,
  VouyModelOptions,
  VouyOnAmbiguous,
  VouyPromptBlock,
  VouyPromptInput,
  VouyProviderCredentials,
  VouyProviderTool,
  VouyResizedImage,
  VouyResourceBlock,
  VouyResumeOptions,
  VouySharedOptions,
  VouySteer,
  VouySteeringInput,
  VouyStopReason,
  VouyTerminal,
  VouyTerminalAdapter,
  VouyTerminalEvent,
  VouyTerminalOptions,
  VouyTextBlock,
  VouyTool,
  VouyToolContext,
  VouyToolObservation,
  VouyWaitRequest,
  VouyWaitResponse,
  VouyToolImage,
  VouyToolResult,
  VouyTools,
  VouyTurnEvent,
  VouyUsage,
  VouyWasmModule,
  VouyWasmSource,
  VouyWorkspace,
  VouyWorkspaceExecResult,
  VouyXtermLike,
  JournalRecord,
  JsonObject,
  JsonValue,
  MemoryPersistence,
  Persistence,
  PersistenceLoadResult,
} from "./libvouy.cjs";

/** Options for `createVouyEngine()` from `libvouy/wasm`. */
export type VouyWasmEngineOptions = VouyEngineOptions & {
  /** The `vouy-core.wasm` asset. */
  wasm: VouyWasmSource;
};

/** Options for `createVouyTerminal()` from `libvouy/wasm`. */
export type VouyWasmTerminalOptions = VouyTerminalOptions & {
  /** The `vouy-term.wasm` asset. */
  wasm: VouyWasmSource;
};

/** One session on one vouy core, with no durability of its own. Requires JSPI. */
export declare function createVouyEngine(options: VouyWasmEngineOptions): Promise<VouyEngine>;

/** The interactive terminal harness on WebAssembly. Requires JSPI. */
export declare function createVouyTerminal(options: VouyWasmTerminalOptions): Promise<VouyTerminal>;
