// The `a2ui` core module (plan 1d Task 5): `render_ui` shows agent UI and updates it in place. It adds no prompt section:
// the `a2ui` skill (skill.ts), listed by the `docs` built-in's `skills` section, teaches the model the Express syntax
// when it wants to draw UI.
//
// `render_ui` validates once, with upstream's Express `parseResponse` (compile.ts `compileUi`, 1d-R17). A failure is an
// error result carrying upstream's message verbatim, so the model can repair the block: upstream's validation-retry
// loop (`a2ui/docs/site/src/content/docs/guides/agent-integration.mdx`, "Non-streaming generation and validation
// retry"). `validatePayload` stays for payloads with no parser (tool views at build time, Task 13).
//
// A conversation is a canvas (Task 4; `@a2ui/agent` 0.3.0 README "Chat and canvas", L42–60): each call parses against
// a `RendererState` rebuilt from the conversation's earlier renders (`setRenderHistory`), so a `surface("id",
// update=true)` scope updates a surface an earlier call created, wherever it is in the conversation (upstream's form:
// a2ui.org guides/agent-integration.md Step 3; `@a2ui/agent` 0.3.0 express `compiler.js` L1059, L1432; the skill
// teaches it, and the compiler still treats a scope with no `root =` as an update). The chat folds those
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
import { MAX_UI_INPUT, capErrorText, compileUi, createRenderState, runtimeCatalogs, surfaceIdOf } from "./compile.ts";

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

/** Renders kept so far (newest first) and their bytes of messages JSON. */
type HistoryFold = { renders: AgentToRendererMessage[][]; bytes: number };

/**
 * Adds the renders among `entries` (newest first) to `fold` while they fit `maxBytes`; `false` once a render would pass
 * the bound, which ends the history (an older render is never kept without the newer ones).
 */
function foldRenders(fold: HistoryFold, entries: readonly EntryRecord[], maxBytes: number): boolean {
  for (const e of entries) {
    // Newest first, so a script's renders (oldest first in its details) are taken from the last.
    for (const details of [...rendersOf(e)].reverse()) {
      const messages = details.messages;
      if (!Array.isArray(messages)) continue;
      fold.bytes += utf8Length(JSON.stringify(messages));
      if (fold.bytes > maxBytes) return false;
      fold.renders.push(messages as AgentToRendererMessage[]);
    }
  }
  return true;
}

/**
 * The `details.messages` of the successful `render_ui` results among `entries` (a conversation's, newest first),
 * oldest first: the newest of them within `maxBytes` of messages JSON. The first render that would pass the bound
 * ends the history, so an older render is never kept without the newer ones.
 */
export function renderHistoryOf(entries: readonly EntryRecord[], maxBytes = RENDER_HISTORY_BYTES): AgentToRendererMessage[][] {
  const fold: HistoryFold = { renders: [], bytes: 0 };
  foldRenders(fold, entries, maxBytes);
  return fold.renders.reverse();
}

/** How many entries `pagedRenderHistory` asks for at a time. */
const RENDER_HISTORY_PAGE = 100;

/**
 * `renderHistoryOf` a conversation's newest `RENDER_HISTORY_ENTRIES` entries, read a page at a time (`readPage`:
 * `want` entries newest first, from `cursor`): it stops reading once a render passes `maxBytes` (Final I3), so a long
 * conversation with recent renders reads one page, not a thousand entries.
 */
export async function pagedRenderHistory<C>(
  readPage: (want: number, cursor: C | undefined) => Promise<{ items: readonly EntryRecord[]; next?: C | undefined }>,
  maxBytes = RENDER_HISTORY_BYTES,
): Promise<AgentToRendererMessage[][]> {
  const fold: HistoryFold = { renders: [], bytes: 0 };
  let read = 0;
  let cursor: C | undefined;
  do {
    const page = await readPage(Math.min(RENDER_HISTORY_PAGE, RENDER_HISTORY_ENTRIES - read), cursor);
    const items = page.items.slice(0, RENDER_HISTORY_ENTRIES - read);
    read += items.length;
    if (!foldRenders(fold, items, maxBytes)) break;
    cursor = page.next;
  } while (cursor !== undefined && cursor !== null && read < RENDER_HISTORY_ENTRIES);
  return fold.renders.reverse();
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
 * accepts). A render the state rejects is skipped whole. It pauses for a new CPU slice after each
 * `REBUILD_SLICE_BYTES` applied, and at the end when it applied any (P9).
 */
export async function rebuildState(history: readonly AgentToRendererMessage[][]): Promise<{
  state: ReturnType<typeof createRenderState>;
}> {
  const state = createRenderState();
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
  }
  if (sinceSlice > 0) await nextSlice();
  return { state };
}

/**
 * The messages of a call that reach the user's pinned copies (Rust `apply_messages`): every `createSurface`,
 * `updateComponents` and `updateDataModel`, in order. A create resets the pins of its id to the new surface (D3), on
 * every call, so Home follows the surface the chat shows: after a delete, and also when the model creates an id again
 * because its creating render is past the history bound and the state no longer knows it (ruling Final I2; it
 * replaces P21, which left the pin alone for that one call and let later updates reach the old pin). The state
 * refuses a create of an id it knows, so a create here always starts a new surface. `deleteSurface` is left out: a
 * delete alone keeps the pin.
 */
export function messagesForPins(messages: readonly AgentToRendererMessage[]): AgentToRendererMessage[] {
  return messages.filter(
    m => surfaceIdOf(m) !== undefined && ("createSurface" in m || "updateComponents" in m || "updateDataModel" in m),
  );
}

/** The ids `messages` delete and do not create again after the delete. */
export function removedIdsOf(messages: readonly AgentToRendererMessage[]): string[] {
  const removed = new Set<string>();
  for (const m of messages) {
    const id = surfaceIdOf(m);
    if (id === undefined) continue;
    if ("deleteSurface" in m) removed.add(id);
    else if ("createSurface" in m) removed.delete(id);
  }
  return [...removed];
}

/** `render_ui`'s text for the model (exact Copy; `Removed: <ids>.` for the surfaces it deleted, Minor 1). */
export function renderText(
  surfaceIds: readonly string[],
  updatedIds: readonly string[],
  pins: { updated: number } | { error: string } | undefined,
  removedIds: readonly string[] = [],
): string {
  const parts: string[] = [];
  if (surfaceIds.length > 0 || (updatedIds.length === 0 && removedIds.length === 0)) {
    parts.push(`Shown: ${surfaceIds.join(", ")}.`);
  }
  if (updatedIds.length > 0) parts.push(`Updated in place: ${updatedIds.join(", ")}.`);
  if (removedIds.length > 0) parts.push(`Removed: ${removedIds.join(", ")}.`);
  let text = parts.join(" ");
  if (pins !== undefined && "error" in pins) text += ` Home copies not updated: ${pins.error.replace(/\.+$/, "")}.`;
  else if (pins !== undefined && pins.updated > 0) text += ` Pinned copies on Home updated: ${pins.updated}.`;
  return text;
}

/**
 * The task id (as a string) of the tool that made this call, when it is nested in another tool's (pi-durable
 * `ToolTaskInput` `kind: "nested"`, `parent`); `undefined` for a model-issued call.
 */
async function nestedCaller(
  api: { taskId: unknown; getTask?: (id: never, context: Context) => Promise<{ input?: unknown } | undefined> },
  context: Context,
): Promise<string | undefined> {
  if (typeof api.getTask !== "function") return undefined; // tests that call `execute` with a bare API
  const task = await api.getTask(api.taskId as never, context);
  const input = task?.input as { kind?: unknown; parent?: unknown } | undefined;
  return input?.kind === "nested" ? String(input.parent) : undefined;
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
  // in its answer: one sequential call makes its whole round sequential (pi-durable 1.8.0 `harness/types.d.ts` L353,
  // `generation.js` L931–932), and each result is appended as its call settles (`tool.js` L929). Calls nested in a
  // codemode script still run as made (`types.d.ts` L311).
  executionMode: "sequential",
  execute: async (args, api, context) => {
    const inputBytes = utf8Length(args.ui);
    if (inputBytes > MAX_UI_INPUT) return failure(`UI too large: ${inputBytes} bytes of input (at most ${MAX_UI_INPUT}).`);
    const conversationId = String(api.conversationId);
    // A nested call is shown only when the recorder of the script that made it holds it (`recordCodemodeRenders`); any
    // other nested caller's result would reach no screen, so it is an error, not a success (`nestedCaller`).
    const caller = await nestedCaller(api, context);
    const recording = caller === undefined ? undefined : running.get(caller);
    if (caller !== undefined && recording === undefined) {
      return failure("UI not shown: render_ui can be called by the model or from a codemode script only.");
    }
    const { state } = await rebuildState([
      ...(renderHistory === undefined ? [] : await renderHistory(conversationId, context)),
      ...(recording?.renders.flatMap(d => (Array.isArray(d.messages) ? [d.messages as AgentToRendererMessage[]] : [])) ?? []),
    ]);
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
    // The user's pinned copies, scoped to this conversation's pins (F12). A refusal (a `write /ui/surfaces` deny, a pin
    // over its cap) goes into the text: the UI in the chat is shown either way (P8).
    const forPins = messagesForPins(compiled.messages);
    const removed = removedIdsOf(compiled.messages);
    let pins: { updated: number } | { error: string } | undefined;
    // A script's render touches no pin yet: the recorder applies them once the script's result carries the render, so
    // a render it refuses, or a script that fails to return, leaves Home as it was.
    if (forPins.length > 0 && recording === undefined) {
      try {
        pins = await apply(forPins, { conversationId }, context);
      } catch (e) {
        pins = { error: capErrorText(e instanceof Error ? e.message : String(e)) };
      }
    }
    return {
      output: [{ type: "text", text: renderText(compiled.surfaceIds, compiled.updatedIds, pins, removed) }],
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

let catalogs: ReturnType<typeof runtimeCatalogs>[number]["transformedCatalog"][] | undefined;

/**
 * The turn renderer message `message` from surface `surfaceKey` becomes, or `undefined` when there is none: a
 * message `RendererToAgentMessageProcessor` refuses (not v1.0, malformed) or answers itself (a `callAgentFunction`:
 * PiDroid declares no agent functions, so it is an error reply, which has no way back to the renderer), and a
 * `rendererFunctionResponse` (PiDroid calls no renderer functions). One processor per message, as upstream's README
 * allows ("build one per agent, or one per request"): it keeps no state.
 */
export async function uiTurn(surfaceKey: string, message: unknown, renderId = ""): Promise<UiTurn | undefined> {
  catalogs ??= runtimeCatalogs().map(c => c.transformedCatalog);
  let turn: UiTurn | undefined;
  const processor = new RendererToAgentMessageProcessor({
    catalogs,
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
    for (const { surfaceIds: created, updatedIds: updated } of rendersOf(e)) {
      if ((Array.isArray(created) && created.includes(surfaceKey)) || (Array.isArray(updated) && updated.includes(surfaceKey))) {
        return String(e.id);
      }
    }
  }
  return undefined;
}

/** What one `render_ui` drew, as its details carry it. */
export type RenderDetails = { messages?: unknown; surfaceIds?: unknown; updatedIds?: unknown };

/** The details of `entry` when it is a successful `render_ui` result, else `undefined`. */
export function renderDetailsOf(entry: EntryRecord): RenderDetails | undefined {
  const m = entry.model?.[0];
  if (entry.kind !== "pi.tool-result" || m?.role !== "toolResult" || m.toolName !== "render_ui" || m.isError) return undefined;
  const details = m.details as RenderDetails | undefined;
  return details !== null && typeof details === "object" ? details : undefined;
}

/**
 * What a script drew with `tools.render_ui`, oldest first: the `renders` of its `codemode` result's details
 * ({@link recordCodemodeRenders}), whether or not the script then failed (what it drew is on screen).
 */
export function codemodeRendersOf(entry: EntryRecord): RenderDetails[] {
  const m = entry.model?.[0];
  if (entry.kind !== "pi.tool-result" || m?.role !== "toolResult" || m.toolName !== "codemode") return [];
  const renders = (m.details as { renders?: unknown } | null | undefined)?.renders;
  return Array.isArray(renders) ? renders.filter((r): r is RenderDetails => r !== null && typeof r === "object") : [];
}

/** Every render `entry` made, oldest first: a `render_ui` result's, or a `codemode` script's. */
export function rendersOf(entry: EntryRecord): RenderDetails[] {
  const direct = renderDetailsOf(entry);
  return direct === undefined ? codemodeRendersOf(entry) : [direct];
}

// A script's `tools.render_ui` is a nested call: its result goes back to the script and never enters the transcript
// (pi-durable 1.12.0 `harness/types.d.ts` `executeTool`: "Its result returns here instead of entering the transcript";
// the result "retires with the caller"), so the feed could not show it. The codemode built-in therefore wraps the
// `codemode` tool's `executeTool` (`recordCodemodeRenders`): each successful nested `render_ui` is kept for the script's
// own later calls (its recording in `running`) and added to the script's result as `details.renders`, which the feed
// (ui-feed.ts) and Flutter (`codemodeRenders`) show like a direct call's details.

/** The most bytes of renders (their details as JSON) one script may draw: what the feed holds beside the call summary. */
export const MAX_CODEMODE_RENDER_BYTES = MAX_RENDER_DETAILS - 512;

/** What one running script has drawn so far (renders and their bytes), by its `codemode` call's task id. */
const running = new Map<string, { renders: RenderDetails[]; bytes: number }>();

/** The subset of a tool execution API that {@link recordCodemodeRenders} wraps. */
type NestedApi = { readonly conversationId: unknown; readonly taskId: unknown; executeTool: (...args: any[]) => Promise<any> };

/**
 * Runs `body` with `api.executeTool` wrapped to record the script's `render_ui` results; returns `body`'s result with
 * `details.renders` added when the script drew any. A render that would take the script past
 * {@link MAX_CODEMODE_RENDER_BYTES} is refused to the script as an error (never a normal-looking success for a surface
 * the screen cannot hold): a direct `render_ui` call holds one `MAX_RENDER_DETAILS`.
 */
export async function recordCodemodeRenders<A extends NestedApi, R extends object>(
  api: A,
  context: Context,
  body: (api: A) => Promise<R>,
): Promise<R> {
  const conversationId = String(api.conversationId);
  const key = String(api.taskId);
  const mine = { renders: [] as RenderDetails[], bytes: 0 };
  running.set(key, mine);
  const wrapped = new Proxy(api, {
    get(target, prop) {
      if (prop !== "executeTool") {
        const v = Reflect.get(target, prop, target);
        return typeof v === "function" ? v.bind(target) : v;
      }
      return async (name: string, ...rest: unknown[]) => {
        const called = await target.executeTool(name, ...rest);
        if (name !== "render_ui") return called;
        // With `{ wait: false }` (code mode's calls) the answer is a handle, whose `result()` resolves with it.
        if (typeof called?.result !== "function") return record(called);
        return { ...called, result: async (...args: unknown[]) => record(await called.result(...args)) };
      };
    },
  });
  /** `result`, a nested `render_ui`'s, after keeping what it drew: an error instead where that is too large. */
  function record(result: any): any {
    if (result?.isError || result?.details === undefined) return result;
    // Without the built-in stamp (`_pidroid`), as the feed shows a direct call's details.
    const { _pidroid: _stamp, ...details } = result.details as RenderDetails & { _pidroid?: unknown };
    const bytes = utf8Length(JSON.stringify(details));
    if (mine.bytes + bytes > MAX_CODEMODE_RENDER_BYTES) {
      return {
        ...result,
        isError: true,
        structuredOutput: undefined,
        details: undefined,
        diagnostics: [
          {
            severity: "error",
            code: "ui_too_large",
            message:
              `UI not shown: a script's render_ui calls may draw at most ${MAX_CODEMODE_RENDER_BYTES} bytes together ` +
              `(this one would bring it to ${mine.bytes + bytes}). Call render_ui directly, outside a script, for larger UI.`,
          },
        ],
      };
    }
    mine.bytes += bytes;
    mine.renders.push(details);
    return result;
  }
  try {
    const result = await body(wrapped);
    // A park (`kind`) has no details; the script's result is stored and returned again on a rerun, without nested calls.
    const details = (result as { details?: unknown }).details;
    if (mine.renders.length === 0 || "kind" in result || details === null || typeof details !== "object") return result;
    // The script's renders are in its result: now they reach the user's pinned copies, as a direct call's do. A script
    // whose call throws (abort, closed sandbox) gets here never, so nothing it drew persists, pins included.
    const refused: string[] = [];
    for (const render of mine.renders) {
      const forPins = messagesForPins((render.messages ?? []) as AgentToRendererMessage[]);
      if (forPins.length === 0) continue;
      try {
        await apply(forPins, { conversationId }, context);
      } catch (e) {
        refused.push(capErrorText(e instanceof Error ? e.message : String(e)));
      }
    }
    const output = (result as { output?: unknown }).output;
    const note =
      refused.length > 0 && Array.isArray(output)
        ? { output: [...output, { type: "text", text: `Home copies not updated: ${refused[0]!.replace(/\.+$/, "")}.` }] }
        : {};
    return { ...result, ...note, details: { ...details, renders: mine.renders } };
  } finally {
    running.delete(key);
  }
}

export const A2ui = defineExtension({ name: "a2ui", tools: [renderUi] });
