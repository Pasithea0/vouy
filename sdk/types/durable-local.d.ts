// `libvouy/durable-local` (durable/local.mjs): sessions in files on this
// machine, through the Workflow local World libvouy bundles.
import type { Durability } from "./libvouy.cjs";

export type { Durability } from "./libvouy.cjs";

/** Options for `local()`. */
export interface LocalOptions {
  /** Where the sessions live. */
  dir?: string;
  /** Each delivery runs as if its function stopped after this long, as on Woozlit, at most 2147483647. No limit by default. */
  maxDurationMs?: number;
  /** How long before the deadline each delivery stops. Default 30000. */
  reserveMs?: number;
}

/** Keeps sessions in files on this machine. A session held by a process that died is free at once. */
export declare function local(options?: LocalOptions): Durability;
