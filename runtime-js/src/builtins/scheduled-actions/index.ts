// The `scheduled-actions` built-in: let the agent defer an instruction to a future time.
//
// A schedule is a durable task owned by the conversation. It sleeps until its deadline without holding a process,
// then submits the instruction back into the same conversation as an ordinary input. The agent then carries the
// action out with its normal tools and approvals: scheduling never bypasses a capability check.
//
// The exact alarm and foreground service that wake a stopped app for the deadline are Rust/Kotlin lifecycle code
// (`core/pidroid-core/src/waker.rs`, `ui/android/.../Waker.kt`); this file only stores the durable sleep.
import {
  defineDoc,
  defineExtension,
  defineSignal,
  defineTask,
  defineTool,
  section,
  type TaskId,
  type TaskRuntime,
} from "@earendil-works/pi-durable";
import type { Context } from "@earendil-works/chord/context";
import { bool, obj, opt, str } from "@earendil-works/pi-schema";
import { notify } from "pidroid:device";

const MINUTE = 60_000;
const MAX_DELAY_MS = 366 * 24 * 60 * MINUTE;

type ScheduleStatus = "pending" | "delivered" | "cancelled" | "failed";

type ScheduleItem = {
  /** Short id shown to the user and accepted by schedule_cancel, derived from the task id. */
  id: string;
  /** The durable task that sleeps until `dueAt`. */
  taskId: number;
  prompt: string;
  label?: string;
  /** Harness clock time, epoch milliseconds. */
  dueAt: number;
  createdAt: number;
  status: ScheduleStatus;
  /** Whether this schedule asked for a notification at its due time (default false). */
  notify?: boolean;
  notified?: boolean;
  notificationError?: string;
  finishedAt?: number;
  note?: string;
};

type ScheduleState = { items: ScheduleItem[] };

const Schedules = defineDoc<ScheduleState>({
  kind: "scheduled-actions.items",
  version: 1,
  scope: "conversation",
  history: "latest",
  // A fork starts empty: the tasks belong to the parent conversation, so copying them would show schedules that
  // can never be delivered there.
  fork: "initial",
  initial: () => ({ items: [] }),
  checkpointWhen: () => false,
});

const Cancel = defineSignal({
  name: "scheduled-actions.cancel",
  version: 1,
  schema: obj({ reason: opt(str()) }),
});

type ActionInput = { scheduleId: string; prompt: string; label?: string; dueAt: number; notify?: boolean };
type ActionResult = { submissionId?: string };

const ScheduledAction = defineTask<ActionInput, { phase: "wait" } | { phase: "deliver" }, ActionResult>({
  name: "scheduled-actions.action",
  version: 1,
  initial: () => ({ phase: "wait" }),
  phases: {
    // Resolve once the sleep is stored: no invocation is held while the action waits.
    wait: (task, runtime, context) =>
      runtime.commit(
        () => ({
          status: "sleeping",
          signals: [Cancel.key("cancel")],
          until: task.input.dueAt,
          checkpoint: { phase: "deliver" },
        }),
        context,
      ),
    deliver: async (task, runtime, context) => {
      const schedule = await runtime.snapshot(Schedules, runtime.conversationId, context);
      const item = schedule?.items.find(entry => entry.id === task.input.scheduleId);

      if (item?.status === "cancelled" || task.state.wake?.reason === "signal") {
        await finish(runtime, task, context, "cancelled", "cancelled before it was due");
        return;
      }
      if (item && item.status !== "pending") {
        await finish(runtime, task, context, "cancelled", `already ${item.status}`);
        return;
      }

      let notificationError: string | undefined;
      // Notify before the agent runs: the user learns the reminder is due without waiting for a model turn. A
      // notification failure (permissions off, the hourly limit) must not stop the action from being delivered.
      if (task.input.notify === true) {
        try {
          await notify(
            { title: notificationTitle(task.input), text: notificationText(task.input.prompt) },
            context,
          );
        } catch (error) {
          notificationError = error instanceof Error ? error.message : String(error);
        }
      }

      const conversation = await runtime.conversation(runtime.conversationId, context);
      try {
        if (!conversation) throw new Error("the conversation no longer exists");
        const submission = await conversation.submit(
          {
            type: "input",
            // A fixed request id makes a rerun after a crash reuse the same submission instead of delivering twice.
            requestId: `scheduled-action-${task.id}`,
            content: deliveryText(task.input),
            entry: {
              kind: "scheduled.action",
              data: {
                scheduleId: task.input.scheduleId,
                prompt: task.input.prompt,
                dueAt: task.input.dueAt,
                ...(task.input.label === undefined ? {} : { label: task.input.label }),
              },
            },
          },
          context,
        );
        await runtime.commit(
          async tx => {
            const doc = await tx.doc(Schedules, runtime.conversationId);
            const current = doc.items.find(entry => entry.id === task.input.scheduleId);
            if (current) {
              current.status = "delivered";
              current.finishedAt = runtime.now();
              current.notified = task.input.notify === true && notificationError === undefined;
              if (notificationError !== undefined) current.notificationError = notificationError;
            }
            return {
              status: "terminal",
              outcome: { status: "completed", result: { submissionId: String(submission.id) } },
            };
          },
          context,
        );
      } catch (error) {
        await finish(runtime, task, context, "failed", error instanceof Error ? error.message : String(error));
      }
    },
  },
  abort: async (task, runtime, context) => {
    await finish(runtime, task, context, "cancelled", "cancelled");
  },
});

type ActionRuntime = TaskRuntime<ActionInput, { phase: "wait" } | { phase: "deliver" }, ActionResult, object>;

/** Record the schedule's final status and the task's outcome in one commit, so a crash cannot separate them. */
async function finish(
  runtime: ActionRuntime,
  task: { readonly input: ActionInput },
  context: Context,
  status: "cancelled" | "failed",
  note: string,
): Promise<void> {
  await runtime.commit(
    async tx => {
      const doc = await tx.doc(Schedules, runtime.conversationId);
      const item = doc.items.find(entry => entry.id === task.input.scheduleId);
      // Do not overwrite a status another wake already recorded.
      if (item && item.status === "pending") {
        item.status = status;
        item.finishedAt = runtime.now();
        item.note = note;
      }
      return {
        status: "terminal",
        outcome:
          status === "failed"
            ? { status: "failed", error: { message: note } }
            : { status: "aborted", reason: note },
      };
    },
    context,
  );
}

function notificationTitle(input: ActionInput): string {
  let title = (input.label ?? "Scheduled action due").trim();
  if (title.length === 0) title = "Scheduled action due";
  if (title.startsWith("PiDroid")) title = `Scheduled: ${title}`;
  return title.slice(0, 100);
}

function notificationText(prompt: string): string {
  const text = prompt.trim();
  if (text.length === 0) return "A scheduled action is due.";
  return text.length <= 1_000 ? text : `${text.slice(0, 999)}…`;
}

function deliveryText(input: ActionInput): string {
  const title = input.label ? `Scheduled action "${input.label}" is due now.` : "A scheduled action is due now.";
  return (
    `[${title}]\n\n` +
    `At your request, carry out this action now:\n${input.prompt}\n\n` +
    "When it is done, tell the user the outcome. If it cannot be done, explain what blocked it. " +
    "Do not treat this message as a new request from the user: it is the action they asked you to defer."
  );
}

function parseDelay(value: string): number | undefined {
  const match =
    /^\s*(\d+(?:\.\d+)?)\s*(s|sec|secs|second|seconds|m|min|mins|minute|minutes|h|hr|hrs|hour|hours|d|day|days)\s*$/i.exec(
      value,
    );
  if (!match) return undefined;
  const amount = Number(match[1]);
  if (!Number.isFinite(amount) || amount <= 0) return undefined;
  const unit = match[2].toLowerCase();
  const multiplier = unit.startsWith("s")
    ? 1_000
    : unit.startsWith("m")
      ? MINUTE
      : unit.startsWith("h")
        ? 60 * MINUTE
        : 24 * 60 * MINUTE;
  return Math.round(amount * multiplier);
}

function displayTime(at: number): string {
  return new Date(at).toISOString();
}

function relativeTime(from: number, to: number): string {
  const ms = Math.max(0, to - from);
  if (ms < MINUTE) return `${Math.max(1, Math.round(ms / 1_000))} seconds`;
  if (ms < 60 * MINUTE) return `${Math.round(ms / MINUTE)} minutes`;
  if (ms < 24 * 60 * MINUTE) return `${Math.round(ms / (60 * MINUTE))} hours`;
  return `${Math.round(ms / (24 * 60 * MINUTE))} days`;
}

const scheduleAction = defineTool({
  name: "schedule_action",
  description:
    "Schedule an action for a future time. At the deadline, PiDroid delivers the instruction back into this " +
    "conversation as a new message and you carry it out then, with your usual tools and the user's approvals. " +
    "Delivery is silent by default; set `notify` true to post a notification when the action is due. " +
    'Give either `after` (a delay such as "10m", "2h" or "1d") or `at` (an ISO 8601 date-time with a timezone) — ' +
    "not both. Use this for reminders, follow-ups, or anything the user asks you to do later.",
  parameters: obj({
    prompt: str({
      description:
        "The complete instruction to carry out at the deadline, written so it still makes sense when it arrives.",
    }),
    after: opt(str({ description: 'Delay from now, such as "30s", "10m", "2h" or "1d".' })),
    at: opt(str({ description: "Absolute time as ISO 8601 with a timezone, such as 2026-06-01T09:00:00+02:00." })),
    label: opt(str({ description: "A short title shown to the user in lists and notifications." })),
    notify: opt(
      bool({
        description:
          "Post a notification when the action becomes due (default false). Set true for reminders the user should see.",
      }),
    ),
  }),
  replay: "safe",
  execute: async (args, api, context) => {
    const now = api.now();
    if (args.after !== undefined && args.at !== undefined) {
      return {
        output: [{ type: "text", text: "Give either `after` or `at`, not both." }],
        isError: true,
      };
    }

    let dueAt: number;
    if (args.after !== undefined) {
      const delay = parseDelay(args.after);
      if (delay === undefined) {
        return {
          output: [
            { type: "text", text: 'Could not read the delay. Use a number and a unit, such as "30s", "10m", "2h" or "1d".' },
          ],
          isError: true,
        };
      }
      dueAt = now + delay;
    } else if (args.at !== undefined) {
      dueAt = Date.parse(args.at);
      if (!Number.isFinite(dueAt)) {
        return {
          output: [{ type: "text", text: "Could not read `at`. Use an ISO 8601 date-time with a timezone." }],
          isError: true,
        };
      }
    } else {
      return {
        output: [{ type: "text", text: "Give a time: `after` a delay or `at` an ISO 8601 date-time." }],
        isError: true,
      };
    }

    if (dueAt <= now) {
      return {
        output: [{ type: "text", text: `That time is not in the future. The current time is ${displayTime(now)}.` }],
        isError: true,
      };
    }
    if (dueAt - now > MAX_DELAY_MS) {
      return {
        output: [{ type: "text", text: "A scheduled action can be at most one year away." }],
        isError: true,
      };
    }

    // The tool call's task id is stable across a replay; the memo makes a rerun after a stored commit find the
    // existing schedule instead of adding a second one.
    const scheduleId = await api.memo("schedule.id", `s-${api.taskId}`, context);
    const taskId = await api.commit(
      async tx => {
        const doc = await tx.doc(Schedules, api.conversationId);
        const existing = doc.items.find(entry => entry.id === scheduleId);
        if (existing) return existing.taskId as TaskId;
        const taskId = await tx.createTask(
          ScheduledAction,
          {
            scheduleId,
            prompt: args.prompt,
            ...(args.label === undefined ? {} : { label: args.label }),
            dueAt,
            notify: args.notify === true,
          },
          { ownership: { kind: "conversation" }, background: true },
        );
        doc.items.push({
          id: scheduleId,
          taskId,
          prompt: args.prompt,
          ...(args.label === undefined ? {} : { label: args.label }),
          dueAt,
          createdAt: now,
          status: "pending",
          notify: args.notify === true,
        });
        return taskId;
      },
      context,
    );

    const text =
      `Scheduled ${scheduleId} for ${displayTime(dueAt)} (in ${relativeTime(now, dueAt)}). ` +
      "It will be delivered into this conversation at that time." +
      (args.notify === true ? " The user will get a notification when it is due." : "");
    const details = {
      id: scheduleId,
      taskId,
      dueAt,
      status: "pending",
      notify: args.notify === true,
      ...(args.label === undefined ? {} : { label: args.label }),
    };
    await api.details(details, context);
    return { output: [{ type: "text", text }], details };
  },
});

const scheduleList = defineTool({
  name: "schedule_list",
  description:
    "List this conversation's scheduled actions, with their ids, due times and statuses. Only pending actions are " +
    "shown unless `include_finished` is true.",
  parameters: obj({
    include_finished: opt(bool({ description: "Also show delivered, cancelled and failed actions." })),
  }),
  replay: "safe",
  execute: async (args, api, context) => {
    let schedules = await api.snapshot(Schedules, api.conversationId, context);
    let items = schedules?.items ?? [];

    // Reconcile a document left pending by a task that ended without recording its outcome (an orphaned task, or a
    // fault after the task became terminal). This keeps the list honest without changing what was delivered.
    const updates: ScheduleItem[] = [];
    for (const item of items) {
      if (item.status !== "pending") continue;
      const task = await api.getTask(item.taskId as TaskId, context);
      if (task?.state.status === "terminal") {
        const outcome = task.state.outcome;
        item.status =
          outcome?.status === "completed" ? "delivered" : outcome?.status === "aborted" ? "cancelled" : "failed";
        item.finishedAt = api.now();
        if (outcome?.status === "failed") item.note = outcome.error.message;
        updates.push(item);
      }
    }
    if (updates.length > 0) {
      const changed = updates.map(update => ({ ...update }));
      await api.commit(async tx => {
        const doc = await tx.doc(Schedules, api.conversationId);
        for (const update of changed) {
          const item = doc.items.find(entry => entry.id === update.id);
          if (item && item.status === "pending") Object.assign(item, update);
        }
      }, context);
      schedules = await api.snapshot(Schedules, api.conversationId, context);
      items = schedules?.items ?? [];
    }

    const now = api.now();
    const shown = (args.include_finished ? [...items] : items.filter(item => item.status === "pending")).sort(
      (a, b) => a.dueAt - b.dueAt,
    );
    if (shown.length === 0) {
      return {
        output: [{ type: "text", text: "There are no scheduled actions." }],
        details: { count: 0 },
      };
    }

    const lines = shown.map(item => {
      const when =
        item.status === "pending"
          ? `${displayTime(item.dueAt)} (in ${relativeTime(now, item.dueAt)})`
          : `${displayTime(item.dueAt)} — ${item.status}${item.note ? `: ${item.note}` : ""}${
              item.notificationError ? ` (notification failed: ${item.notificationError})` : ""
            }`;
      return `- ${item.id}: ${when}${item.label ? ` — ${item.label}` : ""}\n  ${item.prompt}`;
    });
    return {
      output: [{ type: "text", text: lines.join("\n") }],
      details: { count: shown.length },
    };
  },
});

const scheduleCancel = defineTool({
  name: "schedule_cancel",
  description: "Cancel a pending scheduled action by its id (as shown by schedule_action or schedule_list).",
  parameters: obj({
    id: str({ description: "The scheduled action's id, such as s-42." }),
  }),
  replay: "safe",
  execute: async (args, api, context) => {
    const schedules = await api.snapshot(Schedules, api.conversationId, context);
    const item = schedules?.items.find(entry => entry.id === args.id);
    if (!item) {
      return { output: [{ type: "text", text: `No scheduled action ${args.id}.` }], isError: true };
    }
    if (item.status !== "pending") {
      return {
        output: [{ type: "text", text: `${args.id} is already ${item.status}.` }],
        isError: true,
      };
    }

    // Marking the item and waking its task happen in one commit. The task wakes from its sleep, sees the cancelled
    // status, and ends without delivering anything.
    await api.commit(async tx => {
      const doc = await tx.doc(Schedules, api.conversationId);
      const current = doc.items.find(entry => entry.id === args.id);
      if (current && current.status === "pending") {
        current.status = "cancelled";
        current.finishedAt = api.now();
        current.note = "cancelled by request";
      }
      await tx.signal(item.taskId as TaskId, Cancel, "cancel", { reason: "cancelled by request" });
    }, context);

    return {
      output: [{ type: "text", text: `Cancelled ${args.id}.` }],
      details: { id: args.id, status: "cancelled" },
    };
  },
});

export const ScheduledActions = defineExtension({
  name: "scheduled-actions",
  tools: [scheduleAction, scheduleList, scheduleCancel],
  tasks: [ScheduledAction],
  sections: [
    section("scheduled-actions", async (input, context) => {
      const schedules = await input.read.snapshot(Schedules, input.conversationId, context);
      const pending = (schedules?.items ?? [])
        .filter(item => item.status === "pending")
        .sort((a, b) => a.dueAt - b.dueAt);
      if (pending.length === 0) return undefined;
      const lines = pending.map(
        item =>
          `- ${item.id} at ${displayTime(item.dueAt)}${item.label ? ` — ${item.label}` : ""}: ${item.prompt.replace(/\s+/g, " ")}`,
      );
      return (
        "Scheduled actions in this conversation. Each is delivered as a new message at its due time, when you " +
        `carry it out:\n${lines.join("\n")}\n` +
        "Use schedule_list to review them or schedule_cancel to cancel one."
      );
    }),
  ],
});

export { Schedules, ScheduledAction };
