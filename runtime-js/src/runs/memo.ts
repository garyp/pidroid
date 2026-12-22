// `ctx.memo`: a run's durable memos, for values the handler must keep the same on every pass (an idempotency key for an
// external call made before a dialog). They are the run task's own memos (Pi Durable's `TaskRuntime.memo`: the first
// write wins, and the value survives reruns and restarts). Their names carry a prefix, so none can collide with a memo
// the runner keeps for itself.
import type { Context } from "@earendil-works/chord/context";
import type { JsonValue } from "@earendil-works/chord/json";
import type { RunContext } from "../pidroid/ui.ts";

/** The part of the run task's runtime that holds memos. */
export type MemoStore = {
  memo(name: string, context: Context): Promise<JsonValue | undefined>;
  memo(name: string, candidate: JsonValue, context: Context): Promise<JsonValue>;
};

/** The prefix of a handler's memo names in the run task. */
const MEMO_PREFIX = "ext:";
/** Deepest nesting a candidate may have (a cycle is deeper than any limit). */
const MAX_DEPTH = 64;

/** Whether `v` is JSON: `null`, a boolean, a finite number, a string, or an array or plain object of them. */
function isJson(v: unknown, depth = 0): boolean {
  if (depth > MAX_DEPTH) return false;
  if (v === null || typeof v === "boolean" || typeof v === "string") return true;
  if (typeof v === "number") return Number.isFinite(v);
  if (Array.isArray(v)) return v.every(x => isJson(x, depth + 1));
  if (typeof v !== "object") return false;
  const proto = Object.getPrototypeOf(v);
  if (proto !== Object.prototype && proto !== null) return false;
  return Object.values(v).every(x => isJson(x, depth + 1));
}

const clone = <T>(v: T): T => (v === undefined ? v : structuredClone(v));

/** `ctx.memo` over `store`, on `context`; throws `invalid: …` for an empty name or a candidate that is not JSON. */
export function memoCalls(store: MemoStore, context: Context): RunContext["memo"] {
  return (async (name: string, ...rest: unknown[]) => {
    if (typeof name !== "string" || name === "") throw new Error("invalid: a memo name is a non-empty string");
    // Durable keeps the stored value in the task record, which it freezes: the handler gets a copy it may change.
    if (rest.length === 0) return clone(await store.memo(MEMO_PREFIX + name, context));
    const candidate = rest[0];
    if (!isJson(candidate)) throw new Error("invalid: a memo value is JSON");
    return clone(await store.memo(MEMO_PREFIX + name, structuredClone(candidate) as JsonValue, context));
  }) as RunContext["memo"];
}
