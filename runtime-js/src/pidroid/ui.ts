// `pidroid:ui`: draws A2UI surfaces in the app's UI slots, over the Rust `ui_slot_set` and `ui_slot_update` host
// functions. A slot surface belongs to the extension that set it, under a key the extension picks; setting the same
// (slot, key) again replaces it, and `undefined` removes it. Rust authorizes `write /ui/surfaces` (default allow),
// checks the surface against the slot's catalog and size caps, and applies it all or nothing. Surfaces vanish with the
// extension (disable, uninstall) and are dropped at boot when their extension did not load.
//
// Rust routes each tap to the extension that holds the tapped surface, and each command to the extension that has it,
// and the runtime's `pidroid.ext-run` task (src/runs) calls the handler (spec
// docs/superpowers/specs/2026-12-17-pidroid-v2-phase8-extension-surfaces-design.md §5.6). An extension gives its
// commands and tap handler in its object (`definePiDroidExtension`), which the runtime registers (`setExtensionUi`).
// Whenever the commands change, the whole list goes to Rust (`ui_commands`), which names them in the sheet.
//
// Extensions written for an older PiDroid register by calling `registerCommand` and `onAction`, or call `setSlot` while
// their module loads (spec docs/superpowers/specs/2026-12-27-extension-objects-design.md §4). Those calls throw and are
// recorded, so that such an extension is refused even when it catches the error. An installed extension's instance of
// this module belongs to one version (`bind`), and may `setSlot` once that version has finished installing (`sealUi`).
import type { ToolExecutionApi } from "@earendil-works/pi-durable";
import type { Context } from "@earendil-works/chord/context";
import type { JsonValue } from "@earendil-works/chord/json";
import { callOf } from "../approvals.ts";
import { behindOf } from "../asked-by.ts";
import { hostCall, hostCallUntil } from "../host.ts";
import { customAnswer, dialogKey, showDialog, UiAnswerSignal } from "../runs/dialogs.ts";

/** How a run's `ctx.ui.notify` message reads: the app's transient message shows it. */
export type NotifyLevel = "info" | "warning" | "error";

/** A surface a run shows in place of the composer: A2UI components, data and catalog as for a slot surface. */
export interface CustomSurface {
  components: unknown[];
  data?: unknown;
  catalogId?: string;
}

/** How the user answered a custom input: the A2UI action of the component they tapped (its `name` and `context`). */
export interface CustomAnswer {
  name: string;
  context: Record<string, unknown>;
}

/**
 * What a tool's `ask` gives: `park`, which the tool returns as it is (Durable runs `execute` again once the user has
 * answered), or the user's `answer`, `undefined` when they cancelled.
 */
export type Asked =
  | { park: { kind: "sleep"; signals: ReturnType<typeof UiAnswerSignal.key>[] }; answer?: undefined }
  | { park?: undefined; answer: CustomAnswer | undefined };

/**
 * Shows `surface` to the user from inside a tool call, as a run's `ctx.ui.custom` does, and returns how to go on
 * (`Asked`). The wait holds no process and survives a restart. A call asks one question: `execute` runs from the top
 * once it is answered, so code before `ask` must be safe to repeat (`replay: "safe"`). `api` and `context` are the
 * tool call's own.
 */
export async function ask(
  surface: CustomSurface,
  opts: { title?: string },
  api: ToolExecutionApi,
  context: Context,
): Promise<Asked> {
  const stored = await api.readSignal(UiAnswerSignal, dialogKey(1), context);
  if (stored?.kind === "value") return { answer: customAnswer(stored.value) };
  const lease = callOf(context);
  if (lease === undefined) throw new Error("invalid: ask takes the tool call's own context");
  await showDialog(lease, 1, surface, opts.title, behindOf(String(api.taskId)));
  return { park: { kind: "sleep", signals: [UiAnswerSignal.key(dialogKey(1))] } };
}

/**
 * A run's UI. `notify` shows a message naming the extension as a transient message in the app (at most three a run).
 *
 * The dialogs show a surface in place of the conversation's composer and resolve with the user's answer; a cancel
 * (Android Back, or the close button) resolves `custom`, `select` and `input` with `undefined` and `confirm` with
 * `false`. `custom` resolves with the action of the first tapped component that has an `event` action. A dialog ends
 * the run's step: the run sleeps until it is answered, also across restarts, then the handler runs again from its
 * top, and each dialog it already passed returns its stored answer at once. So code before a dialog runs again on
 * every answer (a `notify` there shows again): keep its side effects idempotent, or do them after the last dialog.
 * Await one dialog before asking the next. One custom input shows per conversation at a time; later ones wait in
 * order, and they show only while their conversation is open.
 */
export interface RunUi {
  notify(message: string, level?: NotifyLevel): void;
  custom(surface: CustomSurface, opts?: { title?: string }): Promise<CustomAnswer | undefined>;
  /** One button per option; the option tapped. */
  select(title: string, options: string[]): Promise<string | undefined>;
  /** `message` with No and Yes buttons; `true` for Yes. */
  confirm(title: string, message: string): Promise<boolean>;
  /** A text field and OK; the text entered. */
  input(title: string, placeholder?: string): Promise<string | undefined>;
}

/**
 * How `sendUserMessage` delivers its message. `deliverAs` applies while the agent is answering: `followUp` (the
 * default) waits for the answer to end and starts the next one, `steer` joins the current answer after its tool round.
 * `triggerTurn: false` never starts an answer: the message is added to the conversation, and the model reads it with
 * the next message the user sends.
 */
export interface SendUserMessageOptions {
  deliverAs?: "steer" | "followUp";
  triggerTurn?: boolean;
}

/**
 * What a run's handler gets besides its request: the conversation the run belongs to, a signal aborted when the run is
 * stopped (pass it to `fetch`, so Rust names the run's requests by its lease), the run's UI, and `sendUserMessage`,
 * which sends `text` to the conversation as the user's own message. A run's messages are sent once each: a rerun of
 * the handler (after a dialog's answer) sends the ones it already sent again, and the conversation drops those
 * repeats, matching each by its place among the run's `sendUserMessage` calls. `memo` keeps a value the same across
 * those reruns.
 */
export interface RunContext {
  conversationId: string;
  signal: AbortSignal;
  ui: RunUi;
  sendUserMessage(text: string, opts?: SendUserMessageOptions): Promise<void>;
  /**
   * The run's durable memo `name`: the value stored under it, or `undefined` when none is. With a `candidate` (any JSON
   * value), stores it unless the memo exists, and returns the stored value: the first write wins, across reruns after
   * a dialog and across restarts. Code before a dialog reruns, so `await ctx.memo("order", crypto.randomUUID())` gives
   * an external call the same idempotency key on every pass.
   */
  memo<T extends JsonValue>(name: string): Promise<T | undefined>;
  memo<T extends JsonValue>(name: string, candidate: T): Promise<T>;
}

/** A tap on one of the extension's slot surfaces: the A2UI action's `name` and `context`, and the surface's slot and key. */
export interface SlotAction {
  name: string;
  context: Record<string, unknown>;
  slot: string;
  key: string;
}

export type ActionHandler = (action: SlotAction, ctx: RunContext) => Promise<void>;
/** A command's handler: the text typed after the command, and the run's context. */
export type CommandHandler = (args: string, ctx: RunContext) => Promise<void>;

/** A command as an extension registers it: what the `/` sheet shows under its name, and its handler. */
export interface CommandSpec {
  description: string;
  handler: CommandHandler;
}

/** A command's name: a lowercase letter, then up to 31 lowercase letters, digits and `-`. */
export const COMMAND_NAME = /^[a-z][a-z0-9-]{0,31}$/;

/** The handlers of each extension's object. */
const handlers = new Map<string, { commands: Map<string, CommandSpec>; onAction?: ActionHandler }>();

/** What starts the message of every refusal of an old-style extension; Rust looks for it (`agent.rs`). */
export const OLD_STYLE_MARK = "old-style extension: ";

/** What each binding, by `ext@version`, called of the old style. */
const oldStyleUses = new Map<string, string>();
/** The bindings, by `ext@version`, whose version has finished installing. */
const sealed = new Set<string>();
const bindingKey = (ext: string, version: string | undefined): string => `${ext}@${version ?? ""}`;

/** What `ext`'s binding for `version` called of the old style, even if it caught the error. */
export function oldStyleUse(ext: string, version?: string): string | undefined {
  return oldStyleUses.get(bindingKey(ext, version));
}

/** Version `version` of `ext` finished installing: its `setSlot` calls are ones made while something runs. */
export function sealUi(ext: string, version: string): void {
  sealed.add(bindingKey(ext, version));
}

/** Records and throws the refusal of an old-style call by `ext`'s binding for `version`. */
function refuseOldStyle(ext: string, version: string | undefined, what: string): never {
  const message = OLD_STYLE_MARK + what;
  oldStyleUses.set(bindingKey(ext, version), message);
  throw new Error(message);
}

/** The command list Rust last took (`ui_commands`), as JSON; a report goes only when the list changed. */
let reportedCommands = "[]";
/** How long after a failed report it is sent again, once per delay. */
const REPORT_RETRY_MS = [1_000, 10_000, 60_000];
/** Failed reports since the last one Rust took. */
let reportFailures = 0;
/** A report is due at the end of the current job, so changes made in one job go in one report. */
let reportDue = false;

/** Every registered command, by extension then name, as `ui_commands` takes them. */
function commandList(): { ext: string; name: string; description: string }[] {
  return [...handlers].flatMap(([ext, { commands }]) =>
    [...commands].map(([name, spec]) => ({ ext, name, description: spec.description })),
  );
}

/** Reports the command list to Rust once the current job ends, if it changed since the last report. */
function reportCommands(): void {
  if (reportDue) return;
  reportDue = true;
  queueMicrotask(() => {
    reportDue = false;
    const commands = commandList();
    const json = JSON.stringify(commands);
    if (json === reportedCommands) return;
    reportedCommands = json;
    hostCall("ui_commands", { commands }).then(
      () => {
        reportFailures = 0;
      },
      e => {
        // The retry, or the next change, reports the whole list again.
        reportedCommands = "";
        console.warn(`pidroid: the command list was not reported: ${e instanceof Error ? e.message : String(e)}`);
        const delay = REPORT_RETRY_MS[reportFailures++];
        if (delay !== undefined) setTimeout(reportCommands, delay);
      },
    );
  });
}

/** Extension `ext`'s `onAction` handler, if it has one. */
export function actionHandlerOf(ext: string): ActionHandler | undefined {
  return handlers.get(ext)?.onAction;
}

/** Extension `ext`'s handler of command `command`, if it has one. */
export function commandHandlerOf(ext: string, command: string): CommandHandler | undefined {
  return handlers.get(ext)?.commands.get(command)?.handler;
}

/** One command of an extension, checked, as a copy of its own. */
function checkCommand(name: unknown, spec: CommandSpec): CommandSpec {
  if (typeof name !== "string" || !COMMAND_NAME.test(name)) {
    throw new Error("invalid: a command name is a lowercase letter, then up to 31 of a-z, 0-9 and -");
  }
  if (spec === null || typeof spec !== "object" || typeof spec.handler !== "function") {
    throw new Error("invalid: a command is {description, handler}");
  }
  const { description, handler } = spec;
  if (typeof description !== "string") throw new Error("invalid: a command's description is a string");
  return { description, handler };
}

/** The `commands` of extension `ext`'s object, checked, by name. Throws before anything changes. */
export function checkCommands(ext: string, commands: unknown): Map<string, CommandSpec> {
  if (commands === undefined) return new Map();
  if (commands === null || typeof commands !== "object" || Array.isArray(commands)) {
    throw new Error(`invalid: ${ext}'s commands are an object, by command name`);
  }
  return new Map(Object.entries(commands as Record<string, CommandSpec>).map(([name, spec]) => [name, checkCommand(name, spec)]));
}

/** Registers the commands and tap handler of extension `ext`'s object, replacing those of the version before. */
export function setExtensionUi(ext: string, parts: { commands?: Record<string, CommandSpec>; onAction?: ActionHandler }): void {
  const commands = checkCommands(ext, parts.commands);
  const { onAction } = parts;
  if (commands.size === 0 && onAction === undefined) handlers.delete(ext);
  else handlers.set(ext, { commands, onAction });
  reportCommands();
}

/** Forgets every handler of extension `ext`: it was uninstalled. */
export function clearExtensionUi(ext: string): void {
  if (handlers.delete(ext)) reportCommands();
}

/** An A2UI surface for a slot. `catalogId` defaults to `pidroid-app`, the app's superset catalog. */
export interface SlotSurface {
  components: unknown[];
  data?: unknown;
  catalogId?: string;
}

export function bind(ext: string, version?: string): {
  /** The extension this instance is bound to. */
  readonly ext: string;
  /** A tool call's dialog (`ask`). */
  ask: typeof ask;
  /**
   * Sets (or, with `surface` undefined, removes) the surface under `key` in `slot` (`status`, `statusLine`,
   * `aboveComposer` or `belowComposer`). With `opts.conversationId` the surface shows in that conversation only;
   * `opts.order` sorts it among the slot's surfaces. Inside a tool call, pass its `context` so Rust names the call.
   * A refusal (`CapabilityDenied`, `invalid`, `LimitExceeded`) rejects and changes nothing.
   */
  setSlot(
    slot: string,
    key: string,
    surface: SlotSurface | undefined,
    opts?: { conversationId?: string; order?: number },
    context?: Context,
  ): Promise<void>;
  /**
   * Sets `value` at JSON Pointer `path` in the data model of this extension's surface under `key` in `slot`, with A2UI
   * `updateDataModel` semantics. A refusal rejects and changes nothing.
   */
  updateSlot(
    slot: string,
    key: string,
    path: string,
    value: unknown,
    opts?: { conversationId?: string },
    context?: Context,
  ): Promise<void>;
} {
  const binding = {
    ext,
    ask,
    setSlot: async (slot: string, key: string, surface: SlotSurface | undefined, opts?: { conversationId?: string; order?: number }, context?: Context) => {
      const call = context === undefined ? undefined : callOf(context);
      await hostCallUntil<unknown>(
        "ui_slot_set",
        {
          ext,
          ...(call === undefined ? {} : { call }),
          slot,
          key,
          ...(opts?.conversationId === undefined ? {} : { conversationId: opts.conversationId }),
          ...(surface === undefined ? {} : { surface }),
          ...(opts?.order === undefined ? {} : { order: opts.order }),
        },
        context?.abortSignal,
      );
    },
    updateSlot: async (slot: string, key: string, path: string, value: unknown, opts?: { conversationId?: string }, context?: Context) => {
      if (value === undefined) throw new Error("invalid: value is undefined");
      const call = context === undefined ? undefined : callOf(context);
      await hostCallUntil<unknown>(
        "ui_slot_update",
        {
          ext,
          ...(call === undefined ? {} : { call }),
          slot,
          key,
          ...(opts?.conversationId === undefined ? {} : { conversationId: opts.conversationId }),
          path,
          value,
        },
        context?.abortSignal,
      );
    },
  };
  // Exported, though not in the type, so that old-style code, which imports them by name or calls them on the module's
  // namespace, is refused rather than loaded without its handlers.
  const removed = {
    onAction: (): never => refuseOldStyle(ext, version, "onAction is gone: give `onAction` to definePiDroidExtension"),
    registerCommand: (): never =>
      refuseOldStyle(ext, version, "registerCommand is gone: give `commands` to definePiDroidExtension"),
  };
  // Not `async`: a top-level call that is never awaited still fails the module, or is recorded.
  const setSlot: typeof binding.setSlot = (...args) => {
    if (version !== undefined && !sealed.has(bindingKey(ext, version))) {
      refuseOldStyle(ext, version, "setSlot while the module loads is refused: give `slots` to definePiDroidExtension");
    }
    return binding.setSlot(...args);
  };
  return { ...binding, setSlot, ...removed };
}
