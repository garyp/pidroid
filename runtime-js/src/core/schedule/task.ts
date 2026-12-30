// The durable task behind one schedule. It sleeps until the due time without holding a process, survives a restart
// (the extension registers its definition), and then, by the schedule's fields:
//
// - `message`: posts a notification (title the label, text the message) and writes a `pidroid.scheduled-notice` entry.
// - `prompt`: delivers it into the conversation as a `pidroid.scheduled-input` (`start: "on_open"`: only once the user
//   taps the notification, within 7 days).
// - `report`: waits for the agent's reply (at most a day) and posts the start of it as a notification.
//
// A prompt due while the phone is offline is held: the deliver phase sleeps and looks again (`hold.ts`), and the
// conversation says it is waiting. A prompt that finds no network more than 24 hours past due, after at least one
// pause, is delivered marked `skipped`, so that its run fails and can be retried (`scheduled-failure.ts` says it was
// skipped).
//
// A schedule whose due work starts more than five minutes after its due time (the app was stopped, the phone was off,
// Android delayed the alarm) says so: the reminder's text gets a "shown late" line, the entries carry `lateMs`, the
// delivered prompt tells the agent, and the item's note says `ran late`.
//
// The agent's prompt is never notification text. `schedule_cancel` wakes the task with `Cancel` and marks the item
// cancelled; every phase that acts reads the item first and does nothing once it is no longer the status it expects.
// Notifications go through `pidroid:device` from outside commits; a crash after one is posted and before the commit
// that records it reruns the phase, so the user can see that notification twice. A failed post never stops delivery:
// its error code goes into the item's note.
import { defineTask, SubmissionSettled, type ConversationHandle, type ConversationId, type Tx } from "@earendil-works/pi-durable";
import type { Context } from "@earendil-works/chord/context";
import { NotificationTapped, notify } from "pidroid:device";
import { BACKGROUND_WAIT_MS, unlistedModel } from "../../model-wait.ts";
import { lacksProvider } from "../../scheduled-failure.ts";
import { SCHEDULED_INPUT_KIND, SCHEDULED_NOTICE_KIND } from "../../ui-feed.ts";
import { Cancel, Schedules, type ScheduleItem, type ScheduleTaskInput } from "./doc.ts";
import { holdPause, reachable } from "./hold.ts";
import { dueShort, LATE_AFTER_MS, localText } from "./time.ts";
import { HOLD_WINDOW } from "./window.ts";

declare const crypto: { getRandomValues<T extends Uint8Array>(a: T): T };

type Phase =
  | { phase: "wait" }
  | { phase: "due"; nonce?: string }
  /**
   * `unshown`: the `on_open` reminder could not be posted, so the prompt goes now and says so. `lateMs`: the prompt goes
   * right after a late due phase (not after the user's tap), by that much.
   */
  | { phase: "deliver"; unshown?: boolean; lateMs?: number; held?: number }
  | { phase: "report"; skipped?: boolean };

export const SCHEDULE_TASK = "pidroid.schedule";

const DAY = 86_400_000;
/** The line the conversation shows, once, while a run waits for a network. */
const WAITING_LINE = "Waiting for a connection to run this.";
/** The line that takes its place when the run is cancelled while it waits. */
const CANCELLED_LINE = "Cancelled while waiting for a connection.";
/** The item's note while it waits. */
const WAITING_NOTE = "waiting for a connection";
/** How long an `on_open` schedule waits for the user's tap. */
const OPEN_WINDOW = 7 * DAY;
/** How long a reporting schedule waits for the agent's reply. */
const REPORT_WINDOW = DAY;
/** The most code points of the reply a report notification shows. */
const MAX_REPORT = 300;
/** The most code points of a notification's text (the device `notify` limit). */
const MAX_NOTIFY_TEXT = 1_000;

/** A random key of 32 lowercase hex characters: only this task and its notification know it. */
function nonce(): string {
  return Array.from(crypto.getRandomValues(new Uint8Array(16)), b => b.toString(16).padStart(2, "0")).join("");
}

/**
 * The text of the input delivered to the agent. `unshown`: the reminder notification the prompt was to wait behind
 * could not be posted, so the agent is told to let the user know in the conversation.
 */
export function deliveryText(
  input: Pick<ScheduleTaskInput, "label" | "prompt" | "report">,
  unshown = false,
  late?: string,
  offline = false,
): string {
  const why = offline ? "the phone was offline" : "PiDroid wasn't running";
  const lateness = late === undefined ? "" : `\n\nThis was due at ${late} and is running late because ${why} then.`;
  const missed = unshown
    ? "\n\nThe reminder notification for this action couldn't be shown, so the user hasn't seen it. Tell them about it in your reply."
    : "";
  const report = input.report
    ? "\n\nYour reply's first sentence is shown to the user in a notification, so start with a one-sentence summary of the outcome."
    : "";
  return `This is the scheduled action "${input.label}" that the user set up earlier. Carry it out now:\n\n${input.prompt ?? ""}${lateness}${missed}${report}`;
}

/** The first paragraph of `text`, at most 300 code points; a cut one ends with an ellipsis. */
export function reportText(text: string): string {
  const first = text.trim().split(/\n\s*\n/)[0]?.trim() ?? "";
  const points = Array.from(first);
  return points.length <= MAX_REPORT ? first : `${points.slice(0, MAX_REPORT - 1).join("")}\u2026`;
}

/** How late the due work started, `undefined` unless more than `LATE_AFTER_MS` after the due time. */
function lateBy(dueAt: number, now: number): number | undefined {
  return now - dueAt > LATE_AFTER_MS ? now - dueAt : undefined;
}

/**
 * The reminder's notification text: `message`, then a line saying it is late when it is. The late line always fits:
 * the message is cut (with an ellipsis) to leave room for it.
 */
export function reminderText(message: string, late: string | undefined): string {
  if (late === undefined) return message;
  const line = `Due ${late}, shown late because PiDroid wasn't running.`;
  const room = MAX_NOTIFY_TEXT - Array.from(line).length - 1;
  const points = Array.from(message);
  const kept = points.length <= room ? message : `${points.slice(0, room - 1).join("")}…`;
  return `${kept}\n${line}`;
}

/** The entry data of a scheduled entry: the feed shows `label` (never empty) and `message`; `lateMs` when late. */
function entryData(input: ScheduleTaskInput, withMessage: boolean, lateMs?: number) {
  return {
    scheduleId: input.scheduleId,
    label: input.label,
    ...(withMessage && input.message !== undefined ? { message: input.message } : {}),
    dueAt: input.dueAt,
    ...(lateMs === undefined ? {} : { lateMs }),
  };
}

/** Posts a notification into the conversation; the failure's code as a note, or `undefined` once it is posted. */
async function post(
  args: { title: string; text: string; conversationId: string; tap?: { taskId: string; key: string } },
  context: Context,
): Promise<string | undefined> {
  try {
    await notify(args, context);
    return undefined;
  } catch (e) {
    const code = (e as { code?: unknown } | null)?.code;
    return `notification not shown: ${typeof code === "string" ? code : e instanceof Error ? e.message : String(e)}`;
  }
}

/** The schedule's item in the conversation document read through `tx`. */
async function itemOf(tx: Tx, conversationId: ConversationId, scheduleId: string) {
  const doc = await tx.doc(Schedules, conversationId);
  return { doc, item: doc.items.find(entry => entry.id === scheduleId) };
}

/** `items` with the schedule's item changed by `patch`, its note joined to any note it has. */
function patched(items: readonly ScheduleItem[], scheduleId: string, patch: Partial<ScheduleItem>): ScheduleItem[] {
  return items.map(entry => {
    if (entry.id !== scheduleId) return entry;
    const note = [entry.note, patch.note].filter(n => n !== undefined).join("; ");
    return { ...entry, ...patch, ...(note === "" ? {} : { note }) };
  });
}

/** `items` with `notes` taken off the schedule's note. */
function without(items: readonly ScheduleItem[], scheduleId: string, notes: readonly string[]): ScheduleItem[] {
  return items.map(entry => {
    if (entry.id !== scheduleId || entry.note === undefined) return entry;
    const note = entry.note.split("; ").filter(n => !notes.includes(n)).join("; ");
    const { note: _note, ...rest } = entry;
    return note === "" ? rest : { ...rest, note };
  });
}

/** Says in the conversation that a held run was cancelled, in place of its waiting line. */
async function sayCancelled(
  tx: Tx,
  handle: ConversationHandle | undefined,
  input: ScheduleTaskInput,
): Promise<void> {
  await handle?.admit(tx, {
    type: "write",
    entry: { kind: SCHEDULED_NOTICE_KIND, data: { ...entryData(input, false), message: CANCELLED_LINE } },
  });
}

/** The task's outcome once its item left the status it acted on: aborted when the item was cancelled. */
function ended(item: ScheduleItem | undefined) {
  return {
    status: "terminal" as const,
    outcome:
      item?.status === "cancelled"
        ? { status: "aborted" as const, reason: "cancelled" }
        : { status: "completed" as const, result: {} },
  };
}

export const ScheduleTask = defineTask<ScheduleTaskInput, Phase, object>({
  name: SCHEDULE_TASK,
  version: 1,
  initial: () => ({ phase: "wait" }),
  phases: {
    // The tap key is made here, in the commit that enters `due`, so every rerun of `due` posts the same key.
    wait: (task, runtime, context) =>
      runtime.commit(async tx => {
        const { item } = await itemOf(tx, runtime.conversationId, task.input.scheduleId);
        if (item !== undefined && item.status !== "pending") return ended(item);
        return {
          status: "sleeping",
          signals: [Cancel.key("cancel")],
          until: task.input.dueAt,
          checkpoint: { phase: "due", ...(task.input.start === "on_open" ? { nonce: nonce() } : {}) },
        };
      }, context),

    due: async (task, runtime, context) => {
      const { input } = task;
      const conversationId = String(runtime.conversationId);
      const key = task.state.checkpoint.nonce;
      if (task.state.wake?.reason === "signal") {
        return runtime.commit(() => ({ status: "terminal", outcome: { status: "aborted", reason: "cancelled" } }), context);
      }
      // A cheap look before posting; the commit below checks again.
      const before = (await runtime.snapshot(Schedules, runtime.conversationId, context))?.items.find(
        entry => entry.id === input.scheduleId,
      );
      if (before?.status !== "pending") return runtime.commit(() => ended(before), context);

      const started = runtime.now();
      const lateMs = lateBy(input.dueAt, started);
      const note =
        input.message === undefined
          ? undefined
          : await post(
              {
                title: input.label,
                text: reminderText(input.message, lateMs === undefined ? undefined : await dueShort(input.dueAt, started)),
                conversationId,
                ...(input.start === "on_open" && key !== undefined ? { tap: { taskId: String(task.id), key } } : {}),
              },
              context,
            );
      const handle = input.message === undefined ? undefined : await runtime.conversation(runtime.conversationId, context);
      await runtime.commit(async tx => {
        const { doc, item } = await itemOf(tx, runtime.conversationId, input.scheduleId);
        if (item?.status !== "pending") return ended(item);
        if (handle !== undefined) {
          await handle.admit(tx, {
            type: "write",
            entry: { kind: SCHEDULED_NOTICE_KIND, data: entryData(input, true, lateMs) },
          });
        }
        const now = runtime.now();
        const notes = [note, lateMs === undefined ? undefined : "ran late"].filter(n => n !== undefined).join("; ");
        if (input.prompt === undefined) {
          doc.items = patched(doc.items, input.scheduleId, {
            status: "done",
            finishedAt: now,
            ...(notes === "" ? {} : { note: notes }),
          });
          return { status: "terminal", outcome: { status: "completed", result: {} } };
        }
        if (notes !== "") doc.items = patched(doc.items, input.scheduleId, { note: notes });
        if (input.start === "on_open" && key !== undefined) {
          // No notification carries the tap, so nobody could open it: the prompt goes now instead.
          if (note) {
            return {
              status: "running",
              checkpoint: { phase: "deliver", unshown: true, ...(lateMs === undefined ? {} : { lateMs }) },
            };
          }
          doc.items = patched(doc.items, input.scheduleId, { status: "waiting" });
          return {
            status: "sleeping",
            // The due sleep's deadline expired its "cancel" key, so this wait has a key of its own.
            signals: [Cancel.key("cancel-open"), NotificationTapped.key(key)],
            // From now, not from the due time: a phone that was off past the window still gets the full week.
            until: Math.max(input.dueAt, now) + OPEN_WINDOW,
            checkpoint: { phase: "deliver" },
          };
        }
        return { status: "running", checkpoint: { phase: "deliver", ...(lateMs === undefined ? {} : { lateMs }) } };
      }, context);
    },

    deliver: async (task, runtime, context) => {
      const { input } = task;
      const wake = task.state.wake;
      const handle = await runtime.conversation(runtime.conversationId, context);
      const { held, unshown } = task.state.checkpoint;
      const cancelled = wake?.reason === "signal" && wake.signal === Cancel.name;
      // The user's tap: they are there, so the prompt goes whatever the network does.
      const tapped = wake?.reason === "signal" && !cancelled;
      // An `on_open` wait that ran out. A hold's pause that ran out is just the time to look again.
      const unopened = wake?.reason === "expired" && held === undefined;

      const looked = runtime.now();
      const online = cancelled || unopened || tapped || (await reachable(runtime, runtime.conversationId, context));
      const expired = looked >= input.dueAt + HOLD_WINDOW;
      // A first look past the window pauses once all the same: the phone may only just have started.
      if (!online && (!expired || held === undefined)) {
        return runtime.commit(async tx => {
          const { doc, item } = await itemOf(tx, runtime.conversationId, input.scheduleId);
          if (item?.status !== "pending") {
            if (item?.status === "cancelled" && held !== undefined) await sayCancelled(tx, handle, input);
            return ended(item);
          }
          if (held === undefined && !expired) {
            if (handle !== undefined) {
              await handle.admit(tx, {
                type: "write",
                entry: {
                  kind: SCHEDULED_NOTICE_KIND,
                  data: { ...entryData(input, false), message: WAITING_LINE, waiting: true },
                },
              });
            }
            doc.items = patched(doc.items, input.scheduleId, { note: WAITING_NOTE });
          }
          const looks = held ?? 0;
          return {
            status: "sleeping",
            // A key of its own for each pause: a pause that ran out expired the one before it.
            signals: [Cancel.key(`cancel-hold-${looks}`)],
            until: expired ? runtime.now() + holdPause(looks) : Math.min(runtime.now() + holdPause(looks), input.dueAt + HOLD_WINDOW),
            checkpoint: { ...task.state.checkpoint, held: looks + 1 },
          };
        }, context);
      }

      const skipped = !online;
      // A run that waited here is late by the time it goes, not by the time it was due.
      const lateMs = held === undefined && !skipped ? task.state.checkpoint.lateMs : lateBy(input.dueAt, looked);
      const late = lateMs === undefined ? undefined : await localText(input.dueAt);
      const due = held === undefined || skipped ? undefined : await dueShort(input.dueAt, looked);
      // Whatever the wait finds, the prompt goes: a run that ends for want of its model is in the conversation to retry.
      if (!cancelled && !unopened && !skipped) {
        await unlistedModel(runtime, runtime.conversationId, BACKGROUND_WAIT_MS, context);
      }
      await runtime.commit(async tx => {
        const { doc, item } = await itemOf(tx, runtime.conversationId, input.scheduleId);
        if (item?.status === "cancelled" && held !== undefined) await sayCancelled(tx, handle, input);
        if (item?.status !== "pending" && item?.status !== "waiting") return ended(item);
        if (cancelled) {
          return { status: "terminal", outcome: { status: "aborted", reason: "cancelled" } };
        }
        const now = runtime.now();
        if (unopened) {
          doc.items = patched(doc.items, input.scheduleId, { status: "done", finishedAt: now, note: "not opened" });
          return { status: "terminal", outcome: { status: "completed", result: {} } };
        }
        if (handle === undefined) {
          doc.items = patched(doc.items, input.scheduleId, { status: "failed", finishedAt: now, note: "conversation not found" });
          return { status: "terminal", outcome: { status: "completed", result: {} } };
        }
        // The request id makes a rerun of this commit find the input it admitted instead of admitting a second.
        await handle.admit(tx, {
          type: "input",
          requestId: `sched:${task.id}:1`,
          content: deliveryText(input, unshown === true, late, held !== undefined),
          whenBusy: "followUp",
          onAbort: "keep",
          entry: {
            kind: SCHEDULED_INPUT_KIND,
            data: {
              ...entryData(input, false, lateMs),
              ...(due === undefined ? {} : { due }),
              ...(skipped ? { skipped: true } : {}),
            },
          },
          ...(input.report ? { notify: { taskId: task.id, key: "settled" } } : {}),
        });
        // A skipped run did not "run late".
        doc.items = without(doc.items, input.scheduleId, skipped ? [WAITING_NOTE, "ran late"] : [WAITING_NOTE]);
        const note = skipped ? "sent after 24 hours offline" : held !== undefined && lateMs !== undefined ? "ran late" : undefined;
        const joined = note !== undefined && item.note?.split("; ").includes(note) !== true ? { note } : {};
        if (!input.report) {
          doc.items = patched(doc.items, input.scheduleId, { status: "done", finishedAt: now, ...joined });
          return { status: "terminal", outcome: { status: "completed", result: {} } };
        }
        doc.items = patched(doc.items, input.scheduleId, { status: "running", ...joined });
        // A failed run settles its own inputs `unanswered`, but an input queued behind another run's failure stays queued
        // (`afterFailedRun: "keep"`) until a later run places it, so the wait has a deadline.
        return {
          status: "sleeping",
          // A cancel wakes the wait at once, so the item stops counting as live. Its key is its own again: the earlier
          // waits' deadlines expired "cancel" and "cancel-open".
          signals: [SubmissionSettled.key("settled"), Cancel.key("cancel-report")],
          until: now + REPORT_WINDOW,
          checkpoint: { phase: "report", ...(skipped ? { skipped: true } : {}) },
        };
      }, context);
    },

    report: async (task, runtime, context) => {
      const { input } = task;
      const conversationId = String(runtime.conversationId);
      const wake = task.state.wake;
      if (wake?.reason === "signal" && wake.signal === Cancel.name) {
        return runtime.commit(() => ({ status: "terminal", outcome: { status: "aborted", reason: "cancelled" } }), context);
      }
      const settled = await runtime.readSignal(SubmissionSettled, "settled", context);
      let status: "done" | "failed";
      let text: string | undefined;
      let note: string | undefined;
      if (settled?.kind === "value" && settled.value.status === "done") {
        status = "done";
        const answer = settled.value.answer === undefined ? undefined : await runtime.entry(settled.value.answer, context);
        const reply = (answer?.model ?? [])
          .flatMap(message => (message.role === "assistant" ? message.content : []))
          .flatMap(block => (block.type === "text" ? [block.text] : []))
          .join("\n\n");
        text = reportText(reply) || `"${input.label}" finished.`;
      } else if (settled?.kind === "value") {
        status = "failed";
        note = settled.value.status === "unanswered" ? settled.value.reason : undefined;
        // A run refused for want of a model provider has its own notification (`scheduled-failure.ts`).
        // So does a run skipped for want of a network.
        const told =
          note !== undefined &&
          ((task.state.checkpoint.skipped === true && note !== "aborted") ||
            (await lacksProvider(note, runtime.conversationId, runtime, context)));
        text = told ? undefined : `"${input.label}" didn't finish.`;
      } else {
        status = "failed";
        text = `"${input.label}" didn't finish.`;
        note = "no reply within a day";
      }

      // A schedule cancelled while its run was going gets no report.
      const before = (await runtime.snapshot(Schedules, runtime.conversationId, context))?.items.find(
        entry => entry.id === input.scheduleId,
      );
      if (before?.status !== "running") return runtime.commit(() => ended(before), context);
      const failure = text === undefined ? undefined : await post({ title: input.label, text, conversationId }, context);
      await runtime.commit(async tx => {
        const { doc, item } = await itemOf(tx, runtime.conversationId, input.scheduleId);
        if (item?.status !== "running") return ended(item);
        const joined = [note, failure].filter(n => n !== undefined).join("; ");
        doc.items = patched(doc.items, input.scheduleId, {
          status,
          finishedAt: runtime.now(),
          ...(joined === "" ? {} : { note: joined }),
        });
        return { status: "terminal", outcome: { status: "completed", result: {} } };
      }, context);
    },
  },
  abort: (_task, runtime, context) =>
    runtime.commit(() => ({ status: "terminal", outcome: { status: "aborted", reason: "cancelled" } }), context),
});
