// Waiting for a conversation's model to be listed. Durable looks a run's model up synchronously and ends the run
// (`no_model`) when pi-ai does not list it, and a provider with a dynamic model list has none until it is restored or
// fetched. So whatever starts or resumes a run waits here first, for a bounded time.
import { AgentDoc } from "@earendil-works/pi-durable";
import type { ConversationId, Harness } from "@earendil-works/pi-durable";
import type { Context } from "@earendil-works/chord/context";
import type { ProviderSet } from "./providers.ts";

/** How long an action of the user waits for its model. */
export const USER_WAIT_MS = 5_000;
/** How long work nobody watches start waits: long enough for a phone that just woke to get its network back. */
export const BACKGROUND_WAIT_MS = 10_000;

let providers: ProviderSet | undefined;

/** The booted runtime's providers; undefined once it is closed. */
export function bindModelWait(set: ProviderSet | undefined): void {
  providers = set;
}

/**
 * Waits up to `timeoutMs` until pi-ai lists the model conversation `id` is configured with (`ProviderSet.waitForModel`).
 * Returns the model's id if it is still not listed, undefined when it is or the conversation has no model.
 */
export async function unlistedModel(
  read: Pick<Harness, "snapshot">,
  id: ConversationId,
  timeoutMs: number,
  context: Context,
): Promise<string | undefined> {
  const ref = (await read.snapshot(AgentDoc, id, context))?.model;
  if (ref === undefined || providers === undefined) return undefined;
  return (await providers.waitForModel(ref.provider, ref.modelId, timeoutMs, context.abortSignal)) ? undefined : ref.modelId;
}
