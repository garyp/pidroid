// The `schedule` built-in's conversation document, its cancel signal and the input of its durable task.
import { defineDoc, defineSignal } from "@earendil-works/pi-durable";
import { obj, opt, str } from "@earendil-works/pi-schema";

/**
 * One schedule. `waiting`: the user was notified and the prompt waits for their tap. `running`: the prompt was
 * delivered and the task waits for the agent's report.
 */
export type ScheduleItem = {
  /**
   * `s-<n>`, n being the id of the `schedule_create` call's task: it is the same on every rerun of that call, so a
   * rerun finds the item instead of adding a second. Shown to the model and accepted by schedule_cancel.
   */
  id: string;
  /** The durable task that sleeps until `dueAt`. */
  taskId: number;
  label: string;
  message?: string;
  prompt?: string;
  start: "due" | "on_open";
  report: boolean;
  /** Harness clock time, epoch milliseconds. */
  dueAt: number;
  createdAt: number;
  status: "pending" | "waiting" | "running" | "done" | "cancelled" | "failed";
  finishedAt?: number;
  note?: string;
};

export type ScheduleState = { items: ScheduleItem[] };

export const Schedules = defineDoc<ScheduleState>({
  kind: "schedule.items",
  version: 1,
  scope: "conversation",
  history: "latest",
  // A fork starts empty: its tasks belong to the parent conversation, so copying the items would list schedules
  // that can never be delivered in the fork.
  fork: "initial",
  initial: () => ({ items: [] }),
  checkpointWhen: () => false,
});

export const Cancel = defineSignal({
  name: "schedule.cancel",
  version: 1,
  schema: obj({ reason: opt(str()) }),
});

/** The input of a `pidroid.schedule` task. */
export type ScheduleTaskInput = {
  scheduleId: string;
  label: string;
  message?: string;
  prompt?: string;
  start: "due" | "on_open";
  report: boolean;
  dueAt: number;
};

/** How many finished items the document keeps. */
export const KEEP_FINISHED = 20;

/** Whether an item has reached a final status. */
export function isFinished(item: ScheduleItem): boolean {
  return item.status === "done" || item.status === "cancelled" || item.status === "failed";
}

/** `items` without the oldest finished ones: all unfinished items stay, and the 20 most recent finished ones. */
export function prune(items: readonly ScheduleItem[]): ScheduleItem[] {
  const finished = items
    .filter(isFinished)
    .sort((a, b) => (b.finishedAt ?? b.createdAt) - (a.finishedAt ?? a.createdAt))
    .slice(0, KEEP_FINISHED);
  const keep = new Set<ScheduleItem>(finished);
  return items.filter(item => !isFinished(item) || keep.has(item));
}
