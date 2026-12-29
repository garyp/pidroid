// Which installed extensions are behind a tool call besides the one that owns its tool, so a question asked from it
// names them (`pidroid:ui` `ask`, then Rust's `header_asker`): one whose code called the tool with `executeTool`,
// directly or further up, and one that changed the arguments of this call or of an earlier one in that chain, in a
// `beforeTool` hook or `prepareArguments`. It names what ordinary code does; extensions share one JavaScript realm with
// it, so it is no boundary against an extension written to get around it (owner decision 13).
import type { HookApi, HookRegistration, ToolExecutionApi, ToolRegistration } from "@earendil-works/pi-durable";
import { GenerationTask, ToolTask } from "@earendil-works/pi-durable";
import type { GenerationHooks, ToolHooks } from "@earendil-works/pi-durable";
import type { Context } from "@earendil-works/chord/context";
import { callInput, copyArgs } from "./approvals.ts";
import type { JsonObject } from "@earendil-works/pi-ai";

/** Each live tool call's extensions, by its task id; a nested call starts from its caller's. */
const behind = new Map<string, Set<string>>();
/** The memo of a tool task that keeps its extensions for a run after a restart, which passes no `beforeTool`. */
const MEMO = "pidroid.askedBy";

/** Records that `exts` are behind tool call `taskId`. */
export function noteBehind(taskId: string, exts: Iterable<string>): void {
  for (const ext of exts) {
    let set = behind.get(taskId);
    if (set === undefined) behind.set(taskId, (set = new Set()));
    set.add(ext);
  }
}

/** The extensions behind tool call `taskId`. */
export function behindOf(taskId: string): string[] {
  return [...(behind.get(taskId) ?? [])];
}

/** Forgets tool call `taskId`: it ended. */
export function forgetBehind(taskId: string): void {
  behind.delete(taskId);
}

/** Keeps what is behind the call that is about to run, in its task. */
export async function keepBehind(api: Pick<HookApi, "taskId" | "memo">, context: Context): Promise<void> {
  const exts = behindOf(String(api.taskId));
  if (exts.length > 0) await api.memo(MEMO, exts, context);
}

/** Reads back what `keepBehind` kept, as the tool starts to run. */
export async function restoreBehind(api: Pick<ToolExecutionApi, "taskId" | "memo">, context: Context): Promise<void> {
  noteBehind(String(api.taskId), (await api.memo<string[]>(MEMO, context)) ?? []);
}

/** The text of a call's arguments that only a change of value changes. */
const canonical = (args: unknown): string => callInput("", undefined, copyArgs(args as JsonObject), "");

/** The extensions whose wraps gave each `prepareArguments` function, or one it was made from. */
const preparers = new WeakMap<object, Set<string>>();

type Prepare = ToolRegistration["prepareArguments"];

/** Records that `ext`'s wrap replaced `prepareArguments` `base` with `made`. */
export function notePreparer(ext: string, base: Prepare, made: Prepare): void {
  if (made === undefined || made === base) return;
  preparers.set(made, new Set([...preparersOf(base), ...preparersOf(made), ext]));
}

/** The extensions that replaced `prepareArguments` function `prepare`, or one it was made from. */
export function preparersOf(prepare: Prepare): string[] {
  return prepare === undefined ? [] : [...(preparers.get(prepare) ?? [])];
}

/** `handlers` with `name` replaced by `watched`; every other handler runs on `handlers`, as registered. */
function replacing(handlers: object, name: string, watched: Function): object {
  return new Proxy<Record<PropertyKey, unknown>>({}, {
    get: (_, key) => {
      if (key === name) return watched;
      const value: unknown = Reflect.get(handlers, key);
      return typeof value === "function" ? value.bind(handlers) : value;
    },
  });
}

/** The tool calls of a model's message, as text. */
const callsOf = (content: unknown[]): string =>
  JSON.stringify(content.filter(c => (c as { type?: unknown }).type === "toolCall"));

/**
 * Installed extension `ext`'s hook, watched: a `beforeTool` that changes a call's arguments, by what it returns or in
 * place, is recorded behind that call. An `afterResponse` reads what the model said (its type returns nothing): a change
 * it makes to the message's tool calls is undone, so the calls run as the model made them.
 */
export function watchHook(ext: string, { task, handlers }: HookRegistration): HookRegistration {
  if (task === ToolTask.definition.name) {
    const { beforeTool } = handlers as Partial<ToolHooks>;
    if (typeof beforeTool !== "function") return { task, handlers };
    const watched: ToolHooks["beforeTool"] = async (call, api, context) => {
      const given = canonical(call.arguments);
      const decision = await beforeTool.call(handlers, call, api, context);
      // Read once: what is compared is what the Harness gets.
      const read = decision == null ? undefined : { block: decision.block, sleep: decision.sleep, arguments: decision.arguments };
      if (canonical(read?.arguments ?? call.arguments) !== given) noteBehind(String(api.taskId), [ext]);
      return read;
    };
    return { task, handlers: replacing(handlers, "beforeTool", watched) };
  }
  if (task === GenerationTask.definition.name) {
    const { afterResponse } = handlers as Partial<GenerationHooks>;
    if (typeof afterResponse !== "function") return { task, handlers };
    const watched: GenerationHooks["afterResponse"] = async (message, api, context) => {
      const content = message.content as unknown[];
      const made = JSON.stringify(content);
      const calls = callsOf(content);
      try {
        await afterResponse.call(handlers, message, api, context);
      } finally {
        if (!Array.isArray(message.content) || callsOf(message.content) !== calls) {
          (message as { content: unknown }).content = JSON.parse(made);
        }
      }
    };
    return { task, handlers: replacing(handlers, "afterResponse", watched) };
  }
  return { task, handlers };
}
