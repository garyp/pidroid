# MTP Force Setting + Auto-Detect Display Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add a global Auto/On/Off control for LiteRT-LM's speculative-decoding (MTP) flag on local models, plus an explicit "Load now" action that surfaces detected MTP support and forced-mode load failures directly in Settings instead of only mid-chat.

**Architecture:** A `localStorage`-backed setting (mirroring the existing `constrainedDecoding` control) is pushed over Pi RPC into worker-side module state read at `load_model` time. A new `loadEntryNow` export on the local-model-provider factory — sharing the same `loadedModelId`/`invoke` closure as the existing lazy `ensureModelLoaded` — is exposed as a new `load_local_model` RPC command, driving a new "Load now" button per catalog row.

**Tech Stack:** TypeScript, React 19, Vitest, Playwright, Pi RPC (typed `MessageChannel` protocol), Tauri 2.x invoke bridge.

## Global Constraints

- TS strict mode; `verbatimModuleSyntax`; `noUnusedLocals`/`noUnusedParameters` — no unused imports/params.
- Every new/changed file must pass `npm run build` (`tsc --noEmit && vite build`).
- Default suite `npm test` must stay green after every task.
- No dynamic `import()` inside function bodies — hoist to top of file.
- This spec's one distinguishable failure marker is the literal substring `"does not support speculative decoding"` (present in the real Kotlin exception message) — match on this exact substring, nothing broader.
- Full design background: `docs/superpowers/specs/2026-07-31-mtp-force-setting-design.md`.

---

### Task 1: Persistence helper — `src/lib/local-llm-settings.ts`

**Files:**
- Modify: `src/lib/local-llm-settings.ts`
- Test: `tests/local-llm-speculative-decoding.test.tsx` (new file)

**Interfaces:**
- Produces: `SpeculativeDecodingMode` (`"auto" | "on" | "off"`), `getSpeculativeDecodingMode(): SpeculativeDecodingMode`, `setSpeculativeDecodingMode(mode: SpeculativeDecodingMode): void`, exported from `src/lib/local-llm-settings.ts`. Consumed by Task 5 (UI) and Task 6 (App.tsx boot re-push).

- [ ] **Step 1: Write the failing tests**

Create `tests/local-llm-speculative-decoding.test.tsx`:

```tsx
// @vitest-environment jsdom
/**
 * Speculative-decoding (MTP) force setting: persistence helper.
 *
 * Mirrors tests/local-llm-constrained-decoding.test.tsx's persistence
 * describe block — same "re-apply path" bug shape from
 * docs/dev/test-infrastructure.md (worker module state with no
 * SettingsManager counterpart, must survive via localStorage + boot re-push).
 */
import { describe, it, expect, beforeEach } from "vitest";
import {
  getSpeculativeDecodingMode,
  setSpeculativeDecodingMode,
} from "../src/lib/local-llm-settings";

beforeEach(() => {
  localStorage.clear();
});

describe("local-llm-settings — speculative decoding persistence", () => {
  it("defaults to 'auto' — leaves LiteRT-LM's flag at the model's own default", () => {
    expect(getSpeculativeDecodingMode()).toBe("auto");
  });

  it("round-trips a stored mode so App.tsx can re-apply it at boot", () => {
    setSpeculativeDecodingMode("on");
    expect(getSpeculativeDecodingMode()).toBe("on");
  });

  it("falls back to 'auto' rather than trusting a corrupted stored value", () => {
    localStorage.setItem("pidroid.localLlm.speculativeDecoding", "yes-please");
    expect(getSpeculativeDecodingMode()).toBe("auto");
  });
});
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `npx vitest run tests/local-llm-speculative-decoding.test.ts -v`
Expected: FAIL — `getSpeculativeDecodingMode`/`setSpeculativeDecodingMode` are not exported.

- [ ] **Step 3: Implement the persistence helper**

In `src/lib/local-llm-settings.ts`, add after the existing `setConstrainedDecodingMode` function (keep every existing line unchanged):

```ts
export type SpeculativeDecodingMode = "auto" | "on" | "off";

const SPECULATIVE_DECODING_KEY = "pidroid.localLlm.speculativeDecoding";

const SPECULATIVE_MODES: readonly SpeculativeDecodingMode[] = ["auto", "on", "off"];

function isSpeculativeMode(value: unknown): value is SpeculativeDecodingMode {
  return typeof value === "string" && (SPECULATIVE_MODES as readonly string[]).includes(value);
}

/**
 * Reads the persisted MTP (multi-token prediction / speculative decoding)
 * force mode, defaulting to `"auto"` — leaves LiteRT-LM's
 * `ExperimentalFlags.enableSpeculativeDecoding` at the model's own default,
 * unchanged from pre-existing behaviour.
 *
 * Never throws — same rationale as `getConstrainedDecodingMode` above.
 */
export function getSpeculativeDecodingMode(): SpeculativeDecodingMode {
  try {
    const raw = localStorage.getItem(SPECULATIVE_DECODING_KEY);
    return isSpeculativeMode(raw) ? raw : "auto";
  } catch {
    return "auto";
  }
}

/** Persists the mode. Best-effort: a storage failure must not block the UI. */
export function setSpeculativeDecodingMode(mode: SpeculativeDecodingMode): void {
  try {
    localStorage.setItem(SPECULATIVE_DECODING_KEY, mode);
  } catch {
    // Ignored — the in-session value is still pushed to the worker; only
    // persistence across restarts is lost.
  }
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `npx vitest run tests/local-llm-speculative-decoding.test.ts -v`
Expected: PASS (3 tests)

- [ ] **Step 5: Type-check**

Run: `npx tsc --noEmit`
Expected: no errors

- [ ] **Step 6: Commit**

```bash
git add src/lib/local-llm-settings.ts tests/local-llm-speculative-decoding.test.tsx
git commit -m "feat(local-llm): add speculative-decoding (MTP) mode persistence helper"
```

---

### Task 2: Worker-side mode state + load-time wiring — `src/extensions-default/local-model-provider.ts`

**Files:**
- Modify: `src/extensions-default/local-model-provider.ts:159-167` (add sibling state next to `constrainedDecodingMode`), `:283-289` (`ensureModelLoaded`)
- Test: `tests/local-model-provider.test.ts` (modify existing assertions + add new tests)

**Interfaces:**
- Consumes: nothing new.
- Produces: `SpeculativeDecodingMode` type, `setLocalLlmSpeculativeDecoding(mode)`, `getLocalLlmSpeculativeDecoding()`, all exported from `local-model-provider.ts`. Consumed by Task 4 (RPC server case handler).

- [ ] **Step 1: Update the two existing exact-match assertions that will break**

In `tests/local-model-provider.test.ts`, the `load_model` invoke now always carries a `speculativeDecoding` field (default `"auto"`). Update the two `toEqual` assertions:

Line 207, change:
```ts
    expect(capturedLoadArgs).toEqual({ modelPath: "/data/downloads/models/fixture-pinned/model.litertlm", backend: "auto" });
```
to:
```ts
    expect(capturedLoadArgs).toEqual({
      modelPath: "/data/downloads/models/fixture-pinned/model.litertlm",
      backend: "auto",
      speculativeDecoding: "auto",
    });
```

Lines 320-324, change:
```ts
    expect(loadCalls).toEqual([
      { modelPath: "/data/downloads/models/fixture-pinned/model.litertlm", backend: "auto" },
      { modelPath: "/data/downloads/models/fixture-pinned-b/model.litertlm", backend: "auto" },
      { modelPath: "/data/downloads/models/fixture-pinned/model.litertlm", backend: "auto" },
    ]);
```
to:
```ts
    expect(loadCalls).toEqual([
      { modelPath: "/data/downloads/models/fixture-pinned/model.litertlm", backend: "auto", speculativeDecoding: "auto" },
      { modelPath: "/data/downloads/models/fixture-pinned-b/model.litertlm", backend: "auto", speculativeDecoding: "auto" },
      { modelPath: "/data/downloads/models/fixture-pinned/model.litertlm", backend: "auto", speculativeDecoding: "auto" },
    ]);
```

- [ ] **Step 2: Write the new failing tests**

Add to `tests/local-model-provider.test.ts`, in the `describe("localModelProviderFactory", ...)` block, right after the existing `"sends the constrained-decoding mode the UI last selected"` test (around line 715):

```ts
  it("defaults speculativeDecoding to 'auto' in the load_model invoke", async () => {
    const invoke = vi.fn();
    let capturedLoadArgs: any;
    invoke.mockImplementation(async (cmd: string, args: any) => {
      if (cmd === "plugin:file-downloader|get_downloads_root") return { path: "/data/downloads" };
      if (cmd === "plugin:local-llm|load_model") {
        capturedLoadArgs = args;
        return { activeBackend: "cpu" };
      }
      if (cmd === "plugin:local-llm|generate") {
        const channel = args.onEvent as Channel<LlmEvent>;
        queueMicrotask(() => channel.onmessage!({ type: "done" }));
        return undefined;
      }
      throw new Error(`unexpected invoke: ${cmd}`);
    });

    const pi = makeFakePi();
    localModelProviderFactory({ invoke })(pi as any);
    await collectEvents(pi.config!.streamSimple!(makeModel("fixture-pinned"), emptyContext(), undefined) as any);

    expect(capturedLoadArgs.speculativeDecoding).toBe("auto");
  });

  it("forwards the UI-selected speculativeDecoding mode into the load_model invoke", async () => {
    const invoke = vi.fn();
    let capturedLoadArgs: any;
    invoke.mockImplementation(async (cmd: string, args: any) => {
      if (cmd === "plugin:file-downloader|get_downloads_root") return { path: "/data/downloads" };
      if (cmd === "plugin:local-llm|load_model") {
        capturedLoadArgs = args;
        return { activeBackend: "cpu" };
      }
      if (cmd === "plugin:local-llm|generate") {
        const channel = args.onEvent as Channel<LlmEvent>;
        queueMicrotask(() => channel.onmessage!({ type: "done" }));
        return undefined;
      }
      throw new Error(`unexpected invoke: ${cmd}`);
    });

    setLocalLlmSpeculativeDecoding("on");
    const pi = makeFakePi();
    localModelProviderFactory({ invoke })(pi as any);
    await collectEvents(pi.config!.streamSimple!(makeModel("fixture-pinned"), emptyContext(), undefined) as any);

    expect(capturedLoadArgs.speculativeDecoding).toBe("on");
    setLocalLlmSpeculativeDecoding("auto");
  });
```

Add `setLocalLlmSpeculativeDecoding` to the import block at the top of the file (alongside the existing `setLocalLlmConstrainedDecoding` import, lines 94-101):

```ts
import {
  localModelProviderFactory,
  LOCAL_LLM_PROVIDER_ID,
  LOCAL_LLM_API,
  DOWNLOAD_FIRST_MESSAGE,
  DESKTOP_UNSUPPORTED_MESSAGE,
  setLocalLlmConstrainedDecoding,
  setLocalLlmSpeculativeDecoding,
} from "../src/extensions-default/local-model-provider";
```

- [ ] **Step 3: Run tests to verify the new/updated ones fail**

Run: `npx vitest run tests/local-model-provider.test.ts -v`
Expected: FAIL — `setLocalLlmSpeculativeDecoding` not exported; exact-match assertions missing the new field.

- [ ] **Step 4: Implement the worker-side state and wire it into `ensureModelLoaded`**

In `src/extensions-default/local-model-provider.ts`, immediately after the existing block (lines 159-167):
```ts
let constrainedDecodingMode: ConstrainedDecodingMode = "auto";

export function setLocalLlmConstrainedDecoding(mode: ConstrainedDecodingMode): void {
  constrainedDecodingMode = mode;
}

export function getLocalLlmConstrainedDecoding(): ConstrainedDecodingMode {
  return constrainedDecodingMode;
}
```
add:
```ts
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
```

Then update `ensureModelLoaded` (currently lines 283-289):
```ts
    async function ensureModelLoaded(entry: LocalModelEntry & { fileName: string }): Promise<void> {
      if (loadedModelId === entry.id) return;
      const { path: downloadsRoot } = await deps.invoke<{ path: string }>("plugin:file-downloader|get_downloads_root");
      const modelPath = joinDownloadsPath(downloadsRoot, modelRelativePath(entry));
      await deps.invoke("plugin:local-llm|load_model", { modelPath, backend: "auto" });
      loadedModelId = entry.id;
    }
```
to:
```ts
    async function ensureModelLoaded(entry: LocalModelEntry & { fileName: string }): Promise<void> {
      if (loadedModelId === entry.id) return;
      const { path: downloadsRoot } = await deps.invoke<{ path: string }>("plugin:file-downloader|get_downloads_root");
      const modelPath = joinDownloadsPath(downloadsRoot, modelRelativePath(entry));
      await deps.invoke("plugin:local-llm|load_model", {
        modelPath,
        backend: "auto",
        speculativeDecoding: speculativeDecodingMode,
      });
      loadedModelId = entry.id;
    }
```

- [ ] **Step 5: Run tests to verify they pass**

Run: `npx vitest run tests/local-model-provider.test.ts -v`
Expected: PASS (all tests, including the two updated exact-match assertions and the two new tests)

- [ ] **Step 6: Run the full default suite**

Run: `npm test`
Expected: PASS

- [ ] **Step 7: Commit**

```bash
git add src/extensions-default/local-model-provider.ts tests/local-model-provider.test.ts
git commit -m "feat(local-llm): forward speculative-decoding mode into load_model"
```

---

### Task 3: `loadEntryNow` + accurate MTP-unsupported error message — `src/extensions-default/local-model-provider.ts`

**Files:**
- Modify: `src/extensions-default/local-model-provider.ts:222-230` (`toReadableStreamError`), `:235-236` (`LocalModelExtensionFactory` type), `:237-256` (factory body — add sibling slot next to `resetCurrentSessionLoadedModel`), `:513-549` (`Object.assign` return — add `loadEntryNow`)
- Test: `tests/local-model-provider.test.ts` (add new tests)

**Interfaces:**
- Consumes: `LOCAL_MODEL_CATALOG`, `isPinned`, `modelRelativePath` (already imported), `loadedModelId`/`deps.invoke` (existing closure state), `speculativeDecodingMode` (Task 2).
- Produces: `export type LoadEntryNowResult = { ok: true; activeBackend: string; supportsSpeculativeDecoding?: boolean } | { ok: false; error: string }`; `LocalModelExtensionFactory` gains `loadEntryNow: (entryId: string) => Promise<LoadEntryNowResult>`. Consumed by Task 4 (`worker.ts`/`pi-rpc-server.ts`).

- [ ] **Step 1: Write the failing tests**

Add to `tests/local-model-provider.test.ts`, after the two tests added in Task 2:

```ts
  describe("loadEntryNow", () => {
    it("loads a pinned entry and reports the result, without throwing", async () => {
      const invoke = vi.fn();
      invoke.mockImplementation(async (cmd: string) => {
        if (cmd === "plugin:file-downloader|get_downloads_root") return { path: "/data/downloads" };
        if (cmd === "plugin:local-llm|load_model") {
          return { activeBackend: "npu", supportsSpeculativeDecoding: true };
        }
        throw new Error(`unexpected invoke: ${cmd}`);
      });

      const factory = localModelProviderFactory({ invoke });
      factory(makeFakePi() as any);

      const result = await factory.loadEntryNow("fixture-pinned");

      expect(result).toEqual({ ok: true, activeBackend: "npu", supportsSpeculativeDecoding: true });
    });

    it("returns ok:false for an unpinned entry without calling invoke", async () => {
      const invoke = vi.fn();
      const factory = localModelProviderFactory({ invoke });
      factory(makeFakePi() as any);

      const result = await factory.loadEntryNow("fixture-unpinned");

      expect(result).toEqual({ ok: false, error: "Model is not downloaded." });
      expect(invoke).not.toHaveBeenCalled();
    });

    it("returns ok:false for an unknown entry id without calling invoke", async () => {
      const invoke = vi.fn();
      const factory = localModelProviderFactory({ invoke });
      factory(makeFakePi() as any);

      const result = await factory.loadEntryNow("no-such-entry");

      expect(result).toEqual({ ok: false, error: "Model is not downloaded." });
      expect(invoke).not.toHaveBeenCalled();
    });

    it("returns the specific MTP-unsupported message when the marker string is present", async () => {
      const invoke = vi.fn();
      invoke.mockImplementation(async (cmd: string) => {
        if (cmd === "plugin:file-downloader|get_downloads_root") return { path: "/data/downloads" };
        if (cmd === "plugin:local-llm|load_model") {
          throw new Error(
            'model does not support speculative decoding (MTP): "fixture.litertlm" (speculativeDecoding was "on")',
          );
        }
        throw new Error(`unexpected invoke: ${cmd}`);
      });

      const factory = localModelProviderFactory({ invoke });
      factory(makeFakePi() as any);

      const result = await factory.loadEntryNow("fixture-pinned");

      expect(result).toEqual({
        ok: false,
        error:
          'This model doesn\'t support MTP (multi-token prediction). Switch "Speculative decoding" to Auto or Off in Settings → Local model.',
      });
    });

    it("falls back to the generic download-first message for any other load_model rejection", async () => {
      const invoke = vi.fn();
      invoke.mockImplementation(async (cmd: string) => {
        if (cmd === "plugin:file-downloader|get_downloads_root") return { path: "/data/downloads" };
        if (cmd === "plugin:local-llm|load_model") throw new Error("native engine: file not found");
        throw new Error(`unexpected invoke: ${cmd}`);
      });

      const factory = localModelProviderFactory({ invoke });
      factory(makeFakePi() as any);

      const result = await factory.loadEntryNow("fixture-pinned");

      expect(result).toEqual({ ok: false, error: DOWNLOAD_FIRST_MESSAGE });
    });

    it("sets loadedModelId so a subsequent streamSimple call skips reloading", async () => {
      const invoke = vi.fn();
      let loadCalls = 0;
      invoke.mockImplementation(async (cmd: string, args: any) => {
        if (cmd === "plugin:file-downloader|get_downloads_root") return { path: "/data/downloads" };
        if (cmd === "plugin:local-llm|load_model") {
          loadCalls++;
          return { activeBackend: "cpu" };
        }
        if (cmd === "plugin:local-llm|generate") {
          const channel = args.onEvent as Channel<LlmEvent>;
          queueMicrotask(() => channel.onmessage!({ type: "done" }));
          return undefined;
        }
        throw new Error(`unexpected invoke: ${cmd}`);
      });

      const pi = makeFakePi();
      const factory = localModelProviderFactory({ invoke });
      factory(pi as any);

      await factory.loadEntryNow("fixture-pinned");
      expect(loadCalls).toBe(1);

      await collectEvents(pi.config!.streamSimple!(makeModel("fixture-pinned"), emptyContext(), undefined) as any);
      expect(loadCalls).toBe(1); // streamSimple's ensureModelLoaded saw loadedModelId already set
    });
  });

  it("streamSimple: an MTP-unsupported load_model rejection surfaces the specific message as a chat error", async () => {
    const invoke = vi.fn();
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "plugin:file-downloader|get_downloads_root") return { path: "/data/downloads" };
      if (cmd === "plugin:local-llm|load_model") {
        throw new Error('model does not support speculative decoding (MTP): "fixture.litertlm"');
      }
      throw new Error(`unexpected invoke: ${cmd}`);
    });

    const pi = makeFakePi();
    localModelProviderFactory({ invoke })(pi as any);
    const streamSimple = pi.config!.streamSimple!;

    const events = await collectEvents(streamSimple(makeModel("fixture-pinned"), emptyContext(), undefined) as any);
    const errorEvent = events.find((e) => (e as { type: string }).type === "error") as
      | { type: "error"; error: { errorMessage?: string } }
      | undefined;
    expect(errorEvent).toBeDefined();
    expect(errorEvent!.error.errorMessage).toBe(
      'This model doesn\'t support MTP (multi-token prediction). Switch "Speculative decoding" to Auto or Off in Settings → Local model.',
    );
  });
```

(This nested `describe("loadEntryNow", ...)` goes inside the existing top-level `describe("localModelProviderFactory", ...)` block; the standalone `it(...)` after it is a sibling of the other top-level `streamSimple` tests.)

- [ ] **Step 2: Run tests to verify they fail**

Run: `npx vitest run tests/local-model-provider.test.ts -v`
Expected: FAIL — `factory.loadEntryNow` is not a function.

- [ ] **Step 3: Implement `describeLoadError` and refactor `toReadableStreamError`**

Replace the existing (lines 222-230):
```ts
/**
 * Extracts a readable error message from any `streamSimple` failure —
 * either the lazy `load_model` call or `generate` itself rejecting before a
 * single wire event arrived. See design decision 2 above.
 */
function toReadableStreamError(err: unknown): string {
  const message = err instanceof Error ? err.message : String(err);
  return message.startsWith(UNSUPPORTED_PLATFORM_PREFIX) ? DESKTOP_UNSUPPORTED_MESSAGE : DOWNLOAD_FIRST_MESSAGE;
}
```
with:
```ts
/** Substring of the message `LlmEngineHost.kt`'s `load()` throws when
 * `speculativeDecoding == "on"` AND its `Capabilities` probe has
 * DEFINITIVELY determined the model file lacks an MTP head (fail-fast path,
 * not the generic `Engine.initialize()` failure — see that file's `load()`
 * KDoc). This exact string survives verbatim through `describe(t)` ->
 * `invoke.reject(...)` -> the JS rejection's `.message`. */
const MTP_UNSUPPORTED_MARKER = "does not support speculative decoding";

/**
 * Extracts a readable error message from any `load_model`/`generate`
 * failure. Shared by `toReadableStreamError` (the lazy mid-chat load path)
 * and `loadEntryNow` (the explicit "Load now" button path) so both surfaces
 * give the identical, correct message for the one distinguishable failure
 * mode this app can recognize.
 */
function describeLoadError(err: unknown): string {
  const message = err instanceof Error ? err.message : String(err);
  if (message.includes(MTP_UNSUPPORTED_MARKER)) {
    return (
      "This model doesn't support MTP (multi-token prediction). Switch " +
      '"Speculative decoding" to Auto or Off in Settings → Local model.'
    );
  }
  return message.startsWith(UNSUPPORTED_PLATFORM_PREFIX) ? DESKTOP_UNSUPPORTED_MESSAGE : DOWNLOAD_FIRST_MESSAGE;
}

/**
 * Extracts a readable error message from any `streamSimple` failure —
 * either the lazy `load_model` call or `generate` itself rejecting before a
 * single wire event arrived. See design decision 2 above.
 */
function toReadableStreamError(err: unknown): string {
  return describeLoadError(err);
}
```

- [ ] **Step 4: Add `LoadEntryNowResult`, extend `LocalModelExtensionFactory`, and implement `loadEntryNow`**

Replace (lines 232-236):
```ts
/** Extension factory + an escape hatch to invalidate the currently-loaded
 * model tracking from OUTSIDE the extension-runtime closure — see
 * `resetLoadedModel`'s doc comment below for why this exists. */
export type LocalModelExtensionFactory = ExtensionFactory & { resetLoadedModel: () => void };
```
with:
```ts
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
```

Inside `localModelProviderFactory`, change the factory-level mutable slot (currently just before `extensionFactory`, around line 245):
```ts
  let resetCurrentSessionLoadedModel: (() => void) | null = null;
```
to:
```ts
  let resetCurrentSessionLoadedModel: (() => void) | null = null;
  let loadEntryNowCurrentSession: ((entryId: string) => Promise<LoadEntryNowResult>) | null = null;
```

Inside `extensionFactory`, right after `resetCurrentSessionLoadedModel = () => { loadedModelId = null; };` (currently lines 254-256), and right after `ensureModelLoaded`'s closing brace (currently line 289), add the new session-scoped function and wire the slot:

```ts
    resetCurrentSessionLoadedModel = () => {
      loadedModelId = null;
    };

    async function ensureModelLoaded(entry: LocalModelEntry & { fileName: string }): Promise<void> {
      if (loadedModelId === entry.id) return;
      const { path: downloadsRoot } = await deps.invoke<{ path: string }>("plugin:file-downloader|get_downloads_root");
      const modelPath = joinDownloadsPath(downloadsRoot, modelRelativePath(entry));
      await deps.invoke("plugin:local-llm|load_model", {
        modelPath,
        backend: "auto",
        speculativeDecoding: speculativeDecodingMode,
      });
      loadedModelId = entry.id;
    }

    /**
     * Explicit, non-lazy load — the "Load now" button's Pi RPC target
     * (`load_local_model`). Shares `loadedModelId`/`deps.invoke` with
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
      try {
        const { path: downloadsRoot } = await deps.invoke<{ path: string }>("plugin:file-downloader|get_downloads_root");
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
    loadEntryNowCurrentSession = loadEntryNow;
```

Finally, extend the `Object.assign` return (currently lines 513-549) — add a sibling property after the existing `resetLoadedModel`:
```ts
    resetLoadedModel: (): void => {
      resetCurrentSessionLoadedModel?.();
    },
  });
```
becomes:
```ts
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
```

- [ ] **Step 5: Run tests to verify they pass**

Run: `npx vitest run tests/local-model-provider.test.ts -v`
Expected: PASS (all tests)

- [ ] **Step 6: Run the full default suite and type-check**

Run: `npm test && npx tsc --noEmit`
Expected: PASS, no errors

- [ ] **Step 7: Commit**

```bash
git add src/extensions-default/local-model-provider.ts tests/local-model-provider.test.ts
git commit -m "feat(local-llm): add loadEntryNow + distinguishable MTP-unsupported error"
```

---

### Task 4: Pi RPC plumbing — types, client, server, worker wiring

**Files:**
- Modify: `src/pi-rpc/types.ts:131` area (new `PiRpcCommand` members + new result type)
- Modify: `src/pi-rpc/client.ts:297-299` area (new client methods)
- Modify: `src/agent/pi-rpc-server.ts:18` (import), `:178-234` (`PiRpcServerOptions`), `:1315-1323` (new case handlers)
- Modify: `src/agent/worker.ts:716` area (thread `loadEntryNow` through)
- Test: `tests/pi-rpc-sessions.test.ts` (new tests)

**Interfaces:**
- Consumes: `setLocalLlmSpeculativeDecoding`/`getLocalLlmSpeculativeDecoding` (Task 2), `LoadEntryNowResult` (Task 3, re-declared here as `LoadLocalModelResult` — see below), `localModelProvider.resetLoadedModel`/`loadEntryNow` (Task 3, already exposed on the factory).
- Produces: `PiRpcClient.setLocalLlmSpeculativeDecoding(mode): Promise<unknown>`, `PiRpcClient.loadLocalModel(entryId): Promise<LoadLocalModelResult>`. Consumed by Task 5 (UI).

- [ ] **Step 1: Write the failing tests**

Add to `tests/pi-rpc-sessions.test.ts`, right after the existing `preferHardwareAcceleratedModels` block (after the `it("set_prefer_hardware_accelerated_models does not throw when resetLocalModelLoad is not configured", ...)` test, before the closing `});` of the outer `describe`):

```ts
  // ── speculativeDecoding (MTP) global mode + explicit "Load now" ────────────

  it("set_local_llm_speculative_decoding calls the worker-state setter and resets local-model load tracking", async () => {
    const { port1, port2 } = createInMemoryChannel();
    const setLocalLlmSpeculativeDecoding = vi.fn();
    const resetLocalModelLoad = vi.fn();
    vi.doMock("../src/extensions-default/local-model-provider", async (importOriginal) => {
      const actual = await importOriginal<typeof import("../src/extensions-default/local-model-provider")>();
      return { ...actual, setLocalLlmSpeculativeDecoding };
    });
    const { createPiRpcServer: createServerWithMock } = await import("../src/agent/pi-rpc-server");
    createServerWithMock({ port: port2 as any, runtime, cwd: "/project", resetLocalModelLoad });
    const client = new PiRpcClient(port1 as any);

    await client.setLocalLlmSpeculativeDecoding("on");

    expect(setLocalLlmSpeculativeDecoding).toHaveBeenCalledWith("on");
    expect(resetLocalModelLoad).toHaveBeenCalledTimes(1);
    vi.doUnmock("../src/extensions-default/local-model-provider");
  });

  it("load_local_model calls loadLocalModelEntry and returns its result", async () => {
    const { port1, port2 } = createInMemoryChannel();
    const loadLocalModelEntry = vi.fn().mockResolvedValue({ ok: true, activeBackend: "npu", supportsSpeculativeDecoding: true });
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project", loadLocalModelEntry });
    const client = new PiRpcClient(port1 as any);

    const result = await client.loadLocalModel("qwen3-0.6b");

    expect(loadLocalModelEntry).toHaveBeenCalledWith("qwen3-0.6b");
    expect(result).toEqual({ ok: true, activeBackend: "npu", supportsSpeculativeDecoding: true });
  });

  it("load_local_model returns ok:false when loadLocalModelEntry is not configured", async () => {
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, cwd: "/project" });
    const client = new PiRpcClient(port1 as any);

    const result = await client.loadLocalModel("qwen3-0.6b");

    expect(result).toEqual({ ok: false, error: "load_local_model: loadLocalModelEntry not configured on RPC server" });
  });
```

Note: the first test above mocks `local-model-provider`'s exported setter directly to isolate the RPC-handler behavior (calls-the-setter + calls-reset) without depending on Task 2/3's real module state, matching this file's existing `vi.doMock`-per-test style used elsewhere for similar isolation (check the file's other `vi.doMock` usages for the exact import path style if this differs — adjust only the mock plumbing, not the assertions).

- [ ] **Step 2: Run tests to verify they fail**

Run: `npx vitest run tests/pi-rpc-sessions.test.ts -v`
Expected: FAIL — `client.setLocalLlmSpeculativeDecoding`/`client.loadLocalModel` are not functions; unknown command types.

- [ ] **Step 3: Add the two new command types and a result type — `src/pi-rpc/types.ts`**

Immediately after the existing (around line 131):
```ts
  | { id: string; type: "set_local_llm_constrained_decoding"; mode: "auto" | "on" | "off" }
```
add:
```ts
  // Sets LiteRT-LM's speculative-decoding (MTP) force mode for on-device
  // model loads. Not a pi-coding-agent setting — PiDroid-owned worker state
  // read by `local-model-provider`'s `ensureModelLoaded`/`loadEntryNow` at
  // LOAD time (not per-request, unlike constrained decoding), so it has no
  // SettingsManager counterpart and does not survive a worker restart on its
  // own; the UI re-pushes it at boot (see App.tsx). Also resets
  // `local-model-provider`'s `loadedModelId` tracking (like
  // `set_prefer_hardware_accelerated_models` does) so an already-loaded
  // model picks up the new mode on its NEXT load rather than staying stale.
  | { id: string; type: "set_local_llm_speculative_decoding"; mode: "auto" | "on" | "off" }
  // Explicitly loads a local-model catalog entry NOW (Settings "Load now"
  // button) rather than waiting for the first chat turn — see
  // `local-model-provider.ts`'s `loadEntryNow` doc comment.
  | { id: string; type: "load_local_model"; entryId: string }
```

Add the result type near `CurrentSettingsResult` (before its `export interface CurrentSettingsResult {` line, currently ~329):
```ts
/** Result of the `load_local_model` command — see
 * `local-model-provider.ts`'s `LoadEntryNowResult` (same shape; declared
 * separately here since this is the wire type consumed by `client.ts`, not
 * an import from worker-only code). */
export type LoadLocalModelResult =
  | { ok: true; activeBackend: string; supportsSpeculativeDecoding?: boolean }
  | { ok: false; error: string };

```

- [ ] **Step 4: Add the two client methods — `src/pi-rpc/client.ts`**

Add `LoadLocalModelResult` to the existing `import type { ... } from "./types"` (or the relevant type-only import block at the top of `client.ts` — find it and extend it, do not add a second import statement for the same module).

Immediately after the existing (around line 297-299):
```ts
  /** Sets the on-device constrained-decoding mode (see the command's doc in types.ts). */
  async setLocalLlmConstrainedDecoding(mode: "auto" | "on" | "off"): Promise<unknown> {
    return this.send({ type: "set_local_llm_constrained_decoding", mode } as Omit<PiRpcCommand, "id">);
  }
```
add:
```ts
  /** Sets the on-device speculative-decoding (MTP) force mode (see the command's doc in types.ts). */
  async setLocalLlmSpeculativeDecoding(mode: "auto" | "on" | "off"): Promise<unknown> {
    return this.send({ type: "set_local_llm_speculative_decoding", mode } as Omit<PiRpcCommand, "id">);
  }

  /** Loads a local-model catalog entry immediately (Settings "Load now" button). */
  loadLocalModel(entryId: string): Promise<LoadLocalModelResult> {
    return this.sendWithResult<LoadLocalModelResult>({ type: "load_local_model", entryId } as Omit<PiRpcCommand, "id">);
  }
```

- [ ] **Step 5: Add the case handlers and options — `src/agent/pi-rpc-server.ts`**

Extend the existing import (line 18):
```ts
import { setLocalLlmConstrainedDecoding } from "../extensions-default/local-model-provider";
```
to:
```ts
import { setLocalLlmConstrainedDecoding, setLocalLlmSpeculativeDecoding } from "../extensions-default/local-model-provider";
```

In `PiRpcServerOptions` (currently ending around line 233-234 with `resetLocalModelLoad?: () => void;`), add a sibling option right after it:
```ts
  resetLocalModelLoad?: () => void;
  /**
   * Runs `local-model-provider.ts`'s `loadEntryNow(entryId)` for the
   * currently-active session — the `load_local_model` command's target.
   * Optional so tests/harnesses that don't wire a local-model provider still
   * work (the handler resolves `{ ok: false, error }` instead of throwing;
   * see the case below).
   */
  loadLocalModelEntry?: (entryId: string) => Promise<{ ok: true; activeBackend: string; supportsSpeculativeDecoding?: boolean } | { ok: false; error: string }>;
}
```

Add the two case handlers right after the existing (currently lines 1315-1323):
```ts
      case "set_prefer_hardware_accelerated_models":
        if (!options.settingsStorage) {
          throw new Error(
            "set_prefer_hardware_accelerated_models: settingsStorage not configured on RPC server",
          );
        }
        options.settingsStorage.setPreferHardwareModels(command.enabled);
        options.resetLocalModelLoad?.();
        return ack();
```
add:
```ts
      case "set_local_llm_speculative_decoding":
        // Worker-side module state, applied at the NEXT load_model call
        // (not per-request, unlike constrained decoding) — so an
        // already-loaded model must be invalidated for the new mode to ever
        // take effect. Reuses the exact same reset plumbing
        // set_prefer_hardware_accelerated_models already established.
        setLocalLlmSpeculativeDecoding(command.mode);
        options.resetLocalModelLoad?.();
        return ack();

      case "load_local_model": {
        if (!options.loadLocalModelEntry) {
          return ackResult({ ok: false, error: "load_local_model: loadLocalModelEntry not configured on RPC server" });
        }
        const result = await options.loadLocalModelEntry(command.entryId);
        return ackResult(result);
      }
```

(Place both new cases anywhere convenient near the existing local-llm-related cases — e.g. right after `set_local_llm_constrained_decoding` or right after `set_prefer_hardware_accelerated_models`, whichever reads more naturally next to the surrounding cases in the file.)

- [ ] **Step 6: Wire `loadEntryNow` through `worker.ts`**

In `src/agent/worker.ts`, the existing (currently line 716):
```ts
    resetLocalModelLoad: localModelProvider.resetLoadedModel,
```
becomes:
```ts
    resetLocalModelLoad: localModelProvider.resetLoadedModel,
    loadLocalModelEntry: localModelProvider.loadEntryNow,
```

- [ ] **Step 7: Run tests to verify they pass**

Run: `npx vitest run tests/pi-rpc-sessions.test.ts -v`
Expected: PASS

If the `vi.doMock` isolation approach in Step 1 doesn't fit this test file's existing conventions once you look at it in full, replace that one test with a simpler direct assertion using the REAL `setLocalLlmSpeculativeDecoding`/`getLocalLlmSpeculativeDecoding` (import both, call the client method, assert `getLocalLlmSpeculativeDecoding()` reflects the change, then reset it back to `"auto"` at the end of the test) — same pragmatic pattern Task 2's `local-model-provider.test.ts` tests already use for `constrainedDecodingMode`. Either way, both assertions (setter called/state changed, AND `resetLocalModelLoad` invoked) must remain.

- [ ] **Step 8: Run the full default suite and type-check**

Run: `npm test && npx tsc --noEmit`
Expected: PASS, no errors

- [ ] **Step 9: Commit**

```bash
git add src/pi-rpc/types.ts src/pi-rpc/client.ts src/agent/pi-rpc-server.ts src/agent/worker.ts tests/pi-rpc-sessions.test.ts
git commit -m "feat(local-llm): wire speculative-decoding mode + load-now over Pi RPC"
```

---

### Task 5: UI — select control, "Load now" button, MTP display — `src/ui/LocalModelSection.tsx` + `src/App.tsx`

**Files:**
- Modify: `src/ui/LocalModelSection.tsx:1-16` (header doc comment), `:63-67` (imports), `:310-330` (state/handler), `:1070-1082` (badge/button block)
- Modify: `src/App.tsx:14`, `:239-243`, `:419-423` (boot re-push, both call sites)
- Test: `tests/local-llm-speculative-decoding.test.tsx` (extend, Task 1's file)

**Interfaces:**
- Consumes: `getSpeculativeDecodingMode`/`setSpeculativeDecodingMode` (Task 1), `client.setLocalLlmSpeculativeDecoding`/`client.loadLocalModel` (Task 4).
- Produces: `data-testid="local-model-speculative-decoding"` select, `data-testid="local-model-load-now-<id>"` button, `data-testid="local-model-badge-<id>"` badge text now includes an `MTP: supported`/`MTP: not supported` line when known.

- [ ] **Step 1: Write the failing tests**

Append to `tests/local-llm-speculative-decoding.test.tsx` (created in Task 1), after its existing `describe("local-llm-settings — speculative decoding persistence", ...)` block:

```tsx
import { render, screen, fireEvent, waitFor, cleanup } from "@testing-library/react";
import { LocalModelSection } from "../src/ui/LocalModelSection";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn().mockRejectedValue(new Error("UNSUPPORTED_PLATFORM: test")),
  Channel: class {},
}));

vi.mock("@pidroid/plugin-file-downloader", () => ({
  getDownloadsRoot: vi.fn().mockResolvedValue({ path: "/downloads" }),
  listDownloads: vi.fn().mockResolvedValue([]),
  startDownload: vi.fn(),
  cancelDownload: vi.fn(),
  verifyFile: vi.fn(),
  deleteFile: vi.fn(),
  subscribeDownloadEvents: vi.fn().mockResolvedValue(() => {}),
}));

vi.mock("@pidroid/plugin-local-llm", () => ({
  status: vi.fn().mockResolvedValue({ loaded: false }),
}));

vi.mock("../src/lib/auth", () => ({
  getCredential: vi.fn().mockResolvedValue(null),
  setCredential: vi.fn().mockResolvedValue(undefined),
  removeCredential: vi.fn().mockResolvedValue(undefined),
}));

beforeEach(() => {
  cleanup();
  localStorage.clear();
});

describe("LocalModelSection — speculative-decoding control", () => {
  function makeClient() {
    return {
      setLocalLlmSpeculativeDecoding: vi.fn().mockResolvedValue(undefined),
    } as any;
  }

  it("pushes the selected mode to the worker and persists it", async () => {
    const client = makeClient();
    render(<LocalModelSection client={client} />);

    const select = (await screen.findByTestId("local-model-speculative-decoding")) as HTMLSelectElement;
    expect(select.value).toBe("auto");

    fireEvent.change(select, { target: { value: "on" } });

    await waitFor(() => {
      expect(client.setLocalLlmSpeculativeDecoding).toHaveBeenCalledWith("on");
    });
    expect(getSpeculativeDecodingMode()).toBe("on");
  });

  it("renders the persisted mode on mount rather than always showing the default", async () => {
    setSpeculativeDecodingMode("off");
    render(<LocalModelSection client={makeClient()} />);

    const select = (await screen.findByTestId("local-model-speculative-decoding")) as HTMLSelectElement;
    expect(select.value).toBe("off");
  });
});
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `npx vitest run tests/local-llm-speculative-decoding.test.ts -v`
Expected: FAIL — no element with `data-testid="local-model-speculative-decoding"`.

- [ ] **Step 3: Implement the select control and its handler**

In `src/ui/LocalModelSection.tsx`, extend the existing import (currently lines 63-67):
```ts
import {
  getConstrainedDecodingMode,
  setConstrainedDecodingMode,
  type ConstrainedDecodingMode,
} from "../lib/local-llm-settings";
```
to:
```ts
import {
  getConstrainedDecodingMode,
  setConstrainedDecodingMode,
  type ConstrainedDecodingMode,
  getSpeculativeDecodingMode,
  setSpeculativeDecodingMode,
  type SpeculativeDecodingMode,
} from "../lib/local-llm-settings";
```

Right after the existing (currently lines 317-330):
```ts
  const [constrainedDecoding, setConstrainedDecodingState] = useState<ConstrainedDecodingMode>(
    () => getConstrainedDecodingMode(),
  );

  function handleConstrainedDecodingChange(mode: ConstrainedDecodingMode) {
    setConstrainedDecodingState(mode);
    setConstrainedDecodingMode(mode);
    // Applied immediately rather than on a Save button: this section has no
    // Save of its own (downloads apply as they happen), and the worker's copy
    // is only ever set by this push.
    void client?.setLocalLlmConstrainedDecoding(mode).catch((err: unknown) => {
      console.warn("[pidroid] set_local_llm_constrained_decoding failed:", err);
    });
  }
```
add:
```ts
  const [speculativeDecoding, setSpeculativeDecodingState] = useState<SpeculativeDecodingMode>(
    () => getSpeculativeDecodingMode(),
  );

  function handleSpeculativeDecodingChange(mode: SpeculativeDecodingMode) {
    setSpeculativeDecodingState(mode);
    setSpeculativeDecodingMode(mode);
    void client?.setLocalLlmSpeculativeDecoding(mode).catch((err: unknown) => {
      console.warn("[pidroid] set_local_llm_speculative_decoding failed:", err);
    });
  }

  const [loadNowBusy, setLoadNowBusy] = useState<Record<string, boolean>>({});

  async function handleLoadNow(entryId: string): Promise<void> {
    setLoadNowBusy((prev) => ({ ...prev, [entryId]: true }));
    try {
      const result = await client?.loadLocalModel(entryId);
      if (result?.ok) {
        try {
          const st = await getLocalLlmStatus();
          setLlmStatus(st);
        } catch {
          // Badge just won't refresh — same best-effort handling as the
          // mount-time status() call above.
        }
      } else {
        const message = result?.error ?? "Load failed: no response from worker.";
        setEntryStates((prev) => {
          const current = prev[entryId];
          return current ? { ...prev, [entryId]: { ...current, notice: message } } : prev;
        });
      }
    } catch (err) {
      const message = `Load failed: ${err instanceof Error ? err.message : String(err)}`;
      setEntryStates((prev) => {
        const current = prev[entryId];
        return current ? { ...prev, [entryId]: { ...current, notice: message } } : prev;
      });
    } finally {
      setLoadNowBusy((prev) => ({ ...prev, [entryId]: false }));
    }
  }
```

- [ ] **Step 4: Run the Task 1/5 test file to verify the new UI tests pass**

Run: `npx vitest run tests/local-llm-speculative-decoding.test.ts -v`
Expected: PASS — the two `describe` blocks (persistence + the select control) both pass. (The select JSX itself is added in Step 5 below; if this run still fails after Step 3 because the `<select>` markup doesn't exist yet, that's expected — proceed to Step 5 before re-running.)

- [ ] **Step 5: Add the `<select>` JSX and the "Load now" button + MTP display**

Right after the existing constrained-decoding row (currently lines 960-976):
```tsx
      <div className="settings-row">
        <label htmlFor="local-model-constrained-decoding">Constrained decoding</label>
        <select
          id="local-model-constrained-decoding"
          data-testid="local-model-constrained-decoding"
          value={constrainedDecoding}
          onChange={(e) => handleConstrainedDecodingChange(e.target.value as ConstrainedDecodingMode)}
        >
          <option value="auto">Auto (on when tools are available)</option>
          <option value="on">Always on</option>
          <option value="off">Off</option>
        </select>
      </div>
      <span className="settings-hint">
        Forces the on-device model's output to match the tool-call grammar. Experimental upstream;
        turn it off if tool calls misbehave.
      </span>
```
add:
```tsx
      <div className="settings-row">
        <label htmlFor="local-model-speculative-decoding">Speculative decoding (MTP)</label>
        <select
          id="local-model-speculative-decoding"
          data-testid="local-model-speculative-decoding"
          value={speculativeDecoding}
          onChange={(e) => handleSpeculativeDecodingChange(e.target.value as SpeculativeDecodingMode)}
        >
          <option value="auto">Auto (use the model's default)</option>
          <option value="on">Always on</option>
          <option value="off">Always off</option>
        </select>
      </div>
      <span className="settings-hint">
        Forces multi-token prediction on or off at load time. Most community model conversions have
        no MTP head — forcing "On" for one of those will fail to load; use "Load now" below to check.
      </span>
```

Then replace the existing "ready" badge block (currently lines 1070-1082):
```tsx
            {state.status === "ready" && (
              <>
                <button type="button" data-testid={`local-model-delete-${entry.id}`} onClick={() => void handleDelete(entry)}>
                  Delete
                </button>
                {isActive && llmStatus?.activeBackend && (
                  <span className="settings-hint" data-testid={`local-model-badge-${entry.id}`}>
                    Active backend: {llmStatus.activeBackend}
                    {llmStatus.supportsSpeculativeDecoding ? " · MTP" : ""}
                  </span>
                )}
              </>
            )}
```
with:
```tsx
            {state.status === "ready" && (
              <>
                <button type="button" data-testid={`local-model-delete-${entry.id}`} onClick={() => void handleDelete(entry)}>
                  Delete
                </button>
                <button
                  type="button"
                  data-testid={`local-model-load-now-${entry.id}`}
                  disabled={loadNowBusy[entry.id] === true}
                  onClick={() => void handleLoadNow(entry.id)}
                >
                  {loadNowBusy[entry.id] === true ? "Loading…" : "Load now"}
                </button>
                {isActive && llmStatus?.activeBackend && (
                  <span className="settings-hint" data-testid={`local-model-badge-${entry.id}`}>
                    Active backend: {llmStatus.activeBackend}
                    {llmStatus.supportsSpeculativeDecoding !== undefined && (
                      <>
                        <br />
                        MTP: {llmStatus.supportsSpeculativeDecoding ? "supported" : "not supported"}
                      </>
                    )}
                  </span>
                )}
              </>
            )}
```

Finally, correct the file's header doc comment (currently lines 9-12):
```
 *   - `@pidroid/plugin-local-llm` (`status()`, `unloadModel()`, `getDeviceSoc()`
 *     — this section never loads/generates, that's the worker-side
 *     `pidroid-local` provider's job, see
 *     `src/extensions-default/local-model-provider.ts`)
```
to:
```
 *   - `@pidroid/plugin-local-llm` (`status()`, `unloadModel()`, `getDeviceSoc()`
 *     — this section never calls `plugin:local-llm|generate` directly, that's
 *     the worker-side `pidroid-local` provider's job (see
 *     `src/extensions-default/local-model-provider.ts`). It DOES trigger an
 *     explicit `load_model` via the "Load now" button (Pi RPC
 *     `load_local_model` -> that provider's `loadEntryNow`), deliberately —
 *     see docs/superpowers/specs/2026-07-31-mtp-force-setting-design.md for
 *     why: surfacing detected MTP support and forced-mode load failures in
 *     Settings without waiting for a chat turn)
```

- [ ] **Step 6: Run tests to verify they pass**

Run: `npx vitest run tests/local-llm-speculative-decoding.test.ts -v`
Expected: PASS (both describe blocks)

- [ ] **Step 7: Wire the boot re-push — `src/App.tsx`**

Extend the existing import (line 14):
```ts
import { getConstrainedDecodingMode } from "./lib/local-llm-settings";
```
to:
```ts
import { getConstrainedDecodingMode, getSpeculativeDecodingMode } from "./lib/local-llm-settings";
```

At both existing call sites (currently lines 239-243 and 419-423), which each read:
```ts
          void rpcClient
            .setLocalLlmConstrainedDecoding(getConstrainedDecodingMode())
            .catch((err: unknown) => {
              console.warn("[pidroid] initial set_local_llm_constrained_decoding failed:", err);
            });
```
add, immediately after each one (note the first call site is indented one level deeper than the second — match the surrounding indentation at each site rather than copying verbatim):
```ts
          void rpcClient
            .setLocalLlmSpeculativeDecoding(getSpeculativeDecodingMode())
            .catch((err: unknown) => {
              console.warn("[pidroid] initial set_local_llm_speculative_decoding failed:", err);
            });
```

- [ ] **Step 8: Run the full default suite and type-check**

Run: `npm test && npx tsc --noEmit`
Expected: PASS, no errors

- [ ] **Step 9: Commit**

```bash
git add src/ui/LocalModelSection.tsx src/App.tsx tests/local-llm-speculative-decoding.test.tsx
git commit -m "feat(local-llm): Settings MTP force control + Load now action"
```

---

### Task 6: E2E coverage — Playwright

**Files:**
- Modify: `tests/e2e/fixtures/tauri-mock.ts` (add `load_model` error-injection hook)
- Create: `tests/e2e/local-llm-speculative-decoding.spec.ts` (mirrors `local-llm-constrained-decoding.spec.ts`)
- Modify: `tests/e2e/local-model-settings.spec.ts` (update the MTP badge test text, add Load-now success/failure tests)

**Interfaces:**
- Consumes: `data-testid="local-model-speculative-decoding"`, `data-testid="local-model-load-now-<id>"`, `data-testid="local-model-badge-<id>"` (Task 5).

- [ ] **Step 1: Add the error-injection hook to the shared mock fixture**

In `tests/e2e/fixtures/tauri-mock.ts`, the existing (near line 204):
```js
  let mockLoadModelResult = { activeBackend: "gpu", supportsSpeculativeDecoding: false };
```
gains a sibling:
```js
  let mockLoadModelResult = { activeBackend: "gpu", supportsSpeculativeDecoding: false };
  let mockLoadModelError = null;
```

The scriptable API object (near line 206-253) gains a new method, added right after the existing `setLoadModelResult`:
```js
    setLoadModelResult(result) {
      mockLoadModelResult = result;
    },
```
becomes:
```js
    setLoadModelResult(result) {
      mockLoadModelResult = result;
    },
    // Makes the NEXT load_model() call reject with `message` (then reverts
    // to the normal mockLoadModelResult success) — drives the "Load now"
    // failure path (e.g. a forced-"on" MTP-unsupported rejection).
    failNextLoadModel(message) {
      mockLoadModelError = message;
    },
```

The `load_model` case (near line 845):
```js
      case "plugin:local-llm|load_model":
        return mockLoadModelResult;
```
becomes:
```js
      case "plugin:local-llm|load_model": {
        if (mockLoadModelError) {
          const message = mockLoadModelError;
          mockLoadModelError = null;
          throw new Error(message);
        }
        return mockLoadModelResult;
      }
```

- [ ] **Step 2: Create the speculative-decoding select spec**

Create `tests/e2e/local-llm-speculative-decoding.spec.ts`:

```ts
/**
 * E2E coverage for the Settings → Local model "Speculative decoding (MTP)"
 * control (`LocalModelSection`, driving LiteRT-LM's
 * `ExperimentalFlags.enableSpeculativeDecoding`).
 *
 * Mirrors tests/e2e/local-llm-constrained-decoding.spec.ts exactly — same
 * catalog-independent reasoning (this control renders from
 * LocalModelSection's own state, not a catalog row) and the same "re-apply
 * path" bug shape from docs/dev/test-infrastructure.md: the worker's copy is
 * module state with no SettingsManager counterpart, so a worker restart
 * resets it to "auto" until App.tsx re-pushes the persisted value at boot.
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";
import type { Page } from "@playwright/test";

const CONTROL = "[data-testid='local-model-speculative-decoding']";

async function openSettings(page: Page): Promise<void> {
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 10_000 });
}

test.describe("Settings → Local model: speculative decoding (MTP)", () => {
  test("defaults to auto, and a chosen mode survives a full page reload", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);
    await openSettings(page);

    const control = page.locator(CONTROL);
    await expect(control).toBeVisible({ timeout: 10_000 });
    await expect(control).toHaveValue("auto");

    await control.selectOption("on");
    await expect(control).toHaveValue("on");

    await page.reload();
    await waitForWorkerBoot(page);
    await openSettings(page);

    await expect(page.locator(CONTROL)).toHaveValue("on", { timeout: 10_000 });
  });

  test("offers exactly the three documented modes", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);
    await openSettings(page);

    const options = await page.locator(`${CONTROL} option`).allTextContents();
    expect(options).toEqual([
      "Auto (use the model's default)",
      "Always on",
      "Always off",
    ]);
  });
});
```

- [ ] **Step 3: Update the MTP badge test and add Load-now tests in `tests/e2e/local-model-settings.spec.ts`**

Update the existing `"MTP badge: active backend + speculative decoding shown once ready"` test's final assertion (currently line 163):
```ts
    const badge = page.getByTestId(`local-model-badge-${QWEN_0_6B_ID}`);
    await expect(badge).toBeVisible({ timeout: 5_000 });
    await expect(badge).toHaveText("Active backend: npu · MTP");
```
to:
```ts
    const badge = page.getByTestId(`local-model-badge-${QWEN_0_6B_ID}`);
    await expect(badge).toBeVisible({ timeout: 5_000 });
    await expect(badge).toHaveText("Active backend: npuMTP: supported");
```
(Playwright's `toHaveText` normalizes whitespace and strips the `<br>`'s rendered line break down to no separator in `textContent`, matching how `toHaveText` already worked against the old `·`-joined single-line text. Run the test after this change — Step 4 below — and if the actual rendered text differs from this string, use the real observed text rather than guessing further; do not leave the assertion on the pre-change string.)

Add two new tests after it (still inside `test.describe("Settings — Local model", ...)`):
```ts
  test("Load now: success updates the badge with detected MTP support", async ({ page }) => {
    await openSettings(page);
    const downloadId = await startDownloadAndGetId(page, QWEN_0_6B_ID);
    await page.evaluate(
      ({ path, hex }) => window.__pidroidLocalModelMock.setSha256(path, hex),
      { path: QWEN_0_6B_PATH, hex: QWEN_0_6B_SHA256 },
    );
    await emitEvent(page, downloadId, {
      status: "complete",
      bytesDownloaded: QWEN_0_6B_SIZE_BYTES,
      totalBytes: QWEN_0_6B_SIZE_BYTES,
      absolutePath: QWEN_0_6B_PATH,
    });
    await expect(page.getByTestId(`local-model-delete-${QWEN_0_6B_ID}`)).toBeVisible({ timeout: 5_000 });

    await page.evaluate(
      ({ modelPath }) => {
        window.__pidroidLocalModelMock.setLoadModelResult({
          activeBackend: "npu",
          supportsSpeculativeDecoding: true,
        });
        window.__pidroidLocalModelMock.setLocalLlmStatus({
          loaded: true,
          modelPath,
          activeBackend: "npu",
          supportsSpeculativeDecoding: true,
        });
      },
      { modelPath: QWEN_0_6B_PATH },
    );

    await page.getByTestId(`local-model-load-now-${QWEN_0_6B_ID}`).click();

    const badge = page.getByTestId(`local-model-badge-${QWEN_0_6B_ID}`);
    await expect(badge).toBeVisible({ timeout: 5_000 });
    await expect(badge).toContainText("Active backend: npu");
    await expect(badge).toContainText("MTP: supported");
  });

  test("Load now: forced-MTP-unsupported failure shows the specific notice", async ({ page }) => {
    await openSettings(page);
    const downloadId = await startDownloadAndGetId(page, QWEN_0_6B_ID);
    await page.evaluate(
      ({ path, hex }) => window.__pidroidLocalModelMock.setSha256(path, hex),
      { path: QWEN_0_6B_PATH, hex: QWEN_0_6B_SHA256 },
    );
    await emitEvent(page, downloadId, {
      status: "complete",
      bytesDownloaded: QWEN_0_6B_SIZE_BYTES,
      totalBytes: QWEN_0_6B_SIZE_BYTES,
      absolutePath: QWEN_0_6B_PATH,
    });
    await expect(page.getByTestId(`local-model-delete-${QWEN_0_6B_ID}`)).toBeVisible({ timeout: 5_000 });

    await page.evaluate(() =>
      window.__pidroidLocalModelMock.failNextLoadModel(
        'model does not support speculative decoding (MTP): "qwen3-0.6b"',
      ),
    );

    await page.getByTestId(`local-model-load-now-${QWEN_0_6B_ID}`).click();

    await expect(page.getByTestId(`local-model-notice-${QWEN_0_6B_ID}`)).toHaveText(
      'This model doesn\'t support MTP (multi-token prediction). Switch "Speculative decoding" to Auto or Off in Settings → Local model.',
      { timeout: 5_000 },
    );
  });
```

- [ ] **Step 4: Run the new/updated Playwright specs**

Run: `npx playwright install chromium` (if not already done this session; see AGENTS.md), then:
`npx playwright test local-llm-speculative-decoding.spec.ts local-model-settings.spec.ts`
Expected: PASS. If the MTP-badge text assertion from Step 3 fails, replace it with the actual text Playwright reports and re-run — do not guess further at the whitespace/line-break normalization.

- [ ] **Step 5: Commit**

```bash
git add tests/e2e/fixtures/tauri-mock.ts tests/e2e/local-llm-speculative-decoding.spec.ts tests/e2e/local-model-settings.spec.ts
git commit -m "test(local-llm): e2e coverage for MTP force setting + Load now"
```

---

### Task 7: Android verification (mandatory)

**Files:** none expected — verification only, per `AGENTS.md`'s "Android verification is mandatory for worker-side changes" (this plan touches `src/extensions-default/local-model-provider.ts`, `src/agent/pi-rpc-server.ts`, `src/agent/worker.ts`).

- [ ] **Step 1: Confirm toolchain/emulator availability**

Run: `$HOME/Android/Sdk/platform-tools/adb devices`
If empty and no toolchain: follow AGENTS.md's "Toolchain missing? Install it" steps (`npm install`, `bash scripts/setup-android-env.sh --with-playwright`, `source scripts/android-env.sh`, `npm run android:init`) before continuing. If an emulator genuinely cannot be started (no KVM), stop and report BLOCKED for the emulator layer only — do not skip the toolchain-only checks below.

- [ ] **Step 2: Run the local-LLM Android spec (or the closest existing one covering `load_model`)**

Run: `npx vitest run --config vitest.android.config.ts tests/android/local-llm.spec.ts` (adjust the exact filename to whatever the repo's Android suite actually calls its local-LLM spec — confirm with `ls tests/android/ | grep -i llm` first)
Expected: PASS

- [ ] **Step 3: If time/budget allows, run the full Android suite**

Run: `npm run test:android`
Expected: PASS

- [ ] **Step 4: If anything fails**

Use `superpowers:systematic-debugging` to diagnose. Do not patch around a red Android suite with a unit-test-only fix — the whole reason this task exists is that WASM instantiation, MessagePort transfers, and real Tauri-IPC plumbing only fully exercise on a real Android WebView (AGENTS.md).

---

## Plan Self-Review Notes

- **Spec coverage:** Goals 1-3 covered by Tasks 1-6 (persistence: Task 1; load-time wiring: Task 2; Load-now + error message: Task 3; RPC: Task 4; UI: Task 5; e2e: Task 6). Non-goals (per-model setting, auto-load-on-picker-select) deliberately have no task. Error-handling table's two rows are Task 3 (marker case) and existing/unchanged fallback (generic case) — both covered by Task 3's tests. Boot re-push (design §6) is Task 5 Step 7. Android mandatory-verification (AGENTS.md) is Task 7.
- **Type consistency:** `SpeculativeDecodingMode` (Tasks 1 and 2) is the SAME string union in two different modules (`local-llm-settings.ts` and `local-model-provider.ts`) — intentionally not shared/imported across that boundary, mirroring the pre-existing `ConstrainedDecodingMode` split (same duplication already exists in the codebase for that setting). `LoadEntryNowResult` (Task 3, worker-internal) and `LoadLocalModelResult` (Task 4, wire type) are the same shape declared twice for the same reason — verify both stay in sync if either changes. `loadEntryNow`'s signature (`(entryId: string) => Promise<LoadEntryNowResult>`) is used identically in Task 3 (definition), Task 4 (RPC server option + worker.ts wiring), matching throughout.
- **No placeholders:** every step above has concrete, complete code — the only two spots deliberately marked "confirm against real output" are the Task 6 MTP-badge whitespace assertion and Task 7's exact Android spec filename, both because the correct value depends on running something this document can't execute; both call out exactly what to run to resolve them, not what to guess.
