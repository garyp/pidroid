// `pidroid:ui`: draws A2UI surfaces in the app's UI slots, over the Rust `ui_slot_set` and `ui_slot_update` host
// functions. A slot surface belongs to the extension that set it, under a key the extension picks; setting the same
// (slot, key) again replaces it, and `undefined` removes it. Rust authorizes `write /ui/surfaces` (default allow),
// checks the surface against the slot's catalog and size caps, and applies it all or nothing. Surfaces vanish with the
// extension (disable, uninstall) and are dropped at boot when their extension did not load.
//
// `onAction` registers the extension's handler for taps on its slot surfaces. Rust routes each tap to the extension
// that holds the tapped surface and the `ext-run` built-in's `pidroid.ext-run` task calls the handler (spec
// docs/superpowers/specs/2026-12-17-pidroid-v2-phase8-extension-surfaces-design.md §5.6). The handlers live here, in
// maps keyed by extension that the extensions' modules fill as they load (every boot). Rust clears an extension's
// handlers (`forgetExtensionUi`) before it loads a version of it, and `uninstallExtension` clears them too.
import type { Context } from "@earendil-works/chord/context";
import { callOf } from "../approvals.ts";
import { hostCallUntil } from "../host.ts";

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
 * What a run's handler gets besides its request: the conversation the run belongs to, a signal aborted when the run is
 * stopped (pass it to `fetch`, so Rust names the run's requests by its lease), and the run's UI.
 */
export interface RunContext {
  conversationId: string;
  signal: AbortSignal;
  ui: RunUi;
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

/** Each extension's `onAction` handler. */
const actionHandlers = new Map<string, ActionHandler>();
/** Each extension's command handlers, by command name; `commandHandlerOf` reads them for a command run. */
const commandHandlers = new Map<string, Map<string, CommandHandler>>();

/** Extension `ext`'s `onAction` handler, if it registered one. */
export function actionHandlerOf(ext: string): ActionHandler | undefined {
  return actionHandlers.get(ext);
}

/** Extension `ext`'s handler of command `command`, if it registered one. */
export function commandHandlerOf(ext: string, command: string): CommandHandler | undefined {
  return commandHandlers.get(ext)?.get(command);
}

/** Forgets every handler extension `ext` registered: it was uninstalled, or a version of it is about to load. */
export function forgetExtensionUi(ext: string): void {
  actionHandlers.delete(ext);
  commandHandlers.delete(ext);
}

/** An A2UI surface for a slot. `catalogId` defaults to `pidroid-app`, the app's superset catalog. */
export interface SlotSurface {
  components: unknown[];
  data?: unknown;
  catalogId?: string;
}

export function bind(ext: string): {
  /** The extension this instance is bound to. */
  readonly ext: string;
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
  /**
   * Sets this extension's handler for taps on its slot surfaces, replacing any it set before. Each tap runs it once,
   * in its own run: `action` is the tapped component's A2UI action (`name`, `context`) and the surface's `slot` and
   * `key`. A handler that throws ends its run, and its error shows briefly in the app naming the extension.
   */
  onAction(handler: ActionHandler): void;
} {
  return {
    ext,
    setSlot: async (slot, key, surface, opts, context) => {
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
    updateSlot: async (slot, key, path, value, opts, context) => {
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
    onAction: handler => {
      if (typeof handler !== "function") throw new Error("invalid: onAction takes a function");
      actionHandlers.set(ext, handler);
    },
  };
}
