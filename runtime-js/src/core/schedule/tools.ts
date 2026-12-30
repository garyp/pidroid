// The `schedule` built-in's tools: create, list and cancel one-shot schedules.
//
// Creating a schedule needs the user's approval (`write /schedules/<conversationId>`, asked unless the user allowed it for the conversation): the tool
// declares the request in index.ts, and the card shows the label, when, message, prompt, start and report.
import { defineTool, type ConversationId, type TaskId, type Tx } from "@earendil-works/pi-durable";
import type { JsonObject, JsonValue } from "@earendil-works/pi-ai";
import type { Context } from "@earendil-works/chord/context";
import { arr, bool, obj, oneOf, opt, str, type Static } from "@earendil-works/pi-schema";
import { Cancel, isFinished, prune, Schedules, type ScheduleItem } from "./doc.ts";
import { AT_NOTICE, LOCAL, localText, MAX_ZONE, relative, resolveWhen, ZONE } from "./time.ts";
import { SCHEDULE_TASK, ScheduleTask } from "./task.ts";

/** At most this many unfinished schedules across the app. */
export const MAX_LIVE = 20;
/** The statuses of a task that is not terminal. */
const LIVE_STATUSES = ["pending", "running", "waiting", "sleeping", "completing"] as const;

const MAX_WHEN = 64;
const MAX_LABEL = 100;
const MAX_MESSAGE = 1_000;
const MAX_PROMPT = 4_000;

const chars = (s: string) => Array.from(s).length;

/**
 * The card's `when`: a local `at` followed by its `zone`, or by "(your local time)" without one; or `in <after>`.
 * `undefined` unless exactly one of `at` and `after` is given.
 */
export function whenText(args: JsonObject): string | undefined {
  const { at, after, zone } = args;
  if (typeof at === "string" && after === undefined) {
    if (!LOCAL.test(at)) return at;
    return `${at.replace("T", " ")} ${typeof zone === "string" ? zone : "(your local time)"}`;
  }
  if (typeof after === "string" && at === undefined) return `in ${after.trim()}`;
  return undefined;
}

const ZONE_NOTICE = "`zone` is an IANA time zone name such as America/New_York.";

const LABEL_NOTICE =
  '`label` is the notification title: no line breaks, control or invisible formatting characters (such as the joiner in combined emoji), and it can\'t start with "PiDroid".';

/** Whether `label` would be refused as a notification title: it starts with "PiDroid", or has a control, format or line/paragraph separator character. */
const labelProblem = (label: string) => /^pidroid/i.test(label.trim()) || /[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]/u.test(label);

/** What is wrong with the shape of `args` (lengths and which fields go together), as a sentence; `undefined` when nothing. */
export function shapeProblem(args: JsonObject): string | undefined {
  const { label, message, prompt, start, report } = args;
  if (typeof label !== "string" || chars(label.trim()) < 1 || chars(label) > MAX_LABEL) {
    return `\`label\` must be 1 to ${MAX_LABEL} characters.`;
  }
  if (labelProblem(label)) return LABEL_NOTICE;
  const when = whenText(args);
  if (when === undefined) return "Give exactly one of `at` and `after`.";
  // The limit is on what the agent wrote, not on the card's wording around an `at`.
  if (chars(typeof args.at === "string" ? args.at : when) > MAX_WHEN) {
    return `\`at\` or \`after\` is too long (at most ${MAX_WHEN} characters).`;
  }
  if (typeof args.at === "string" && !LOCAL.test(args.at)) return AT_NOTICE;
  if (args.zone !== undefined) {
    if (args.at === undefined) return "`zone` goes with `at`, not `after`.";
    if (typeof args.zone !== "string" || chars(args.zone) > MAX_ZONE || !ZONE.test(args.zone)) return ZONE_NOTICE;
  }
  if (message !== undefined && (typeof message !== "string" || chars(message) < 1 || chars(message) > MAX_MESSAGE)) {
    return `\`message\` must be 1 to ${MAX_MESSAGE} characters.`;
  }
  if (prompt !== undefined && (typeof prompt !== "string" || chars(prompt) < 1 || chars(prompt) > MAX_PROMPT)) {
    return `\`prompt\` must be 1 to ${MAX_PROMPT} characters.`;
  }
  if (message === undefined && prompt === undefined) {
    return "Give a `message` (shown to the user), a `prompt` (for you to carry out), or both.";
  }
  if (start !== undefined && start !== "due" && start !== "on_open") return '`start` must be "due" or "on_open".';
  if (start === "on_open" && (message === undefined || prompt === undefined)) {
    return '`start: "on_open"` needs both a `message` (the notification the user taps) and a `prompt` (delivered then).';
  }
  if (report !== undefined && typeof report !== "boolean") return "`report` must be true or false.";
  if (report === true && prompt === undefined) return "`report` needs a `prompt`: there is no reply to report otherwise.";
  return undefined;
}

const text = (t: string, isError = false) => ({ output: [{ type: "text" as const, text: t }], ...(isError ? { isError } : {}) });

const reportClause = (item: Pick<ScheduleItem, "report">) =>
  item.report ? " When you finish, the start of your reply is shown to the user in a notification." : "";

/** What happens at the due time, in a sentence for the model. */
function whatHappens(item: Pick<ScheduleItem, "message" | "prompt" | "start" | "report">): string {
  if (item.prompt === undefined) return "At that time the user gets a notification and a note in this conversation; you do not run.";
  if (item.start === "on_open") {
    return `At that time the user gets a notification; when they open it, the prompt is delivered to you.${reportClause(item)}`;
  }
  const notified = item.message === undefined ? "" : "The user gets a notification, and ";
  return `${notified}${notified ? "t" : "T"}he prompt is delivered to you at that time.${reportClause(item)}`;
}

/** The unfinished schedule tasks across the app. */
async function liveCount(tx: Tx): Promise<number> {
  let count = 0;
  for (const status of LIVE_STATUSES) {
    count += (await tx.scanTasks({ kind: SCHEDULE_TASK, status }, MAX_LIVE + 1)).items.length;
  }
  return count;
}

export const scheduleCreate = defineTool({
  name: "schedule_create",
  description:
    "Schedule something for a later time, once: a reminder, an agent run, or both. The user approves a schedule on " +
    "a card showing the label, time, message and prompt (an approval may cover later ones in this conversation: " +
    "reminders and agent runs, which have a `prompt`, are approved separately). Pick the use case:\n" +
    "- Reminder: give only `message`. The user gets a notification and a note in this conversation; you do not run.\n" +
    "- Remind, then act when they are ready: give `message` and `prompt` with `start: \"on_open\"`. The prompt is " +
    "delivered to you when the user taps the notification (at once if it can't be shown; dropped after 7 days).\n" +
    "- Do something at the time and tell them: give `prompt` with `report: true`. You run then, and the first " +
    "paragraph of your reply (up to 300 characters) is shown in a notification.\n" +
    "- Silent follow-up: give only `prompt`. You run then, with no notification.\n" +
    "`message` is shown to the user, so write it for them. `prompt` is for you later, so make it self-contained; it is " +
    "never shown as notification text. Give exactly one of `at` and `after`. `at` is a local " +
    "date and time in the phone's time zone, with no Z or offset; a time the user gives in another time zone goes in " +
    "`at` with that IANA `zone`. It must be due 1 minute to 366 days ahead. " +
    `At most ${MAX_LIVE} schedules can be waiting at once.`,
  parameters: obj({
    label: str({ description: "The notification's title, 1 to 100 characters." }),
    at: opt(str({ description: "Due time: local YYYY-MM-DDTHH:MM in the phone's time zone (or in `zone`), with no Z or offset." })),
    zone: opt(str({ description: "IANA time zone of `at`, such as America/New_York, when the user names a time in another zone. Leave it out for the phone's own time zone." })),
    after: opt(str({ description: 'Delay from now, such as "20m", "2h" or "1d".' })),
    message: opt(str({ description: "Shown to the user as the notification text and in this conversation, up to 1,000 characters. Write it for them." })),
    prompt: opt(str({ description: "Your instruction for later, up to 4,000 characters. Make it self-contained; the user does not see it as a notification." })),
    start: opt(oneOf(["due", "on_open"] as const, { description: 'When the prompt is delivered: "due" (default) or "on_open" (when the user taps the notification; needs message and prompt).' })),
    report: opt(bool({ description: "Notify the user with the first paragraph of your reply when you finish (default false; needs a prompt)." })),
  }),
  replay: "safe",
  execute: async (args, api, context) => {
    const now = api.now();
    // A rerun of this call finds the schedule it already made, whatever the clock says now.
    const scheduleId = `s-${api.taskId}`;
    const made = (await api.snapshot(Schedules, api.conversationId, context))?.items.find(entry => entry.id === scheduleId);
    if (made) return created(made, now, api, context, args);
    const problem = shapeProblem(args as JsonObject);
    if (problem !== undefined) return text(problem, true);
    const when = await resolveWhen({ at: args.at, after: args.after, zone: args.zone }, now);
    if ("error" in when) return text(when.error, true);
    const { dueAt } = when;
    const start = args.start ?? "due";
    const report = args.report === true;

    const result = await api.commit(async (tx): Promise<{ refused: true } | { item: ScheduleItem }> => {
      // Reads of other tasks come before the first write of the commit.
      const live = await liveCount(tx);
      const doc = await tx.doc(Schedules, api.conversationId);
      const existing = doc.items.find(entry => entry.id === scheduleId);
      if (existing) return { item: { ...existing } };
      if (live >= MAX_LIVE) return { refused: true };
      const taskId = await tx.createTask(
        ScheduleTask,
        {
          scheduleId,
          label: args.label,
          ...(args.message === undefined ? {} : { message: args.message }),
          ...(args.prompt === undefined ? {} : { prompt: args.prompt }),
          start,
          report,
          dueAt,
        },
        { ownership: { kind: "conversation" }, background: true },
      );
      const item: ScheduleItem = {
        id: scheduleId,
        taskId: Number(taskId),
        label: args.label,
        ...(args.message === undefined ? {} : { message: args.message }),
        ...(args.prompt === undefined ? {} : { prompt: args.prompt }),
        start,
        report,
        dueAt,
        createdAt: now,
        status: "pending",
      };
      doc.items = prune([...doc.items, item]);
      return { item };
    }, context);
    if ("refused" in result) return text(`You already have ${MAX_LIVE} scheduled actions. Cancel one first.`, true);
    return created(result.item, now, api, context, args);
  },
});

/**
 * The result of `schedule_create` for `item`: the due time in the phone's zone, and also in `args.zone` when the model
 * gave one.
 */
async function created(
  item: ScheduleItem,
  now: number,
  api: { details(value: JsonValue, context: Context): Promise<void> },
  context: Context,
  args: { at?: string; zone?: string },
) {
  const given = args.zone !== undefined && args.at !== undefined ? ` (${args.at.replace("T", " ")} ${args.zone})` : "";
  const result =
    `Scheduled ${item.id} for ${await localText(item.dueAt)}${given} (in ${relative(now, item.dueAt)}). ` + whatHappens(item);
  const details = { id: item.id, taskId: item.taskId, dueAt: item.dueAt, status: item.status };
  await api.details(details, context);
  return { output: [{ type: "text" as const, text: result }], details };
}

/** The status a finished task gives its item, when the task itself did not record one. */
function statusOfOutcome(outcome: { status: string } | undefined): ScheduleItem["status"] {
  return outcome?.status === "completed" ? "done" : outcome?.status === "aborted" ? "cancelled" : "failed";
}

/** What a script gets from `schedule_list`. */
const listOutput = obj({
  schedules: arr(
    obj({
      id: str(),
      label: str(),
      status: oneOf(["pending", "waiting", "running", "done", "cancelled", "failed"]),
      due: str({ description: "ISO 8601." }),
      start: oneOf(["due", "on_open"]),
      report: bool(),
      message: opt(str()),
      prompt: opt(str({ description: "Absent for a plain reminder." })),
      note: opt(str({ description: "Why it ended as it did." })),
    }),
  ),
});

/** `item` as a script gets it, with what the text shows of it. */
function listed(item: ScheduleItem): Static<typeof listOutput>["schedules"][number] {
  const { id, label, status, dueAt, start, report, message, prompt, note } = item;
  return {
    id,
    label,
    status,
    due: new Date(dueAt).toISOString(),
    start,
    report,
    ...(message === undefined ? {} : { message }),
    ...(prompt === undefined ? {} : { prompt }),
    ...(isFinished(item) && note ? { note } : {}),
  };
}

export const scheduleList = defineTool({
  name: "schedule_list",
  description:
    "List this conversation's schedules with their ids, local due times and statuses. Unfinished ones are listed " +
    "unless `include_finished` is true, which also lists finished and cancelled ones. Only the 20 most recently " +
    "finished ones are kept.",
  parameters: obj({
    include_finished: opt(bool({ description: "Also list done, cancelled and failed schedules." })),
  }),
  structuredOutputSchema: listOutput,
  replay: "safe",
  execute: async (args, api, context) => {
    let items = (await api.snapshot(Schedules, api.conversationId, context))?.items ?? [];

    // An item still unfinished whose task ended without recording it (a fault after the task became terminal) takes
    // the task's outcome. The snapshot is the live cached document: the patches are new objects, applied in a commit.
    const patches = new Map<string, Partial<ScheduleItem>>();
    for (const item of items) {
      if (isFinished(item)) continue;
      const task = await api.getTask(item.taskId as TaskId, context);
      if (task?.state.status !== "terminal") continue;
      const outcome = task.state.outcome;
      patches.set(item.id, {
        status: statusOfOutcome(outcome),
        finishedAt: api.now(),
        ...(outcome?.status === "failed" ? { note: outcome.error.message } : {}),
      });
    }
    if (patches.size > 0) {
      await api.commit(async tx => {
        const doc = await tx.doc(Schedules, api.conversationId);
        doc.items = doc.items.map(entry => {
          const patch = patches.get(entry.id);
          return patch && !isFinished(entry) ? { ...entry, ...patch } : entry;
        });
      }, context);
      items = (await api.snapshot(Schedules, api.conversationId, context))?.items ?? [];
    }

    // The list is not capped here: with `include_finished`, its finished items are bounded only by `prune` (doc.ts),
    // which runs when a schedule is created.
    const shown = items.filter(item => args.include_finished === true || !isFinished(item)).sort((a, b) => a.dueAt - b.dueAt);
    const structuredOutput: Static<typeof listOutput> = { schedules: shown.map(listed) };
    if (shown.length === 0) {
      return { output: [{ type: "text", text: "There are no scheduled actions." }], structuredOutput, details: { count: 0 } };
    }
    const now = api.now();
    const lines: string[] = [];
    for (const item of shown) {
      const due = await localText(item.dueAt);
      const state = isFinished(item) ? `${item.status}${item.note ? `: ${item.note}` : ""}` : `${item.status}, in ${relative(now, item.dueAt)}`;
      const flags = [item.prompt === undefined ? "reminder" : item.start === "on_open" ? "runs when opened" : "runs when due", ...(item.report ? ["reports"] : [])];
      lines.push(`- ${item.id} "${item.label}" due ${due} (${state}; ${flags.join(", ")})`);
      if (item.message !== undefined) lines.push(`  message: ${item.message}`);
      if (item.prompt !== undefined) lines.push(`  prompt: ${item.prompt}`);
    }
    return { output: [{ type: "text", text: lines.join("\n") }], structuredOutput, details: { count: shown.length } };
  },
});

/**
 * Cancels `item` in one commit: marks it cancelled and wakes its task. A task sleeps on a `Cancel` key of its own for
 * each wait (a key a wait's deadline passed cannot be used again), so the wake goes to every `Cancel` key its sleep
 * lists. A task that is running, or whose sleep's deadline passed, gets no signal: it reads the item in each commit that
 * acts. `false` when the task
 * already ended (its item is not reconciled yet): nothing is cancelled.
 */
export async function cancelSchedule(tx: Tx, conversationId: ConversationId, item: ScheduleItem, now: number): Promise<boolean> {
  // Reads of the task and the signals come before the document's write.
  const task = await tx.task(item.taskId as TaskId);
  if (task === undefined || task.state.status === "terminal" || task.state.status === "completing") return false;
  // A sleep whose deadline passed has not woken yet: its keys are as good as expired, and the task's next phase reads
  // the item anyway.
  const waking = task.state.status === "sleeping" && task.state.until !== undefined && task.state.until <= now;
  const keys =
    task.state.status === "sleeping" && !waking ? (task.state.signals ?? []).filter(k => k.signal === Cancel.name) : [];
  for (const { key } of keys) {
    const result = await tx.signal(item.taskId as TaskId, Cancel, key, { reason: "cancelled by request" });
    if (result === "closed" || result === "not_found") return false;
  }
  const doc = await tx.doc(Schedules, conversationId);
  doc.items = doc.items.map(entry =>
    entry.id === item.id && !isFinished(entry)
      ? { ...entry, status: "cancelled" as const, finishedAt: now, note: "cancelled by request" }
      : entry,
  );
  return true;
}

export const scheduleCancel = defineTool({
  name: "schedule_cancel",
  description: "Cancel an unfinished schedule by its id (as shown by schedule_create or schedule_list).",
  parameters: obj({ id: str({ description: "The schedule's id, such as s-42." }) }),
  replay: "safe",
  execute: async (args, api, context) => {
    const item = (await api.snapshot(Schedules, api.conversationId, context))?.items.find(entry => entry.id === args.id);
    if (!item) return text(`No schedule ${args.id}.`, true);
    if (item.status === "cancelled" && item.note === "cancelled by request") return cancelled(args.id);
    if (isFinished(item)) return text(`${args.id} already finished.`, true);

    const delivered = await api.commit(tx => cancelSchedule(tx, api.conversationId, item, api.now()), context);
    if (!delivered) return text(`${args.id} already finished.`, true);
    return cancelled(args.id);
  },
});

const cancelled = (id: string) => ({
  output: [{ type: "text" as const, text: `Cancelled ${id}.` }],
  details: { id, status: "cancelled" },
});
