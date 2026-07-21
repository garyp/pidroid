import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import type { MessageRendererFactory } from "./widgets/widget";
import { Text, Row, Column, Button, List, bind, Card, Image, Icon, Divider, ProgressBar, CheckBox, TextField, ChoicePicker, DateTimeInput, Slider, call, formatDate, formatString, formatNumber, formatCurrency, pluralize, openUrl, and, or, not, add, subtract, multiply, divide, equals, notEquals, greaterThan, lessThan, contains, startsWith, endsWith } from "./widgets/tree";

export interface ExtensionHostDeps {
  getHistory: () => unknown[];
  registerCompactableType: (customType: string, keyFn: (details: unknown) => string) => void;
}

const messageRenderers = new Map<string, MessageRendererFactory>();

export function wrapPiForExtension(
  extensionName: string,
  raw: ExtensionAPI,
  deps: ExtensionHostDeps = { getHistory: () => [], registerCompactableType: () => {} },
): ExtensionAPI {
  const wrapped = Object.create(Object.getPrototypeOf(raw)) as Record<string, unknown>;
  for (const key in raw) {
    wrapped[key] = (raw as unknown as Record<string, unknown>)[key];
  }

  wrapped["registerMessageRenderer"] = (customType: string, renderer: MessageRendererFactory): void => {
    if (messageRenderers.has(customType)) {
      console.warn(
        `[pidroid] extension '${extensionName}' re-registered renderer for '${customType}' (last-write-wins).`,
      );
    }
    messageRenderers.set(customType, renderer);
  };

  // Expose A2UI tree builders and a live session-history accessor on pi.ui
  // so user-installed CJS extension bundles can build widget trees without
  // importing Node modules. Widget implementations (e.g. ChecklistWidget) are
  // intentionally NOT exposed here — extensions should import them directly or
  // bundle their own widget logic.
  wrapped["ui"] = {
    Text,
    Row,
    Column,
    Button,
    List,
    bind,
    // Phase 2 display-catalog additions
    Card,
    Image,
    Icon,
    Divider,
    ProgressBar,
    // Phase 3 interactive input additions
    CheckBox,
    TextField,
    ChoicePicker,
    DateTimeInput,
    Slider,
    // Phase 5 function-call expression helpers
    call,
    formatDate,
    formatString,
    formatNumber,
    formatCurrency,
    pluralize,
    openUrl,
    // Boolean, arithmetic, comparison, and string predicate helpers
    and,
    or,
    not,
    add,
    subtract,
    multiply,
    divide,
    equals,
    notEquals,
    greaterThan,
    lessThan,
    contains,
    startsWith,
    endsWith,
    history: () => deps.getHistory(),
    registerCompactableType: <T>(customType: string, keyFn: (details: T) => string) =>
      deps.registerCompactableType(customType, keyFn as (details: unknown) => string),
  };

  return wrapped as unknown as ExtensionAPI;
}

export function takeRegisteredRenderers(): Array<[string, MessageRendererFactory]> {
  return [...messageRenderers.entries()];
}

/**
 * Clears the module-level renderer registry. Called by OPFSResourceLoader
 * before every loadExtensionsAsync() run (initial boot and every later
 * session replacement) so re-registering the same renderers doesn't trip the
 * "last-write-wins" warning below. Also used by tests to isolate state.
 */
export function resetRegisteredRenderers(): void {
  messageRenderers.clear();
}
