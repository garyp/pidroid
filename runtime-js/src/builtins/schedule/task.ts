// The durable task behind one schedule: it sleeps until the due time (or a cancel signal) and ends. It holds no
// process while it sleeps, and it survives a restart because the extension registers its definition.
import { defineTask } from "@earendil-works/pi-durable";
import { Cancel, type ScheduleTaskInput } from "./doc.ts";

type Phase = { phase: "wait" } | { phase: "finish" };

export const SCHEDULE_TASK = "pidroid.schedule";

export const ScheduleTask = defineTask<ScheduleTaskInput, Phase, object>({
  name: SCHEDULE_TASK,
  version: 1,
  initial: () => ({ phase: "wait" }),
  phases: {
    wait: (task, runtime, context) =>
      runtime.commit(
        () => ({
          status: "sleeping",
          signals: [Cancel.key("cancel")],
          until: task.input.dueAt,
          checkpoint: { phase: "finish" },
        }),
        context,
      ),
    finish: (task, runtime, context) =>
      runtime.commit(
        () => ({
          status: "terminal",
          outcome:
            task.state.wake?.reason === "signal"
              ? { status: "aborted", reason: "cancelled" }
              : { status: "completed", result: {} },
        }),
        context,
      ),
  },
  abort: (_task, runtime, context) =>
    runtime.commit(() => ({ status: "terminal", outcome: { status: "aborted", reason: "cancelled" } }), context),
});
