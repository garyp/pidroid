// The run lifecycle: PiDroid's `pidroid.ext-run` task kind, which runs one extension handler (spec
// docs/superpowers/specs/2026-12-17-pidroid-v2-phase8-extension-surfaces-design.md §5.6 "One runner task"). Rust routes
// a tap on an extension's slot surface (or a command) to the extension that owns it and calls `runExtension`
// (harness-adapter.ts), which starts one task here with `startRun`. The runtime installs the task kind's Durable
// extension (`RunExtension`) itself, so a run never waits on a missing definition. A missing handler (an extension
// that failed to load) or one that throws ends the run `failed`, and Rust sends a transient message naming the
// extension (`ui_run_notice`), which the app shows as a snackbar. A handler that fails because its task's abort signal
// fired (Stop, or the Harness closing while it waits on an approval card) sends no notice and commits nothing: Stop's
// abort ends the run `aborted`, and after a close the run reruns from the top when the agent reopens.
//
// The run's first step is its gate: `broker_check` with the route token Rust handed `runExtension`. Rust binds the
// route to this task and mints the run's lease under the pseudo-tool `run:<ext>/action` (or `run:<ext>/<command>`),
// which it attributes to the extension (spec §5.7); the token cannot be bound by any other task. The handler's
// `ctx.signal` is bound to that lease, so a `fetch` made with it names the run, and its gated requests ask on the
// run's own cards. The run ends its lease (`broker_task_ended`) when it is terminal. A gate that refuses the run leaves
// it no lease, so it reports that with `ui_run_refused`, and Rust tells the user it did not run.
//
// The run is one phase, `run`. A pass of it runs the handler with a context whose dialogs (dialogs.ts) either return a
// stored answer or park the pass; a parked pass ends asleep on the dialog's signal key (README "Sleeping and Waking
// Up": there is no sleep in the middle of a phase), and Rust's `answerRun`, after the user taps or cancels, delivers
// the answer and wakes the task. The request stays in the task input. Each run records the extension's version in its
// input (Rust's: the active installed version, or for a built-in `builtin:` and the key of the JavaScript build that
// runs); Rust aborts a run whose extension is turned off or replaced, or whose built-in's code changed, so a rerun
// never replays answers into code that changed.
//
// A command run writes its row in the chat (conversation.ts) when its handler starts. An `onAction` run writes it only
// once it asks the user: its gated requests ask in Rust, inside the host call, and Rust reports the tasks whose host
// call waits on a card (`waitingChanged`), which reaches `runsWaitingOnCards` here.
import { defineExtension, defineTask } from "@earendil-works/pi-durable";
import type { ConversationId, Harness, ReportInfo, TaskId, TaskOutcome } from "@earendil-works/pi-durable";
import { BACKGROUND_CONTEXT, withCancel } from "@earendil-works/chord/context";
import type { Context } from "@earendil-works/chord/context";
import { bindCall, bindSignal, gateCall } from "../approvals.ts";
import type { GateOutcome } from "../approvals.ts";
import { hostCall } from "../host.ts";
import { BACKGROUND_WAIT_MS, unlistedModel } from "../model-wait.ts";
import type { NotifyLevel, RunContext } from "../pidroid/ui.ts";
import { appendRunEnd, conversationCalls } from "./conversation.ts";
import type { Conversation } from "./conversation.ts";
import { dialogKey, dialogs, UiAnswerSignal } from "./dialogs.ts";
import { EXCHANGE_KIND } from "./exchange.ts";
import type { Exchange } from "./exchange.ts";
import { memoCalls } from "./memo.ts";
import type { MemoStore } from "./memo.ts";
import { handlerFor, missing, pseudoTool } from "./request.ts";
import type { RunRequest } from "./request.ts";

/** The task kind of an extension run. */
export const EXT_RUN_TASK = "pidroid.ext-run";

type RunInput = { conversationId: string; routeToken: string; request: RunRequest };
/** `waiting`: the dialog the run sleeps on, once one parked it. */
type RunState = { phase: "run"; waiting?: number };

/**
 * Tells Rust that the gate refused a run of `ext` in conversation `conversationId`, or, `unanswered`, that the gate call
 * failed. The user is then told.
 */
async function refused(conversationId: string, ext: string, unanswered: boolean): Promise<void> {
  try {
    await hostCall("ui_run_refused", { conversationId, ext, ...(unanswered ? { unanswered } : {}) });
  } catch (e) {
    console.warn(`pidroid: a run's refusal was not reported: ${e instanceof Error ? e.message : String(e)}`);
  }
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
  modelListed: (context: Context) => Promise<unknown>,
  memos: MemoStore,
  context: Context,
): Promise<Pass> {
  const { request, conversationId } = input;
  // A gate call that fails ends the run as a refusal does, but Rust gave no verdict.
  let unanswered = false;
  const gate = await gateCall(taskId, conversationId, conversationId, pseudoTool(request), [], undefined, input.routeToken).catch(
    (e): GateOutcome => {
      unanswered = true;
      return { kind: "refused", text: e instanceof Error ? e.message : String(e) };
    },
  );
  if (gate.kind !== "run") {
    if (stop.aborted) return { kind: "stopped" };
    const why = gate.kind === "refused" ? gate.text : "the run's gate asked for approval";
    console.error(`pidroid: run ${taskId} of ${request.ext} did not start: ${why}`);
    await refused(conversationId, request.ext, unanswered);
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
  const { row, send, written } = conversationCalls(taskId, request, open, () => modelListed(run.context), run.context, context);
  const ctx: RunContext = {
    conversationId,
    signal,
    ui: { notify: (message, level) => void notice(lease, String(message), level ?? "info"), ...ui },
    sendUserMessage: send,
    memo: memoCalls(memos, run.context),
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

export const RunTask = defineTask<RunInput, RunState, null>({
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
      const modelListed = (c: Context) => unlistedModel(runtime, runtime.conversationId, BACKGROUND_WAIT_MS, c);
      const pass = await runHandler(String(task.id), task.input, runtime.signal, read, open, modelListed, runtime, context);
      if (pass.kind === "stopped") return;
      if (pass.kind === "park") {
        await runtime.commit(
          () => ({ status: "sleeping", signals: [UiAnswerSignal.key(dialogKey(pass.n))], checkpoint: { phase: "run", waiting: pass.n } }),
          context,
        );
        return;
      }
      await runtime.commit(async tx => {
        if (pass.outcome.status === "failed") await appendRunEnd(tx, runtime.conversationId, String(task.id), "failed");
        return { status: "terminal", outcome: pass.outcome };
      }, context);
      await endRun(String(task.id));
    },
  },
  abort: async (task, runtime, context) => {
    await runtime.commit(async tx => {
      await appendRunEnd(tx, runtime.conversationId, String(task.id), "stopped");
      return { status: "terminal", outcome: { status: "aborted" } };
    }, context);
    await endRun(String(task.id));
  },
});

/**
 * For a report that Durable ended a task itself (`task_faulted`: its phase threw, or it was cut off too often): when the
 * task is a run, marks its row failed and ends its lease. Such a run reaches neither of its own ends: its row would
 * read as running until the next start, and then as done.
 */
export async function failEndedRun(harness: Harness, r: ReportInfo): Promise<void> {
  if (r.kind !== "task_faulted" || r.task.kind !== EXT_RUN_TASK) return;
  const { conversationId, id } = r.task;
  await harness.commit(tx => appendRunEnd(tx, conversationId, String(id), "failed"), BACKGROUND_CONTEXT);
  await endRun(String(id));
}

/** The Durable extension that registers the run task kind. */
export const RunExtension = defineExtension({ name: "ext-run", tasks: [RunTask] });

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
    tx => tx.createTask(RunTask, input, { ownership: { kind: "conversation" }, conversationId }),
    BACKGROUND_CONTEXT,
  );
}

/** An answer to a run's dialog: the tapped component's action as `value`, or `cancelled`. */
export type UiAnswer = { value?: { name: string; context: Record<string, unknown> }; cancelled: boolean };

/**
 * Delivers `answer` to run `taskId`'s dialog `n` (signal key `ui-<n>`): Durable's result (`delivered`, `duplicate` once
 * the dialog holds an answer, `closed` once the run ended, `not_found`). Rust checks that the dialog is the one its
 * conversation shows before it calls this.
 *
 * `exchange` (a tool's question and this answer) becomes an entry of the task's conversation in the same commit, once:
 * only a `delivered` answer writes it. The task is read first and the entry written last, since Durable refuses a
 * read after a write. Scheduling resumes before the commit, as in `Harness.signal`: nothing can fail after the commit,
 * so an error means that nothing was stored.
 */
export async function answerRun(harness: Harness, taskId: TaskId, n: number, answer: UiAnswer, exchange?: Exchange): Promise<string> {
  if (!Number.isInteger(n) || n < 1) throw new Error("invalid: a dialog number is a positive integer");
  harness.resume();
  return harness.commit(async tx => {
    const task = await tx.task(taskId);
    const result = await tx.signal(taskId, UiAnswerSignal, dialogKey(n), answer);
    if (result === "delivered" && task !== undefined && exchange !== undefined) {
      await tx.appendEntry(task.conversationId, { kind: EXCHANGE_KIND, data: exchange });
    }
    return result;
  }, BACKGROUND_CONTEXT);
}
