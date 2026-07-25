import type { ExtensionAPI, ProviderConfig, ProviderModelConfig } from "@earendil-works/pi-coding-agent";
import type { MessageRendererFactory } from "./widgets/widget";
import { Text, Row, Column, Button, List, bind, Card, Image, Icon, Divider, ProgressBar, CheckBox, TextField, ChoicePicker, DateTimeInput, Slider, call, formatDate, formatString, formatNumber, formatCurrency, pluralize, openUrl, and, or, not, add, subtract, multiply, divide, equals, notEquals, greaterThan, lessThan, contains, startsWith, endsWith } from "./widgets/tree";
import { scopeCtx, type Capability, type CapabilityGrant } from "./extension-capabilities";
import type { JsFetchRequestMeta, JsFetchResult } from "./js-engine/types";

export interface ExtensionHostDeps {
  getHistory: () => unknown[];
  registerCompactableType: (customType: string, keyFn: (details: unknown) => string) => void;
  /**
   * Host-mediated buffered fetch (net-host-api's `fetchBuffered`), exposed to
   * extensions as `pi.fetch` when the `network` capability is granted. Rust
   * still gates every request per-origin (via `withApproval`) at call time —
   * granting `network` only exposes the surface, not blanket egress.
   */
  netFetch?: (req: JsFetchRequestMeta, body?: Uint8Array) => Promise<JsFetchResult>;
}

const messageRenderers = new Map<string, MessageRendererFactory>();

// pi.* action methods gated behind a capability. `registerMessageRenderer` is
// handled separately below (it is also `ui`-gated, but its granted branch
// keeps the existing renderer-map override rather than a raw pass-through).
const METHOD_CAP: Record<string, Capability> = {
  registerTool: "register-tool",
  registerCommand: "register-command",
  registerProvider: "register-provider",
  unregisterProvider: "register-provider",
  registerShortcut: "ui",
  registerEntryRenderer: "ui",
};

// --- registerProvider registration-time validation -------------------------
//
// `register-provider` (above) gates the *ability* to call
// pi.registerProvider/unregisterProvider at all. It does not, on its own,
// distinguish a LOCAL provider (data never leaves the device — its transport
// is something other than pi-ai's built-in HTTP client, e.g. a custom
// `streamSimple` backed by Tauri `invoke()`) from a NETWORK-backed one (pi-ai
// makes real HTTP requests on the extension's behalf). That distinction is
// enforced here: an extension holding `register-provider` but NOT `network`
// may only register configs that carry no HTTP-transport marker.
//
// Fields enumerated from `ProviderConfig`/`ProviderModelConfig`
// (`@earendil-works/pi-coding-agent`'s `dist/core/extensions/types.d.ts`,
// structurally identical to `dist/core/provider-composer.d.ts`'s internal
// `ProviderConfigInput`):
//
// - `oauth`, `headers`, `authHeader`, `refreshModels` ALWAYS imply pi-ai's
//   own HTTP transport (an OAuth login/refresh round-trip, custom request
//   headers, an Authorization-header injection, or a live model-list refetch
//   respectively) — gated unconditionally, `streamSimple` or not.
// - `baseUrl`, `api`, `apiKey` (top-level) are HTTP-transport markers ONLY
//   when `streamSimple` is absent. When `streamSimple` IS present,
//   `validateExtensionProvider`/`composeModelProvider`
//   (`provider-composer.js`) require a placeholder `baseUrl` (its "baseUrl
//   is required when defining custom models" check) and an `apiKey`/`oauth`
//   (its "no authentication method configured" check) purely to satisfy
//   library bookkeeping — `composeModelProvider` only ever invokes the
//   extension's own `streamSimple` for a model whose `api` matches the
//   provider's `api`, never pi-ai's built-in HTTP client. So a
//   `streamSimple`-paired `baseUrl`/`api`/`apiKey` never actually causes an
//   HTTP request; it's exempt from the gate.
// - A `models[]` entry's own `baseUrl`/`api` is gated UNCONDITIONALLY, even
//   under `streamSimple`: it diverts exactly that model away from the
//   provider's `streamSimple` implementation onto pi-ai's built-in HTTP
//   client (`composeModelProvider` only calls `streamSimple` when
//   `model.api === extension.api`), so it is a real per-model escape hatch
//   into network transport that the top-level exemption must not cover.
//
// This is a GUARDRAIL against honest-but-buggy config, not a sandbox: an
// extension's own `streamSimple` body could still call `fetch` directly if
// it could reach it (it can't, on the worker's shadowed globals) or reach
// Tauri's network commands directly (Rust's `provider_hosts` allowlist is
// the actual backstop there — see docs/architecture/security.md).
const ALWAYS_NETWORK_MARKERS = ["oauth", "headers", "authHeader", "refreshModels"] as const;
const STREAM_SIMPLE_EXEMPT_MARKERS = ["baseUrl", "api", "apiKey"] as const;

function assertProviderConfigAllowedWithoutNetwork(
  extensionName: string,
  providerId: string,
  config: ProviderConfig,
): void {
  const fail = (field: string): never => {
    throw new Error(
      `extension '${extensionName}' called registerProvider("${providerId}", ...) with "${field}" set, ` +
        `which requires the 'network' capability (a local-only provider must rely solely on 'streamSimple' ` +
        `with no HTTP-transport fields)`,
    );
  };

  for (const field of ALWAYS_NETWORK_MARKERS) {
    if (config[field] !== undefined) fail(field);
  }

  const hasStreamSimple = typeof config.streamSimple === "function";
  if (!hasStreamSimple) {
    for (const field of STREAM_SIMPLE_EXEMPT_MARKERS) {
      if (config[field] !== undefined) fail(field);
    }
  }

  for (const model of config.models ?? []) {
    const m = model as ProviderModelConfig;
    if (m.baseUrl !== undefined) fail("models[].baseUrl");
    if (m.api !== undefined) fail("models[].api");
  }
}

export function wrapPiForExtension(
  extensionName: string,
  raw: ExtensionAPI,
  deps: ExtensionHostDeps = { getHistory: () => [], registerCompactableType: () => {} },
  grant: CapabilityGrant,
): ExtensionAPI {
  const wrapped = Object.create(Object.getPrototypeOf(raw)) as Record<string, unknown>;
  for (const key in raw) {
    wrapped[key] = (raw as unknown as Record<string, unknown>)[key];
  }

  const rawAny = raw as unknown as Record<string, (...args: unknown[]) => unknown>;
  const granted = (cap: Capability): boolean => grant.has(cap);
  const denied = (method: string, cap: Capability) => (): never => {
    throw new Error(`extension '${extensionName}' called ${method} without the '${cap}' capability`);
  };

  // Gate pi.* action methods. A gated-out method is replaced with a stub that
  // throws instead of reaching raw pi.
  for (const [method, cap] of Object.entries(METHOD_CAP)) {
    if (typeof rawAny[method] === "function" && !granted(cap)) {
      wrapped[method] = denied(method, cap);
    }
  }

  // `on` is always allowed (the `events:current-session` default). The runner
  // mints a fresh ctx at dispatch time and hands it straight to raw's handler
  // arg, so scoping happens by wrapping the handler we register with raw.
  wrapped["on"] = (event: unknown, handler: (event: unknown, ctx: object) => unknown) =>
    rawAny["on"]?.(event, (e: unknown, ctx: object) => handler(e, scopeCtx(ctx, grant)));

  if (granted("register-command")) {
    wrapped["registerCommand"] = (
      name: string,
      options: { handler: (args: string, ctx: object) => unknown } & Record<string, unknown>,
    ) =>
      rawAny["registerCommand"]?.(name, {
        ...options,
        handler: (args: string, ctx: object) => options.handler(args, scopeCtx(ctx, grant)),
      });
  }

  if (granted("register-tool")) {
    wrapped["registerTool"] = (
      def: { execute: (...args: unknown[]) => unknown } & Record<string, unknown>,
    ) =>
      rawAny["registerTool"]?.({
        ...def,
        // execute(toolCallId, params, signal, onUpdate, ctx) — ctx is the last arg.
        execute: (...args: unknown[]) => {
          const ctx = args[args.length - 1];
          return def.execute(...args.slice(0, -1), scopeCtx(ctx as object, grant));
        },
      });
  }

  if (granted("register-provider")) {
    // Registration-time validation: an extension holding `register-provider`
    // but not `network` may only register configs with no HTTP-transport
    // marker (see assertProviderConfigAllowedWithoutNetwork's doc comment
    // above). When `network` IS granted, every config passes unmodified —
    // the extension is trusted with real HTTP transport already.
    wrapped["registerProvider"] = (name: string, config: ProviderConfig) => {
      if (!granted("network")) {
        assertProviderConfigAllowedWithoutNetwork(extensionName, name, config);
      }
      return rawAny["registerProvider"]?.(name, config);
    };
  }

  if (granted("ui")) {
    wrapped["registerShortcut"] = (
      key: unknown,
      options: { handler: (ctx: object) => unknown } & Record<string, unknown>,
    ) =>
      rawAny["registerShortcut"]?.(key, {
        ...options,
        handler: (ctx: object) => options.handler(scopeCtx(ctx, grant)),
      });
  }

  // pi.fetch: the host-mediated buffered fetch, exposed only when `network` is
  // granted. Without it `pi.fetch` is absent entirely (not a throwing stub) —
  // a bundle calling it gets a plain "pi.fetch is not a function".
  if (granted("network") && deps.netFetch) {
    wrapped["fetch"] = deps.netFetch;
  }

  wrapped["registerMessageRenderer"] = granted("ui")
    ? (customType: string, renderer: MessageRendererFactory): void => {
        if (messageRenderers.has(customType)) {
          console.warn(
            `[pidroid] extension '${extensionName}' re-registered renderer for '${customType}' (last-write-wins).`,
          );
        }
        messageRenderers.set(customType, renderer);
      }
    : denied("registerMessageRenderer", "ui");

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
