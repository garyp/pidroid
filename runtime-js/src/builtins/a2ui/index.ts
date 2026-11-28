// The `a2ui` built-in (plan 1d Task 5): `render_ui` shows agent UI, `update_surface_data` refreshes surfaces the user
// pinned to Home. It adds no prompt section: the `a2ui` skill (skill.ts), listed by the `docs` built-in's `skills`
// section, teaches the model the Express syntax when it wants to draw UI.
//
// `render_ui` validates once, with upstream's Express `parseResponse` (compile.ts `compileUi`, 1d-R17). A failure is an
// error result carrying upstream's message verbatim, so the model can repair the block: upstream's validation-retry
// loop (`a2ui/docs/site/src/content/docs/guides/agent-integration.mdx`, "Non-streaming generation and validation
// retry"). `validatePayload` stays for payloads with no parser (tool views at build time, Task 13).
//
// What a surface sends back (plan 1d Task 16) takes upstream's renderer→agent path: the Flutter renderer's
// `ActionMessage`/`ErrorMessage` (a2ui_core `MessageProcessor(outboundListener:, unifiedOutbound: true)`), checked here
// by `@a2ui/agent`'s `RendererToAgentMessageProcessor` (README "Agent functions"), becomes a user turn with upstream's
// content `{"a2ui":{"messages":[message]}}` (`a2ui/docs/site/src/content/docs/guides/agent-integration.mdx`, "Step 4"),
// framed as data in a `<ui_action>`/`<ui_error>` tag (F12; the a2ui skill says so). Rust has checked its size and shape.
import { RendererToAgentMessageProcessor } from "@a2ui/agent";
import type { ActionMessage, ErrorMessage } from "@a2ui/agent";
import { defineExtension, defineTool } from "@earendil-works/pi-durable";
import type { EntryRecord, ToolExecutionResult } from "@earendil-works/pi-durable";
import { obj, str, unknown } from "@earendil-works/pi-schema";
import { update } from "pidroid:surface";
import { MAX_UI_JSON, UI_ACTION_KIND, UI_ERROR_KIND, utf8Length } from "../../ui-feed.ts";
import { MAX_UI_INPUT, capErrorText, compileUi, runtimeCatalog } from "./compile.ts";

/** The largest serialized `render_ui` details: `MAX_UI_JSON` less room for the version stamp (F13). */
export const MAX_RENDER_DETAILS = MAX_UI_JSON - 256;

/** An error result with `text` for the model (details: only the stamp). */
function failure(text: string): ToolExecutionResult {
  return { output: [{ type: "text", text }], isError: true };
}

const renderUi = defineTool({
  name: "render_ui",
  description: "Show UI. Read the a2ui skill (/resources/skills/a2ui/SKILL.md) before the first call.",
  parameters: obj({
    ui: str({ description: "One A2UI Express block: <a2ui> … </a2ui>." }),
  }),
  replay: "safe",
  execute: async args => {
    const inputBytes = utf8Length(args.ui);
    if (inputBytes > MAX_UI_INPUT) return failure(`UI too large: ${inputBytes} bytes of input (at most ${MAX_UI_INPUT}).`);
    let compiled: ReturnType<typeof compileUi>;
    try {
      compiled = compileUi(args.ui);
    } catch (e) {
      // Upstream's message, verbatim up to the cap: it can quote the input (Review Focus 1).
      return failure(capErrorText(e instanceof Error ? e.message : String(e)));
    }
    const details = { messages: compiled.messages, surfaceIds: compiled.surfaceIds };
    const bytes = utf8Length(JSON.stringify(details));
    if (bytes > MAX_RENDER_DETAILS) return failure(`UI too large: ${bytes} bytes (at most ${MAX_RENDER_DETAILS}).`);
    return {
      output: [{ type: "text", text: `Shown: ${compiled.surfaceIds.join(", ")}.` }],
      details: details as unknown as ToolExecutionResult["details"],
    };
  },
});

const updateSurfaceData = defineTool({
  name: "update_surface_data",
  description:
    "Refresh the data of a surface the user pinned to Home: sets value at path (a JSON Pointer; \"/\" replaces the " +
    "whole data model) in every pinned surface made with this surfaceId. The components do not change.",
  parameters: obj({
    surfaceId: str({ description: "The surfaceId the surface was rendered with." }),
    path: str({ description: 'A JSON Pointer into the surface\'s data model, such as "/items/0/done".' }),
    value: unknown({ description: "The new JSON value at path." }),
  }),
  replay: "safe",
  execute: async (args, api, context) => {
    // Only the pins made from this conversation change: agents reuse ids like `main` (F12).
    const conversationId = String(api.conversationId);
    const { updated } = await update(args.surfaceId, args.path, args.value, { conversationId }, context);
    return { output: [{ type: "text", text: `Updated ${updated} pinned surface(s).` }] };
  },
});

/** Error turns in a row before the user's next turn (upstream `chat_session.dart` `maxErrorTurns`). */
export const MAX_ERROR_TURNS = 2;

/** The input a renderer message becomes: its content for the model and the entry the feed shows. */
export type UiTurn = {
  content: string;
  entry: { kind: typeof UI_ACTION_KIND; data: { surfaceKey: string; name: string; userMessage?: string } }
    | { kind: typeof UI_ERROR_KIND; data: { surfaceKey: string; code: string; renderId: string } };
};

/**
 * `message` as data in `<tag>`: upstream's turn JSON, with every `<` escaped (`\u003c`, the same JSON value) so text
 * the surface carries cannot close the tag.
 */
function framed(tag: string, message: ActionMessage | ErrorMessage): string {
  const json = JSON.stringify({ a2ui: { messages: [message] } }).replace(/</g, "\\u003c");
  return `<${tag}>${json}</${tag}>`;
}

let catalog: ReturnType<typeof runtimeCatalog>["transformedCatalog"] | undefined;

/**
 * The turn renderer message `message` from surface `surfaceKey` becomes, or `undefined` when there is none: a
 * message `RendererToAgentMessageProcessor` refuses (not v1.0, malformed) or answers itself (a `callAgentFunction`:
 * PiDroid declares no agent functions, so it is an error reply, which has no way back to the renderer), and a
 * `rendererFunctionResponse` (PiDroid calls no renderer functions). One processor per message, as upstream's README
 * allows ("build one per agent, or one per request"): it keeps no state.
 */
export async function uiTurn(surfaceKey: string, message: unknown, renderId = ""): Promise<UiTurn | undefined> {
  catalog ??= runtimeCatalog().transformedCatalog;
  let turn: UiTurn | undefined;
  const processor = new RendererToAgentMessageProcessor({
    catalogs: [catalog],
    onAction: m => {
      const userMessage = m.action.userMessage;
      turn = {
        content: framed("ui_action", m),
        entry: {
          kind: UI_ACTION_KIND,
          data: { surfaceKey, name: m.action.name, ...(userMessage ? { userMessage } : {}) },
        },
      };
    },
    onError: m => {
      turn = {
        content: framed("ui_error", m),
        entry: { kind: UI_ERROR_KIND, data: { surfaceKey, code: m.error.code, renderId } },
      };
    },
  });
  try {
    await processor.processMessage(message);
  } catch {
    return undefined;
  }
  return turn;
}

/** A user-side input of a conversation, as `errorTurnAllowed` reads it: its entry kind and data. */
export type UserSideInput = { kind: string; data?: unknown };

/**
 * Whether error turn `error` (from surface `surfaceKey` as render `renderId` drew it: the entry id of that `render_ui`
 * result, since call ids can repeat or be empty) may follow `inputs`: the conversation's newest user-side inputs, oldest
 * first, queued ones last. `latestRender` is the newest successful `render_ui` result that drew `surfaceKey` among the
 * entries read (`undefined`: none there).
 *
 * - Only the newest render reports: an error from an older render, or one older than the entries read, is stale.
 * - Each render reports once (upstream `chat_session.dart` `_reported`, cleared each turn: here, each redraw is a new
 *   result): a surface mounted again (the conversation reopened, the app restarted) does not report again, and the
 *   model's redraw, a new result, may.
 * - Not when the last `MAX_ERROR_TURNS` inputs are all error turns (upstream `maxErrorTurns`), so a surface that keeps
 *   failing cannot keep the model busy; the user's next turn or action resets it.
 */
export function errorTurnAllowed(
  inputs: readonly UserSideInput[],
  latestRender: string | undefined,
  error: { surfaceKey: string; renderId: string },
): boolean {
  if (latestRender === undefined || latestRender !== error.renderId) return false;
  const reported = inputs.some(it => {
    const d = it.data as { surfaceKey?: unknown; renderId?: unknown } | null | undefined;
    return it.kind === UI_ERROR_KIND && d?.surfaceKey === error.surfaceKey && d?.renderId === error.renderId;
  });
  if (reported) return false;
  const last = inputs.slice(-MAX_ERROR_TURNS);
  return last.length < MAX_ERROR_TURNS || last.some(it => it.kind !== UI_ERROR_KIND);
}

/**
 * The entry id (as a string, as Rust's `UiToolCall.result_id` gives it) of the newest successful `render_ui` result
 * among `entries` (newest first) whose `surfaceIds` include `surfaceKey`, or `undefined`.
 */
export function latestRenderOf(entries: readonly EntryRecord[], surfaceKey: string): string | undefined {
  for (const e of entries) {
    const m = e.model?.[0];
    if (e.kind !== "pi.tool-result" || m?.role !== "toolResult" || m.toolName !== "render_ui" || m.isError) continue;
    const ids = (m.details as { surfaceIds?: unknown } | undefined)?.surfaceIds;
    if (Array.isArray(ids) && ids.includes(surfaceKey)) return String(e.id);
  }
  return undefined;
}

export const A2ui = defineExtension({ name: "a2ui", tools: [renderUi, updateSurfaceData] });
