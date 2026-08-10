/**
 * Desktop end-to-end acceptance for the llama.cpp/GGUF runtime.
 *
 * ── What this covers that nothing else did ───────────────────────────────
 * Before this suite the coverage matrix had a hole on the diagonal:
 *
 *   layer                   engine   Tauri IPC   runs off-device
 *   cargo tests (61)        real     —           yes
 *   Playwright E2E          —        mocked      yes
 *   Android emulator specs  real     real        NO (needs a device)
 *
 * Nothing that ran off-device put a REAL engine behind a REAL Tauri IPC
 * bridge. This suite does: the shipping desktop binary, its own WebView, its
 * own `__TAURI_INTERNALS__` bridge, the plugin's own guest-js bindings, a
 * real `Channel`, and a real 550 MB GGUF decoded by real llama.cpp. That is
 * newly possible because
 * `src-tauri/plugins/tauri-plugin-local-llm/src/desktop.rs` constructs a real
 * `LlamaCppEngine` on desktop — `Runtime::LitertLm` cannot exist there (it is
 * Kotlin), which makes llama.cpp the first local-LLM engine testable without
 * an emulator.
 *
 * ── What this does NOT cover, and why ────────────────────────────────────
 * It does not drive the React UI or the agent worker. That is not a choice;
 * WebKitGTK 2.52 (the only WebView Tauri has on Linux) cannot run PiDroid's
 * frontend at all:
 *
 *   - `navigator.storage` is undefined — the `StorageAPI`, `FileSystem`,
 *     `FileSystemWritableStream` and `AccessHandle` runtime features all
 *     ship DISABLED in WebKitGTK, and neither wry 0.55 nor tauri-runtime-wry
 *     exposes `webkit_settings_set_feature_enabled` to turn them on;
 *   - so `src/agent/opfs-fs-root.ts`'s `isOpfsEnv` is false, and
 *     pi-coding-agent's prompt-templates module throws "OPFS not available in
 *     this environment" from a module-scope sync read — React never mounts,
 *     `#root` stays empty;
 *   - and even with all four features force-enabled (verified with a
 *     standalone GTK WebView harness), `createSyncAccessHandle()` throws
 *     `NotSupportedError: Backend does not support this operation` — the OPFS
 *     sync-handle backend the whole `src/agent/fs-drivers/opfs.ts` layer is
 *     built on is simply not implemented in this port.
 *
 * See tests/desktop/README.md for the full evidence. The UI→worker leg of
 * the local-model path therefore remains Android-emulator-only; this suite
 * closes the worker→IPC→engine leg, which was previously device-only too.
 *
 * ── Fixture honesty ──────────────────────────────────────────────────────
 * The model is the SHIPPING catalog entry `qwen3.5-0.8b`'s own pinned
 * artifact, verified against `catalog-data.json`'s sha256 before it is
 * handed to the engine, placed at the path the APP's own
 * `modelRelativePath()` computes under the APP's own downloads root. Nothing
 * about the file, its location or the request shape is invented here.
 *
 * ── Shared engine state across specs ─────────────────────────────────────
 * All four specs share ONE app process and ONE loaded model — the engine
 * holds one model at a time, and a load costs ~2 s, so reloading per spec
 * would be waste, not isolation. `ensureModelLoaded()` keeps each spec
 * runnable on its own anyway (`vitest -t "streams real"` works): it is a
 * single `status` round trip when the model is already loaded. If you add a
 * spec that UNLOADS or swaps the model, call `ensureModelLoaded()` from the
 * ones after it too.
 */
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import {
  startApp,
  invokeInApp,
  loadGuestModule,
  GUEST_MODULE_GLOBAL,
  type DesktopApp,
} from "./helpers/app";
import { FatalWaitError, waitFor } from "./helpers/webdriver";
import { catalogEntry, ensureCachedGguf, placeModel } from "./helpers/model-fixture";
import { modelRelativePath } from "../../src/local-llm/catalog";

let app: DesktopApp;
/** Absolute path the app itself resolves for this entry's portable slot. */
let modelPath = "";

const entry = catalogEntry();

// ---------------------------------------------------------------------------
// Wire-shape checks — an independent copy of the `LlmEvent` union, for the
// same reason tests/android/local-llm-llama.spec.ts keeps one: the wire union
// is engine-agnostic by design, so a spec asserting against its own copy is
// what would catch a llama.cpp-only regression that a shared type would hide.
// ---------------------------------------------------------------------------

interface LlmEventLike {
  type: string;
  text?: unknown;
  promptTokens?: unknown;
  completionTokens?: unknown;
  message?: unknown;
}

function assertEventShape(e: unknown): asserts e is LlmEventLike {
  expect(e, "event must be an object").toBeTypeOf("object");
  expect(e).not.toBeNull();
  const ev = e as Record<string, unknown>;
  expect(ev["type"], `event missing "type": ${JSON.stringify(ev)}`).toBeTypeOf("string");
  switch (ev["type"]) {
    case "text_delta":
    case "thinking_delta":
      expect(Object.keys(ev).sort(), JSON.stringify(ev)).toEqual(["text", "type"]);
      expect(ev["text"]).toBeTypeOf("string");
      break;
    case "tool_call":
      expect(Object.keys(ev).sort(), JSON.stringify(ev)).toEqual(["argsJson", "id", "name", "type"]);
      break;
    case "usage":
      expect(Object.keys(ev).sort(), JSON.stringify(ev)).toEqual([
        "completionTokens",
        "promptTokens",
        "type",
      ]);
      expect(ev["promptTokens"]).toBeTypeOf("number");
      expect(ev["completionTokens"]).toBeTypeOf("number");
      break;
    case "done":
      expect(Object.keys(ev).sort(), JSON.stringify(ev)).toEqual(["type"]);
      break;
    case "error":
      expect(Object.keys(ev).sort(), JSON.stringify(ev)).toEqual(["message", "type"]);
      expect(ev["message"]).toBeTypeOf("string");
      break;
    default:
      throw new Error(`unknown LlmEvent type on the wire: ${JSON.stringify(ev)}`);
  }
}

/** Exactly one terminal event, and nothing after it. */
function assertExactlyOneTerminalEvent(events: LlmEventLike[]): LlmEventLike {
  const idx = events.findIndex((e) => e.type === "done" || e.type === "error");
  expect(idx, `expected a terminal event; got ${JSON.stringify(events)}`).toBeGreaterThanOrEqual(0);
  expect(
    events.slice(idx + 1),
    `no event may follow the terminal one; got ${JSON.stringify(events.slice(idx + 1))}`,
  ).toEqual([]);
  return events[idx]!;
}

function textOf(events: LlmEventLike[]): string {
  return events
    .filter((e) => e.type === "text_delta")
    .map((e) => e.text as string)
    .join("");
}

// ---------------------------------------------------------------------------
// Page-context drivers. `generate` streams over time, so it is STARTED in the
// page (events accumulating on a window global) and polled from here — rather
// than awaited inside one executeAsync — so the spec can act (cancel) while
// the decode is still running.
// ---------------------------------------------------------------------------

interface GenerateState {
  events: LlmEventLike[];
  invokeSettled: boolean;
  invokeError: string | null;
}

async function startGenerate(request: Record<string, unknown>): Promise<void> {
  const result = await app.driver.execute<string>(
    `const request = arguments[0];
     window.__pidroidGen = { events: [], invokeSettled: false, invokeError: null };
     ${GUEST_MODULE_GLOBAL}.generate(request, (e) => window.__pidroidGen.events.push(e)).then(
       () => { window.__pidroidGen.invokeSettled = true; },
       (e) => { window.__pidroidGen.invokeSettled = true; window.__pidroidGen.invokeError = String(e); },
     );
     return "started";`,
    [request],
  );
  expect(result).toBe("started");
}

function readGenerate(): Promise<GenerateState> {
  return app.driver.execute<GenerateState>(`return window.__pidroidGen;`);
}

function hasTerminal(state: GenerateState): boolean {
  return state.events.some((e) => e.type === "done" || e.type === "error");
}

/**
 * Terminal event, or `null` while the decode is still running — and a THROW
 * if the `generate` invoke itself rejected without ever emitting one.
 *
 * That last case is why this is a function rather than an inline predicate: a
 * mutation run (bogus model path) proved that polling only for a terminal
 * event turns "generate rejected immediately" into a ten-minute hang instead
 * of a failure. The engine's real settle path is a wire event; an invoke
 * rejection with no wire event is a bug, and must read as one.
 */
async function pollForTerminal(): Promise<GenerateState | null> {
  const state = await readGenerate();
  if (hasTerminal(state)) return state;
  if (state.invokeError !== null) {
    throw new FatalWaitError(
      `generate() rejected without emitting a terminal wire event: ${state.invokeError}`,
    );
  }
  return null;
}

interface LocalLlmStatus {
  loaded: boolean;
  runtime?: string;
  modelPath?: string;
  activeBackend?: string;
}

function readStatus(): Promise<LocalLlmStatus> {
  return invokeInApp<LocalLlmStatus>(app.driver, "plugin:local-llm|status");
}

/** Loads the model, asserting the call resolves. Shared by the load spec (which
 * then asserts the whole reported status) and by `ensureModelLoaded`. */
async function loadModelNow(): Promise<string> {
  const loaded = await app.driver.executeAsync<string>(
    `const [modelPath, contextSize, done] = arguments;
     ${GUEST_MODULE_GLOBAL}
       .loadModel({ modelPath, backend: "auto", runtime: "llama-cpp", contextSize })
       .then((r) => done("ok:" + JSON.stringify(r)), (e) => done("ERR:" + String(e)));`,
    // Exactly what src/extensions-default/local-model-provider.ts sends for a
    // llama-cpp slot: backend "auto", the slot's runtime, and the entry's own
    // contextWindow as n_ctx.
    [modelPath, entry.contextWindow],
  );
  expect(loaded, "loadModel must resolve").toMatch(/^ok:/);
  return loaded;
}

/**
 * Makes the generate/cancel specs runnable ON THEIR OWN.
 *
 * The engine holds one model at a time and the load survives across specs, so
 * running the file top-to-bottom would work without this — but
 * `vitest -t "streams real"` would then fail with `NO_MODEL_LOADED`, sending
 * whoever is debugging one test chasing a ghost. This is a no-op (one `status`
 * round trip) in a full run and a ~2 s load in a filtered one.
 */
async function ensureModelLoaded(): Promise<void> {
  const status = await readStatus();
  if (status.loaded && status.runtime === "llama-cpp" && status.modelPath === modelPath) return;
  await loadModelNow();
}

beforeAll(async () => {
  const cached = await ensureCachedGguf();
  app = await startApp({ waitForBoot: false });
  await loadGuestModule(app.driver);
  const { path: downloadsRoot } = await invokeInApp<{ path: string }>(
    app.driver,
    "plugin:file-downloader|get_downloads_root",
  );
  modelPath = placeModel(downloadsRoot, cached);
  // The app's own path computation, not a literal spelled out here.
  expect(modelPath).toBe(`${downloadsRoot}/${modelRelativePath(entry, "portable")}`);
}, 900_000);

afterAll(async () => {
  await app?.stop();
});

describe("llama.cpp runtime, real engine behind real Tauri IPC", () => {
  it("loads the shipping catalog entry's own GGUF and reports it back", async () => {
    const loaded = await loadModelNow();
    expect(JSON.parse(loaded.slice(3))).toEqual({ activeBackend: "cpu" });

    const status = await readStatus();
    // The engine's own view: it is the llama.cpp engine that holds the model,
    // and the file it holds is the .gguf at the app-computed slot path. Had
    // the `runtime` field not survived the IPC hop as "llama-cpp", the load
    // would have gone to `Runtime::LitertLm` and failed with
    // UNSUPPORTED_PLATFORM instead.
    expect(status.loaded).toBe(true);
    expect(status.runtime).toBe("llama-cpp");
    expect(status.modelPath).toBe(modelPath);
    expect(status.modelPath!.endsWith(".gguf")).toBe(true);
    expect(status.activeBackend).toBe("cpu");
  });

  it("streams real generated tokens back over a real Channel", async () => {
    await ensureModelLoaded();
    const requestId = `desktop-${Date.now()}`;
    await startGenerate({
      requestId,
      messages: [{ role: "user", text: "Reply with exactly one word: BANANA" }],
      systemPrompt: "You are a terse assistant. Answer in as few words as possible.",
      maxTokens: 64,
      temperature: 0,
      // Qwen3.5 reasons by default; this is the documented off switch and is
      // what keeps the assertion about ANSWER text (not thinking text).
      enableThinking: false,
    });

    const final = await waitFor(
      pollForTerminal,
      "the decode to reach a terminal event",
      300_000,
      500,
    );

    for (const e of final.events) assertEventShape(e);
    const terminal = assertExactlyOneTerminalEvent(final.events);
    expect(terminal.type, `terminal event was ${JSON.stringify(terminal)}`).toBe("done");
    expect(final.invokeError).toBeNull();

    const text = textOf(final.events);
    console.log(`[desktop] generated ${JSON.stringify(text)}`);
    // The load-bearing assertion: characters that exist only because a real
    // llama.cpp decode produced them. Nothing in this process could have
    // supplied them — there is no mock in this build (the suite's Vite server
    // runs without PIDROID_MOCK_LLM) and the IPC bridge is the app's own.
    expect(final.events.filter((e) => e.type === "text_delta").length).toBeGreaterThan(0);
    expect(text.trim().length).toBeGreaterThan(0);

    const usage = final.events.find((e) => e.type === "usage");
    expect(usage, "a usage event must arrive").toBeDefined();
    expect(usage!.promptTokens as number).toBeGreaterThan(0);
    expect(usage!.completionTokens as number).toBeGreaterThan(0);
  });

  it("cancel_generation stops a running decode", async () => {
    await ensureModelLoaded();
    const requestId = `desktop-cancel-${Date.now()}`;
    const maxTokens = 1024;
    await startGenerate({
      requestId,
      messages: [
        { role: "user", text: "Count from 1 to 400. One number per line. Do not stop early." },
      ],
      maxTokens,
      temperature: 0,
      enableThinking: false,
    });

    // Wait until the decode is demonstrably running before cancelling, so a
    // pass cannot come from cancelling something that never started.
    const beforeCancel = await waitFor(
      async () => {
        const state = await readGenerate();
        if (state.invokeError !== null) {
          throw new FatalWaitError(`generate() rejected before any token: ${state.invokeError}`);
        }
        const deltas = state.events.filter((e) => e.type === "text_delta").length;
        // A terminal event before the 5th delta means the decode is OVER and
        // the ≥5 threshold can never be met — waiting out the 300 s would then
        // report "timed out waiting for the decode to emit its first tokens",
        // which is the wrong diagnosis for "it finished in 3 tokens" or for a
        // regression that stopped token emission. Turn it into an instant,
        // legible failure that names what actually happened.
        if (hasTerminal(state)) {
          throw new FatalWaitError(
            `the decode reached a terminal event after only ${deltas} text_delta(s), before ` +
              `this test could cancel it — nothing was cancelled. Events: ` +
              JSON.stringify(state.events),
          );
        }
        return deltas >= 5 ? state : null;
      },
      "the decode to emit its first tokens",
      300_000,
      250,
    );
    // No `expect(hasTerminal(...)).toBe(false)` here: the probe above already
    // throws on a terminal event, so reaching this line means the decode is
    // still running.
    const deltasAtCancel = beforeCancel.events.filter((e) => e.type === "text_delta").length;

    const cancelledAt = Date.now();
    await invokeInApp(app.driver, "plugin:local-llm|cancel_generation", { requestId });

    const final = await waitFor(
      pollForTerminal,
      "the cancelled decode to settle",
      60_000,
      250,
    );
    const settleMs = Date.now() - cancelledAt;
    console.log(`[desktop] cancelled decode settled after ${settleMs}ms`);

    for (const e of final.events) assertEventShape(e);
    const terminal = assertExactlyOneTerminalEvent(final.events);

    // A cancelled decode terminates as an ERROR carrying llama/mod.rs's
    // `Error::Cancelled` display string, NOT as `done`: `decode_turn` returns
    // `Err(Error::Cancelled)` from its per-token poll, which
    // llama_cpp_engine.rs maps to `LlmEvent::Error`. That also means the
    // `Usage` event at the end of `run_generation` is never reached — asserted
    // below, because "no usage on a cancelled run" is a real part of the
    // contract `event-adapter.ts` consumes, not an accident.
    expect(terminal.type).toBe("error");
    expect(String(terminal.message)).toMatch(/cancel/i);
    expect(
      final.events.find((e) => e.type === "usage"),
      "a cancelled decode never reaches run_generation's Usage emission",
    ).toBeUndefined();

    // Three independent halves, and each rules out a different false pass.
    // `settleMs` alone would pass if the model happened to finish right then;
    // `deltasAfterCancel` alone would pass if the decode had already stalled;
    // `< maxTokens` alone would pass if the model just stopped on its own.
    const deltasAtTerminal = final.events.filter((e) => e.type === "text_delta").length;
    const deltasAfterCancel = deltasAtTerminal - deltasAtCancel;
    console.log(
      `[desktop] ${deltasAtCancel} deltas at cancel, ${deltasAtTerminal} at terminal ` +
        `(+${deltasAfterCancel}), cap was ${maxTokens}`,
    );
    expect(settleMs).toBeLessThan(30_000);
    expect(deltasAfterCancel).toBeLessThan(100);
    expect(deltasAtTerminal).toBeLessThan(maxTokens);
  });

  it("the LiteRT-LM runtime is unconstructible here, and says so", async () => {
    // The other half of desktop.rs's factory. Asserted through the same real
    // IPC path so the error string callers pattern-match on
    // (`local-model-provider.ts`'s UNSUPPORTED_PLATFORM prefix) is checked as
    // it actually arrives in JS, not as Rust spells it.
    const result = await app.driver.executeAsync<string>(
      `const [modelPath, done] = arguments;
       ${GUEST_MODULE_GLOBAL}
         .loadModel({ modelPath, backend: "auto", runtime: "litert-lm" })
         .then(() => done("UNEXPECTED_OK"), (e) => done("ERR:" + String(e)));`,
      [modelPath],
    );
    expect(result).toMatch(/^ERR:/);
    expect(result).toContain("UNSUPPORTED_PLATFORM");
  });
});
