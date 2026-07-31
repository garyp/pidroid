# MTP (speculative decoding) force setting + auto-detect display

## Context

`tauri-plugin-local-llm` already supports forcing LiteRT-LM's speculative-decoding
(MTP, multi-token prediction) flag on/off at load time — `loadModel(opts)` accepts
`speculativeDecoding?: "auto" | "on" | "off"` (default `"auto"`), and both
`loadModel`'s response and `status()` report a best-effort
`supportsSpeculativeDecoding?: boolean`, introspected from the model file itself.
See `docs/architecture/local-llm.md` § "Speculative decoding (MTP) knob" and
`LlmEngineHost.kt`'s `load()` KDoc for the full plugin-level contract.

None of that is wired into the app. `src/extensions-default/local-model-provider.ts`
calls `plugin:local-llm|load_model` with a hardcoded `{ modelPath, backend: "auto" }`
— no `speculativeDecoding` argument at all, so it's always implicitly `"auto"`. The
only UI trace is a passive `" · MTP"` suffix appended to the "Active backend" badge
in `src/ui/LocalModelSection.tsx` when `status()` reports
`supportsSpeculativeDecoding: true` for the currently-active model — and that only
ever populates once a model has been loaded via an actual chat turn, since loading
is otherwise lazy (`ensureModelLoaded`, triggered from `streamSimple`).

This spec adds a global force-mode setting and an explicit "Load now" action so
detection and failures surface directly in Settings, not just mid-chat.

## Goals

1. A global Auto/On/Off control for speculative decoding, mirroring the existing
   "Constrained decoding" control already in `LocalModelSection.tsx`.
2. A "Load now" action per downloaded model that loads it immediately (rather than
   waiting for the first chat turn), so the row can show detected MTP support and
   any load failure right away.
3. An accurate, distinguishable error message for the one failure mode the plugin
   makes distinguishable: forcing `"on"` against a model whose `Capabilities` probe
   definitively reports no MTP head. (The other failure mode — the probe itself
   being inconclusive and `Engine.initialize()` throwing generically — is NOT
   distinguishable from any other init failure per `LlmEngineHost.kt`'s own doc
   comment, and is out of scope; it keeps using today's fallback message.)

## Non-goals

- Per-model force setting. MTP support is a property of the model file, but the
  user only asked for (and this spec only adds) one global preference, same shape
  as the existing constrained-decoding control.
- Automatically loading a model when it's picked in the generic Active-Model
  provider/model dropdown (`SettingsView.tsx`). That dropdown is provider-agnostic
  and its Save action has never triggered any load, for any provider; entangling a
  multi-second, multi-hundred-MB local-model load into it would be a surprising,
  untested side effect on an unrelated screen. The new "Load now" button lives in
  `LocalModelSection.tsx` instead, as an explicit user action.

## Design

### 1. Persistence — `src/lib/local-llm-settings.ts`

Add, as an exact mirror of the existing `ConstrainedDecodingMode` /
`getConstrainedDecodingMode` / `setConstrainedDecodingMode`:

- `export type SpeculativeDecodingMode = "auto" | "on" | "off"`
- `const SPECULATIVE_DECODING_KEY = "pidroid.localLlm.speculativeDecoding"`
- `getSpeculativeDecodingMode(): SpeculativeDecodingMode` — defaults to `"auto"`,
  never throws (same localStorage-unavailable/hand-edited-value handling as the
  existing function).
- `setSpeculativeDecodingMode(mode): void` — best-effort, same as existing.

Same rationale as the file's existing doc comment: this is PiDroid-owned worker
state with no `SettingsManager` counterpart, so it lives in `localStorage` on the
main thread and gets pushed to the worker over Pi RPC — the worker itself has no
`localStorage` and defaults to `"auto"` on every restart.

### 2. Worker-side state and load path — `src/extensions-default/local-model-provider.ts`

- Module-level `speculativeDecodingMode` variable (default `"auto"`) +
  `export function setLocalLlmSpeculativeDecoding(mode)` /
  `export function getLocalLlmSpeculativeDecoding()`, mirroring the existing
  `constrainedDecodingMode` / `setLocalLlmConstrainedDecoding` /
  `getLocalLlmConstrainedDecoding`.

- `ensureModelLoaded`'s `plugin:local-llm|load_model` invoke gains
  `speculativeDecoding: speculativeDecodingMode`, read at call time (so a setting
  change before the NEXT load takes effect without any other change needed).

- New session-scoped async function, defined next to `ensureModelLoaded` inside
  `extensionFactory` (so it shares the same `loadedModelId` closure variable and
  `deps.invoke`):

  ```ts
  type LoadEntryNowResult =
    | { ok: true; activeBackend: string; supportsSpeculativeDecoding?: boolean }
    | { ok: false; error: string };

  async function loadEntryNow(entryId: string): Promise<LoadEntryNowResult> {
    const entry = LOCAL_MODEL_CATALOG.find((c) => c.id === entryId);
    if (!entry || !isPinned(entry)) {
      return { ok: false, error: "Model is not downloaded." };
    }
    try {
      const { path: downloadsRoot } = await deps.invoke<{ path: string }>(
        "plugin:file-downloader|get_downloads_root",
      );
      const modelPath = joinDownloadsPath(downloadsRoot, modelRelativePath(entry));
      const result = await deps.invoke<{ activeBackend: string; supportsSpeculativeDecoding?: boolean }>(
        "plugin:local-llm|load_model",
        { modelPath, backend: "auto", speculativeDecoding: speculativeDecodingMode },
      );
      loadedModelId = entry.id;
      return { ok: true, ...result };
    } catch (err) {
      return { ok: false, error: describeLoadError(err) };
    }
  }
  ```

  `describeLoadError` is a small new helper (see §3) shared with
  `toReadableStreamError`'s new branch, so both call sites recognize the same
  distinguishable failure string once, not twice.

  Exposed the same way `resetLoadedModel` already is: a factory-level
  `let loadEntryNowCurrentSession: ((entryId: string) => Promise<LoadEntryNowResult>) | null`
  slot, assigned inside `extensionFactory` (alongside
  `resetCurrentSessionLoadedModel = ...`), and returned from
  `localModelProviderFactory` as `loadEntryNow: (entryId) => loadEntryNowCurrentSession
  ? loadEntryNowCurrentSession(entryId) : Promise.resolve({ ok: false, error: "not
  ready" })`.

- Update this file's own header doc comment (the one on `LocalModelSection.tsx`,
  see §4) — its current claim that "this section never loads/generates" becomes
  false once the "Load now" button exists, and must be corrected, not left stale.

### 3. Error message — shared `describeLoadError` helper

`LlmEngineHost.kt`'s `load()` throws, verbatim, a message containing the substring
`"model does not support speculative decoding (MTP)"` when `speculativeDecoding ==
"on"` AND its `Capabilities` probe has definitively determined the model lacks an
MTP head (confirmed by reading `LlmEngineHost.kt` lines ~367–374: this exact string
is constructed there, and `describe(t)` in both `LlmEngineHost.kt` and
`LocalLlmPlugin.kt` forwards `t.message` unchanged into `invoke.reject(...)`, which
Tauri surfaces as that exact string on the rejected JS promise's `.message`).

Add, once, near `toReadableStreamError`:

```ts
const MTP_UNSUPPORTED_MARKER = "does not support speculative decoding";

function describeLoadError(err: unknown): string {
  const message = err instanceof Error ? err.message : String(err);
  if (message.includes(MTP_UNSUPPORTED_MARKER)) {
    return 'This model doesn\'t support MTP (multi-token prediction). Switch ' +
      '"Speculative decoding" to Auto or Off in Settings → Local model.';
  }
  return message.startsWith(UNSUPPORTED_PLATFORM_PREFIX) ? DESKTOP_UNSUPPORTED_MESSAGE : DOWNLOAD_FIRST_MESSAGE;
}
```

`toReadableStreamError` (used by `streamSimple`'s lazy load path, i.e. the mid-chat
failure) becomes a thin wrapper calling `describeLoadError`, so the chat path and
the "Load now" button path give the identical, correct message for this failure
mode. This is a safety net for the case where the setting is changed to `"on"`
*after* a different, already-loaded model is active and the user starts a new chat
turn without pressing "Load now" first.

### 4. UI — `src/ui/LocalModelSection.tsx`

- Import `getSpeculativeDecodingMode`, `setSpeculativeDecodingMode`, and the
  `SpeculativeDecodingMode` type from `../lib/local-llm-settings`.
- New state `const [speculativeDecoding, setSpeculativeDecodingState] =
  useState<SpeculativeDecodingMode>(() => getSpeculativeDecodingMode())`.
- New handler `handleSpeculativeDecodingChange`, an exact mirror of
  `handleConstrainedDecodingChange`: updates local state, persists via the lib
  function, pushes `client?.setLocalLlmSpeculativeDecoding(mode)` over RPC.
- New `<select>` row placed directly after the existing "Constrained decoding" row:
  label "Speculative decoding (MTP)", options Auto ("Use the model's default") / On
  ("Always force on") / Off ("Always force off"), plus a hint line explaining that
  forcing "On" against a model with no MTP head will fail to load (pointing at the
  new error message so the two pieces of UI corroborate each other).
- New `const [loadNowBusy, setLoadNowBusy] = useState<Record<string, boolean>>({})`,
  keyed by entry id — a purely transient UI flag kept OUTSIDE `entryStates` (not
  part of the existing `EntryRuntimeState` union, same reasoning as
  `preferHardwareBusy` being tracked separately: it's UI-only busy state, not a
  download/verify lifecycle state).
- New "Load now" button, rendered in the `state.status === "ready"` branch next to
  the existing Delete button. On click:
  1. Set `loadNowBusy` for that entry.
  2. Call a new `client?.loadLocalModel(entry.id)` RPC method.
  3. On `{ ok: true, ... }`: re-fetch `getLocalLlmStatus()` (same call already used
     at mount) and `setLlmStatus(...)` with the fresh result, so the existing
     "Active backend" badge logic picks it up without a separate code path.
  4. On `{ ok: false, error }`: write `error` into that entry's `state.notice`
     (the same slot download/verify failures already use), via `setEntryStates`.
  5. Clear `loadNowBusy` regardless of outcome.
- The existing "Active backend: …" badge (rendered only when `isActive &&
  llmStatus?.activeBackend`) gains a second line, rendered whenever
  `llmStatus?.supportsSpeculativeDecoding` is not `undefined` (i.e. detection
  actually ran, whether the answer was true or false — a never-loaded model shows
  nothing, per this design's resolution of that question):
  `MTP: supported` when `true`, `MTP: not supported` when `false`. This replaces
  the current `" · MTP"` suffix, which only fired on `true` and gave no signal for
  `false`/never-checked.
- Correct the file's header doc comment: it currently states "this section never
  loads/generates, that's the worker-side `pidroid-local` provider's job" — update
  to note the "Load now" button is the one deliberate exception, and why (surfacing
  detection/errors in Settings without waiting for a chat turn).

### 5. Pi RPC plumbing

- `src/pi-rpc/types.ts`: two new `PiRpcCommand` union members, placed next to
  `set_local_llm_constrained_decoding`:
  - `{ id: string; type: "set_local_llm_speculative_decoding"; mode: "auto" | "on" | "off" }`
  - `{ id: string; type: "load_local_model"; entryId: string }`
- `src/agent/pi-rpc-server.ts`:
  - `set_local_llm_speculative_decoding` case: calls
    `setLocalLlmSpeculativeDecoding(command.mode)` AND `options.resetLocalModelLoad?.()`,
    `return ack()`. Unlike constrained decoding (a per-request flag re-read on
    every `generate()` call regardless of `loadedModelId`), speculative decoding is
    only applied inside `load_model` — so `ensureModelLoaded`'s
    `if (loadedModelId === entry.id) return;` guard would otherwise skip re-loading
    (and thus skip applying the new mode) for as long as the same model stays
    "already loaded". Calling `resetLocalModelLoad()` here reuses the EXACT
    existing plumbing `set_prefer_hardware_accelerated_models` already established
    (no new wiring needed beyond this one extra call) so a mode change always takes
    effect on the next load — whether that's the next chat turn or a "Load now"
    press.
  - `load_local_model` case: calls the local-model-provider's exposed
    `loadEntryNow(command.entryId)`, `return ackResult(result)`.
  - `LocalModelProviderDeps`/RPC-server `options` gains whatever plumbing is needed
    to reach `loadEntryNow` from the RPC handler — mirroring exactly how
    `resetLocalModelLoad` is threaded through `worker.ts` today
    (`resetLocalModelLoad: localModelProvider.resetLoadedModel` at the
    `createPiRpcServer` call site becomes a second line,
    `loadLocalModelEntry: localModelProvider.loadEntryNow`).
- `src/pi-rpc/client.ts`: two new typed methods, mirroring
  `setLocalLlmConstrainedDecoding`:
  - `setLocalLlmSpeculativeDecoding(mode): Promise<unknown>` via `send(...)`.
  - `loadLocalModel(entryId): Promise<LoadEntryNowResult>` via `sendWithResult(...)`.

### 6. Boot re-push — `src/App.tsx`

Both existing `setLocalLlmConstrainedDecoding(getConstrainedDecodingMode())` call
sites (foreground-service handoff path and normal worker-boot path — the two
places documented as "re-apply PiDroid-owned worker state that has no
SettingsManager counterpart") gain a sibling call:
`rpcClient.setLocalLlmSpeculativeDecoding(getSpeculativeDecodingMode())`, same
fire-and-forget-with-console.warn-on-failure shape. Without this, the user's forced
mode would silently revert to `"auto"` on every worker restart (foreground-service
handoff, `/clear`, a crash) until they happened to revisit Settings — the exact
"re-apply path gap" bug shape called out in `docs/dev/test-infrastructure.md`.

## Error handling summary

| Failure | Surfaced as |
|---|---|
| Forced `"on"`, `Capabilities` probe definitively says unsupported | Specific MTP message, both from "Load now" (row notice) and mid-chat (assistant error) |
| Forced `"on"`, probe inconclusive, `Engine.initialize()` throws generically | Existing generic fallback message (indistinguishable from any other init failure — out of scope, matches upstream's own documented limitation) |
| Model not downloaded/pinned | Existing `DOWNLOAD_FIRST_MESSAGE` / "Model is not downloaded." |
| Desktop / unsupported platform | Existing `DESKTOP_UNSUPPORTED_MESSAGE` |

## Testing

1. **Unit (vitest)**:
   - `src/lib/local-llm-settings.test.ts` (or equivalent existing test file): new
     getter/setter round-trip + default-on-missing/garbage-value tests for
     `SpeculativeDecodingMode`, mirroring the existing constrained-decoding tests.
   - `local-model-provider` tests: `loadEntryNow` success path (asserts
     `speculativeDecoding` is forwarded into the `load_model` invoke call with the
     currently-set mode), not-downloaded path, and the `describeLoadError` MTP-marker
     branch (mock a rejection whose message contains the marker string; assert the
     specific message comes back, not the generic one).
   - `toReadableStreamError`/`streamSimple` test: same MTP-marker rejection surfaces
     the specific message as the chat error event.
2. **Playwright E2E**: extend `tests/e2e/local-model-settings.spec.ts`:
   - New "Speculative decoding" select persists across a remount (localStorage
     round-trip) and pushes the RPC command on change (assert against the mocked
     Tauri IPC/RPC transport).
   - "Load now" success: mock `load_local_model` resolving `{ ok: true,
     activeBackend: "npu", supportsSpeculativeDecoding: true }`; assert the row
     shows `MTP: supported` and the active-backend text.
   - "Load now" failure: mock a rejection/`{ ok: false, error }` containing the MTP
     marker; assert the row's notice shows the specific message.
   - `supportsSpeculativeDecoding: false` case: assert `MTP: not supported` renders
     (distinguishing from today's badge, which showed nothing for `false`).
3. **Android** (mandatory per `AGENTS.md` — this touches
   `src/extensions-default/local-model-provider.ts` and the RPC surface): run the
   existing local-LLM Android spec (`tests/android/local-llm.spec.ts` or whichever
   covers `load_model`) after implementation, plus any new assertions needed for
   the "Load now" round-trip if that spec exercises the Settings UI.

## Open risk / limitation carried forward

The generic (non-marker) `Engine.initialize()` failure case cannot be distinguished
from "model lacks MTP" at the JS layer — this is an upstream limitation already
documented in `LlmEngineHost.kt` and `docs/architecture/local-llm.md`, not something
this feature introduces or is expected to fully solve.
