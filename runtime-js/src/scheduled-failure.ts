// The notice for a scheduled run that could not run for want of a model provider: the model's provider has no auth, or
// the model is gone. Pi Durable's `onRunEnd` hook sees the run holding the delivered prompt end unanswered and tells
// Rust (`run_failed`, reason `no_provider`), which adds the Inbox's `RunFailed` card and answers with its title and
// text; those are posted as the notification. Rust adds one card per failed run, so a run gets one notification.
import type { Context } from "@earendil-works/chord/context";
import {
  AgentDoc,
  defineExtension,
  GenerationTask,
  hook,
  type ConversationId,
  type DocumentReader,
  type RunEnd,
  type RunEndApi,
} from "@earendil-works/pi-durable";
import { hostCall } from "./host.ts";
import { bind } from "./pidroid/device.ts";
import { SCHEDULED_INPUT_KIND } from "./ui-feed.ts";

/** The most of a run's first entries searched for its delivered prompt. */
const RUN_HEAD = 20;

/**
 * Whether an input left unanswered for `reason` was refused because its conversation's model has no usable provider.
 * `false` when the provider's auth can't be read (a failed OAuth refresh, a credential store error): it is set up.
 */
export async function lacksProvider(
  reason: string,
  conversationId: ConversationId,
  api: DocumentReader & Pick<RunEndApi, "models">,
  context: Context,
): Promise<boolean> {
  if (reason !== "model_error" && reason !== "no_model") return false;
  const ref = (await api.snapshot(AgentDoc, conversationId, context))?.model;
  const model = ref && api.models.getModel(ref.provider, ref.modelId);
  if (model === undefined) return true;
  try {
    return (await api.models.getAuth(model)) === undefined;
  } catch {
    return false;
  }
}

async function onRunEnd(end: RunEnd, api: RunEndApi, context: Context): Promise<void> {
  if (end.kind !== "unanswered" || end.first === undefined) return;
  const head = await api.entries({ minEntryId: end.first, maxEntryId: end.last, order: "ascending" }, RUN_HEAD, undefined, context);
  const input = head.items.find(entry => entry.kind === SCHEDULED_INPUT_KIND);
  const label = (input?.data as { label?: unknown } | undefined)?.label;
  if (typeof label !== "string" || !(await lacksProvider(end.reason, api.conversationId, api, context))) return;
  const conversationId = String(api.conversationId);
  const notice = await hostCall<{ title?: string; text?: string }>("run_failed", {
    conversationId,
    taskId: String(end.taskId),
    reason: "no_provider",
    label,
  });
  if (notice.title === undefined || notice.text === undefined) return;
  await bind("schedule").notify({ title: notice.title, text: notice.text, conversationId }, context);
}

export const ScheduledFailure = defineExtension({
  name: "scheduled-failure",
  hooks: [hook(GenerationTask, { onRunEnd })],
});
