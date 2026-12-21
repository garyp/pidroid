// What a run is asked to do, and the handler that does it. A run request is Rust's `RunRequest::to_wire`: a tap on an
// extension's slot surface (an A2UI action) or one of its commands, each naming the extension and the version Rust
// routed it by. The handler is looked up when the run runs, by extension and request, in the `pidroid:ui` registry the
// extensions' modules fill as they load (src/pidroid/ui.ts).
import { actionHandlerOf, commandHandlerOf } from "../pidroid/ui.ts";
import type { RunContext } from "../pidroid/ui.ts";

/** A tap on an extension's slot surface: the surface's slot and key, and the A2UI action. */
export type ActionRequest = {
  kind: "action";
  ext: string;
  version: string;
  slot: string;
  key: string;
  action: { name: string; context: Record<string, unknown> };
};
/** An extension's command, with the text typed after it. */
export type CommandRequest = { kind: "command"; ext: string; version: string; command: string; args: string };
export type RunRequest = ActionRequest | CommandRequest;

export const isObject = (v: unknown): v is Record<string, unknown> => v !== null && typeof v === "object" && !Array.isArray(v);
export const isString = (v: unknown): v is string => typeof v === "string";

/** `v` as a run request (Rust's `RunRequest::to_wire`); throws `invalid: …` for anything else. */
export function runRequest(v: unknown): RunRequest {
  if (!isObject(v) || !isString(v.ext) || v.ext === "" || !isString(v.version)) {
    throw new Error("invalid: a run request names its extension and version");
  }
  if (v.kind === "action") {
    const a = v.action;
    if (!isString(v.slot) || !isString(v.key) || !isObject(a) || !isString(a.name)) {
      throw new Error("invalid: an action request has a slot, a key and a named action");
    }
    const context = isObject(a.context) ? a.context : {};
    return { kind: "action", ext: v.ext, version: v.version, slot: v.slot, key: v.key, action: { name: a.name, context } };
  }
  if (v.kind === "command" && isString(v.command) && v.command !== "" && isString(v.args)) {
    return { kind: "command", ext: v.ext, version: v.version, command: v.command, args: v.args };
  }
  throw new Error("invalid: a run request is an action or a command");
}

/** The name the run's lease and cards carry (Rust's `RunRequest::pseudo_tool`). */
export function pseudoTool(r: RunRequest): string {
  return `run:${r.ext}/${r.kind === "action" ? "action" : r.command}`;
}

/**
 * The registered handler for `r`, bound to its request; `undefined` when the extension registered none. A handler may
 * be synchronous (its return value is ignored), so callers wrap the call in a promise.
 */
export function handlerFor(r: RunRequest): ((ctx: RunContext) => unknown) | undefined {
  if (r.kind === "action") {
    const h = actionHandlerOf(r.ext);
    return h && (ctx => h({ name: r.action.name, context: r.action.context, slot: r.slot, key: r.key }, ctx));
  }
  const h = commandHandlerOf(r.ext, r.command);
  return h && (ctx => h(r.args, ctx));
}

/** What a missing handler's notice says. */
export function missing(r: RunRequest): string {
  return r.kind === "action" ? "no handler for taps on its surfaces" : `no handler for its command /${r.command}`;
}

