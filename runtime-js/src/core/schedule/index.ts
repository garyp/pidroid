// The `schedule` core module: one-shot schedules that post a reminder, run the agent, or both, at a later time.
//
// Each schedule is a durable `pidroid.schedule` task owned by the conversation, plus an item in the conversation's
// `schedule.items` document. The task sleeps until the due time without holding a process. Creating a schedule needs
// the user's approval (`write /schedules/<conversationId>`). The phone's time zone and the conversion of local times
// are Rust's (`time_*` host calls).
import { defineExtension, section } from "@earendil-works/pi-durable";
import { declareCapabilities, scheduleRequest } from "../../approvals.ts";
import { hostCall } from "../../host.ts";
import { Schedules } from "./doc.ts";
import { ScheduleTask } from "./task.ts";
import { localText } from "./time.ts";
import { scheduleCancel, scheduleCreate, scheduleList, shapeProblem, whenText } from "./tools.ts";

declareCapabilities("schedule_create", (args, _cwd, conversationId) => {
  const when = whenText(args);
  if (when === undefined || shapeProblem(args) !== undefined) return [];
  const { label, message, prompt, start, report, zone, at } = args;
  return [
    scheduleRequest(
      {
        label: String(label),
        when,
        ...(typeof message === "string" ? { message } : {}),
        ...(typeof prompt === "string" ? { prompt } : {}),
        ...(start === "due" || start === "on_open" ? { start } : {}),
        ...(typeof report === "boolean" ? { report } : {}),
        ...(typeof zone === "string" ? { zone } : {}),
        ...(typeof at === "string" ? { at } : {}),
      },
      conversationId,
    ),
  ];
});

export const Schedule = defineExtension({
  name: "schedule",
  namespace: { name: "schedule", description: "Schedule reminders and agent runs for later" },
  tools: [scheduleCreate, scheduleList, scheduleCancel],
  tasks: [ScheduleTask],
  sections: [
    // The text changes once a day at most (the zone, the date, and absolute local times), so the prompt cache holds.
    section("schedule", async (input, context) => {
      const today = await hostCall<{ date: string; weekday: string; zone: string }>("time_now", {});
      const items = ((await input.read.snapshot(Schedules, input.conversationId, context))?.items ?? [])
        .filter(item => item.status === "pending" || item.status === "waiting")
        .sort((a, b) => a.dueAt - b.dueAt);
      const lines = [`The phone's time zone is ${today.zone}. Today is ${today.weekday}, ${today.date}.`];
      if (items.length > 0) {
        lines.push("Schedules in this conversation:");
        for (const item of items) lines.push(`- ${item.id} "${item.label}" due ${await localText(item.dueAt)}`);
        lines.push("Use schedule_list to review them or schedule_cancel to cancel one.");
      }
      return lines.join("\n");
    }),
  ],
});
