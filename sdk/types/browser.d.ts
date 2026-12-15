// `libvouy` in browsers and other non-Node hosts, and `libvouy/browser` (browser.js).
import type {
  VouyAgent,
  VouyAgentOptions,
  VouyBrowserBackendOptions,
  VouyEngine,
  VouyEngineOptions,
  VouyTerminal,
  VouyTerminalOptions,
} from "./libvouy.cjs";

export {
  createMemoryPersistence,
  encodeXtermKeyEvent,
  VouyFencedError,
  VouyJournalVersionError,
  vouySdkApiVersion,
  listModels,
  memory,
  supportsJspi,
  xtermAdapter,
} from "./libvouy.cjs";

export type {
  Durability,
  VouyAccepted,
  VouyAgent,
  VouyAgentEvent,
  VouyAgentHostTool,
  VouyAgentKeyedTool,
  VouyAgentOptions,
  VouyAgentTool,
  VouyAgentTools,
  VouyApiKeyCredentials,
  VouyBrowserBackendOptions,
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
  VouyIdleResult,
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
  VouyPromptOptions,
  VouyProviderCredentials,
  VouyProviderTool,
  VouyResizedImage,
  VouyResourceBlock,
  VouyResumeOptions,
  VouyResumeTurn,
  VouySession,
  VouySessionEvent,
  VouySessionImageBlock,
  VouySessionOptions,
  VouySessionPromptInput,
  VouySessionTurnEvent,
  VouySharedOptions,
  VouySteer,
  VouySteerOptions,
  VouySteered,
  VouySteeringInput,
  VouyStopReason,
  VouyStreamLine,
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
  VouyTurn,
  VouyTurnEvent,
  VouyTurnResult,
  VouyTurnView,
  VouyUsage,
  VouyWasmModule,
  VouyWasmSource,
  VouyWorkspace,
  VouyWorkspaceExecResult,
  VouyXtermLike,
  JournalRecord,
  JsonObject,
  JsonValue,
  MemoryOptions,
  MemoryPersistence,
  Persistence,
  PersistenceLoadResult,
} from "./libvouy.cjs";

/** Options for `createVouyAgent()` in browsers. */
export type VouyBrowserAgentOptions = VouyAgentOptions & VouyBrowserBackendOptions;

/** Options for `createVouyEngine()` in browsers. */
export type VouyBrowserEngineOptions = VouyEngineOptions & VouyBrowserBackendOptions;

/** Options for `createVouyTerminal()` in browsers. */
export type VouyBrowserTerminalOptions = VouyTerminalOptions & VouyBrowserBackendOptions;

/**
 * An agent whose sessions live in this page unless `durability` says
 * otherwise. It returns at once and does no I/O until a session runs a turn.
 */
export declare function createVouyAgent(options?: VouyBrowserAgentOptions): VouyAgent;

/** One vouy session on WebAssembly, with no durability of its own. `apiKey` is required. */
export declare function createVouyEngine(options: VouyBrowserEngineOptions): Promise<VouyEngine>;

/** The interactive terminal harness. Connect it to xterm.js with `xtermAdapter()`. */
export declare function createVouyTerminal(options: VouyBrowserTerminalOptions): Promise<VouyTerminal>;

/** The version of the libvouy agent API. */
export declare const libvouyApiVersion: 3;
