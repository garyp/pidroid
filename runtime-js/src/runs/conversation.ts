// A run's calls into its conversation: `ctx.sendUserMessage` and the run's row in the chat.
//
// `ctx.sendUserMessage` admits the text to the run's conversation with request id `run-<taskId>-<index>`, `<index>`
// counting the pass's calls from 0, so a rerun's repeats carry the ids of the first pass's calls and Durable drops
// them (README "Busy Conversations": a duplicate `requestId` returns the existing submission).
//
// A run's row in the chat (spec §5.6 "Approvals in runs") is a transcript entry of kind `pidroid.ext-run` that the
// model does not see, with the run's task id, so the app attaches the run's approval cards to it. The write carries
// request id `run-<taskId>-row`, so a rerun's write is dropped too. When a run writes its row is the lifecycle's
// business (lifecycle.ts).
import type { SubmissionDraft } from "@earendil-works/pi-durable";
import type { Context } from "@earendil-works/chord/context";
import type { SendUserMessageOptions } from "../pidroid/ui.ts";
import { USER_INPUT_KIND } from "../builtins/attachments/index.ts";
import type { RunRequest } from "./request.ts";

/** The transcript entry kind of a run's row in the chat (the model does not see it). */
export const EXT_RUN_ENTRY_KIND = "pidroid.ext-run";

/** The data of a run's row entry: its task id and extension, and the command and its args, or the action's name. */
function rowData(taskId: string, r: RunRequest): Record<string, string> {
  return r.kind === "command"
    ? { taskId, ext: r.ext, command: r.command, args: r.args }
    : { taskId, ext: r.ext, action: r.action.name };
}

/** What one pass of a run uses of its conversation: Durable's handle, bound to the pass's invocation. */
export type Conversation = { submit(draft: SubmissionDraft, context: Context): Promise<unknown> };

/**
 * The conversation-facing calls of one pass of run `taskId`: `row()` writes the run's row (once per pass; Durable drops
 * a rerun's), and `send` is `ctx.sendUserMessage`. Each opens the conversation's handle on first use. `send` runs on
 * the handler's `context`; the row is written on the pass's `rowContext`, which the handler's end does not cancel, so
 * a row whose write started (the run asked) lands even when the handler returns at once after the answer. `written()`
 * is the row's write once started.
 */
export function conversationCalls(
  taskId: string,
  request: RunRequest,
  open: () => Promise<Conversation | undefined>,
  context: Context,
  rowContext: Context,
) {
  let handle: Promise<Conversation> | undefined;
  const conversation = () =>
    (handle ??= open().then(c => {
      if (c === undefined) throw new Error("NotFound: the run's conversation is gone");
      return c;
    }));
  let rowWritten: Promise<void> | undefined;
  const row = (): Promise<void> =>
    (rowWritten ??= conversation()
      .then(c =>
        c.submit(
          { type: "write", requestId: `run-${taskId}-row`, entry: { kind: EXT_RUN_ENTRY_KIND, data: rowData(taskId, request) } },
          rowContext,
        ),
      )
      .then(
        () => {},
        e => console.warn(`pidroid: run ${taskId}'s row was not written: ${e instanceof Error ? e.message : String(e)}`),
      ));
  let sent = 0;
  const send = async (text: string, opts?: SendUserMessageOptions): Promise<void> => {
    if (typeof text !== "string") throw new Error("invalid: sendUserMessage takes a string");
    const deliverAs = opts?.deliverAs ?? "followUp";
    if (deliverAs !== "followUp" && deliverAs !== "steer") throw new Error("invalid: deliverAs is steer or followUp");
    const requestId = `run-${taskId}-${sent}`;
    sent += 1;
    const c = await conversation();
    if (opts?.triggerTurn === false) {
      // A write the model sees and that starts nothing: placed at the next boundary, or at once while idle.
      const message = { role: "user" as const, content: text, timestamp: Date.now() };
      await c.submit(
        { type: "write", requestId, entry: { kind: USER_INPUT_KIND, data: { attachments: [] }, model: [message] } },
        context,
      );
      return;
    }
    await c.submit({ type: "input", content: text, requestId, whenBusy: deliverAs }, context);
  };
  return { row, send, written: () => rowWritten };
}
