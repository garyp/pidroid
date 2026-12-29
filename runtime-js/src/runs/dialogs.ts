// The dialogs of a run: `ctx.ui.custom` and the `select`, `confirm` and `input` built on it. They are numbered in call
// order. The nth reads signal key `ui-<n>` (`pidroid.ui-answer`): a stored answer returns at once; otherwise the dialog
// asks Rust to show its surface as the conversation's custom input (`ui_custom_show`), and the pass ends parked on that
// key (the lifecycle then sleeps the task on it). The answer wakes the task, and the handler runs again from its top:
// the dialogs it already passed return their stored answers (README "Signals": a key holds its value), so the handler
// reaches the next unanswered one. Code before a dialog therefore runs again on every wake.
import { defineSignal } from "@earendil-works/pi-durable";
import { bool, obj, opt, unknown } from "@earendil-works/pi-schema";
import type { CustomAnswer, CustomSurface } from "../pidroid/ui.ts";
import { hostCall } from "../host.ts";
import { isObject, isString } from "./guards.ts";

/** The basic A2UI catalog the built-in dialogs draw with. */
const BASIC_CATALOG = "https://a2ui.org/specification/v1_0/catalogs/basic/catalog.json";
/** The app's catalog: the basic one and PiDroid's app functions; the default for `custom`. */
const APP_CATALOG = "pidroid-app";

/** A text button answering `event`. */
function button(id: string, label: string, event: { name: string; context: Record<string, unknown> }, primary = false) {
  return [
    { id, component: "Button", child: `${id}_label`, action: { event }, ...(primary ? { variant: "primary" } : {}) },
    { id: `${id}_label`, component: "Text", text: label },
  ];
}

/** The answer to a dialog of a run or a tool call: its value, or `cancelled`. */
export const UiAnswerSignal = defineSignal({
  name: "pidroid.ui-answer",
  version: 1,
  schema: obj({ value: opt(unknown()), cancelled: bool() }),
});

/** The signal key of a task's `n`th dialog. */
export const dialogKey = (n: number): string => `ui-${n}`;

/** A stored answer as a dialog call returns it: `undefined` for a cancel. */
export function customAnswer(stored: { value?: unknown; cancelled: boolean }): CustomAnswer | undefined {
  if (stored.cancelled || !isObject(stored.value)) return undefined;
  const { name, context } = stored.value;
  return { name: isString(name) ? name : "", context: isObject(context) ? context : {} };
}

/**
 * Has Rust show `surface` as dialog `n` of the run or tool call holding `lease` (`ui_custom_show`). `by`: the installed
 * extensions behind a tool call besides its tool's owner (asked-by.ts), which the dialog's header names.
 */
export async function showDialog(lease: string, n: number, surface: CustomSurface, title?: string, by: string[] = []): Promise<void> {
  if (surface === null || typeof surface !== "object" || !Array.isArray(surface.components)) {
    throw new Error("invalid: a custom input is {components, data?, catalogId?}");
  }
  await hostCall("ui_custom_show", {
    call: lease,
    n,
    surface: { catalogId: surface.catalogId ?? APP_CATALOG, components: surface.components, data: surface.data ?? {} },
    ...(title === undefined ? {} : { title: String(title) }),
    ...(by.length === 0 ? {} : { by }),
  });
}

/** `select`'s surface: one button per option, each answering its index. */
function selectSurface(options: string[]): CustomSurface {
  if (!Array.isArray(options) || options.length === 0 || !options.every(isString)) {
    throw new Error("invalid: select takes at least one option, each a string");
  }
  const ids = options.map((_, i) => `option_${i}`);
  return {
    catalogId: BASIC_CATALOG,
    components: [
      { id: "root", component: "Column", children: ids },
      ...options.flatMap((o, i) => button(ids[i]!, o, { name: "select", context: { index: i } })),
    ],
  };
}

/** `confirm`'s surface: the message, then No and Yes. */
function confirmSurface(message: string): CustomSurface {
  return {
    catalogId: BASIC_CATALOG,
    components: [
      { id: "root", component: "Column", children: ["message", "buttons"] },
      { id: "message", component: "Text", text: String(message) },
      { id: "buttons", component: "Row", children: ["no", "yes"] },
      ...button("no", "No", { name: "confirm", context: { ok: false } }),
      ...button("yes", "Yes", { name: "confirm", context: { ok: true } }, true),
    ],
  };
}

/** `input`'s surface: a text field bound to `/value`, and OK answering its text. */
function inputSurface(placeholder: string | undefined): CustomSurface {
  return {
    catalogId: BASIC_CATALOG,
    components: [
      { id: "root", component: "Column", children: ["field", "ok"] },
      {
        id: "field",
        component: "TextField",
        label: "",
        value: { "@path": "/value" },
        ...(placeholder === undefined ? {} : { placeholder: String(placeholder) }),
      },
      ...button("ok", "OK", { name: "submit", context: { value: { "@path": "/value" } } }, true),
    ],
    data: { value: "" },
  };
}

/** A dialog call that never resolves: the pass ends at the dialog it parked on. */
const never = (): Promise<never> => new Promise<never>(() => {});

/**
 * The dialogs of one pass of a run: the nth call returns the answer stored under `ui-<n>`, or shows its surface and
 * parks the pass (`parked` resolves with `n`; the call itself never resolves, as the pass ends there). Once the pass
 * parks, no other dialog shows: one waiting at a time.
 */
export function dialogs(lease: string, read: (n: number) => Promise<{ value?: unknown; cancelled: boolean } | undefined>) {
  let count = 0;
  let parking: number | undefined;
  let park: (n: number) => void = () => {};
  const parked = new Promise<number>(resolve => {
    park = resolve;
  });
  const custom = async (surface: CustomSurface, opts?: { title?: string }): Promise<CustomAnswer | undefined> => {
    if (surface === null || typeof surface !== "object" || !Array.isArray(surface.components)) {
      throw new Error("invalid: a custom input is {components, data?, catalogId?}");
    }
    count += 1;
    const n = count;
    const stored = await read(n);
    if (parking !== undefined) return never();
    if (stored !== undefined) return customAnswer(stored);
    parking = n;
    try {
      await showDialog(lease, n, surface, opts?.title);
    } catch (e) {
      // Nothing shows: the handler may catch this and ask again.
      parking = undefined;
      throw e;
    }
    park(n);
    return never();
  };
  const ui = {
    custom,
    select: async (title: string, options: string[]) => {
      const a = await custom(selectSurface(options), { title });
      const i = a?.context.index;
      return typeof i === "number" && Number.isInteger(i) ? options[i] : undefined;
    },
    confirm: async (title: string, message: string) =>
      (await custom(confirmSurface(message), { title }))?.context.ok === true,
    input: async (title: string, placeholder?: string) => {
      const v = (await custom(inputSurface(placeholder), { title }))?.context.value;
      return isString(v) ? v : undefined;
    },
  };
  return { ui, parked };
}
