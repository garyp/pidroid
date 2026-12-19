// The `ext-run` built-in: PiDroid's `pidroid.ext-run` task kind, which runs one extension handler (spec
// docs/superpowers/specs/2026-12-17-pidroid-v2-phase8-extension-surfaces-design.md §5.6 "One runner task"). Rust routes
// a tap on an extension's slot surface (or a command) to the extension that owns it and calls `runExtension`
// (harness-adapter.ts), which starts one task here with `startRun`. The task kind is a built-in's, so a run never
// waits on a missing definition; the handler is looked up when the run runs, by extension and request, in the
// `pidroid:ui` registry the extensions' modules fill as they load (src/pidroid/ui.ts). A missing handler (an extension
// that failed to load) or one that throws ends the run `failed`, and Rust sends a transient message naming the
// extension (`ui_run_notice`), which the app shows as a snackbar. A handler that fails because its task's abort signal
// fired (Stop, or the Harness closing while it waits on an approval card) sends no notice and commits nothing: Stop's
// abort ends the run `aborted`, and after a close the run reruns from the top when the agent reopens.
//
// The run's first step is its gate: `broker_check` with the route token Rust handed `runExtension`. Rust binds the
// route to this task and mints the run's lease under the pseudo-tool `run:<ext>/action` (or `run:<ext>/<command>`),
// which it attributes to the extension (spec §5.7); the token cannot be bound by any other task. The handler's
// `ctx.signal` is bound to that lease, so a `fetch` made with it names the run, and its gated requests ask on the
// run's own cards. The run ends its lease (`broker_task_ended`) when it is terminal.
//
// The run is one phase, `run`. Its dialogs (`ctx.ui.custom` and the `select`, `confirm` and `input` built on it) are
// numbered in call order. The nth reads signal key `ui-<n>` (`pidroid.ui-answer`): a stored answer returns at once;
// otherwise the dialog asks Rust to show its surface as the conversation's custom input (`ui_custom_show`), and the
// phase ends asleep on that key (README "Sleeping and Waking Up": there is no sleep in the middle of a phase). The
// answer (Rust's `answerRun`, after the user taps or cancels) wakes the task, and the phase runs the handler again from
// its top: the dialogs it already passed return their stored answers (README "Signals": a key holds its value), so the
// handler reaches the next unanswered one. Code before a dialog therefore runs again on every wake. The request stays
// in the task input. Each run records the extension's version in its input (Rust's: the active installed version, or
// for a built-in `builtin:` and the key of the JavaScript build that runs); Rust aborts a run whose extension is turned
// off or replaced, or whose built-in's code changed, so a rerun never replays answers into code that changed.
//
// `ctx.sendUserMessage` admits the text to the run's conversation with request id `run-<taskId>-<index>`, `<index>`
// counting the pass's calls from 0, so a rerun's repeats carry the ids of the first pass's calls and Durable drops
// them (README "Busy Conversations": a duplicate `requestId` returns the existing submission).
//
// A run's row in the chat (spec §5.6 "Approvals in runs") is a transcript entry of kind `pidroid.ext-run` that the
// model does not see, with the run's task id, so the app attaches the run's approval cards to it. A command run writes
// it when its handler starts. An `onAction` run writes it only once it asks the user: its gated requests ask in Rust,
// inside the host call, and Rust reports the tasks whose host call waits on a card (`waitingChanged`), which reaches
// `runsWaitingOnCards` here. The write carries request id `run-<taskId>-row`, so a rerun's write is dropped too.
import { defineExtension, defineSignal, defineTask } from "@earendil-works/pi-durable";
import type { ConversationId, Harness, SubmissionDraft, TaskId, TaskOutcome } from "@earendil-works/pi-durable";
import { BACKGROUND_CONTEXT, withCancel } from "@earendil-works/chord/context";
import type { Context } from "@earendil-works/chord/context";
import { bool, obj, opt, unknown } from "@earendil-works/pi-schema";
import { bindCall, bindSignal, gateCall } from "../../approvals.ts";
import { hostCall } from "../../host.ts";
import { actionHandlerOf, commandHandlerOf } from "../../pidroid/ui.ts";
import type { CustomAnswer, CustomSurface, NotifyLevel, RunContext, SendUserMessageOptions } from "../../pidroid/ui.ts";
import { USER_INPUT_KIND } from "../attachments/index.ts";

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
/** `waiting`: the dialog the run sleeps on, once one parked it. */
type RunState = { phase: "run"; waiting?: number };

/** The signal key of a run's `n`th dialog. */
const dialogKey = (n: number): string => `ui-${n}`;

/** The basic A2UI catalog the built-in dialogs draw with. */
const BASIC_CATALOG = "https://a2ui.org/specification/v1_0/catalogs/basic/catalog.json";
/** The app's catalog: the basic one and PiDroid's app functions; the default for `custom`. */
const APP_CATALOG = "pidroid-app";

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

/**
 * The registered handler for `r`, bound to its request; `undefined` when the extension registered none. A handler may
 * be synchronous (its return value is ignored), so callers wrap the call in a promise.
 */
function handlerFor(r: RunRequest): ((ctx: RunContext) => unknown) | undefined {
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
 * How one pass of a run ended: its outcome, parked on dialog `n`, or `stopped` by its task's abort signal (Stop, or the
 * Harness closing, which leaves the task to rerun from the top). A stopped pass commits nothing and sends no notice.
 */
type Pass = { kind: "done"; outcome: TaskOutcome<null> } | { kind: "park"; n: number } | { kind: "stopped" };

const done = (outcome: TaskOutcome<null>): Pass => ({ kind: "done", outcome });

/**
 * The live passes of runs that write their row only when they ask (`onAction` runs), by task id: each one's row writer.
 * Rust's report of the tasks waiting on a card (`runsWaitingOnCards`) calls the writers of those among them.
 */
const rowOnAsk = new Map<string, () => void>();

/** Rust's report: tasks `taskIds` have a host call waiting on an approval card. A run among them writes its row. */
export function runsWaitingOnCards(taskIds: ReadonlySet<string>): void {
  for (const [taskId, write] of rowOnAsk) if (taskIds.has(taskId)) write();
}

/** The data of a run's row entry: its task id and extension, and the command and its args, or the action's name. */
function rowData(taskId: string, r: RunRequest): Record<string, string> {
  return r.kind === "command"
    ? { taskId, ext: r.ext, command: r.command, args: r.args }
    : { taskId, ext: r.ext, action: r.action.name };
}

/** What one pass of a run uses of its conversation: Durable's handle, bound to the pass's invocation. */
type Conversation = { submit(draft: SubmissionDraft, context: Context): Promise<unknown> };

/**
 * The conversation-facing calls of one pass of run `taskId`: `row()` writes the run's row (once per pass; Durable drops
 * a rerun's), and `send` is `ctx.sendUserMessage`. Each opens the conversation's handle on first use. `send` runs on
 * the handler's `context`; the row is written on the pass's `rowContext`, which the handler's end does not cancel, so
 * a row whose write started (the run asked) lands even when the handler returns at once after the answer. `written()`
 * is the row's write once started.
 */
function conversationCalls(
  taskId: string,
  request: RunRequest,
  open: () => Promise<Conversation | undefined>,
  context: Context,
  rowContext: Context,
) {
  let handle: Promise<Conversation> | undefined;
  const conversation = () =>
    (handle ??= open().then(c => {
      if (c === undefined) throw new Error("NotFound: the run's conversation is gone");
      return c;
    }));
  let rowWritten: Promise<void> | undefined;
  const row = (): Promise<void> =>
    (rowWritten ??= conversation()
      .then(c =>
        c.submit(
          { type: "write", requestId: `run-${taskId}-row`, entry: { kind: EXT_RUN_ENTRY_KIND, data: rowData(taskId, request) } },
          rowContext,
        ),
      )
      .then(
        () => {},
        e => console.warn(`pidroid: run ${taskId}'s row was not written: ${e instanceof Error ? e.message : String(e)}`),
      ));
  let sent = 0;
  const send = async (text: string, opts?: SendUserMessageOptions): Promise<void> => {
    if (typeof text !== "string") throw new Error("invalid: sendUserMessage takes a string");
    const deliverAs = opts?.deliverAs ?? "followUp";
    if (deliverAs !== "followUp" && deliverAs !== "steer") throw new Error("invalid: deliverAs is steer or followUp");
    const requestId = `run-${taskId}-${sent}`;
    sent += 1;
    const c = await conversation();
    if (opts?.triggerTurn === false) {
      // A write the model sees and that starts nothing: placed at the next boundary, or at once while idle.
      const message = { role: "user" as const, content: text, timestamp: Date.now() };
      await c.submit(
        { type: "write", requestId, entry: { kind: USER_INPUT_KIND, data: { attachments: [] }, model: [message] } },
        context,
      );
      return;
    }
    await c.submit({ type: "input", content: text, requestId, whenBusy: deliverAs }, context);
  };
  return { row, send, written: () => rowWritten };
}

/** A text button answering `event`. */
function button(id: string, label: string, event: { name: string; context: Record<string, unknown> }, primary = false) {
  return [
    { id, component: "Button", child: `${id}-label`, action: { event }, ...(primary ? { variant: "primary" } : {}) },
    { id: `${id}-label`, component: "Text", text: label },
  ];
}

/** `select`'s surface: one button per option, each answering its index. */
function selectSurface(options: string[]): CustomSurface {
  if (!Array.isArray(options) || options.length === 0 || !options.every(isString)) {
    throw new Error("invalid: select takes at least one option, each a string");
  }
  const ids = options.map((_, i) => `option-${i}`);
  return {
    catalogId: BASIC_CATALOG,
    components: [
      { id: "root", component: "Column", children: ids },
      ...options.flatMap((o, i) => button(ids[i]!, o, { name: "select", context: { index: i } })),
    ],
  };
}

/** `confirm`'s surface: the message, then No and Yes. */
function confirmSurface(message: string): CustomSurface {
  return {
    catalogId: BASIC_CATALOG,
    components: [
      { id: "root", component: "Column", children: ["message", "buttons"] },
      { id: "message", component: "Text", text: String(message) },
      { id: "buttons", component: "Row", children: ["no", "yes"] },
      ...button("no", "No", { name: "confirm", context: { ok: false } }),
      ...button("yes", "Yes", { name: "confirm", context: { ok: true } }, true),
    ],
  };
}

/** `input`'s surface: a text field bound to `/value`, and OK answering its text. */
function inputSurface(placeholder: string | undefined): CustomSurface {
  return {
    catalogId: BASIC_CATALOG,
    components: [
      { id: "root", component: "Column", children: ["field", "ok"] },
      {
        id: "field",
        component: "TextField",
        label: "",
        value: { "@path": "/value" },
        ...(placeholder === undefined ? {} : { placeholder: String(placeholder) }),
      },
      ...button("ok", "OK", { name: "submit", context: { value: { "@path": "/value" } } }, true),
    ],
    data: { value: "" },
  };
}

/** A dialog call that never resolves: the pass ends at the dialog it parked on. */
const never = (): Promise<never> => new Promise<never>(() => {});

/**
 * The dialogs of one pass of a run: the nth call returns the answer stored under `ui-<n>`, or shows its surface and
 * parks the pass (`parked` resolves with `n`; the call itself never resolves, as the pass ends there). Once the pass
 * parks, no other dialog shows: one waiting at a time.
 */
function dialogs(lease: string, read: (n: number) => Promise<{ value?: unknown; cancelled: boolean } | undefined>) {
  let count = 0;
  let parking: number | undefined;
  let park: (n: number) => void = () => {};
  const parked = new Promise<number>(resolve => {
    park = resolve;
  });
  const custom = async (surface: CustomSurface, opts?: { title?: string }): Promise<CustomAnswer | undefined> => {
    if (surface === null || typeof surface !== "object" || !Array.isArray(surface.components)) {
      throw new Error("invalid: a custom input is {components, data?, catalogId?}");
    }
    count += 1;
    const n = count;
    const stored = await read(n);
    if (parking !== undefined) return never();
    if (stored !== undefined) {
      if (stored.cancelled || !isObject(stored.value)) return undefined;
      const { name, context } = stored.value;
      return { name: isString(name) ? name : "", context: isObject(context) ? context : {} };
    }
    parking = n;
    try {
      await hostCall("ui_custom_show", {
        call: lease,
        n,
        surface: { catalogId: surface.catalogId ?? APP_CATALOG, components: surface.components, data: surface.data ?? {} },
        ...(opts?.title === undefined ? {} : { title: String(opts.title) }),
      });
    } catch (e) {
      // Nothing shows: the handler may catch this and ask again.
      parking = undefined;
      throw e;
    }
    park(n);
    return never();
  };
  const ui = {
    custom,
    select: async (title: string, options: string[]) => {
      const a = await custom(selectSurface(options), { title });
      const i = a?.context.index;
      return typeof i === "number" && Number.isInteger(i) ? options[i] : undefined;
    },
    confirm: async (title: string, message: string) =>
      (await custom(confirmSurface(message), { title }))?.context.ok === true,
    input: async (title: string, placeholder?: string) => {
      const v = (await custom(inputSurface(placeholder), { title }))?.context.value;
      return isString(v) ? v : undefined;
    },
  };
  return { ui, parked };
}

/**
 * One pass of run `taskId`: its gate (binding the lease to the route), then its handler with a context whose signal
 * is bound to the lease and stopped with `stop`. Resolves with the run's outcome, parked on a dialog, or `stopped` as
 * soon as `stop` fires (the handler may still be running then; its context is cancelled); never throws for the
 * handler's sake.
 */
async function runHandler(
  taskId: string,
  input: RunInput,
  stop: AbortSignal,
  read: (n: number) => Promise<{ value?: unknown; cancelled: boolean } | undefined>,
  open: () => Promise<Conversation | undefined>,
  context: Context,
): Promise<Pass> {
  const { request, conversationId } = input;
  const gate = await gateCall(taskId, conversationId, conversationId, pseudoTool(request), [], undefined, input.routeToken);
  if (gate.kind !== "run") {
    const why = gate.kind === "refused" ? gate.text : "the run's gate asked for approval";
    console.error(`pidroid: run ${taskId} of ${request.ext} did not start: ${why}`);
    return done(failed(why));
  }
  const lease = gate.lease;
  const handler = handlerFor(request);
  if (handler === undefined) {
    await notice(lease, missing(request), "error", true);
    return done(failed(missing(request)));
  }
  const run = withCancel(context);
  // Stop or a close ends the pass at once, whether or not the handler heeds its signal: a handler that hangs must not
  // hold the task (Durable joins the run invocation before it runs the abort, and a close waits for it).
  let stopped: (pass: Pass) => void = () => {};
  const halted = new Promise<Pass>(resolve => (stopped = resolve));
  const cancel = () => {
    run.cancel();
    stopped({ kind: "stopped" });
  };
  stop.addEventListener("abort", cancel);
  if (stop.aborted) cancel();
  const signal = run.context.abortSignal as AbortSignal;
  bindCall(run.context, lease);
  bindSignal(signal, lease);
  const { ui, parked } = dialogs(lease, read);
  const { row, send, written } = conversationCalls(taskId, request, open, run.context, context);
  const ctx: RunContext = {
    conversationId,
    signal,
    ui: { notify: (message, level) => void notice(lease, String(message), level ?? "info"), ...ui },
    sendUserMessage: send,
  };
  if (request.kind === "command") await row();
  else rowOnAsk.set(taskId, () => void row());
  try {
    const ran = Promise.resolve()
      .then(() => handler(ctx))
      .then(() => done({ status: "completed", result: null }));
    const pass = await Promise.race([ran, halted, parked.then((n): Pass => ({ kind: "park", n }))]);
    return stop.aborted && pass.kind !== "park" ? { kind: "stopped" } : pass;
  } catch (e) {
    if (stop.aborted) return { kind: "stopped" };
    const why = e instanceof Error ? e.message : String(e);
    await notice(lease, why, "error", true);
    return done(failed(why));
  } finally {
    rowOnAsk.delete(taskId);
    stop.removeEventListener("abort", cancel);
    run.cancel();
    // The pass commits only after its row, if it asked, is in the conversation.
    await written();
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
      const read = async (n: number) => {
        const state = await runtime.readSignal(UiAnswerSignal, dialogKey(n), context);
        return state?.kind === "value" ? state.value : undefined;
      };
      const open = () => runtime.conversation(runtime.conversationId, context);
      const pass = await runHandler(String(task.id), task.input, runtime.signal, read, open, context);
      if (pass.kind === "stopped") return;
      if (pass.kind === "park") {
        await runtime.commit(
          () => ({ status: "sleeping", signals: [UiAnswerSignal.key(dialogKey(pass.n))], checkpoint: { phase: "run", waiting: pass.n } }),
          context,
        );
        return;
      }
      await runtime.commit(() => ({ status: "terminal", outcome: pass.outcome }), context);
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

/** An answer to a run's dialog: the tapped component's action as `value`, or `cancelled`. */
export type UiAnswer = { value?: { name: string; context: Record<string, unknown> }; cancelled: boolean };

/**
 * Delivers `answer` to run `taskId`'s dialog `n` (signal key `ui-<n>`): Durable's result (`delivered`, `duplicate` once
 * the dialog holds an answer, `closed` once the run ended, `not_found`). Rust checks that the dialog is the one its
 * conversation shows before it calls this.
 */
export async function answerRun(harness: Harness, taskId: TaskId, n: number, answer: UiAnswer): Promise<string> {
  if (!Number.isInteger(n) || n < 1) throw new Error("invalid: a dialog number is a positive integer");
  return harness.signal(taskId, UiAnswerSignal, dialogKey(n), answer, BACKGROUND_CONTEXT);
}
