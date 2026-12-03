// The `a2ui` built-in (plan 1d Task 5): `render_ui` shows agent UI and updates it in place. It adds no prompt section:
// the `a2ui` skill (skill.ts), listed by the `docs` built-in's `skills` section, teaches the model the Express syntax
// when it wants to draw UI.
//
// `render_ui` validates once, with upstream's Express `parseResponse` (compile.ts `compileUi`, 1d-R17). A failure is an
// error result carrying upstream's message verbatim, so the model can repair the block: upstream's validation-retry
// loop (`a2ui/docs/site/src/content/docs/guides/agent-integration.mdx`, "Non-streaming generation and validation
// retry"). `validatePayload` stays for payloads with no parser (tool views at build time, Task 13).
//
// A conversation is a canvas (Task 4; `@a2ui/agent` 0.3.0 README "Chat and canvas", L42–60): each call parses against
// a `RendererState` rebuilt from the conversation's earlier renders (`setRenderHistory`), so a `surface("id")` scope
// with no `root =` updates a surface an earlier call created, wherever it is in the conversation. The chat folds those
// messages into the row that created the surface (Flutter `surfaceTracks`), and `pidroid:surface` `apply()` sends
// them to the copies the user pinned to Home from this conversation (Rust `SurfaceStore::apply_messages`). There is
// one update path: `update_surface_data` is gone (D2); extensions keep `update()`.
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
import type { Context } from "@earendil-works/chord/context";
import type { AgentToRendererMessage } from "@a2ui/agent";
import { obj, str } from "@earendil-works/pi-schema";
import { apply } from "pidroid:surface";
import { MAX_UI_JSON, UI_ACTION_KIND, UI_ERROR_KIND, utf8Length } from "../../ui-feed.ts";
import { MAX_UI_INPUT, capErrorText, compileUi, createRenderState, runtimeCatalog, surfaceIdOf } from "./compile.ts";

/** The largest serialized `render_ui` details: `MAX_UI_JSON` less room for the version stamp (F13). */
export const MAX_RENDER_DETAILS = MAX_UI_JSON - 256;

/** An error result with `text` for the model (details: only the stamp). */
function failure(text: string): ToolExecutionResult {
  return { output: [{ type: "text", text }], isError: true };
}

/**
 * How `render_ui` reads a conversation's earlier renders: each successful `render_ui` result's `details.messages`,
 * oldest first, within `RENDER_HISTORY_ENTRIES` and `RENDER_HISTORY_BYTES` (`renderHistoryOf`; the boot sets it,
 * harness-adapter `readRenderHistory`). Unset (tests that bundle this module alone), a call sees no earlier render.
 */
export type RenderHistory = (conversationId: string, context: Context) => Promise<AgentToRendererMessage[][]>;

let renderHistory: RenderHistory | undefined;

/** Sets how `render_ui` reads a conversation's earlier renders (the boot calls it once). */
export function setRenderHistory(read: RenderHistory): void {
  renderHistory = read;
}

/** How many of a conversation's newest entries `render_ui` reads for its earlier renders (Rust's `MAX_HELD`). */
export const RENDER_HISTORY_ENTRIES = 1000;
/**
 * The most bytes of earlier renders' `details.messages` (as JSON) `render_ui` rebuilds its canvas from, newest first.
 * The rebuild runs in CPU slices of its own (`rebuildState`), so this bounds how long a call takes, not whether it
 * fits the runtime's 2 s slice (P9). Set from the emulator's `render_history` probe (run.cloud API 36, 2026-12-03, the
 * debug APK, renders of 64,758 bytes of dense components): the rebuild took 447 ms for 1 render, 943 ms for 2
 * (129,516 bytes), 1,881 ms for 4 (259,032 bytes) and 3,811 ms for 8, and the 32 KiB parse against it 727 to 801 ms.
 * 128 KiB is the largest bound whose rebuild stays under about 1 s (P9 started at 256 KiB, which took 1.9 s). A
 * surface older than that is unknown, and an update to it fails with upstream's error; the model can create it again.
 */
export const RENDER_HISTORY_BYTES = 128 * 1024;

/**
 * The `details.messages` of the successful `render_ui` results among `entries` (a conversation's, newest first),
 * oldest first: the newest of them within `maxBytes` of messages JSON. The first render that would pass the bound
 * ends the history, so an older render is never kept without the newer ones.
 */
export function renderHistoryOf(entries: readonly EntryRecord[], maxBytes = RENDER_HISTORY_BYTES): AgentToRendererMessage[][] {
  const renders: AgentToRendererMessage[][] = [];
  let bytes = 0;
  for (const e of entries) {
    const messages = renderDetailsOf(e)?.messages;
    if (!Array.isArray(messages)) continue;
    bytes += utf8Length(JSON.stringify(messages));
    if (bytes > maxBytes) break;
    renders.push(messages as AgentToRendererMessage[]);
  }
  return renders.reverse();
}

/**
 * Bytes of earlier renders the rebuild applies between pauses. Each pause lets a timer fire, which starts a new CPU
 * slice (Rust `SliceClock`: "timer firing"), so the rebuild never shares one slice with more than about this much
 * work, and the call's own parse gets a slice of its own. A render is applied whole, so a slice holds at most one
 * render past this (each render is at most `MAX_RENDER_DETAILS`).
 */
export const REBUILD_SLICE_BYTES = 32 * 1024;

/** Lets a timer fire: the runtime starts a new CPU slice before the code after it runs. */
function nextSlice(): Promise<void> {
  return new Promise(resolve => setTimeout(resolve, 0));
}

/**
 * The canvas `render_ui` compiles against: a new `RendererState` with each of `history` applied, oldest first, as the
 * renderer received it (`markChecked`: a later update may have left an earlier component unreachable, which upstream
 * accepts). A render the state rejects is skipped. `deleted` holds the ids the applied renders deleted. It pauses for
 * a new CPU slice after each `REBUILD_SLICE_BYTES` applied, and at the end when it applied any (P9).
 */
export async function rebuildState(history: readonly AgentToRendererMessage[][]): Promise<{
  state: ReturnType<typeof createRenderState>;
  deleted: Set<string>;
}> {
  const state = createRenderState();
  const deleted = new Set<string>();
  let sinceSlice = 0;
  for (const messages of history) {
    if (sinceSlice >= REBUILD_SLICE_BYTES) {
      await nextSlice();
      sinceSlice = 0;
    }
    sinceSlice += utf8Length(JSON.stringify(messages));
    try {
      state.markChecked(state.apply(messages));
    } catch {
      continue;
    }
    for (const m of messages) {
      if ("deleteSurface" in m && m.deleteSurface) deleted.add(m.deleteSurface.surfaceId);
    }
  }
  if (sinceSlice > 0) await nextSlice();
  return { state, deleted };
}

/**
 * The messages of a call that reach the user's pinned copies (Rust `apply_messages`): updates, and a `createSurface`
 * only for an id deleted earlier in the conversation (`deletedBefore`) or earlier in the call (D3: deleted and created
 * again, the pin follows the new surface). A create of any other id, and the messages after it about that id, leave
 * the pins alone (P21: a pinned surface older than the history bound is unknown to the state, so the model can create
 * its id again without deleting it, and that must not reset the user's pin). `deleteSurface` is left out: a delete
 * alone keeps the pin.
 */
export function messagesForPins(
  messages: readonly AgentToRendererMessage[],
  deletedBefore: ReadonlySet<string>,
): AgentToRendererMessage[] {
  const deleted = new Set(deletedBefore);
  const unpinned = new Set<string>();
  const out: AgentToRendererMessage[] = [];
  for (const m of messages) {
    const id = surfaceIdOf(m);
    if (id === undefined) continue;
    if ("deleteSurface" in m) {
      deleted.add(id);
    } else if ("createSurface" in m) {
      if (deleted.has(id)) {
        unpinned.delete(id);
        out.push(m);
      } else {
        unpinned.add(id);
      }
    } else if (("updateComponents" in m || "updateDataModel" in m) && !unpinned.has(id)) {
      out.push(m);
    }
  }
  return out;
}

/** `render_ui`'s text for the model (exact Copy). */
export function renderText(surfaceIds: readonly string[], updatedIds: readonly string[], pins: { updated: number } | { error: string } | undefined): string {
  const parts: string[] = [];
  if (surfaceIds.length > 0 || updatedIds.length === 0) parts.push(`Shown: ${surfaceIds.join(", ")}.`);
  if (updatedIds.length > 0) parts.push(`Updated in place: ${updatedIds.join(", ")}.`);
  let text = parts.join(" ");
  if (pins !== undefined && "error" in pins) text += ` Home copies not updated: ${pins.error.replace(/\.+$/, "")}.`;
  else if (pins !== undefined && pins.updated > 0) text += ` Pinned copies on Home updated: ${pins.updated}.`;
  return text;
}

const renderUi = defineTool({
  name: "render_ui",
  description:
    "Show UI, or update a surface shown earlier in this conversation. Read the a2ui skill " +
    "(/resources/skills/a2ui/SKILL.md) before the first call.",
  parameters: obj({
    ui: str({ description: "One A2UI Express block: <a2ui> … </a2ui>." }),
  }),
  replay: "safe",
  // The canvas is the conversation's earlier renders, in order, so a call must see the results of the calls before it
  // in its answer: one sequential call makes its whole round sequential (pi-durable 1.7.0/1.8.0 `types.d.ts` L353,
  // `generation.js` L931–932), and each result is appended as its call settles (`tool.js` L929). Calls nested in a
  // codemode script still run as made (`types.d.ts` L311).
  executionMode: "sequential",
  execute: async (args, api, context) => {
    const inputBytes = utf8Length(args.ui);
    if (inputBytes > MAX_UI_INPUT) return failure(`UI too large: ${inputBytes} bytes of input (at most ${MAX_UI_INPUT}).`);
    const conversationId = String(api.conversationId);
    const { state, deleted } = await rebuildState(
      renderHistory === undefined ? [] : await renderHistory(conversationId, context),
    );
    let compiled: ReturnType<typeof compileUi>;
    try {
      compiled = compileUi(args.ui, state);
    } catch (e) {
      // Upstream's message, verbatim up to the cap: it can quote the input (Review Focus 1).
      return failure(capErrorText(e instanceof Error ? e.message : String(e)));
    }
    const details = { messages: compiled.messages, surfaceIds: compiled.surfaceIds, updatedIds: compiled.updatedIds };
    const bytes = utf8Length(JSON.stringify(details));
    if (bytes > MAX_RENDER_DETAILS) return failure(`UI too large: ${bytes} bytes (at most ${MAX_RENDER_DETAILS}).`);
    // The user's pinned copies, scoped to this conversation's pins (F12). A refusal (a `surface:write` deny, a pin
    // over its cap) goes into the text: the UI in the chat is shown either way (P8).
    const forPins = messagesForPins(compiled.messages, deleted);
    let pins: { updated: number } | { error: string } | undefined;
    if (forPins.length > 0) {
      try {
        pins = await apply(forPins, { conversationId }, context);
      } catch (e) {
        pins = { error: capErrorText(e instanceof Error ? e.message : String(e)) };
      }
    }
    return {
      output: [{ type: "text", text: renderText(compiled.surfaceIds, compiled.updatedIds, pins) }],
      details: details as unknown as ToolExecutionResult["details"],
    };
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
 * among `entries` (newest first) whose `surfaceIds` or `updatedIds` include `surfaceKey`, or `undefined`: the newest
 * call that drew or updated the surface, which the chat's surface names in its errors (Flutter `surfaceTracks`).
 */
export function latestRenderOf(entries: readonly EntryRecord[], surfaceKey: string): string | undefined {
  for (const e of entries) {
    const details = renderDetailsOf(e);
    if (details === undefined) continue;
    const { surfaceIds: created, updatedIds: updated } = details;
    if ((Array.isArray(created) && created.includes(surfaceKey)) || (Array.isArray(updated) && updated.includes(surfaceKey))) {
      return String(e.id);
    }
  }
  return undefined;
}

/** The details of `entry` when it is a successful `render_ui` result, else `undefined`. */
export function renderDetailsOf(entry: EntryRecord): { messages?: unknown; surfaceIds?: unknown; updatedIds?: unknown } | undefined {
  const m = entry.model?.[0];
  if (entry.kind !== "pi.tool-result" || m?.role !== "toolResult" || m.toolName !== "render_ui" || m.isError) return undefined;
  const details = m.details as { messages?: unknown; surfaceIds?: unknown; updatedIds?: unknown } | undefined;
  return details !== null && typeof details === "object" ? details : undefined;
}

export const A2ui = defineExtension({ name: "a2ui", tools: [renderUi] });
