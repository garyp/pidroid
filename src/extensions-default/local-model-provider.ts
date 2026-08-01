/**
 * local-model-provider — registers PiDroid's on-device LiteRT-LM models as a
 * `pi.registerProvider()` custom-streaming provider (`pidroid-local`).
 *
 * Wires together Task 6's static catalog (`src/local-llm/catalog.ts`) and
 * Task 7's pure adapters (`src/agent/local-llm/request-mapping.ts`,
 * `event-adapter.ts`) with the two guest-js plugins
 * (`@pidroid/plugin-local-llm`, `@pidroid/plugin-file-downloader`) via
 * `streamSimple` — the DOCUMENTED custom-streaming-API extension path (see
 * `node_modules/@earendil-works/pi-coding-agent/docs/custom-provider.md`
 * "Custom Streaming API"), same sanctioned-path rationale as
 * `anthropic-oauth-provider.ts`.
 *
 * Uses the closed-over-deps factory shape:
 * `localModelProviderFactory(deps) => (pi: ExtensionAPI) => void`, matching
 * `anthropic-oauth-provider.ts` and `net-host-api.ts`'s `InvokeFn` DI
 * pattern (`type InvokeFn = typeof tauriInvoke`, type-only import so no
 * runtime dependency on the module is introduced beyond what's actually
 * used). `invoke` is injected so tests can drive the plugin's wire protocol
 * without a real Tauri IPC bridge; `Channel` is imported directly (like
 * `llm-fetch.ts` and the guest-js plugins themselves do) because it carries
 * no state worth mocking beyond its `onmessage` setter — tests `vi.mock`
 * `@tauri-apps/api/core`'s `Channel` export with a minimal fake, the same
 * pattern `tests/llm-fetch.test.ts` already uses.
 *
 * ---------------------------------------------------------------------------
 * MANDATORY DESIGN DECISIONS (Task 7 review; see task-8-report.md):
 *
 * 1. `api`: the plan's "api omitted" note is wrong in practice —
 *    `event-adapter.ts`'s `pumpEventsToStream` copies `model.api` into the
 *    REQUIRED `AssistantMessage.api` field, and `pi-coding-agent`'s
 *    `composeModelProvider` only routes to our `streamSimple` when
 *    `model.api === extension.api` (`provider-composer.js`,
 *    `validateExtensionProvider` also THROWS "api is required when
 *    registering streamSimple" if omitted). `pi-ai`'s `Api` type is
 *    `KnownApi | (string & {})` (`types.d.ts`), so the custom string below
 *    is type-legal and was verified against that declaration.
 *
 * 2. Settle-on-reject: if `invoke("plugin:local-llm|generate", ...)` (or the
 *    lazy `load_model` call before it) REJECTS before any wire event ever
 *    arrives — model file missing, `UNSUPPORTED_PLATFORM` on desktop, or any
 *    other native-engine failure — nothing else would ever settle the
 *    `AssistantMessageEventStream`, and the agent loop would hang forever
 *    waiting for a `done`/`error` event. The `try/catch` around the whole
 *    generate path below always calls the adapter's returned handler with an
 *    `{ type: "error", message }` event on any throw, translating the
 *    Rust-side `UNSUPPORTED_PLATFORM: ...` prefix (see
 *    `src-tauri/plugins/tauri-plugin-local-llm/src/desktop.rs`) to
 *    `DESKTOP_UNSUPPORTED_MESSAGE`, and everything else (there is no stable,
 *    parseable error code for a missing/corrupt model file coming back
 *    through the Kotlin host — see `LocalLlmPlugin.kt`'s generic
 *    `invoke.reject(describe(t))`) to `DOWNLOAD_FIRST_MESSAGE`, which is
 *    also correct for the far more common case: an unpinned or
 *    not-yet-downloaded catalog entry.
 *
 * 3. `temperature`: `SimpleStreamOptions extends StreamOptions`, which
 *    carries `temperature?: number` (`pi-ai/dist/types.d.ts`). Routed into
 *    `ToLocalLlmRequestOptions.temperature` -> `LocalLlmRequest.temperature`
 *    (small addition to `request-mapping.ts`, with its own test).
 *
 * 4. `requestId` uniqueness: minted fresh via `crypto.randomUUID()` on every
 *    `streamSimple` call (NOT reused across retries/calls) — see
 *    `mintRequestId`'s doc comment at the call site below for the
 *    uniqueness contract this satisfies (the Kotlin host derives tool-call
 *    ids from `requestId`, and `cancelGeneration` keys cancellation on it).
 *    `options.signal` is wired to `plugin:local-llm|cancel_generation`.
 * ---------------------------------------------------------------------------
 * FIX ROUND 1 (review of the initial implementation):
 *
 * A. Abort during (or immediately after) the lazy `load_model` call used to
 *    fall through to `generate` unconditionally — `cancelOnAbort` was wired
 *    up but calling it while `load_model` was still in flight is a no-op
 *    (`LiteRtLmEngineHost.kt`'s cancellation keys off a `requestId` that the
 *    native side has never seen yet, since `generate` hadn't been invoked).
 *    Model load is the multi-second operation users are most likely to
 *    cancel, so `streamSimple` now checks `options?.signal?.aborted` TWICE:
 *    before calling `ensureModelLoaded` at all (skip the load entirely), and
 *    again right after it resolves, before the `generate` invoke. Either
 *    check short-circuits through the SAME settle-on-reject path as any
 *    other failure (`handleEvent({ type: "error", ... })`) — not a separate
 *    settle mechanism — so `event-adapter.ts`'s own `signal?.aborted` check
 *    still does the "aborted" vs. "error" `stopReason` discrimination.
 *
 * B. Hand-rolled `invoke()` calls, not the guest-js exports: see the doc
 *    comment directly above `ensureModelLoaded`/the `generate` call site.
 * ---------------------------------------------------------------------------
 * FIX ROUND 2 (whole-branch review, finding C1):
 *
 * C. The abort listener's lifetime is bounded by the STREAM, not by the
 *    `generate` invoke. `LocalLlmPlugin.kt`'s `generate` resolves its
 *    `Invoke` as soon as the decode coroutine is *launched*, so detaching
 *    the listener in a `finally` around `await invoke(...)` (as the original
 *    implementation did) left the listener attached for roughly one IPC
 *    round-trip — never for the multi-second decode a user actually presses
 *    Stop during. `onWireEvent` now detaches on the terminal `done`/`error`
 *    wire event instead; the invoke's rejection path detaches through that
 *    same funnel. See `onWireEvent`'s own doc comment at the call site.
 * ---------------------------------------------------------------------------
 */
import type { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { Channel } from "@tauri-apps/api/core";
import type { ExtensionAPI, ExtensionFactory } from "@earendil-works/pi-coding-agent";
import {
  createAssistantMessageEventStream,
  type AssistantMessageEventStream,
  type Context,
  type Model,
  type SimpleStreamOptions,
} from "@earendil-works/pi-ai";
import type { LlmEvent } from "@pidroid/plugin-local-llm";
import {
  LOCAL_MODEL_CATALOG,
  isPinned,
  modelRelativePath,
  runtimeForSlot,
  type LocalModelEntry,
  type LocalLlmRuntime,
} from "../local-llm/catalog";
import { selectArtifact, type DeviceSoc } from "../local-llm/select-variant";
import { modelFileKeepPaths } from "../local-llm/orphan-sweep";
import { LOCAL_LLM_PROVIDER_ID } from "../local-llm/provider-id";
import { toLocalLlmRequest } from "../agent/local-llm/request-mapping";
import { pumpEventsToStream } from "../agent/local-llm/event-adapter";

/** Same DI shape as `net-host-api.ts`'s `InvokeFn` — the worker's proxied
 * `@tauri-apps/api/core` `invoke` (patched by `worker-tauri-proxy.ts` so it
 * works from inside the worker), injected rather than imported so tests can
 * substitute a scripted mock. */
export type InvokeFn = typeof tauriInvoke;

export interface LocalModelProviderDeps {
  invoke: InvokeFn;
  /** Reads the current `preferHardwareAcceleratedModels` app preference
   * synchronously from the worker's own settings storage. The worker is the
   * source of truth for this setting — Pi RPC's
   * `set_prefer_hardware_accelerated_models` handler persists it directly
   * via `OPFSSettingsStorage` (`src/agent/opfs-settings-storage.ts`), which
   * runs INSIDE the worker — so, unlike `setLlmActiveProvider`, no
   * cross-realm mirroring is needed here. */
  getPreferHardwareModels: () => boolean;
}

/** Registered provider id — shows up as `pidroid-local` in `models.json`
 * overrides, `list_models`, and the Settings model picker. Defined in the shared
 * `local-llm` domain layer (see `provider-id.ts`) so the main-thread UI can match
 * against it without importing from this worker-side extension module; re-exported
 * here for the provider's own callers. */
export { LOCAL_LLM_PROVIDER_ID };

/** Custom `Api` string (see design decision 1 above). Not one of pi-ai's
 * `KnownApi` values — legal because `Api = KnownApi | (string & {})`. */
export const LOCAL_LLM_API = "pidroid-local";

/** Surfaced when the catalog entry backing `model.id` is unpinned (no known
 * download) or its file isn't present on disk (native-engine load/generate
 * rejection with no stable, parseable "missing file" error code). */
export const DOWNLOAD_FIRST_MESSAGE = "Download this model in Settings → Local model";

/** Surfaced when `invoke()` rejects with the Rust `desktop.rs` stub's
 * `UNSUPPORTED_PLATFORM: ...` message (local-llm is Android-only in v1). */
export const DESKTOP_UNSUPPORTED_MESSAGE = "On-device models require Android";

const UNSUPPORTED_PLATFORM_PREFIX = "UNSUPPORTED_PLATFORM";

/** Modes for LiteRT-LM's `enableConversationConstrainedDecoding` flag. */
export type ConstrainedDecodingMode = "auto" | "on" | "off";

/**
 * Current constrained-decoding mode, set from the Settings UI over Pi RPC
 * (`set_local_llm_constrained_decoding`).
 *
 * Module-scoped rather than threaded through `localModelProviderFactory` for
 * the same reason `llm-fetch.ts`'s `setLlmActiveProvider` is: the extension
 * factory is re-created on every /clear|switch|fork, so a value captured at
 * construction time would be silently reset by an unrelated session action.
 * `"auto"` — the Kotlin host's pre-existing tools-present heuristic — is the
 * default, so a worker that has never heard from the UI behaves exactly as it
 * did before this knob existed.
 */
let constrainedDecodingMode: ConstrainedDecodingMode = "auto";

export function setLocalLlmConstrainedDecoding(mode: ConstrainedDecodingMode): void {
  constrainedDecodingMode = mode;
}

export function getLocalLlmConstrainedDecoding(): ConstrainedDecodingMode {
  return constrainedDecodingMode;
}

/** Modes for LiteRT-LM's `ExperimentalFlags.enableSpeculativeDecoding` flag
 * (MTP / multi-token prediction). See
 * docs/architecture/local-llm.md § "Speculative decoding (MTP) knob". */
export type SpeculativeDecodingMode = "auto" | "on" | "off";

/**
 * Current speculative-decoding force mode, set from the Settings UI over Pi
 * RPC (`set_local_llm_speculative_decoding`). Module-scoped for the same
 * reason `constrainedDecodingMode` is (see its doc comment above) — read at
 * `load_model` time, not per-request, since LiteRT-LM applies this flag at
 * Engine creation.
 */
let speculativeDecodingMode: SpeculativeDecodingMode = "auto";

export function setLocalLlmSpeculativeDecoding(mode: SpeculativeDecodingMode): void {
  speculativeDecodingMode = mode;
}

export function getLocalLlmSpeculativeDecoding(): SpeculativeDecodingMode {
  return speculativeDecodingMode;
}

/** Surfaced when `options.signal` was already aborted before (or during)
 * the lazy model load, i.e. before `generate` was ever invoked — see fix
 * round 1 design note A. `event-adapter.ts`'s `pumpEventsToStream` reads
 * `signal?.aborted` itself when handling this event, so it labels the
 * resulting `AssistantMessageEvent`'s `stopReason` `"aborted"` rather than
 * `"error"` even though the message text is the same shape as any other
 * error event. */
const ABORTED_MESSAGE = "Generation cancelled";

/** Placeholder `baseUrl` — `streamSimple` intercepts every request for this
 * provider (see `provider-composer.js`'s `model.api === extension.api`
 * dispatch) so this value is never dereferenced. It still has to be a
 * non-empty string: `applyExtension` in `provider-composer.js` throws
 * `"baseUrl" is required when defining custom models` for a brand-new
 * provider (no `base`/`defaults` to inherit one from) when `config.models`
 * is set and `config.baseUrl` is missing. */
const PLACEHOLDER_BASE_URL = "local://pidroid-local";

/** Placeholder `apiKey` — never read; `streamSimple` never performs HTTP
 * auth of any kind. Still required: `composeModelProvider` throws `"no
 * authentication method configured"` unless at least one of `apiKey`/`oauth`
 * is present, and without it the provider would also show as "not
 * configured" in `list_provider_api_keys` (`ModelRuntime.hasConfiguredAuth`)
 * even though there's nothing to configure. */
const PLACEHOLDER_API_KEY = "unused-local-model-has-no-remote-auth";

/**
 * Collapses pi-ai's graded thinking-level picker to the two states LiteRT-LM
 * actually has. `enable_thinking` (docs/architecture/local-llm.md "Thinking
 * is a setting") is a boolean prompt-template variable — "the graded levels
 * (minimal/low/medium/high) are all equivalent here" — and
 * `local-model-provider.ts`'s own `enableThinking` derivation below already
 * treats every non-"off" level identically. Without this map,
 * `getSupportedThinkingLevels` falls back to the full 7-level default (any
 * level not explicitly nulled survives), so Settings offered "medium" vs
 * "high" as if they were distinct — a distinction the wire protocol has no
 * way to honor. Nulling `minimal`/`low`/`high` leaves exactly `off` and
 * `medium` as the two selectable states; `xhigh`/`max` are excluded by
 * pi-ai's own default (opt-in only, unmapped here).
 */
const LOCAL_LLM_THINKING_LEVEL_MAP = { minimal: null, low: null, high: null } as const;

/** Output-token cap advertised to pi-ai's UI/context-usage accounting only.
 * `LocalLlmRequest.maxTokens` is accepted-then-ignored by the Kotlin host
 * (see `event-adapter.ts`'s "done" mapping-decision doc comment — the wire
 * protocol has no `"length"` stop reason), so this is a display value, not
 * an enforced cap. */
const ADVERTISED_MAX_TOKENS = 4096;

function joinDownloadsPath(downloadsRoot: string, relativePath: string): string {
  return `${downloadsRoot.replace(/\/+$/, "")}/${relativePath}`;
}

/** Substring of the message `LlmEngineHost.kt`'s `load()` throws when
 * `speculativeDecoding == "on"` AND its `Capabilities` probe has
 * DEFINITIVELY determined the model file lacks an MTP head (fail-fast path,
 * not the generic `Engine.initialize()` failure — see that file's `load()`
 * KDoc). This exact string survives verbatim through `describe(t)` ->
 * `invoke.reject(...)` -> the JS rejection's `.message`. */
const MTP_UNSUPPORTED_MARKER = "does not support speculative decoding";

/** Surfaced when a `load_model`/`generate` rejection's message contains
 * `MTP_UNSUPPORTED_MARKER`. Hoisted to a single named constant so
 * `describeLoadError` (the chat path, via `toReadableStreamError`) and
 * `loadEntryNow`'s own catch block (see below) reference the SAME
 * definition instead of two copies that could drift. */
const MTP_UNSUPPORTED_MESSAGE =
  "This model doesn't support MTP (multi-token prediction). Switch " +
  '"Speculative decoding" to Auto or Off in Settings → Local model.';

/**
 * Extracts a readable error message from any `load_model`/`generate`
 * failure for the CHAT path (`toReadableStreamError`, i.e. the lazy
 * mid-chat load inside `streamSimple`). Its non-MTP-marker fallback,
 * `DOWNLOAD_FIRST_MESSAGE`, is correct there because that path's caller
 * (`streamSimple`) already short-circuits unpinned/not-yet-downloaded
 * entries before ever calling `invoke()` — so by the time this function
 * runs, "download this model" is still the best guess for an
 * unrecognized native-engine failure.
 *
 * Do NOT reuse this for `loadEntryNow`: that path is only ever reachable
 * for an already-downloaded, pinned entry (see its own doc comment), so
 * the same fallback would be actively wrong there. `loadEntryNow` has its
 * own catch block with its own fallback message instead.
 *
 * Takes the failing entry's `runtime`: `UNSUPPORTED_PLATFORM` is a real
 * desktop-unsupported signal only for `litert-lm` (`desktop.rs`'s stub
 * rejects EVERY litert-lm call outright on non-Android). llama.cpp DOES run
 * on desktop — see `engine.rs`'s `LLAMA_CPP_UNSUPPORTED_TARGET` (only ever
 * compiled in for a target outside the llama.cpp dependency table, in
 * practice iOS only, which PiDroid does not ship), which happens to share
 * the same `"UNSUPPORTED_PLATFORM: ..."` string prefix as litert-lm's
 * desktop stub even though it means something entirely different (a
 * build-target gate, not "this whole runtime is Android-only") — so an
 * `UNSUPPORTED_PLATFORM`-prefixed rejection for a `llama-cpp` entry must NOT
 * be mislabelled "On-device models require Android"; it falls through to
 * the same DOWNLOAD_FIRST_MESSAGE fallback as any other unrecognized
 * failure.
 */
function describeLoadError(err: unknown, runtime: LocalLlmRuntime): string {
  const message = err instanceof Error ? err.message : String(err);
  if (message.includes(MTP_UNSUPPORTED_MARKER)) {
    return MTP_UNSUPPORTED_MESSAGE;
  }
  return runtime === "litert-lm" && message.startsWith(UNSUPPORTED_PLATFORM_PREFIX)
    ? DESKTOP_UNSUPPORTED_MESSAGE
    : DOWNLOAD_FIRST_MESSAGE;
}

/**
 * Extracts a readable error message from any `streamSimple` failure —
 * either the lazy `load_model` call or `generate` itself rejecting before a
 * single wire event arrived. See design decision 2 above.
 */
function toReadableStreamError(err: unknown, runtime: LocalLlmRuntime): string {
  return describeLoadError(err, runtime);
}

/** Result of an explicit "Load now" attempt (`LocalModelSection.tsx`'s
 * button, via the `load_local_model` Pi RPC command) — mirrors, but is
 * deliberately separate from, `streamSimple`'s settle-on-reject event shape:
 * this is a direct request/response, not a stream. */
export type LoadEntryNowResult =
  | { ok: true; activeBackend: string; supportsSpeculativeDecoding?: boolean }
  | { ok: false; error: string };

/** Extension factory + two escape hatches into the CURRENT session's
 * extension-runtime closure, for callers outside it (Pi RPC command
 * handlers) — see `resetLoadedModel`'s doc comment below for why this
 * pattern exists, and `loadEntryNow`'s own doc comment for why it needs the
 * same pattern. */
export type LocalModelExtensionFactory = ExtensionFactory & {
  resetLoadedModel: () => void;
  loadEntryNow: (entryId: string) => Promise<LoadEntryNowResult>;
};

/**
 * Downloads-root-relative directory this extension owns for on-device model
 * files. The file-downloader plugin is model-agnostic; this is the subtree the
 * local-model feature writes into (`models/<id>/<soc>/model.litertlm`) and the
 * one it asks the plugin to reclaim orphans from.
 */
const MODELS_DIR = "models";

/**
 * One-time-per-worker reclamation of orphaned on-device model files, owned by
 * THIS extension (not the runtime). Resolves the device SoC (so hardware
 * variants for this device are kept), derives the catalog keep-set
 * (`modelFileKeepPaths` — both preferHardware variants of every entry), and asks
 * the file-downloader plugin's generic sweep to delete everything else under the
 * extension's `models/` subtree (`plugin:file-downloader|sweep_orphaned_files`).
 * The plugin additionally preserves any live download's file/temp from its own
 * request store, so this only ever reclaims genuinely untracked leftovers — big
 * files from earlier on-disk naming schemes, removed catalog entries, other
 * devices' SoC variants.
 *
 * Fired fire-and-forget by `localModelProviderFactory` when the extension is
 * instantiated (see there) — the runtime knows nothing about it. Swallows every
 * error — a failed sweep just leaves the disk untouched and never blocks
 * startup. No-op on desktop (the plugin's desktop stub returns `deleted: 0`).
 * Exported for unit testing.
 */
export async function sweepOrphanedModelFiles(deps: Pick<LocalModelProviderDeps, "invoke">): Promise<void> {
  try {
    let deviceSoc: DeviceSoc | null;
    try {
      deviceSoc = await deps.invoke<DeviceSoc>("plugin:local-llm|get_device_soc");
    } catch (e) {
      // Fail-safe: the keep-set is device-SoC-specific, so a FAILED probe (as
      // distinct from a legitimately resolved `null` on a non-Android / <API-31
      // device, which is handled below) means we can't tell which hardware
      // variant this device should keep. Sweeping with a portable-only keep-set
      // would delete a still-valid hardware build, so skip this boot entirely
      // rather than delete on incomplete knowledge.
      console.warn(`[local-model] orphaned-model-file sweep skipped: device SoC probe failed: ${String(e)}`);
      return;
    }
    // A resolved `null` (non-Android / low API) legitimately means "no hardware
    // variant" — proceed with the portable-only keep-set that yields.
    const keepPaths = modelFileKeepPaths(LOCAL_MODEL_CATALOG, deviceSoc);
    const res = await deps.invoke<{ deleted: number }>("plugin:file-downloader|sweep_orphaned_files", {
      relativeDir: MODELS_DIR,
      keepPaths,
    });
    if (res?.deleted) console.log(`[local-model] reclaimed ${res.deleted} orphaned model file(s)`);
  } catch (e) {
    console.warn(`[local-model] orphaned-model-file sweep skipped: ${String(e)}`);
  }
}

export function localModelProviderFactory(deps: LocalModelProviderDeps): LocalModelExtensionFactory {
  // Mutable slot, updated by whichever session's extension-factory
  // invocation ran MOST RECENTLY (loadExtensionsAsync calls the function
  // below fresh on every /clear, session switch, or fork — see that
  // function's own doc comment). `resetLoadedModel` (returned below) always
  // resets the CURRENTLY ACTIVE session's `loadedModelId`, whichever one
  // that is, without changing the existing per-session reset-on-rebuild
  // behavior at all.
  let resetCurrentSessionLoadedModel: (() => void) | null = null;
  let loadEntryNowCurrentSession: ((entryId: string) => Promise<LoadEntryNowResult>) | null = null;

  // Cached once per worker lifetime — device SoC fields never change at
  // runtime (mirrors LocalModelSection.tsx's own boot-time getDeviceSoc()
  // caching). `undefined` = not yet fetched; `null` = fetch attempted and
  // failed (or non-Android) — selectArtifact always falls back to portable
  // in that case, same "never blocks" contract as the UI side.
  let cachedDeviceSoc: DeviceSoc | null | undefined;

  async function resolveDeviceSoc(): Promise<DeviceSoc | null> {
    if (cachedDeviceSoc !== undefined) return cachedDeviceSoc;
    try {
      cachedDeviceSoc = await deps.invoke<DeviceSoc>("plugin:local-llm|get_device_soc");
    } catch {
      cachedDeviceSoc = null;
    }
    return cachedDeviceSoc;
  }

  // The extension owns its on-device model storage, so it owns cleaning up
  // orphans in it — once per worker, when it is instantiated (this factory is
  // built exactly once per worker by the runtime, which knows nothing about the
  // sweep). Fire-and-forget: it must not delay boot and swallows its own errors.
  void sweepOrphanedModelFiles(deps);

  const extensionFactory: ExtensionFactory = (pi: ExtensionAPI): void => {
    // Which (model id, soc slot) is currently loaded into the native engine,
    // if any — `"<entry.id>:<soc>"`, not just entry.id, since switching
    // between two ALREADY-DOWNLOADED slots for the SAME entry (the new
    // instant-switch case) must still trigger a reload; the Kotlin host's
    // load_model unloads whatever engine was previously loaded, so a scalar
    // "currently loaded key" (not a cache/set) still matches that
    // one-engine-at-a-time reality. Closed over per extension-factory
    // instance (recreated on every /clear|switch|fork) so a fresh worker
    // always reloads on its first generate.
    let loadedModelKey: string | null = null;
    resetCurrentSessionLoadedModel = () => {
      loadedModelKey = null;
    };

    /**
     * Lazily loads `entry`'s CURRENTLY PREFERRED variant into the native
     * engine — only when it isn't already the loaded slot. Resolves the
     * slot the exact same way the UI does: `selectArtifact(entry,
     * deviceSoc, preferHardware)`, reading `preferHardware` fresh from
     * `deps.getPreferHardwareModels()` on every call (not cached) so a
     * toggle made after this session's extension factory was built is
     * always picked up on the next generate. Only ever called for a PINNED
     * entry (checked by the caller); an unpinned entry short-circuits
     * before this is reached.
     *
     * Calls `plugin:file-downloader|get_downloads_root` and
     * `plugin:local-llm|load_model` directly via `deps.invoke` rather than
     * the guest-js `getDownloadsRoot()`/`loadModel()` exports
     * (`@pidroid/plugin-file-downloader`, `@pidroid/plugin-local-llm`)
     * those modules provide: the guest-js helpers import `invoke` directly
     * from `@tauri-apps/api/core` at module scope (no DI seam), so they
     * can't be swapped for a scripted test double the way `deps.invoke` can
     * (see the `InvokeFn`/`net-host-api.ts` precedent in the file's top doc
     * comment). This hand-rolls the same command names/argument shapes —
     * `"plugin:file-downloader|get_downloads_root"`,
     * `"plugin:local-llm|load_model"` with `{ modelPath, backend,
     * speculativeDecoding }` — as a DUPLICATE of the contract already
     * defined in those guest-js files; keep the two in sync if either
     * command's name or argument shape ever changes. `loadEntryNow` below is
     * a SECOND call site sharing this same duplicated-contract concern —
     * check both places.
     *
     * Takes `onSlotResolved`, called SYNCHRONOUSLY the moment the slot's
     * runtime is known — before the `load_model` invoke that can reject. A
     * caller that needs to describe a load (or the `generate` call that
     * follows it) failing can use it to capture the right per-slot runtime
     * for `toReadableStreamError` instead of falling back to the parent
     * entry's. This can't instead be a return value: a rejected promise
     * never reaches a `return` statement, so a caller relying on the
     * resolved value alone would lose it on exactly the failure path that
     * needs it most (see this function's own call site in `streamSimple`).
     */
    async function ensureModelLoaded(
      entry: LocalModelEntry & { fileName: string },
      onSlotResolved?: (runtime: LocalLlmRuntime) => void,
    ): Promise<void> {
      const preferHardware = deps.getPreferHardwareModels();
      const deviceSoc = await resolveDeviceSoc();
      // Non-null: entry is pinned (guaranteed by the caller), which
      // guarantees selectArtifact's portable fallback.
      const preferred = selectArtifact(entry, deviceSoc, preferHardware)!;
      // Fix round 1 (Task 9 review, Important 2): the SLOT's own runtime,
      // not `entry.runtime` — `modelPath` below is already computed per slot
      // via `modelRelativePath` -> `runtimeForSlot`, so a variant whose
      // runtime differs from its parent entry's (see `runtimeForSlot`'s doc
      // comment in ../local-llm/catalog) previously shipped a `.gguf` path
      // together with `runtime: "litert-lm"` (or vice versa) — when that
      // mismatch resolves to the `llama-cpp` engine, its magic-byte assertion
      // then fails at load; when it resolves to `litert-lm`, Kotlin has no
      // equivalent check and fails opaquely inside LiteRT-LM instead.
      // `slotRuntime` is the single source both the path and the payload's
      // `runtime`/`contextSize` now read from, so the two can never disagree
      // again.
      const slotRuntime = runtimeForSlot(entry, preferred.soc);
      onSlotResolved?.(slotRuntime);
      // Includes the slot's runtime, not just id + soc: switching between two
      // catalog entries that happen to share an id/soc pairing but differ in
      // runtime (should never happen for the SAME id today, but the key must
      // still be correct in principle) must still trigger a reload, since the
      // native engine slot is keyed by runtime too (see engine.rs's
      // cross-runtime swap). Using `slotRuntime` here (rather than
      // `entry.runtime`) is a no-op for the "portable" slot — `runtimeForSlot`
      // returns `entry.runtime` there by definition — and only changes
      // anything for a non-portable slot whose variant declares its own
      // runtime, which is exactly the case this key must get right.
      const modelKey = `${entry.id}:${preferred.soc}:${slotRuntime}`;
      if (loadedModelKey === modelKey) return;
      const { path: downloadsRoot } = await deps.invoke<{ path: string }>("plugin:file-downloader|get_downloads_root");
      const modelPath = joinDownloadsPath(downloadsRoot, modelRelativePath(entry, preferred.soc));
      await deps.invoke("plugin:local-llm|load_model", {
        modelPath,
        backend: "auto",
        runtime: slotRuntime,
        // n_ctx is a llama.cpp load parameter; a .litertlm artifact bakes its
        // cache_length in at conversion time, so sending one for litert-lm
        // would imply a knob that does not exist. Gated on the SLOT's
        // runtime (see above) — `contextWindow` itself stays an entry-level
        // field (no per-variant override exists in the catalog schema), so
        // only the gating condition, not the value, is per-slot.
        contextSize: slotRuntime === "llama-cpp" ? entry.contextWindow : undefined,
        speculativeDecoding: speculativeDecodingMode,
      });
      loadedModelKey = modelKey;
    }

    /**
     * Explicit, non-lazy load — the "Load now" button's Pi RPC target
     * (`load_local_model`). Shares `loadedModelKey`/`deps.invoke` with
     * `ensureModelLoaded` above (same closure) so the two never disagree
     * about what's currently loaded. Never throws: every failure becomes
     * `{ ok: false, error }` so the RPC round trip always resolves with a
     * result, matching `LoadEntryNowResult`'s contract.
     */
    async function loadEntryNow(entryId: string): Promise<LoadEntryNowResult> {
      const entry = LOCAL_MODEL_CATALOG.find((candidate) => candidate.id === entryId);
      if (!entry || !isPinned(entry)) {
        return { ok: false, error: "Model is not downloaded." };
      }
      // Fix round 4 (final-fix wave, Fix 4): defaults to the parent entry's
      // runtime so an error thrown BEFORE `runtimeForSlot` resolves below
      // (e.g. `get_downloads_root` failing) still has something to report
      // with — overwritten with the real SLOT runtime the moment it's known,
      // same as `ensureModelLoaded`'s returned value serves `streamSimple`.
      let slotRuntimeForError: LocalLlmRuntime = entry.runtime;
      try {
        const preferHardware = deps.getPreferHardwareModels();
        const deviceSoc = await resolveDeviceSoc();
        // Non-null: isPinned(entry) guarantees selectArtifact's portable fallback.
        const preferred = selectArtifact(entry, deviceSoc, preferHardware)!;
        // Fix round 1 (Task 9 review, Important 2): same per-slot resolution
        // as ensureModelLoaded above — see its comment.
        const slotRuntime = runtimeForSlot(entry, preferred.soc);
        slotRuntimeForError = slotRuntime;
        // Same runtime-qualified key as ensureModelLoaded above — see its
        // comment.
        const modelKey = `${entry.id}:${preferred.soc}:${slotRuntime}`;
        const { path: downloadsRoot } = await deps.invoke<{ path: string }>("plugin:file-downloader|get_downloads_root");
        const modelPath = joinDownloadsPath(downloadsRoot, modelRelativePath(entry, preferred.soc));
        const result = await deps.invoke<{ activeBackend: string; supportsSpeculativeDecoding?: boolean }>(
          "plugin:local-llm|load_model",
          {
            modelPath,
            backend: "auto",
            runtime: slotRuntime,
            contextSize: slotRuntime === "llama-cpp" ? entry.contextWindow : undefined,
            speculativeDecoding: speculativeDecodingMode,
          },
        );
        loadedModelKey = modelKey;
        return { ok: true, ...result };
      } catch (err) {
        // Deliberately NOT `describeLoadError` here (see that function's doc
        // comment): `loadEntryNow` is only ever called for a PINNED,
        // already-downloaded entry (the "Load now" button only renders once
        // an entry is `ready`), so `describeLoadError`'s generic fallback —
        // `DOWNLOAD_FIRST_MESSAGE`, "Download this model in Settings" — would
        // be actively misleading and could push a user to delete/re-download
        // a fine multi-hundred-MB file for no reason. This catch keeps the
        // two recognizable failure modes (MTP-unsupported, desktop) but gives
        // any other failure its own message instead.
        //
        // Same runtime gate as `describeLoadError` above (fix round 1,
        // Important 2): `UNSUPPORTED_PLATFORM` only means "desktop is
        // unsupported" for litert-lm — llama.cpp runs on desktop, so an
        // UNSUPPORTED_PLATFORM-prefixed rejection for a llama-cpp entry must
        // fall through to the generic "Load failed" message instead.
        //
        // Fix round 4 (final-fix wave, Fix 4): reads `slotRuntimeForError`
        // (the resolved SLOT runtime), not `entry.runtime` — the fourth and
        // final instance of the per-slot-runtime bug family closed on this
        // branch; a variant whose runtime differs from its parent entry's
        // must not have desktop-unsupported errors mislabelled using the
        // wrong runtime's gate.
        const message = err instanceof Error ? err.message : String(err);
        if (message.includes(MTP_UNSUPPORTED_MARKER)) return { ok: false, error: MTP_UNSUPPORTED_MESSAGE };
        if (slotRuntimeForError === "litert-lm" && message.startsWith(UNSUPPORTED_PLATFORM_PREFIX)) {
          return { ok: false, error: DESKTOP_UNSUPPORTED_MESSAGE };
        }
        return { ok: false, error: `Load failed: ${message}` };
      }
    }
    loadEntryNowCurrentSession = loadEntryNow;

    function streamSimple(
      model: Model<any>,
      context: Context,
      options?: SimpleStreamOptions,
    ): AssistantMessageEventStream {
      const stream = createAssistantMessageEventStream();
      // Set once `generate` has been invoked, so `onEarlyStop` can cancel the
      // decode it started. Null before that point: the native side has never
      // seen `requestId` yet, so a cancel would be a no-op (same reasoning as
      // fix round 1 note A's pre-`generate` abort checks).
      let cancelActiveGeneration: (() => void) | null = null;
      const handleEvent = pumpEventsToStream(model, stream, {
        signal: options?.signal,
        // FIX ROUND 3: the model emitted its own end-of-turn token as literal
        // text, which means the `.litertlm` artifact's stop-token set did not
        // catch it and the native decode is STILL RUNNING past the end of the
        // turn (see response-text-scanner.ts). The adapter has already settled
        // the stream; cancelling here is what stops the wasted decode.
        //
        // It also protects the NEXT turn. `LiteRtLmEngineHost.generate`'s
        // `CancellationException` arm discards the conversation, so the
        // polluted KV cache — which holds the run-on continuation the adapter
        // just dropped — is thrown away and the following request replays a
        // clean history through `rebuildPlan`. Letting the decode finish
        // instead would leave that garbage in the engine's context for the
        // rest of the session, since the prefix-delta rule matches the
        // engine's own turn by role and never re-sends it. The cost is one
        // conversation rebuild per affected turn; a wrong context is worse.
        onEarlyStop: () => cancelActiveGeneration?.(),
      });
      const entry = LOCAL_MODEL_CATALOG.find((candidate) => candidate.id === model.id);

      void (async () => {
        if (!entry || !isPinned(entry)) {
          // No known download (unpinned) or the file isn't confirmed on
          // disk yet — never call invoke() at all; there is no modelPath to
          // pass. This entry is still REGISTERED (see the `models` map
          // below) so it shows up in the model picker; only generation
          // fails, readably, until the user downloads it.
          handleEvent({ type: "error", message: DOWNLOAD_FIRST_MESSAGE });
          return;
        }

        // Mint a UNIQUE requestId for THIS generate call. Uniqueness
        // contract: the Kotlin host (`LiteRtLmEngineHost.kt`) derives tool-call
        // ids from `requestId`, and `cancelGeneration(requestId)` keys
        // cancellation on it — reusing an id across two in-flight or
        // sequential calls would let a stale `cancelGeneration` cancel the
        // wrong generation, or collide tool-call ids between turns. One
        // fresh UUID per call, never reused, never derived from message
        // content.
        const requestId = crypto.randomUUID();
        const request = toLocalLlmRequest(context, {
          requestId,
          maxTokens: options?.maxTokens,
          temperature: options?.temperature,
          // FIX ROUND 3: drive LiteRT-LM's `enable_thinking` prompt-template
          // variable from the session's existing thinking-level setting.
          //
          // pi-agent-core collapses the level to exactly this signal:
          // `reasoning: thinkingLevel === "off" ? undefined : thinkingLevel`
          // (`agent.js`), so `options.reasoning === undefined` means "off" and
          // anything else means "on". LiteRT-LM's knob is a boolean, not a
          // budget — the graded levels (minimal/low/medium/high) therefore all
          // mean the same thing here, and none of them is a token budget.
          //
          // Sent only for entries whose template actually reads the variable:
          // omitting it on the others leaves their template default alone
          // rather than implying a control they don't have.
          enableThinking: entry.thinking ? options?.reasoning !== undefined : undefined,
          constrainedDecoding: constrainedDecodingMode,
        });

        let cancelOnAbort: (() => void) | undefined;

        /** Idempotent detach of `cancelOnAbort`. Safe to call when the
         * listener was never attached (pre-`generate` short-circuits) and
         * safe to call twice (the listener itself is `{ once: true }`). */
        const detachAbortListener = (): void => {
          if (!cancelOnAbort) return;
          options?.signal?.removeEventListener("abort", cancelOnAbort);
          cancelOnAbort = undefined;
        };

        /**
         * Fix round 2 (C1): the SINGLE funnel every wire event passes
         * through, and the only place the abort listener is detached on the
         * success path.
         *
         * The listener must stay attached until the STREAM settles, not
         * until the `generate` invoke resolves. `LocalLlmPlugin.kt`'s
         * `generate` command resolves its `Invoke` IMMEDIATELY (`invoke
         * .resolve()` at the very end of the command body, after merely
         * *launching* the decode coroutine — its own KDoc says so: "Resolves
         * immediately: `generate`'s result is the event stream, not a return
         * value"). So `await deps.invoke(...)` below settles after roughly
         * one IPC round-trip, while the real multi-second decode has barely
         * begun. Detaching there — as this code originally did, in a
         * `finally` — meant a user pressing Stop mid-decode fired an `abort`
         * event with no listener attached, so `cancel_generation` (whose
         * only production caller is that listener) was never invoked: the
         * native decode ran to completion and the next message queued behind
         * it on the host's engine mutex.
         *
         * Terminal `done`/`error` wire events are the real end of the
         * stream (see `event-adapter.ts`'s `settled` flag and
         * `LocalLlmPlugin.kt`'s guarantee that every launched generation
         * emits exactly one of them — including its `CancellationException`
         * arm and the `invokeOnCompletion` "plugin has been destroyed"
         * fallback), so detaching on them keeps the listener alive for
         * exactly the window in which `cancel_generation` can do something,
         * and no longer.
         */
        const onWireEvent = (event: LlmEvent): void => {
          if (event.type === "done" || event.type === "error") {
            detachAbortListener();
            // The generation is over on the wire; a later `onEarlyStop` (which
            // cannot happen, since the adapter is settled by then) must never
            // cancel a subsequent turn's decode.
            cancelActiveGeneration = null;
          }
          handleEvent(event);
        };

        // Fix round 4 (final-fix wave, Fix 4): defaults to the parent entry's
        // runtime so a failure thrown BEFORE `ensureModelLoaded` even gets to
        // resolve the real SLOT runtime (e.g. the pre-load abort check) still
        // has something to report with; overwritten via `ensureModelLoaded`'s
        // `onSlotResolved` callback the moment the slot is known — SYNCHRONOUSLY,
        // before the `load_model` invoke that can reject — so the `catch`
        // below describes the error using the SLOT that was actually
        // (attempted to be) loaded, not the parent entry's, even when
        // `ensureModelLoaded` itself rejects (see its own doc comment for why
        // a return value alone can't do this). See `toReadableStreamError`'s
        // call site below.
        let slotRuntimeForError: LocalLlmRuntime = entry.runtime;

        try {
          // Fix round 1 (A): if the caller already aborted before we even
          // started, don't touch invoke() at all — skip the (potentially
          // multi-second) model load entirely and settle immediately.
          // `handleEvent` reads `options?.signal` itself (captured when
          // `pumpEventsToStream` was constructed above), so it correctly
          // labels this "aborted" rather than "error".
          if (options?.signal?.aborted) {
            onWireEvent({ type: "error", message: ABORTED_MESSAGE });
            return;
          }

          await ensureModelLoaded(entry, (runtime) => {
            slotRuntimeForError = runtime;
          });

          // Fix round 1 (A): re-check immediately after the load resolves.
          // `generate` has NOT been invoked yet at this point, so the
          // native side has never seen `requestId` — calling
          // `cancel_generation` here would be a no-op (nothing to cancel),
          // not a real cancellation. Short-circuit through the same
          // settle-on-reject path instead of firing a cancel for a
          // generation that never started.
          if (options?.signal?.aborted) {
            onWireEvent({ type: "error", message: ABORTED_MESSAGE });
            return;
          }

          if (options?.signal) {
            cancelOnAbort = () => {
              void deps.invoke("plugin:local-llm|cancel_generation", { requestId });
            };
            options.signal.addEventListener("abort", cancelOnAbort, { once: true });
          }

          // Hand-rolled invoke + Channel, not the guest-js `generate()`
          // export — same DI-testability rationale as `ensureModelLoaded`'s
          // doc comment above; this duplicates
          // `"plugin:local-llm|generate"`'s command name/argument shape
          // from `@pidroid/plugin-local-llm`'s guest-js.
          const channel = new Channel<LlmEvent>();
          channel.onmessage = onWireEvent;
          // Armed BEFORE the invoke is awaited: `generate` streams its first
          // wire events as soon as the native decode starts, and `onEarlyStop`
          // can fire on any of them — including one that arrives before this
          // await resumes.
          cancelActiveGeneration = () => {
            void deps.invoke("plugin:local-llm|cancel_generation", { requestId });
          };
          await deps.invoke("plugin:local-llm|generate", { ...request, onEvent: channel });
          // Deliberately NOTHING here: this invoke resolving means the
          // decode has been *launched*, not finished (see `onWireEvent`'s
          // doc comment). The abort listener stays attached; the terminal
          // wire event detaches it.
        } catch (err) {
          // Settle-on-reject (design decision 2): nothing else will ever
          // resolve `stream` if we don't call the handler here — the
          // `settled` guard in pumpEventsToStream makes this safe to call
          // even if a wire "error"/"done" event already settled the stream
          // moments before the invoke() promise itself rejected. Routing it
          // through `onWireEvent` also detaches the abort listener: a
          // genuine invoke REJECTION is the one case where the invoke
          // settling really does mean no stream is coming.
          //
          // Fix round 4 (final-fix wave, Fix 4): `slotRuntimeForError`, not
          // `entry.runtime` — the third and fourth instances of the same
          // per-slot-runtime bug family are `loadEntryNow`'s catch above and
          // this call site; both now read the resolved SLOT runtime.
          onWireEvent({ type: "error", message: toReadableStreamError(err, slotRuntimeForError) });
        }
      })();

      return stream;
    }

    pi.registerProvider(LOCAL_LLM_PROVIDER_ID, {
      name: "On-device (local)",
      baseUrl: PLACEHOLDER_BASE_URL,
      apiKey: PLACEHOLDER_API_KEY,
      api: LOCAL_LLM_API,
      streamSimple,
      // Every catalog entry is registered regardless of pinned state (see
      // design decision 2 / the brief: "unpinned entries ARE registered so
      // they appear in the picker; generate fails readably").
      models: LOCAL_MODEL_CATALOG.map((entry) => ({
        id: entry.id,
        name: entry.name,
        // Gates pi-ai's `getSupportedThinkingLevels`, which returns `["off"]`
        // for a non-reasoning model — and `sdk.js` clamps the session's level
        // against that list. A blanket `false` here (the pre-fix-round-3
        // value) therefore pinned every local session to "off" and made the
        // Settings thinking-level control inert, while the engine went on
        // reasoning anyway because nothing ever set `enable_thinking`.
        reasoning: entry.thinking,
        // Only meaningful when reasoning is true; a false `reasoning` already
        // clamps getSupportedThinkingLevels to ["off"] on its own.
        thinkingLevelMap: entry.thinking ? LOCAL_LLM_THINKING_LEVEL_MAP : undefined,
        input: ["text"],
        cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
        contextWindow: entry.contextWindow,
        maxTokens: ADVERTISED_MAX_TOKENS,
      })),
    });
  };

  return Object.assign(extensionFactory, {
    /**
     * Invalidates the currently-active session's `loadedModelId` tracking.
     *
     * Why this exists: the Settings "Local model" section's hardware-
     * acceleration toggle (`src/ui/LocalModelSection.tsx`'s
     * `redownloadEntry`) can call `plugin:local-llm|unload_model` directly
     * from the MAIN THREAD (that component is UI, not worker code) when it
     * re-downloads a `ready` entry's preferred build after the setting
     * changes. That `unload_model` call reaches the SAME native
     * LocalLlmPlugin instance this worker's `ensureModelLoaded` talks to
     * (both routes end at the one real Tauri invoke bridge — see
     * `worker-tauri-proxy.ts`/`worker-tauri-host.ts`), but it is invisible
     * to THIS closure's `loadedModelId` scalar: nothing about a raw
     * cross-realm `invoke()` call updates worker-side JS state. Without
     * this reset, `ensureModelLoaded` would keep believing `entry.id`'s
     * model is still loaded (skipping `load_model` on the next `generate`)
     * even though the native engine was just unloaded and the on-disk file
     * at `modelRelativePath(entry)` was just overwritten with a different
     * variant — the next chat turn would fail with `DOWNLOAD_FIRST_MESSAGE`
     * against an already-downloaded model, persistently, until a `/clear`,
     * session switch, fork, or full worker restart happened to reset it.
     *
     * Wired to the existing `set_prefer_hardware_accelerated_models` Pi RPC
     * command (see `pi-rpc-server.ts`'s handler and `worker.ts`'s
     * `resetLocalModelLoad` wiring) — that command already runs INSIDE the
     * worker for every toggle, so this reuses that round-trip rather than
     * inventing a new one. Resetting on every toggle (not just when a
     * redownload actually fires) is deliberately conservative: it can cost
     * one redundant `load_model` call on the next generate when nothing
     * needed unloading, which is cheap next to the alternative of silently
     * skipping a reload the native engine actually needs.
     */
    resetLoadedModel: (): void => {
      resetCurrentSessionLoadedModel?.();
    },
    /**
     * Loads `entryId` immediately, for the CURRENTLY-active session's
     * extension-runtime closure — see `resetLoadedModel`'s doc comment
     * above for why an outside-the-closure escape hatch is needed at all.
     * Resolves `{ ok: false, error: "not ready" }` in the (practically
     * unreachable, since `loadEntryNowCurrentSession` is set synchronously
     * during `extensionFactory`) case no session has run yet.
     */
    loadEntryNow: (entryId: string): Promise<LoadEntryNowResult> =>
      loadEntryNowCurrentSession ? loadEntryNowCurrentSession(entryId) : Promise.resolve({ ok: false, error: "not ready" }),
  });
}

export default localModelProviderFactory;
