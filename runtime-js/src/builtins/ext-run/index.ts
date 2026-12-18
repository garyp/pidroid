// The `ext-run` built-in: PiDroid's `pidroid.ext-run` task kind, which runs one extension handler (spec
// docs/superpowers/specs/2026-12-17-pidroid-v2-phase8-extension-surfaces-design.md §5.6 "One runner task"). Rust routes
// a tap on an extension's slot surface (or a command) to the extension that owns it and calls `runExtension`
// (harness-adapter.ts), which starts one task here with `startRun`. The task kind is a built-in's, so a run never
// waits on a missing definition; the handler is looked up when the run runs, by extension and request, in the
// `pidroid:ui` registry the extensions' modules fill as they load (src/pidroid/ui.ts). A missing handler (an extension
// that failed to load) or one that throws ends the run `failed`, and Rust sends a transient message naming the
// extension (`ui_run_notice`), which the app shows as a snackbar.
//
// The run's first step is its gate: `broker_check` with the route token Rust handed `runExtension`. Rust binds the
// route to this task and mints the run's lease under the pseudo-tool `run:<ext>/action` (or `run:<ext>/<command>`),
// which it attributes to the extension (spec §5.7); the token cannot be bound by any other task. The handler's
// `ctx.signal` is bound to that lease, so a `fetch` made with it names the run, and its gated requests ask on the
// run's own cards. The run ends its lease (`broker_task_ended`) when it is terminal.
//
// The run is one phase, `run`, which reruns from its top after a restart (README "Sleeping and Waking Up": there is no
// sleep in the middle of a phase). The request stays in the task input; a later phase that parks on a dialog keeps
// what it needs in its checkpoint. Each run records the extension's version in its input (Rust's: the active
// installed version, or `builtin`).
import { defineExtension, defineSignal, defineTask } from "@earendil-works/pi-durable";
import type { ConversationId, Harness, TaskId, TaskOutcome } from "@earendil-works/pi-durable";
import { BACKGROUND_CONTEXT, withCancel } from "@earendil-works/chord/context";
import type { Context } from "@earendil-works/chord/context";
import { bool, obj, opt, unknown } from "@earendil-works/pi-schema";
import { bindCall, bindSignal, gateCall } from "../../approvals.ts";
import { hostCall } from "../../host.ts";
import { actionHandlerOf, commandHandlerOf } from "../../pidroid/ui.ts";
import type { NotifyLevel, RunContext } from "../../pidroid/ui.ts";

/** The task kind of an extension run. */
export const EXT_RUN_TASK = "pidroid.ext-run";
/** The transcript entry kind of a run's row in the chat (the model does not see it). */
export const EXT_RUN_ENTRY_KIND = "pidroid.ext-run";

/** The answer to a run's dialog: its value, or `cancelled`. */
export const UiAnswerSignal = defineSignal({
  name: "pidroid.ui-answer",
  version: 1,
  schema: obj({ value: opt(unknown()), cancelled: bool() }),
});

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

type RunInput = { conversationId: string; routeToken: string; request: RunRequest };
type RunState = { phase: "run" };

const isObject = (v: unknown): v is Record<string, unknown> => v !== null && typeof v === "object" && !Array.isArray(v);
const isString = (v: unknown): v is string => typeof v === "string";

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
function pseudoTool(r: RunRequest): string {
  return `run:${r.ext}/${r.kind === "action" ? "action" : r.command}`;
}

/** The registered handler for `r`, bound to its request; `undefined` when the extension registered none. */
function handlerFor(r: RunRequest): ((ctx: RunContext) => Promise<void>) | undefined {
  if (r.kind === "action") {
    const h = actionHandlerOf(r.ext);
    return h && (ctx => h({ name: r.action.name, context: r.action.context, slot: r.slot, key: r.key }, ctx));
  }
  const h = commandHandlerOf(r.ext, r.command);
  return h && (ctx => h(r.args, ctx));
}

/** What a missing handler's notice says. */
function missing(r: RunRequest): string {
  return r.kind === "action" ? "no handler for taps on its surfaces" : `no handler for its command /${r.command}`;
}

/** Tells Rust about run `lease`'s message (or, `failed`, why it ended): a transient message naming the extension. */
async function notice(lease: string, message: string, level: NotifyLevel, failed = false): Promise<void> {
  try {
    await hostCall("ui_run_notice", { call: lease, message, level, ...(failed ? { failed } : {}) });
  } catch (e) {
    console.warn(`pidroid: a run's notice was not added: ${e instanceof Error ? e.message : String(e)}`);
  }
}

const failed = (message: string): TaskOutcome<null> => ({ status: "failed", error: { message } });

/**
 * One pass of run `taskId`: its gate (binding the lease to the route), then its handler with a context whose signal
 * is bound to the lease and stopped with `stop`. Resolves with the run's outcome; never throws for the handler's
 * sake.
 */
async function runHandler(taskId: string, input: RunInput, stop: AbortSignal, context: Context): Promise<TaskOutcome<null>> {
  const { request, conversationId } = input;
  const gate = await gateCall(taskId, conversationId, conversationId, pseudoTool(request), [], undefined, input.routeToken);
  if (gate.kind !== "run") {
    const why = gate.kind === "refused" ? gate.text : "the run's gate asked for approval";
    console.error(`pidroid: run ${taskId} of ${request.ext} did not start: ${why}`);
    return failed(why);
  }
  const lease = gate.lease;
  const handler = handlerFor(request);
  if (handler === undefined) {
    await notice(lease, missing(request), "error", true);
    return failed(missing(request));
  }
  const run = withCancel(context);
  const cancel = () => run.cancel();
  stop.addEventListener("abort", cancel);
  const signal = run.context.abortSignal as AbortSignal;
  bindCall(run.context, lease);
  bindSignal(signal, lease);
  const ctx: RunContext = {
    conversationId,
    signal,
    ui: { notify: (message, level) => void notice(lease, String(message), level ?? "info") },
  };
  try {
    await handler(ctx);
    return { status: "completed", result: null };
  } catch (e) {
    const why = e instanceof Error ? e.message : String(e);
    await notice(lease, why, "error", true);
    return failed(why);
  } finally {
    stop.removeEventListener("abort", cancel);
    run.cancel();
  }
}

/** Ends run `taskId`'s lease and route record in Rust; a failure is logged. */
async function endRun(taskId: string): Promise<void> {
  try {
    await hostCall("broker_task_ended", { taskId });
  } catch (e) {
    console.warn(`pidroid: run ${taskId}'s end was not reported: ${e instanceof Error ? e.message : String(e)}`);
  }
}

export const ExtRunTask = defineTask<RunInput, RunState, null>({
  name: EXT_RUN_TASK,
  version: 1,
  initial: () => ({ phase: "run" }),
  phases: {
    run: async (task, runtime, context) => {
      const outcome = await runHandler(String(task.id), task.input, runtime.signal, context);
      await runtime.commit(() => ({ status: "terminal", outcome }), context);
      await endRun(String(task.id));
    },
  },
  abort: async (task, runtime, context) => {
    await runtime.commit(() => ({ status: "terminal", outcome: { status: "aborted" } }), context);
    await endRun(String(task.id));
  },
});

/**
 * The built-in that registers the task kind. `tools: []` is there because the build's built-in check
 * (`src/extension-shape.js`) only recognises an extension that has a tools, hooks or sections array.
 */
export const ExtRun = defineExtension({ name: "ext-run", tools: [], tasks: [ExtRunTask] });

/**
 * Starts a run of `request` in conversation `conversationId`, owned by the conversation (so Stop and a conversation
 * abort stop it), with Rust's `routeToken`; resolves with its task id once its creation is stored. Scheduling runs it.
 */
export async function startRun(
  harness: Harness,
  conversationId: ConversationId,
  request: RunRequest,
  routeToken: string,
): Promise<TaskId> {
  const input: RunInput = { conversationId: String(conversationId), routeToken, request };
  return harness.commit(
    tx => tx.createTask(ExtRunTask, input, { ownership: { kind: "conversation" }, conversationId }),
    BACKGROUND_CONTEXT,
  );
}
