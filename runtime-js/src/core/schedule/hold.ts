// Holding a scheduled run that is due while the phone is offline: how long, how often it looks again, and whether it
// needs a network at all.
import { AgentDoc, type ConversationId, type DocumentReader, type RunEndApi } from "@earendil-works/pi-durable";
import type { Context } from "@earendil-works/chord/context";
import { hostCall } from "../../host.ts";

/** How long after its due time a run is still held; past it the run is skipped. */
export const HOLD_WINDOW = 86_400_000;

const MINUTE = 60_000;
/** The pauses of the first hour or so, then `LONG_PAUSE` each time. */
const PAUSES = [1, 2, 5, 10, 15, 15, 15];
const LONG_PAUSE = 30;

/** The pause after the `held`th earlier look found no network. */
export function holdPause(held: number): number {
  return (PAUSES[held] ?? LONG_PAUSE) * MINUTE;
}

/** Whether `url` names this device, so requests to it need no network. */
function loopback(url: string): boolean {
  return /^https?:\/\/(localhost|127(\.\d{1,3}){3}|\[::1\])(:\d+)?([/?#]|$)/iu.test(url);
}

/**
 * Whether the conversation's run can start now: the phone has a network, or its model is served from the phone. `true`
 * when the host can't say.
 */
export async function reachable(
  api: DocumentReader & Pick<RunEndApi, "models">,
  conversationId: ConversationId,
  context: Context,
): Promise<boolean> {
  const ref = (await api.snapshot(AgentDoc, conversationId, context))?.model;
  const model = ref && api.models.getModel(ref.provider, ref.modelId);
  if (model !== undefined && loopback(model.baseUrl)) return true;
  try {
    return (await hostCall<{ online?: boolean }>("device_online", {})).online !== false;
  } catch {
    return true;
  }
}
