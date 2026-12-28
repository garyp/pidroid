// What the composer sent and Durable has not placed yet (docs/superpowers/specs/2026-12-27-send-while-replying-design.md).
//
// The message itself waits in Durable's inbox (`pi.inbox`): delivery, order and withdrawal are upstream's. The inbox
// holds the built message (skill block, expanded prompt, attachment lines), and a withdrawn one leaves it, so the
// draft as composed is kept here, written by the admission's own commit. A stored format first shipped in 2.5.0: a
// later change to it needs a migration.

import { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";
import { LiveDoc, defineDoc } from "@earendil-works/pi-durable";
import type { Conversation, Harness, InboxState, SubmissionId, Tx } from "@earendil-works/pi-durable";

/** How many sends may wait in one conversation. */
export const MAX_WAITING = 20;
/** UTF-8 bytes of the typed text a waiting send may hold. */
export const MAX_WAITING_TEXT = 256 * 1024;

/** A send as the composer held it: the typed text, attachment paths and what was chosen. Never file contents. */
export type ComposedSend = {
  text: string;
  attachments: string[];
  skill?: string;
  template?: string;
};

type Stored = ComposedSend & { id: string };

export const ComposerSendsDoc = defineDoc<{ items: Stored[] }>({
  kind: "pidroid.composer-sends",
  version: 1,
  scope: "conversation",
  history: "latest",
  fork: "initial",
  initial: () => ({ items: [] }),
  checkpointWhen: value => value.items.length === 0,
});

/**
 * `waiting`: a run works and the message is queued behind it. `notSent`: it is queued and no run works (the run
 * failed; Retry places it). `returned`: an abort or Take back withdrew it, so it goes back to the composer.
 */
export type SendState = "waiting" | "notSent" | "returned";
export type PendingSend = ComposedSend & { id: string; state: SendState };

type State = SendState | "placed";

async function stateOf(harness: Harness, id: string, busy: boolean): Promise<State> {
  const submission = await harness.submission(Number(id) as unknown as SubmissionId, BACKGROUND_CONTEXT);
  if (!submission) return "placed";
  const record = await submission.status(BACKGROUND_CONTEXT);
  if (record.status === "queued") return busy ? "waiting" : "notSent";
  // Settled without ever reaching the transcript: withdrawn.
  if (record.status === "unanswered" && record.entry === undefined) return "returned";
  return "placed";
}

async function stored(harness: Harness, conversation: Conversation): Promise<readonly Stored[]> {
  return (await harness.snapshot(ComposerSendsDoc, conversation.id, BACKGROUND_CONTEXT))?.items ?? [];
}

/** The ids of sends seen in the transcript, per harness: a placed send stays placed. */
const placedSends = new WeakMap<Harness, Set<string>>();

/**
 * The conversation's sends not yet in the transcript, in send order. `busy`: a run works (`pi.live.run`). `inbox`: the
 * watched view's `pi.inbox`, whose items are queued, so their submissions need no read.
 */
export async function pendingSends(
  harness: Harness,
  conversation: Conversation,
  busy: boolean,
  inbox?: unknown,
): Promise<PendingSend[]> {
  const queued = new Set(((inbox as InboxState | undefined)?.items ?? []).map(item => String(item.id)));
  let placed = placedSends.get(harness);
  if (!placed) placedSends.set(harness, (placed = new Set()));
  const out: PendingSend[] = [];
  for (const item of await stored(harness, conversation)) {
    if (placed.has(item.id)) continue;
    const state = queued.has(item.id) ? (busy ? "waiting" : "notSent") : await stateOf(harness, item.id, busy);
    if (state === "placed") placed.add(item.id);
    else out.push({ ...item, state });
  }
  return out;
}

/**
 * Checks a send before it is admitted and returns what `record` needs in the admission commit. A conversation that
 * takes it at once has no limit; one where it would wait refuses past `MAX_WAITING` sends or `MAX_WAITING_TEXT`.
 */
export async function prepareSend(
  harness: Harness,
  conversation: Conversation,
  send: ComposedSend,
): Promise<{ record(tx: Tx, id: SubmissionId): Promise<void> }> {
  const live = await harness.snapshot(LiveDoc, conversation.id, BACKGROUND_CONTEXT);
  const busy = live?.run !== undefined;
  const placed = new Set<string>();
  let queued = 0;
  for (const item of await stored(harness, conversation)) {
    const state = await stateOf(harness, item.id, busy);
    if (state === "placed") placed.add(item.id);
    else if (state !== "returned") queued++;
  }
  if (busy || queued > 0) {
    if (queued >= MAX_WAITING) throw new Error(`LimitExceeded: ${MAX_WAITING} messages are already waiting`);
    if (new TextEncoder().encode(send.text).length > MAX_WAITING_TEXT) {
      throw new Error("LimitExceeded: that message is too long to wait behind a reply");
    }
  }
  return {
    async record(tx, id) {
      const doc = await tx.doc(ComposerSendsDoc, conversation.id);
      for (let i = doc.items.length - 1; i >= 0; i--) if (placed.has(doc.items[i]!.id)) doc.items.splice(i, 1);
      // A repeated request id returns the submission already admitted.
      if (!doc.items.some(item => item.id === String(id))) doc.items.push({ ...send, id: String(id) });
    },
  };
}

/** Forgets sends the composer has taken back into its draft. */
export async function forgetSends(harness: Harness, conversation: Conversation, ids: readonly string[]): Promise<void> {
  const gone = new Set(ids);
  await harness.commit(async tx => {
    const doc = await tx.doc(ComposerSendsDoc, conversation.id);
    for (let i = doc.items.length - 1; i >= 0; i--) if (gone.has(doc.items[i]!.id)) doc.items.splice(i, 1);
  }, BACKGROUND_CONTEXT);
}

/** Take back: withdraws a waiting send. False when it has already been placed. */
export async function takeBackSend(harness: Harness, conversation: Conversation, id: string): Promise<boolean> {
  // Not in the document: the composer has taken it back already, if it was ever withdrawn.
  if (!(await stored(harness, conversation)).some(item => item.id === id)) {
    return (await stateOf(harness, id, false)) === "returned";
  }
  const submission = await harness.submission(Number(id) as unknown as SubmissionId, BACKGROUND_CONTEXT);
  if (!submission) return false;
  if ((await submission.abort(BACKGROUND_CONTEXT)) === "already_placed") return false;
  return (await stateOf(harness, id, false)) === "returned";
}
