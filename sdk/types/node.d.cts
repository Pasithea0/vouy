// `libvouy` and `libvouy/node` on Node.js, for `require` (node.cjs). The ESM entry,
// node.d.ts, re-exports this file: node.cjs is built from node.js.
import type {
  VouyAgent,
  VouyAgentOptions,
  VouyBackendInfo,
  VouyBackendInfoOptions,
  VouyEngine,
  VouyEngineOptions,
  VouyNodeBackendOptions,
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
  wakeHandler,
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
  VouyBackendAttempt,
  VouyBackendChoice,
  VouyBackendInfo,
  VouyBackendInfoOptions,
  VouyBackendReason,
  VouyBackendReasonCode,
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
  VouyNodeBackendOptions,
  VouyNodeWasmSource,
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

/** Options for `createVouyAgent()` on Node.js. */
export type VouyNodeAgentOptions = VouyAgentOptions & VouyNodeBackendOptions & {
  /** On SIGTERM, hand off this agent's turns (`agent.handOff()`) before the process exits. `true`, the default, bounds the wait at 250 ms; `{ within }` sets the bound in milliseconds, from 0 to 2147483647; `false` turns it off. */
  handOffOnSigterm?: boolean | { within?: number };
};

/** Options for `createVouyEngine()` on Node.js. */
export type VouyNodeEngineOptions = VouyEngineOptions & VouyNodeBackendOptions;

/** Options for `createVouyTerminal()` on Node.js. */
export type VouyNodeTerminalOptions = VouyTerminalOptions & VouyNodeBackendOptions;

/**
 * An agent whose sessions survive crashes, timeouts, and redeployments. It
 * returns at once and does no I/O until a session runs a turn. Without
 * `durability`, sessions live in Woozlit's World on Woozlit and in local files
 * elsewhere.
 */
export declare function createVouyAgent(options?: VouyNodeAgentOptions): VouyAgent;

/**
 * The kernel under `createVouyAgent()`: one conversation, held in the memory of
 * the process that runs it. `apiKey` is required, and it resolves once its
 * backend has loaded.
 */
export declare function createVouyEngine(options: VouyNodeEngineOptions): Promise<VouyEngine>;

/** The interactive terminal harness. */
export declare function createVouyTerminal(options: VouyNodeTerminalOptions): Promise<VouyTerminal>;

/** Inspects backend availability without creating an agent or terminal. */
export declare function getBackendInfo(options?: VouyBackendInfoOptions): Promise<VouyBackendInfo>;

/** The version of the libvouy agent API. */
export declare const libvouyApiVersion: 3;
