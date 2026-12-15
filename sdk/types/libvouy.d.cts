// Declarations shared by every libvouy entry point. This file is not an entry
// point: import from "libvouy" or one of its subpaths. Each entry's own file
// re-exports the part of it that entry has at runtime.

export {};

// ---------------------------------------------------------------------------
// Basics

/** A value that survives `JSON.stringify()` and `JSON.parse()`. */
export type JsonValue = string | number | boolean | null | readonly JsonValue[] | JsonObject;

/** A JSON object. A key whose value is `undefined` is dropped when serialized. */
export type JsonObject = { readonly [key: string]: JsonValue | undefined };

/** A JSON Schema object, such as a tool's input schema. */
export type VouyJsonSchema = { readonly [key: string]: any };

/** Bytes: an `ArrayBuffer`, a typed array such as `Uint8Array` or `Buffer`, or a `DataView`. */
export type VouyBytes = ArrayBuffer | ArrayBufferView;

/** `WebAssembly.Module` where the host's TypeScript lib declares it, and `never` where it does not. */
export type VouyWasmModule = typeof globalThis extends { WebAssembly: { Module: abstract new (...args: any[]) => infer Module } } ? Module : never;

/** The `fetch` libvouy calls: always with a URL string and an init object. The global `fetch` fits. */
export type VouyFetch = (input: string, init: RequestInit) => Promise<Response>;

/** An error as libvouy reports it in results and events. Its `code` is `crash_loop` when a turn crashed vouy three times and vouy stopped it. */
export interface VouyErrorSummary {
  name: string;
  message: string;
  code?: string | number;
}

// ---------------------------------------------------------------------------
// Models

/** A reasoning effort: `"default"` leaves the choice to the model; a named level requests that level. */
export type VouyEffort = "default" | "low" | "medium" | "high" | "xhigh" | (string & {});

/** Model configuration: the model ID and model-specific options. */
export interface VouyModelOptions {
  /** The model ID, such as `"anthropic/claude-haiku-4.5"`. Spaces around it are trimmed, and an ID of only spaces names no model. */
  id: string;
  /** The reasoning effort, for models that advertise effort levels. A named level is validated at creation. */
  effort?: VouyEffort;
  /** Enables the fast lane for models that advertise one. */
  fast?: boolean;
  /** Requests Ultrafast mode, the higher-cost service tier, for models whose metadata advertises it. Disables Fast. */
  ultrafast?: boolean;
}

/** A model option: a model object, or a model ID string with the deprecated top-level options. Top-level options cannot be mixed with a model object. */
export type VouyModelChoice =
  | {
    /** The model ID and its options. */
    model: VouyModelOptions;
    effort?: never;
    fast?: never;
    ultrafast?: never;
  }
  | {
    /** The model ID. On AI Gateway it defaults to vouy's built-in model; Google, Codex, Grok, and custom providers need one. Spaces around it are trimmed, and an ID of only spaces names no model. */
    model?: string | undefined;
    /** @deprecated Use `model: { id, effort }`. */
    effort?: VouyEffort;
    /** @deprecated Use `model: { id, fast }`. */
    fast?: boolean;
    /** @deprecated Use `model: { id, ultrafast }`. */
    ultrafast?: boolean;
  };

/** An entry from `https://ai-gateway.vo.uy/coding-agent/v1/models`. */
export interface VouyModelCatalogEntry {
  id: string;
  [key: string]: unknown;
}

/** Options for `listModels()`. */
export interface VouyListModelsOptions {
  /** The AI Gateway credential. */
  apiKey: string;
  /** Replaces the global `fetch` for the catalog request. It must keep each request's `redirect: "manual"`. */
  fetch?: VouyFetch;
}

// ---------------------------------------------------------------------------
// Prompt input

/** A text block. */
export interface VouyTextBlock {
  type: "text";
  text: string;
}

/** A resource block: a URI with optional text, given directly or under `resource`. */
export type VouyResourceBlock =
  | { type: "resource"; resource: { uri: string; text?: string } }
  | { type: "resource"; uri: string; text?: string };

/**
 * An image block: a `Blob` or `File` with a non-empty `type`, raw bytes or
 * canonical base64 with an explicit `mimeType`, or only a `sourceRef` that
 * names a host-owned original. The payload must be PNG, JPEG, GIF, or WebP.
 */
export type VouyImageBlock =
  | { type: "image"; data: Blob; mimeType?: string; sourceRef?: string }
  | { type: "image"; data: string | VouyBytes; mimeType: string; sourceRef?: string }
  | { type: "image"; data?: undefined; mimeType: string; sourceRef: string };

/** One prompt block. */
export type VouyPromptBlock = VouyTextBlock | VouyImageBlock | VouyResourceBlock;

/** Prompt input: a string, or text, image, and resource blocks. */
export type VouyPromptInput = string | readonly VouyPromptBlock[];

/** An image block in a durable session's prompt: base64 data, or only a `sourceRef`. */
export type VouySessionImageBlock =
  | { type: "image"; data: string; mimeType: string; sourceRef?: string }
  | { type: "image"; data?: undefined; mimeType: string; sourceRef: string };

/** A durable session's prompt input. Image data must be a base64 string, because the prompt is stored as JSON before it runs. */
export type VouySessionPromptInput = string | readonly (VouyTextBlock | VouySessionImageBlock | VouyResourceBlock)[];

/** Steering or follow-up input: a string or text blocks. */
export type VouySteeringInput = string | readonly VouyTextBlock[];

/** What `resizeImage` returns: any bytes and their MIME type. */
export interface VouyResizedImage {
  bytes: VouyBytes;
  mimeType: string;
}

// ---------------------------------------------------------------------------
// Tools

/** What a tool's `execute()` receives beside its input. */
export interface VouyToolContext {
  /** Aborts when the turn is cancelled. */
  signal: AbortSignal;
  /** The model's id for the call. It stays the same when the call runs again after a crash. */
  executionId: string;
  /** The session the call belongs to. */
  sessionId: string;
  /** The JSON passed as `context` to the `session()` call whose prompt or steer started the turn. */
  context?: JsonValue;
  /** Present when `observe` is installed. Observes host-owned input waits and child engines. */
  observation?: VouyToolObservation;
}

export interface VouyWaitRequest {
  kind: "approval" | "question" | "mcp_form" | "mcp_url";
  externalId?: string | number;
  server?: string;
  prompt?: string;
  schemaJson?: string;
  questions?: { question: string; options?: { label: string; description?: string }[] }[];
}

export interface VouyWaitResponse<T = unknown> {
  outcome: "accepted" | "denied" | "cancelled" | "failed" | "timed_out";
  answers?: string[];
  value?: T;
}

export interface VouyToolObservation {
  /** Calls the host effect once and preserves its response/error. Never makes a permission decision. */
  wait<T>(request: VouyWaitRequest, run: () => VouyWaitResponse<T> | Promise<VouyWaitResponse<T>>): Promise<VouyWaitResponse<T>>;
  /** Used by the MCP adapter to bind a remote call to this tool invocation. */
  mcp<T>(identity: { server: string | null; tool: string; correlationId?: string | undefined }, run: (request: { correlationId: string | undefined }) => T | Promise<T>): Promise<T>;
  /** Pass this as `observe` to a host-created child engine to retain the parent tool relationship. */
  childObserve(): VouyObserve;
  /** @deprecated Use `childObserve()`. */
  childHooks(): VouyHooks;
}

/** An image in a typed tool result: base64 `data`, or a `sourceRef` with no `data`. */
export type VouyToolImage =
  | { type: "image"; mimeType: string; data: string; sourceRef?: string }
  | { type: "image"; mimeType: string; data?: undefined; sourceRef: string };

/** A typed tool result that returns rich image content. Ordinary values returned by tools are JSON text. */
export interface VouyToolResult {
  type: "libvouy.tool-result";
  text: string;
  /** Up to 8 images. */
  images: readonly VouyToolImage[];
  /** Reports the result as a tool error. */
  isError?: boolean;
}

/** A tool the JavaScript host runs. */
export interface VouyHostTool<Input = any> {
  /** 1 to 64 letters, digits, `_`, or `-`. */
  name: string;
  description: string;
  /** A JSON Schema object for the tool's input. */
  inputSchema: VouyJsonSchema;
  /** Runs one call. A string is sent as is, an `VouyToolResult` as rich content, and any other value as JSON text. */
  execute: (input: Input, context: VouyToolContext) => unknown;
  /** Running a call twice is safe, so a call cut off by a crash runs again. Default `false`. */
  idempotent?: boolean;
  /** Calls must not overlap others: one starts after every earlier call in the response finishes. Defaults to `!idempotent`. */
  writes?: boolean;
  providerExecuted?: false;
}

/** A tool the JavaScript host runs for `createVouyAgent()`, which must say whether a call is safe to run twice. */
export interface VouyAgentHostTool<Input = any> extends VouyHostTool<Input> {
  /** `true` when running a call twice is harmless, `false` when it is not. Required. */
  idempotent: boolean;
}

/** A tool the provider runs, such as Gateway web search. `web_search` is currently the supported name. */
export interface VouyProviderTool {
  name: "web_search";
  providerExecuted: true;
  execute?: never;
}

/** A tool descriptor. */
export type VouyTool = VouyHostTool | VouyProviderTool;

/** A tool descriptor in an object keyed by tool name. A descriptor that includes `name` must match its key. */
export type VouyKeyedTool =
  | (Omit<VouyHostTool, "name"> & { name?: string })
  | (Omit<VouyProviderTool, "name"> & { name?: "web_search" });

/** Tools: an array of descriptors, or an object keyed by tool name. */
export type VouyTools = readonly VouyTool[] | { readonly [name: string]: VouyKeyedTool };

/** A tool descriptor for `createVouyAgent()`. */
export type VouyAgentTool = VouyAgentHostTool | VouyProviderTool;

/** A `createVouyAgent()` tool descriptor in an object keyed by tool name. */
export type VouyAgentKeyedTool =
  | (Omit<VouyAgentHostTool, "name"> & { name?: string })
  | (Omit<VouyProviderTool, "name"> & { name?: "web_search" });

/** `createVouyAgent()` tools: an array of descriptors, or an object keyed by tool name. */
export type VouyAgentTools = readonly VouyAgentTool[] | { readonly [name: string]: VouyAgentKeyedTool };

// ---------------------------------------------------------------------------
// Turn events and results

/** A model or tool event of a turn. */
export type VouyTurnEvent =
  | { type: "text_delta"; delta: string }
  | { type: "reasoning_delta"; delta: string }
  | {
      /** `user_message`: steering entering the turn as its model request carries it. */
      type: "user_message";
      text: string;
      /** The steer's id. */
      id?: string;
    }
  | { type: "tool_start"; id: string; name: string; input?: JsonValue; inputTruncated?: undefined; inputPreview?: undefined }
  | {
      type: "tool_start";
      id: string;
      name: string;
      input?: undefined;
      /** A tool input over 64 KiB of JSON arrives as a prefix in `inputPreview`. The tool still receives complete arguments. */
      inputTruncated: true;
      inputPreview: string;
    }
  | { type: "tool_end"; id: string; name: string; content?: string; isError: boolean };

/** Token usage. Each count is present when the provider reported it. */
export interface VouyUsage {
  inputTokens?: number;
  outputTokens?: number;
  cacheReadTokens?: number;
  cacheWriteTokens?: number;
  reasoningTokens?: number;
}

/** Why an engine turn ended. `yielded`: it stopped at its `yieldAt` and stays open for `resume()`. */
export type VouyStopReason = "end_turn" | "max_output_tokens" | "max_model_turns" | "refused" | "cancelled" | "yielded";

// ---------------------------------------------------------------------------
// Diagnostics

interface VouyEventBase {
  /** `performance.now()` when the event was emitted. */
  timestamp: number;
}

/** The libvouy version, tool set, and model a checkpoint records. */
export interface VouyCheckpointMeta {
  libvouyVersion: string;
  toolSchemaHash: string;
  model: string;
}

/** A runtime diagnostic an engine passes to `onEvent`, separate from model output. */
export type VouyEngineEvent = VouyEventBase & (
  | { type: "runtime.start" }
  | { type: "runtime.ready" }
  | { type: "runtime.exit"; code: number }
  | { type: "acp.send"; message: unknown }
  | { type: "acp.receive"; message: unknown }
  | { type: "transport.start"; attempt: number; method: string; endpoint: string; model: string | undefined }
  | {
    type: "transport.response";
    attempt: number;
    status: number;
    elapsedMs: number;
    requestId: string | null;
    generationId: string | null;
    model: string | undefined;
    provider: string | null;
  }
  | { type: "transport.error"; attempt: number; elapsedMs: number; error: string }
  | { type: "transport.retry"; attempt: number; nextAttempt: number; elapsedMs: number; error: string }
  | {
      /** `transport.activity`: liveness while a response body streams, at most once per 250 ms. */
      type: "transport.activity";
      attempt: number;
      chunkBytes: number;
      totalBytes: number;
    }
  | { type: "permission.request"; request: unknown }
  | { type: "permission.resolve"; optionId: unknown }
  | { type: "journal.open"; events: number; checkpoint: boolean; turns: unknown; resumable: boolean }
  | {
      type: "journal.append";
      events: number;
      /** The record's `barrier`, as `Persistence.append` receives it. */
      barrier: boolean;
    }
  | { type: "journal.error"; error: string }
  | { type: "checkpoint.save"; through: string; bytes: number }
  | { type: "checkpoint.error"; error: string; message: string }
  | {
      /** `checkpoint.mismatch`: a checkpoint saved under a different libvouy version, tool set, or model still loaded. */
      type: "checkpoint.mismatch";
      sessionId: string;
      changed: Array<keyof VouyCheckpointMeta>;
      saved: unknown;
      current: VouyCheckpointMeta;
    }
  | { type: "output.backpressure"; bufferedBytes: number; bufferedEvents: number }
  | { type: "output.discarded"; reason: "cancelled"; bytes: number }
);

/** A durable session's diagnostic: a failed write or engine, a takeover, or a function deadline. */
export type VouySessionEvent = VouyEventBase & (
  | { type: "session.error"; sessionId: string; error: VouyErrorSummary }
  | { type: "session.fenced"; sessionId: string; epoch: number }
  | {
      /** `session.forwarded`: a message for a session of the agent `agent` reached this one, which sent it on. */
      type: "session.forwarded";
      sessionId: string;
      agent: string;
    }
  | {
      /** `session.refused`: a queue delivery named an input the session's log does not hold, or none at all, so it ran nothing. */
      type: "session.refused";
      sessionId?: string;
      messageId?: string;
      reason: "unknown message" | "malformed message";
    }
  | {
      type: "session.deadline";
      sessionId: string;
      epoch: number;
      /** The times in a row the deadline cut off the same step, this one included. */
      cutoffs: number;
    }
  | { type: "session.handoff"; sessionId: string; epoch: number; cutoffs: number }
  | { type: "ui.error"; sessionId: string; error: string }
);

/** What an agent passes to `onEvent`: its engines' diagnostics and its sessions'. */
export type VouyAgentEvent = VouyEngineEvent | VouySessionEvent;

// ---------------------------------------------------------------------------
// Options shared by agents and engines

/** Semantic observation, independent of diagnostics, UI events, permissions, and tracing libraries. */
export interface VouyObserve {
  /** Parent of a host-created child engine. Normally supplied by `context.observation.childObserve()`. */
  parent?: { rootSessionId: string; sessionId: string; turnId: string; callId: string };
  /** Include bounded messages, instructions, tool arguments/results, and schemas. Default false. */
  captureContent?: boolean;
  /** Called in event order, but returned promises are not awaited. The host owns buffering and flushing. */
  onEvent(event: VouyHookEvent): void | Promise<void>;
  /** Receives callback throws and rejected promises. Errors here are contained too. */
  onError?(error: unknown): void | Promise<void>;
}

/** @deprecated Use `VouyObserve`. `hooks` is the old name of the `observe` option. */
export type VouyHooks = VouyObserve;

/** An authoritative model call identity, with no provider replay or credentials. */
export interface VouyHookToolCall {
  callId: string;
  name: string;
  provenance: "vouy_local" | "provider_executed";
  /** Present only with content capture. May be a truncated JSON string. */
  argumentsJson?: string | null;
}

export interface VouyHookMessage {
  role: "system" | "user" | "assistant" | "tool";
  content?: string | null;
  toolCallId: string | null;
  toolName: string | null;
  toolResultStatus: "success" | "failure" | null;
  imageCount: number;
  toolCalls: VouyHookToolCall[];
}

interface VouyHookEnvelope {
  version: 1;
  sessionId: string;
  rootSessionId: string;
  parentSessionId: string | null;
  sourceSessionId: string | null;
  workId: string | null;
  parentTurnId?: string;
  parentCallId?: string;
  /** Stable host turn ID; null for session-scoped journal receipts. */
  turnId: string | null;
  /** Fresh for each execution/resume, not a trace or durable operation ID. */
  executionId: string | null;
  /** One-based within this execution, or 0 outside a step. */
  stepIndex: number;
  /** Milliseconds since the epoch, sampled at the semantic boundary. */
  timestamp: number;
  contentCaptured: boolean;
  /** A content budget or collection limit omitted information. */
  contentTruncated: boolean;
}

/** Versioned execution facts. The host chooses topology, conventions, redaction, and export. */
export type VouyHookEvent = VouyHookEnvelope & (
  | { type: "turn.start"; data: { resumed: boolean; input?: string | null } }
  | { type: "turn.end"; data: { outcome: "completed" | "interrupted" | "failed" | "paused" | "yielded" | "cancelled" | "fenced"; error: string | null; handoff?: boolean } }
  | { type: "step.start" | "step.end"; data: Record<string, never> }
  | { type: "model.start"; data: {
    /** Scoped to executionId. Retries have distinct IDs. */
    modelCallId: number;
    parentCallId: string | null;
    purpose: "agent" | "compaction" | "vision" | "title" | "permission_review" | "auxiliary";
    model: string; toolChoice: string; maxOutputTokens: number | null; messageCount: number;
    instructions?: VouyHookMessage[]; messages?: VouyHookMessage[];
    toolsJson?: string | null;
    tools: { name: string; description?: string | null; inputSchemaJson?: string | null }[];
  } }
  | { type: "model.admitted" | "model.output_start"; data: { modelCallId: number } }
  | { type: "model.end"; data: {
    modelCallId: number; error: string | null; cancelled: boolean; output?: string | null;
    finishReason?: string | null; generationId?: string | null; provider?: string | null;
    usage?: { inputTokens: number | null; outputTokens: number | null; cacheReadTokens: number | null; cacheWriteTokens: number | null; reasoningTokens: number | null };
    toolCalls?: VouyHookToolCall[];
  } }
  | { type: "tool.start"; data: { call: VouyHookToolCall; rerun: boolean } }
  | { type: "permission.start"; data: { call: VouyHookToolCall } }
  | { type: "tool.end"; data: {
    call: VouyHookToolCall; output?: string | null; status: "success" | "failure" | "cancelled"; error: string | null;
    usage?: { inputTokens: number; outputTokens: number; webSearchRequests: number };
  } }
  | {
      /** `tool.result`: acceptance into conversation memory, not proof of durable storage. */
      type: "tool.result";
      data: { call: VouyHookToolCall; output?: string | null; status: "success" | "failure" };
    }
  | {
      /** `permission.end`: permission evaluation can complete without a human prompt. */
      type: "permission.end";
      data: { call: VouyHookToolCall; decision: "once" | "always" | "deny" | "policy_denied" | "permission_required" | null; error: string | null };
    }
  | { type: "wait.start"; data: { requestId: number | string; kind: VouyWaitRequest["kind"]; callId: string | null; externalId: string | number | null; server: string | null; prompt?: string | null; schemaJson?: string | null; questionCount: number; questions?: { question: string; submission?: "none" | "input" | "choice"; options: { label: string; description?: string | null }[] }[] } }
  | { type: "wait.end"; data: { requestId: number | string; outcome: VouyWaitResponse["outcome"]; error: string | null; answers?: string[] } }
  | { type: "mcp.start"; data: { operationId: number | string; callId: string | null; server: string | null; tool: string; transport: string | null } }
  | { type: "mcp.request"; data: { operationId: number | string; requestId: number | string; requestIdKind: "jsonrpc" | "engine" | "correlation" } }
  | {
      type: "mcp.end";
      data: {
        operationId: number | string;
        /** The value `input_required` is deprecated: vouy no longer sends it, because its engine answers an `input_required` round itself. The value stays in this type only so that existing checks still compile. */
        status: "success" | "failure" | "cancelled" | "input_required" | "unavailable" | "unknown";
        error: string | null;
      };
    }
  | {
      /** `delegation`: the dispatch, outcome, and feedback of work that the subagent tool starts. A session made by `createVouyAgent()` or `createVouyEngine()` isn't offered that tool and never emits this event; ACP sessions that set `_meta.vouy.hooks` emit it when the model delegates work. */
      type: "delegation";
      data: { callId: string; childSessionId: string; workId: string; operationId: string | null; phase: "dispatched" | "completed" | "replayed" | "failed" | "cancelled" | "feedback_queued" | "feedback_applied" | "feedback_not_applied" };
    }
  | {
      /** `journal.commit`: emitted only after append resolves and its cursor validates. */
      type: "journal.commit";
      data: { cursor: string; firstSeq: number | null; lastSeq: number | null; eventCount: number };
    }
  | { type: "journal.restore"; data: { cursor: string | null; lastSeq: number; resumable: boolean; openTurnId: string | null; lastTurnId: string | null } }
  | { type: "journal.error"; data: { error: string; fenced: boolean } }
);

/** Options `createVouyAgent()` and `createVouyEngine()` share. */
export interface VouySharedOptions<Event> {
  /** Host-owned observation of native and Wasm execution. Disabled by default. */
  observe?: VouyObserve;
  /** @deprecated Use `observe`. It has the same shape and behavior. */
  hooks?: VouyObserve;
  /** The complete host-owned system context, up to 64 KiB of UTF-8. An array is joined with blank lines. */
  instructions?: string | readonly string[];
  tools?: VouyTools;
  /** Replaces the global `fetch` for model and catalog requests. It must keep each request's `redirect: "manual"`. */
  fetch?: VouyFetch;
  /** The Gateway model catalog, as the response's `{ data }` or the entries alone, so the agent makes no catalog request. */
  modelCatalog?: readonly VouyModelCatalogEntry[] | { readonly data: readonly VouyModelCatalogEntry[] };
  /** Downscales or converts prompt images before they are sent. */
  resizeImage?: (image: { bytes: Uint8Array; mimeType: string }) => VouyResizedImage | Promise<VouyResizedImage>;
  /** Trusted host configuration: the canonical Gateway or an explicit loopback HTTP URL. */
  gatewayChatUrl?: string;
  /** Receives runtime diagnostics separately from model output. */
  onEvent?: (event: Event) => void;
}

/** Where a Node.js factory's backend comes from. */
export type VouyBackendChoice = "auto" | "native" | "wasm";

/** A Wasm asset in browsers and on `libvouy/wasm`: a URL string, a `Response`, bytes, a compiled module, or a promise of one of the last three. */
export type VouyWasmSource = string | Response | VouyBytes | VouyWasmModule | Promise<Response | VouyBytes | VouyWasmModule>;

/** A Wasm asset on Node.js: a path, a URL, a `Response`, bytes, a compiled module, or a promise of an HTTP(S) URL string, a `Response`, bytes, or a module. */
export type VouyNodeWasmSource = string | URL | Response | VouyBytes | VouyWasmModule | Promise<string | Response | VouyBytes | VouyWasmModule>;

/** Backend selection on Node.js. */
export interface VouyNodeBackendOptions {
  /** `"auto"` tries the native addon, then Wasm; `"native"` requires N-API; `"wasm"` requires Wasm and JSPI. */
  backend?: VouyBackendChoice;
  /** Trusted host configuration: the native addon module, its path or URL, or `false` to disable native loading. */
  nativeAddon?: string | URL | false | object;
  /** The Wasm asset to use instead of the packaged one. */
  wasm?: VouyNodeWasmSource;
}

/** Wasm asset selection in browsers. */
export interface VouyBrowserBackendOptions {
  /** The Wasm asset to use instead of the packaged one. */
  wasm?: VouyWasmSource;
}

// ---------------------------------------------------------------------------
// Persistence

/** One stored record of a session's journal. */
export interface JournalRecord {
  cursor: string;
  data: Uint8Array;
}

/** What `Persistence.load()` resolves to: the latest checkpoint, if any, and the records stored after it, oldest first. */
export interface PersistenceLoadResult {
  checkpoint?: { data: VouyBytes; through: string };
  journal?: Iterable<{ cursor: string; data: VouyBytes }> | AsyncIterable<{ cursor: string; data: VouyBytes }>;
  /** The cursor the next `append()` names as `expected`, for a store whose log holds entries of its own after the last record. Defaults to the last record's cursor, or the checkpoint's `through`. */
  head?: string | null;
}

/** What one record tells a store that set `marks: true` about turns: a turn started, ended or yielded, or an input was accepted. Other marks may appear; a store keeps or ignores them. */
export type VouyJournalMark =
  | { start: string }
  | { end: true }
  | { yield: true }
  | { accepted: string }
  | { step: string };

/** A store for one session's records and checkpoints. libvouy writes opaque bytes; the store never parses them. */
export interface Persistence {
  /** Called once by `createVouyEngine()`. Resolve to `{}` for a session with nothing stored. */
  load(): Promise<PersistenceLoadResult>;
  /**
   * Stores one record and resolves to its cursor. Reject with an `VouyFencedError` when `expected` is not the last stored record's cursor.
   * `barrier` is true when libvouy waits for the record before it goes on, such as before a tool call with effects. A store may resolve a record with `barrier: false` before it is durable, if it keeps records in order and resolves one with `barrier: true` only once it and every record before it are durable.
   */
  append(input: { expected: string | null; idempotencyKey: string; data: Uint8Array; barrier: boolean; marks?: VouyJournalMark[] }): Promise<{ cursor: string }>;
  /** Stores a checkpoint covering the records through `through`. */
  saveCheckpoint?(input: { through: string; data: Uint8Array }): Promise<void>;
  /** Set to receive each record's `marks`, for a store that tracks turns and accepted inputs without reading records. */
  marks?: boolean;
}

/** The persistence store `createMemoryPersistence()` returns. */
export interface MemoryPersistence extends Persistence {
  /** The stored records, oldest first. */
  readonly records: Array<JournalRecord & { idempotencyKey: string }>;
  /** The latest checkpoint, or null. */
  readonly checkpoint: { through: string; data: Uint8Array } | null;
  load(): Promise<{ checkpoint?: { data: Uint8Array; through: string }; journal: JournalRecord[] }>;
  saveCheckpoint(input: { through: string; data: Uint8Array }): Promise<void>;
}

/** Another writer took over the session after this agent loaded it. Its `code` is `VOUY_FENCED`. */
export declare class VouyFencedError extends Error {
  constructor(message?: string);
  name: "VouyFencedError";
  code: "VOUY_FENCED";
}

/** The journal, or the `checkpoint` option, was written by a newer libvouy than this one. Its `code` is `VOUY_JOURNAL_VERSION`. */
export declare class VouyJournalVersionError extends Error {
  constructor(message?: string);
  name: "VouyJournalVersionError";
  code: "VOUY_JOURNAL_VERSION";
}

/** A persistence store that keeps the records and the latest checkpoint in memory, for tests and hosts that copy them to their own storage. */
export declare function createMemoryPersistence(): MemoryPersistence;

// ---------------------------------------------------------------------------
// A single engine

/** Called once for each call a resumed turn left running. Return `"rerun"` to run it again under the same `executionId`. */
export type VouyOnAmbiguous = (call: { executionId: string; name: string; input: unknown }) => "rerun" | undefined | void;

/** Options for an engine's `prompt()`. */
export interface VouyEnginePromptOptions {
  /** Cancels the turn when it aborts. */
  signal?: AbortSignal;
  /** The turn's id, so a retried prompt continues or answers the same turn. 1 to 128 letters, digits, `.`, `_`, or `-`. */
  turnId?: string;
  onAmbiguous?: VouyOnAmbiguous;
  /** With `persistence`: a time, in milliseconds since the epoch, after which the turn stops before its next model request with the stop reason `yielded`. The journal keeps it open, and the next `resume()` continues it without telling the model it was interrupted. */
  yieldAt?: number;
}

/** Options for an engine's `resume()`. */
export interface VouyResumeOptions {
  signal?: AbortSignal;
  onAmbiguous?: VouyOnAmbiguous;
  /** As `VouyEnginePromptOptions.yieldAt`. */
  yieldAt?: number;
}

/** How an engine turn ended. */
export interface VouyEngineTurnResult {
  stopReason: VouyStopReason;
  usage: VouyUsage;
}

/**
 * A steer, which carries its `id` at once. It resolves to `{ id }` once the turn takes it at a boundary, and in a
 * session with persistence once its acceptance is stored too, or to `{ id, withdrawn: true }` after `withdraw()`. It
 * rejects with "the turn ended before it took the steer" when the turn ends first, as a cancel or an abort ends it,
 * so the model never saw it. A steer sent while a tool runs waits for that tool, so don't await it inside the tool.
 */
export type VouySteer = Promise<{ id: string; withdrawn?: true }> & { readonly id: string };

/** One engine turn: an async iterable of its events with one consumer. Breaking out of the iterator cancels the turn. */
export interface VouyEngineTurn {
  /** The turn's id. */
  readonly id: string | null;
  readonly result: Promise<VouyEngineTurnResult>;
  /** Stops the turn. `{ reason: "handoff" }` stores nothing more, so the next agent continues it; it needs persistence. */
  cancel(options?: { reason?: "handoff" }): void;
  /** Appends guidance at the next safe model boundary. */
  steer(input: VouySteeringInput, id?: string): VouySteer;
  /** Takes a steer back before the model sees it. */
  withdraw(id: string): Promise<"withdrawn" | "already_placed">;
  /** Stops the turn at its next safe point, the save before a model request after its first: it ends `"yielded"`, and `resume()` continues it. Resolves once vouy has the request. Needs persistence. */
  yield(): Promise<void>;
  [Symbol.asyncIterator](): AsyncIterator<VouyTurnEvent>;
}

/** A follow-up: a promise for its turn that carries its `id` and `accepted`, which resolves `{ id }` once it is stored. */
export type VouyFollowUp = Promise<VouyEngineTurn> & { readonly id: string; readonly accepted: Promise<{ id: string }> };

/** One conversation held in the memory of the process that runs it, with no queue and no session store. */
export interface VouyEngine {
  /** The id the engine uses for AI Gateway session affinity and prompt caching. */
  readonly sessionId: string;
  /** Starts a turn. Only one top-level prompt may run at a time. */
  prompt(input: VouyPromptInput, options?: VouyEnginePromptOptions): VouyEngineTurn;
  /** Continues the turn the last process left open, or the next held follow-up; null when there is none. */
  resume(options?: VouyResumeOptions): VouyEngineTurn | null;
  /** Queues text to run as its own turn once the current turn ends, or at once when none is running. */
  followUp(input: VouySteeringInput): VouyFollowUp;
  /** The conversation as opaque, bounded, versioned bytes, when no prompt is running. */
  checkpoint(): Promise<Uint8Array>;
  close(): Promise<void>;
}

/** Where an engine keeps its conversation: a persistence store, or a checkpoint to start from. The two cannot be combined. */
export type VouyEngineStorage =
  | {
    /** Records the session as it runs, so a new engine can continue it. */
    persistence: Persistence;
    /** Record bytes since the last checkpoint after which a checkpoint is saved. Default 1 MiB. */
    checkpointAfterBytes?: number;
    checkpoint?: undefined;
  }
  | {
    persistence?: undefined;
    checkpointAfterBytes?: undefined;
    /** Checkpoint bytes to restore. */
    checkpoint?: VouyBytes;
  };

/** A subscription provider's credentials: a ChatGPT plan's for Codex, or a Grok plan's. `accountId` and `expiresAt` default to the access token's own claims when it carries them. */
export interface VouyProviderCredentials {
  accessToken: string;
  /** Lets libvouy refresh the access token near expiry and once after a rejection. */
  refreshToken?: string;
  accountId?: string;
  /** Milliseconds since the epoch. */
  expiresAt?: number;
}

/** Runs on AI Gateway, the default. */
export interface VouyGatewayProvider {
  provider?: "gateway" | undefined;
  credentials?: undefined;
  onCredentials?: undefined;
  refreshLock?: undefined;
}

/** Runs on a user's plan instead of AI Gateway. */
interface VouySubscriptionProvider<Provider extends "codex" | "grok"> {
  provider: Provider;
  /** Credentials for the provider's requests, asked for in whichever process runs the turn. `sessionId` is set for model requests and absent for the model list. */
  credentials: (request: { provider: Provider; sessionId?: string }) => VouyProviderCredentials | Promise<VouyProviderCredentials>;
  /** Receives credentials libvouy refreshed, so the host can save them. */
  onCredentials?: (credentials: VouyProviderCredentials, info: { provider: Provider; sessionId?: string }) => void | Promise<void>;
  /**
   * Runs `refresh` while the host holds a lock on the account, so a host with
   * several servers refreshes it on one at a time. libvouy asks `credentials()`
   * again inside it and uses credentials another server already saved.
   */
  refreshLock?: (info: { provider: Provider; sessionId?: string }, refresh: () => Promise<void>) => Promise<unknown>;
}

/** Runs on a ChatGPT plan through Codex instead of AI Gateway. */
export type VouyCodexProvider = VouySubscriptionProvider<"codex">;

/** Runs on a Grok plan instead of AI Gateway. */
export type VouyGrokProvider = VouySubscriptionProvider<"grok">;

/** Runs on Google's Gemini API with a Gemini API key instead of AI Gateway. */
export interface VouyGoogleProvider {
  provider: "google";
  /** The Gemini API key for the provider's requests, asked for in whichever process runs the turn. */
  credentials: (request: { provider: "google"; sessionId?: string }) => VouyApiKeyCredentials | Promise<VouyApiKeyCredentials>;
  onCredentials?: undefined;
  refreshLock?: undefined;
}

/** What libvouy knows about a model a custom provider serves. Unset fields are unknown. */
export interface VouyCustomProviderModel {
  contextWindow?: number;
  /** Less than `contextWindow` when both are set. */
  maxOutputTokens?: number;
  supportsToolUse?: boolean;
  supportsVision?: boolean;
  /** The request field that carries the output limit. Defaults to `"max_tokens"`. */
  outputLimitField?: "max_tokens" | "max_completion_tokens";
  /** Fields sent in the body of every request for the model, such as `{ temperature: 0.2 }`. A field vouy writes itself, such as `messages`, is refused. */
  request?: Record<string, unknown>;
  /** The effort levels the model offers, in order, each with the request fields that choose it, such as `{ high: { reasoning_effort: "high" } }`. A level the model does not list is not sent. */
  reasoningEfforts?: Record<string, Record<string, unknown>>;
}

/** A server that speaks OpenAI Chat Completions, such as a local model server or a router. */
export interface VouyCustomProviderDefinition {
  /** Names the provider to `credentials()`: a letter, then letters, digits, `_` or `-`, at most 64 characters. Not `gateway`, `google`, `codex` or `grok`. */
  name: string;
  /** The API prefix: requests go to `{baseUrl}/chat/completions`. HTTPS, or HTTP on localhost. */
  baseUrl: string;
  /** The models it serves, by id. */
  models?: Record<string, VouyCustomProviderModel>;
  /** Fields for every model, including one `models` does not list, where the model sets none itself. */
  modelDefaults?: VouyCustomProviderModel;
  /** The model that names a session from its first prompt. Without it, a session keeps the title derived from the prompt. */
  titleModel?: string;
  /** The model that reads images for a model that cannot. Without it, the provider has no image fallback. */
  visionModel?: string;
}

/** A custom provider's API key. */
export interface VouyApiKeyCredentials {
  apiKey: string;
}

/** Runs on a custom provider instead of AI Gateway. */
export interface VouyCustomProvider {
  provider: VouyCustomProviderDefinition;
  /** The API key for the provider's requests, asked for in whichever process runs the turn. Omit it for a server that needs no key. */
  credentials?: ((request: { provider: string; sessionId?: string }) => VouyApiKeyCredentials | Promise<VouyApiKeyCredentials>) | undefined;
  onCredentials?: undefined;
  refreshLock?: undefined;
}

/** Options for `createVouyEngine()`. */
export type VouyEngineOptions = VouySharedOptions<VouyEngineEvent> & VouyModelChoice & VouyEngineStorage & (
  | (VouyGatewayProvider & {
    /** The AI Gateway credential. Required. */
    apiKey: string;
  })
  | ((VouyGoogleProvider | VouyCodexProvider | VouyGrokProvider | VouyCustomProvider) & {
    /** The AI Gateway credential, unused by this provider's turns. */
    apiKey?: string | undefined;
    /** The provider's own model. Required: vouy's built-in model is an AI Gateway id. Spaces around an ID are trimmed, and an ID of only spaces names no model. */
    model: string | VouyModelOptions;
  })
) & {
  /** The id for AI Gateway session affinity: 1 to 255 letters, digits, `.`, `_`, or `-`. Give a restored session the id it had before. */
  sessionId?: string | null;
};

// ---------------------------------------------------------------------------
// Durability

declare const durabilityBrand: unique symbol;

/** Where an agent's sessions live: `memory()`, or `local()`, `woozlit()`, or `world()`. */
export interface Durability {
  readonly [durabilityBrand]: true;
}

/** Options for `memory()`. */
export interface MemoryOptions {
  /** Each delivery runs as if its function stopped after this long, at most 2147483647. No limit by default. */
  maxDurationMs?: number;
  /** How long before the deadline each delivery stops. Default 30000. */
  reserveMs?: number;
}

/** The durability that keeps sessions in this process only. Nothing survives the process. */
export declare function memory(options?: MemoryOptions): Durability;

// ---------------------------------------------------------------------------
// Durable agents

/** Options for `createVouyAgent()`. */
export type VouyAgentOptions = Omit<VouySharedOptions<VouyAgentEvent>, "tools"> & VouyModelChoice & (VouyGatewayProvider | VouyGoogleProvider | VouyCodexProvider | VouyGrokProvider | VouyCustomProvider) & {
  /** Every host tool sets `idempotent`. */
  tools?: VouyAgentTools;
  /** The AI Gateway credential. Without it, libvouy uses `AI_GATEWAY_API_KEY`, then on Woozlit the deployment's OIDC token. */
  apiKey?: string | undefined;
  /** Where sessions live. Without it, libvouy picks one from the environment. */
  durability?: Durability | undefined;
  /** Checkpoint bytes the agent's new sessions start from. */
  checkpoint?: VouyBytes;
  /**
   * The agent's name, 1 to 64 letters, digits, `.`, `_` or `-`, starting with a letter or digit. Default `"default"`.
   * A session's turns run only on agents with the name of the agent that created it, so an app can have several
   * durable agents. Agents with the same name are copies of one agent and share its sessions' turns.
   */
  name?: string;
};

/** Options for `agent.session()`. Each applies to the turns this session object starts. */
export interface VouySessionOptions {
  /** JSON every tool call of those turns receives as `context`, copied when `session()` is called. */
  context?: JsonValue;
  /** The model for those turns instead of the agent's whole model choice: a model ID, or a model object. Spaces around an ID are trimmed, as for the agent's. */
  model?: string | VouyModelOptions;
  /** The system context for those turns instead of the agent's. An array is joined with blank lines. */
  instructions?: string | readonly string[];
}

/** Options for a durable session's `prompt()`. */
export interface VouyPromptOptions {
  /** The turn's id, so a retried request reaches the same turn. Follows the session id rule. */
  messageId?: string;
  /** Cancels this prompt's turn when it aborts, whether it runs or still waits, and never a later turn. */
  signal?: AbortSignal;
}

/** Options for a durable session's `steer()`. */
export interface VouySteerOptions {
  /**
   * The steer's id, so a retried request adds nothing. Follows the session id rule. Reusing a prompt's id rejects
   * with `VOUY_MESSAGE_ID_IN_USE`.
   */
  messageId?: string;
}

/** What a durable session's `steer()` resolves to once the steer is stored. */
export interface VouySteered {
  /** The steer's id. Its `user_message` event carries it as `id` when it joins a turn, and its own turn's events carry it as `messageId`. */
  messageId: string;
}

/** What `turn.accepted` resolves to once the prompt is stored. */
export interface VouyAccepted {
  messageId: string;
  sessionId: string;
}

/** How a durable turn ended. */
export interface VouyTurnResult {
  messageId: string;
  /** `error` when the turn failed, with the reason in `error`; `unknown` when the process that ran it stopped before writing how it ended. A yielded turn continues, so it never ends `yielded`. */
  stopReason: Exclude<VouyStopReason, "yielded"> | "error" | "unknown";
  /** Absent when the result is a failure read from the session's log rather than from the turn's end. */
  usage?: VouyUsage;
  error?: VouyErrorSummary;
  /** The lease epoch of the worker that wrote the turn's end. */
  epoch?: number;
  /** Set when a `prompt()` with an already accepted `messageId` reports that turn's outcome. */
  repeated?: true;
}

/** What `session.resume()` resolves to when no turn was left open. */
export interface VouyIdleResult {
  stopReason: "idle";
  usage: VouyUsage;
}

/** A turn event as a durable session delivers it, with the lease epoch of the worker that wrote it. */
export type VouySessionTurnEvent = VouyTurnEvent & { epoch?: number };

/** A view of one durable turn. It reads the session stream only once its events, `readable` or `result` are used. Dropping it cancels nothing; call `session.cancel()` to stop the turn. */
export interface VouyTurnView<Result> {
  /** Resolves once the prompt is stored, or at once for a prompt whose signal had already aborted. */
  readonly accepted: Promise<VouyAccepted>;
  /** Resolves when the turn ends. */
  readonly result: Promise<Result>;
  /** The same turn as an NDJSON stream a route can return as its response body. Each line is an `VouyStreamLine`. */
  readonly readable: ReadableStream<Uint8Array>;
  [Symbol.asyncIterator](): AsyncIterator<VouySessionTurnEvent>;
}

/** A view of a prompted turn. */
export interface VouyTurn extends VouyTurnView<VouyTurnResult> {
  /** The turn's id, which libvouy chooses unless the prompt passed one. */
  readonly messageId: string;
}

/** A view of the turn `session.resume()` continues. `accepted` carries the resume request's id. */
export interface VouyResumeTurn extends VouyTurnView<VouyTurnResult | VouyIdleResult> {
  /** The continued turn's id, once known. */
  readonly messageId: string | null;
}

/** One line of `session.stream()` or `turn.readable`, parsed from NDJSON. */
export type VouyStreamLine = (
  | (VouyTurnEvent & { messageId: string })
  | { type: "turn_start"; messageId: string; sessionId: string; input?: string }
  | { type: "turn_resume"; messageId: string; sessionId: string }
  | { type: "turn_yield"; messageId: string }
  | {
    type: "turn_end";
    messageId: string;
    stopReason: Exclude<VouyStopReason, "yielded"> | "error" | "unknown";
    usage?: VouyUsage;
    error?: VouyErrorSummary;
    repeated?: true;
  }
  | { type: "idle"; requestId: string }
) & {
  /** The lease epoch of the line's writer. Readers hide a line whose epoch is lower than one before it. */
  epoch?: number;
  /** The position `stream()` resumes after. Present on every line of `stream()`; a turn view's `readable` omits it from the `turn_end` of a turn that had already ended. */
  cursor?: number;
};

/** One durable conversation. Opening a session reads nothing; its first prompt does. */
export interface VouySession {
  /** The session's id; for a new session, null until its first prompt is accepted. */
  readonly id: string | null;
  /**
   * Queues `input` as the session's next turn and returns a view of that turn. Throws a
   * TypeError or RangeError for an input libvouy refuses, and stores nothing. A prompt whose
   * `signal` aborts before it is stored is never stored, and ends `cancelled`.
   */
  prompt(input: VouySessionPromptInput, options?: VouyPromptOptions): VouyTurn;
  /** Continues a turn a stopped process left open; its result has the stop reason `idle` when there was none. */
  resume(): VouyResumeTurn;
  /** Every event the session has produced from `cursor` on, as NDJSON, staying open for the events after them. */
  stream(cursor?: number): ReadableStream<Uint8Array>;
  /**
   * Steers the running turn the way the vouy CLI does: it cuts a streaming reply short, waits for a running tool, and
   * joins a turn waiting to start. When no turn runs or waits, it starts one. A steer with images or resources cannot
   * join a turn: the running one ends at its next safe point and the steer runs next.
   */
  steer(input: VouySessionPromptInput, options?: VouySteerOptions): Promise<VouySteered>;
  /** Cancels the running turn. */
  cancel(): Promise<void>;
  /** The session's history as opaque bytes, read without changing the session. */
  checkpoint(): Promise<Uint8Array>;
}

/** An agent: the configuration its sessions run under. Create one per server and open a session per conversation. */
export interface VouyAgent {
  /** The agent's name, `"default"` unless `createVouyAgent()` gave one. */
  readonly name: string;
  /** Opens the session `id`, or starts a new one without it. Any other value, `null` included, throws. */
  session(id?: string, options?: VouySessionOptions): VouySession;
  /** An id for a new session, before its first prompt. */
  newSessionId(): Promise<string>;
  /** The id of the session `agent.prompt()` uses, once known. */
  readonly sessionId: string | null;
  /** Prompts a session the agent opens for itself, for code that holds one conversation. */
  prompt(input: VouySessionPromptInput, options?: VouyPromptOptions): VouyTurn;
  /** The history of the session `agent.prompt()` uses, as opaque bytes. */
  checkpoint(): Promise<Uint8Array>;
  /** The request handler a deployment mounts for queue deliveries; it delivers to whichever agent in the process a message names. */
  wakeHandler(): (request: Request) => Promise<Response>;
  /** Stops every turn this process runs at its next safe point, so another process continues it, and sends new work to other processes. A turn that reaches no safe point within `within` milliseconds, from 0 to 2147483647, is cut off as at its deadline; when several calls give a bound, the earliest cut-off holds. Resolves once this process let go of its sessions. */
  handOff(options?: { within?: number }): Promise<void>;
  /** Waits for the turns this process is running, then lets their sessions go. */
  close(): Promise<void>;
}

/**
 * The request handler a deployment mounts for queue deliveries, for every durable agent in the process: each
 * delivery goes to the agent its message names. One route and one queue trigger serve any number of agents.
 */
export declare function wakeHandler(): (request: Request) => Promise<Response>;

// ---------------------------------------------------------------------------
// Backend diagnostics (Node.js)

/** A stable backend diagnostic code. */
export type VouyBackendReasonCode =
  | "LIBVOUY_UNSUPPORTED_PLATFORM"
  | "LIBVOUY_NATIVE_ARTIFACT_MISSING"
  | "LIBVOUY_NATIVE_LOAD_FAILED"
  | "LIBVOUY_NATIVE_API_MISMATCH"
  | "LIBVOUY_NATIVE_SURFACE_MISSING"
  | "LIBVOUY_NATIVE_DISABLED"
  | "LIBVOUY_JSPI_UNAVAILABLE"
  | "LIBVOUY_WASM_LOAD_FAILED";

/** Why a backend was unavailable. `causeCode` retains a Node error code such as `ENOENT` when one exists. */
export interface VouyBackendReason {
  code: VouyBackendReasonCode;
  message: string;
  causeCode?: string | number;
}

/** One backend `getBackendInfo()` tried. */
export type VouyBackendAttempt =
  | { backend: "native" | "wasm-jspi"; available: true; reason: null }
  | { backend: "native" | "wasm-jspi"; available: false; reason: VouyBackendReason };

/** Options for `getBackendInfo()`. */
export interface VouyBackendInfoOptions {
  /** `"agent"` by default. */
  surface?: "agent" | "terminal";
  backend?: VouyBackendChoice;
  nativeAddon?: string | URL | false | object;
  wasm?: VouyNodeWasmSource;
}

/** What `getBackendInfo()` resolves to. */
export interface VouyBackendInfo {
  surface: "agent" | "terminal";
  backend: "native" | "wasm-jspi" | "unavailable";
  attempts: VouyBackendAttempt[];
}

// ---------------------------------------------------------------------------
// Interactive terminal

/** The terminal a terminal runtime draws on. `xtermAdapter()` builds one from xterm.js. */
export interface VouyTerminalAdapter {
  write(bytes: Uint8Array): void;
  /** Subscribes to user input; returns the unsubscribe function. */
  onData(callback: (data: string | Uint8Array) => void): (() => void) | void;
  onKeyData?(callback: (data: string | Uint8Array) => void): (() => void) | void;
  onResize(callback: () => void): (() => void) | void;
  readonly cols: number;
  readonly rows: number;
  /** Resolves once written output has drained. */
  drain?(): unknown;
}

/** The result of one workspace command. */
export interface VouyWorkspaceExecResult {
  exitCode: number;
  stdout: string;
  stderr: string;
}

/** A browser workspace: completion-only `shell.run` and optional AGENTS.md reads. */
export interface VouyWorkspace {
  info: { version: 1; root: string; cwd: string; home: string; gitAvailable: false; ephemeral: true };
  permission: "allow-sandboxed" | "prompt";
  exec(request: { command: string; cwd: string; signal: AbortSignal; timeoutMs: number; outputLimitBytes: number }): VouyWorkspaceExecResult | Promise<VouyWorkspaceExecResult>;
  /** Returns a string, UTF-8 bytes, or null when the file does not exist. */
  readFile?(request: { path: string; signal: AbortSignal }): string | VouyBytes | null | undefined | Promise<string | VouyBytes | null | undefined>;
}

/** A diagnostic a terminal runtime passes to `onEvent`. */
export interface VouyTerminalEvent {
  type: string;
  timestamp: number;
  [key: string]: unknown;
}

/** Options for `createVouyTerminal()`. */
export interface VouyTerminalOptions {
  terminal: VouyTerminalAdapter;
  env?: Readonly<Record<string, string>>;
  args?: readonly string[];
  /** Input that aborts host effects. Default Ctrl+C (`"\x03"`). */
  interruptKey?: string;
  /** Replaces the global `fetch` for the terminal's sign-in, model and usage requests. It must keep each request's `redirect: "manual"`. */
  fetch?: VouyFetch;
  onEvent?: (event: VouyTerminalEvent) => void;
  workspace?: VouyWorkspace;
  /** Defaults to `navigator.clipboard`. */
  clipboard?: { writeText(text: string): unknown } | null;
  /** Opens a URL; return `false` when it was not opened. */
  openUrl?: (url: string) => unknown;
  sessionStore?: unknown;
  configStore?: unknown;
  oauthSessionStore?: unknown;
  promptHistoryStore?: unknown;
}

/** A running terminal harness. */
export interface VouyTerminal {
  /** Resolves once the terminal is interactive. */
  readonly interactive: Promise<void>;
  /** Resolves with the exit code. */
  readonly exited: Promise<number>;
  write(data: string | Uint8Array): void;
  resize(): void;
  abort(): void;
}

/** The parts of a keyboard event `encodeXtermKeyEvent()` reads. */
export interface VouyKeyEventLike {
  readonly type: string;
  readonly key: string;
  readonly altKey: boolean;
  readonly ctrlKey: boolean;
  readonly shiftKey: boolean;
  readonly metaKey: boolean;
}

/** The parts of an xterm.js `Terminal` `xtermAdapter()` uses. */
export interface VouyXtermLike {
  readonly cols: number;
  readonly rows: number;
  write(data: string): void;
  onData(callback: (data: string) => void): { dispose(): void };
  onResize(callback: (size: { cols: number; rows: number }) => void): { dispose(): void };
  attachCustomKeyEventHandler?(handler: (event: VouyKeyEventLike) => boolean): void;
  hasSelection?(): boolean;
  readonly element?: unknown;
  readonly modes?: { readonly mouseTrackingMode?: string };
}

/** Connects an xterm.js terminal to `createVouyTerminal()`. */
export declare function xtermAdapter(term: VouyXtermLike): VouyTerminalAdapter;

/** The terminal input for a browser keyboard shortcut the composer handles, or null. */
export declare function encodeXtermKeyEvent(event: VouyKeyEventLike): string | null;

// ---------------------------------------------------------------------------
// Shared values

/** Whether this JavaScript runtime provides JavaScript Promise Integration (JSPI). */
export declare function supportsJspi(): boolean;

/** Sorted, unique chat model IDs, language models, routers, and virtual models, from one bounded Gateway request. */
export declare function listModels(options: VouyListModelsOptions): Promise<string[]>;

/** The version of the WebAssembly SDK API. */
export declare const vouySdkApiVersion: 2;
