// Whether the whole Harness waits only on the user, and the wake PiDroid reports for it (plan 2c Task 7, owner answer
// 2: "No, fully pause"). While it does, PiDroid counts as idle: with no UI attached, Rust closes the agent cleanly at
// once (after a fresh `wakeReport`), then stops the foreground service and releases the wakelock (plan 2c Task 11 fix
// round 1). Durable does not count that close as a restart (pi-durable 1.8.0 `dist/harness/scheduler.js` L389, against L262–264 for a kill).
//
// Upstream has no such signal: `Harness.wake()` stays `active` while any task runs (`dist/harness/types.d.ts`
// `Wake`), and a script awaiting a parked nested call keeps running (README "Parallel children"). So the rule is
// PiDroid's, over upstream's `Harness.inspect()` (`TaskInspection`, `dist/harness/types.d.ts`), with the one waiting
// predicate shared with `isParked` (`waitsOnUser`, preflight F6).
import { HOLD_WINDOW } from "./core/schedule/window.ts";
import type { ConversationId, HarnessInspection, TaskInspection, Wake } from "@earendil-works/pi-durable";
import { EXT_RUN_TASK } from "./runs/index.ts";
import { waitsOnUser } from "./ui-feed.ts";
import type { LiveTask } from "./ui-feed.ts";

/** A sleep due within this long is not a park: the adapter's timer resumes it (spec §7.3, the 2-minute grace). */
export const GRACE_MS = 120_000;
/** How often the adapter re-checks `isWaitingOnUser` while the Harness is active (a nested park changes no `Wake`). */
export const WAKE_RECHECK_MS = 15_000;
/**
 * When the adapter looks for a gate park to have committed, as delays after the gate's `ask` (each after the last):
 * `beforeTool` returns before `parkAtGate` stores the park (`dist/harness/tool.js`), and upstream has no task-state
 * event. The `WAKE_RECHECK_MS` poll stays the backstop.
 */
export const PARK_SETTLE_MS: readonly number[] = [10, 40, 200, 750, 2000];
/** Durable's tool task kind (`dist/harness/tool.js` `ToolTask`, `name: "pi.tool"`), model-issued and nested. */
const TOOL_TASK = "pi.tool";

/**
 * Whether every live task of the Harness waits only on the user, so nothing can go on until the user answers a card
 * (or a sleep past the grace window comes due). True exactly when:
 * - at least one live task exists, and none is `pending`;
 * - every `sleeping` task has no `until`, or one more than `GRACE_MS` past `now`;
 * - every `running` task is a `pi.tool` or `pidroid.ext-run` task that waits only on the user (`waitsOnUser`): it is
 *   in `blocked` (a host call of it waits on a card, Rust's `waitingChanged` set), or it has at least one live
 *   descendant (by `record.owner`) and all of them wait, recursively.
 *
 * An extension run released this way turns `pending` at the clean close and its one phase reruns from the top when the
 * agent reopens (the answer to its card reopens it), as after any wake (spec
 * docs/superpowers/specs/2026-12-17-pidroid-v2-phase8-extension-surfaces-design.md §5.6, "the rerun rule"); the card
 * stays pending for the rerun's identical request. Any other running task (a generation, a compaction, a hook task, a
 * tool or run whose request is in flight) makes it false.
 * `waiting`, `completing` and `blocked` tasks wait on other live tasks or on nothing that runs, so they count only
 * through those (`Wake`: "waits on live tasks do not count; the work they wait for does").
 */
export function isWaitingOnUser(inspection: HarnessInspection, blocked: ReadonlySet<string>, now: number): boolean {
  const { tasks } = inspection;
  if (tasks.length === 0) return false;
  const children = childrenOf(tasks);
  for (const t of tasks) {
    const { state } = t;
    if (state.kind === "pending") return false;
    if (state.kind === "sleeping" && state.until !== undefined && state.until - now <= GRACE_MS) return false;
    if (state.kind === "running") {
      const kind = t.record.kind;
      if ((kind !== TOOL_TASK && kind !== EXT_RUN_TASK) || !waitsOnUser(liveTask(t), children, blocked)) return false;
    }
  }
  return true;
}

/**
 * Whether a `pi.tool` task is running in its execute phase without a replay-safe policy. A clean close turns every
 * running task `pending` again, and recovery reruns a call only when its stored policy says `safe`; any other call ends
 * `interrupted` (`dist/harness/tool.js` L134–169). So PiDroid never suspends while one runs (owner answer 6). A call in
 * its `call` phase (at its gate) has run no tool code, and a parked one runs none at a restart (README L426).
 */
export function holdsUnsafeCall(inspection: HarnessInspection): boolean {
  return inspection.tasks.some(t => {
    if (t.state.kind !== "running" || t.record.kind !== TOOL_TASK) return false;
    const checkpoint = (t.record.state as { checkpoint?: { phase?: unknown; replay?: unknown } }).checkpoint;
    if (checkpoint?.phase === "call") return false;
    return checkpoint?.replay !== "safe";
  });
}

/** Whether tool call `taskId`'s gate park has committed: the call is no longer `running`, or is gone. */
export function parkSettled(inspection: HarnessInspection, taskId: string): boolean {
  const t = inspection.tasks.find(task => String(task.record.id) === taskId);
  return t === undefined || t.state.kind !== "running";
}

/** The wake reported to Rust: inactive while the Harness waits only on the user, keeping its earliest sleep. */
export function reportedWake(wake: Wake, waiting: boolean): Wake {
  return waiting ? { active: false, at: wake.at } : wake;
}

/** Task kinds whose sleeps must wake the phone even while the awake cap pauses everything else. */
export const MUST_FIRE_TASKS: ReadonlySet<string> = new Set(["pidroid.schedule"]);

/**
 * The earliest `until` of a sleeping task whose kind is in `MUST_FIRE_TASKS`, or null. Rust keeps an alarm for it
 * under the awake cap; a due time already past is reported as is, and the alarm fires at once. A schedule that is
 * held for want of a network counts from the end of its hold, not from its next look: an alarm at this time ends the
 * cap's pause, which looks every few minutes must not.
 */
export function alarmAt(inspection: HarnessInspection): number | null {
  let earliest: number | null = null;
  for (const t of inspection.tasks) {
    if (!MUST_FIRE_TASKS.has(t.record.kind) || t.state.kind !== "sleeping" || t.state.until === undefined) continue;
    const at = heldUntil(t.record) ?? t.state.until;
    if (earliest === null || at < earliest) earliest = at;
  }
  return earliest;
}

/** When a held schedule stops being held, or undefined for a task that is not one. */
function heldUntil(record: TaskInspection["record"]): number | undefined {
  const { input, state } = record as { input?: { dueAt?: unknown }; state: { checkpoint?: { held?: unknown } } };
  if (state.checkpoint?.held === undefined || typeof input?.dueAt !== "number") return undefined;
  return input.dueAt + HOLD_WINDOW;
}

/** Task kinds that wait for their conversation's model themselves, just before they send it a message. */
const SELF_WAITING_TASKS: ReadonlySet<string> = new Set(["pidroid.schedule", EXT_RUN_TASK]);

/**
 * Whether `record` is a tool call parked at its gate until an answer. Every `Harness.open` wakes such a call to ask its
 * gate again (`dist/harness/tool.js` `gatedCall`), so `inspect()` shows it `pending` before scheduling starts. It
 * normally goes straight back to its card; but if a standing grant made after the card covers the request, the gate lets
 * it run (`plan_request`, `broker/approvals.rs`), and its model has not been waited for.
 */
function parkedAtGate(record: TaskInspection["record"]): boolean {
  const state = record.state as { status: string; until?: number; checkpoint?: { phase?: unknown } };
  return record.kind === TOOL_TASK && state.status === "sleeping" && state.until === undefined && state.checkpoint?.phase === "call";
}

/**
 * The conversations with work that may start a model request as soon as scheduling starts: those of every task that is
 * ready, running, or asleep until within the grace window, and of the tasks `answered`, whose answer is about to be
 * delivered. A task that waits on others counts through those, so a turn parked on a card or a question does not: its
 * answer waits for the model. Nor do `SELF_WAITING_TASKS`.
 */
export function dueConversations(
  inspection: HarnessInspection,
  now: number,
  answered: ReadonlySet<string> = new Set(),
): Set<ConversationId> {
  const due = new Set<ConversationId>();
  for (const { record, state } of inspection.tasks) {
    if (record.conversationId === undefined || SELF_WAITING_TASKS.has(record.kind)) continue;
    const ready =
      (state.kind === "pending" && !parkedAtGate(record)) ||
      state.kind === "running" ||
      (state.kind === "sleeping" && state.until !== undefined && state.until - now <= GRACE_MS);
    if (ready || answered.has(String(record.id))) due.add(record.conversationId);
  }
  return due;
}

/** A task as `waitsOnUser` reads it: `String(id)` (as the broker names it) and its inspection state. */
function liveTask(t: TaskInspection): LiveTask {
  return { taskId: String(t.record.id), status: t.state.kind };
}

/** The live tasks each task owns (`record.owner`), by `String(owner)`. */
function childrenOf(tasks: readonly TaskInspection[]): (taskId: string) => readonly LiveTask[] {
  const byOwner = new Map<string, LiveTask[]>();
  for (const t of tasks) {
    if (t.record.owner === undefined) continue;
    const owner = String(t.record.owner);
    const list = byOwner.get(owner) ?? [];
    list.push(liveTask(t));
    byOwner.set(owner, list);
  }
  return taskId => byOwner.get(taskId) ?? [];
}
