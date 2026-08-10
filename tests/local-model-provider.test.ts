import { afterEach, describe, expect, it, vi } from "vitest";
import type { Api, Context, Model } from "@earendil-works/pi-ai";
import { getSupportedThinkingLevels } from "@earendil-works/pi-ai";
import type { LocalModelEntry } from "../src/local-llm/catalog";

// --- Mock @tauri-apps/api/core: minimal Channel (mirrors tests/llm-fetch.test.ts's
// FakeChannel exactly — no-arg constructor, caller-assigned `onmessage`) + a
// vi.fn() invoke placeholder. The provider factory takes `invoke` via DI
// (see local-model-provider.ts's doc comment), so tests never use this
// module's `invoke` export directly — only `Channel` matters here.
vi.mock("@tauri-apps/api/core", async () => {
  class FakeChannel<T> {
    onmessage: ((data: T) => void) | undefined;
  }
  return {
    invoke: vi.fn(),
    Channel: FakeChannel,
  };
});

// --- Mock the catalog: the real catalog-data.json ships fully unpinned (see
// src/local-llm/catalog.ts's module doc comment — huggingface.co is
// proxy-blocked in this sandbox), so a "happy path" generate test needs a
// synthetic PINNED entry. Keep every other export (isPinned, modelRelativePath,
// the LocalModelEntry type) real — only LOCAL_MODEL_CATALOG's contents are
// swapped, via importOriginal (same partial-mock pattern as
// tests/worker-boot-model-resume.test.ts).
// vi.mock factories are hoisted above the file's top-level const
// declarations, so the fixtures they close over must be created via
// vi.hoisted() rather than plain module-scope consts.
const {
  PINNED_ENTRY,
  PINNED_ENTRY_B,
  PINNED_ENTRY_WITH_VARIANT,
  UNPINNED_ENTRY,
  PINNED_GGUF_ENTRY,
  PINNED_ENTRY_WITH_MIXED_RUNTIME_VARIANT,
} = vi.hoisted(() => {
  const pinned: LocalModelEntry = {
    id: "fixture-pinned",
    name: "Fixture Pinned Model",
    hfRepo: "litert-community/Fixture-Pinned",
    runtime: "litert-lm",
    url: "https://huggingface.co/litert-community/Fixture-Pinned/resolve/main/fixture.litertlm",
    fileName: "fixture.litertlm",
    sizeBytes: 123456,
    sha256: "a".repeat(64),
    pinned: true,
    requiresHfToken: false,
    toolCalling: true,
    thinking: true,
    backends: ["cpu"],
    contextWindow: 8192,
  };
  // A second pinned fixture — needed to prove the reload-on-model-switch
  // path (`loadedModelId !== entry.id`) actually fires; a catalog with only
  // ONE pinned entry can never exercise it (fix round 1, finding 2).
  const pinnedB: LocalModelEntry = {
    id: "fixture-pinned-b",
    name: "Fixture Pinned Model B",
    hfRepo: "litert-community/Fixture-Pinned-B",
    runtime: "litert-lm",
    url: "https://huggingface.co/litert-community/Fixture-Pinned-B/resolve/main/fixture-b.litertlm",
    fileName: "fixture-b.litertlm",
    sizeBytes: 654321,
    sha256: "b".repeat(64),
    pinned: true,
    requiresHfToken: false,
    toolCalling: true,
    thinking: true,
    backends: ["cpu"],
    contextWindow: 4096,
  };
  const unpinned: LocalModelEntry = {
    id: "fixture-unpinned",
    name: "Fixture Unpinned Model",
    hfRepo: "litert-community/Fixture-Unpinned",
    runtime: "litert-lm",
    url: null,
    fileName: null,
    sizeBytes: null,
    sha256: null,
    pinned: false,
    requiresHfToken: false,
    toolCalling: true,
    // Deliberately false: proves `reasoning` is read per-entry rather than
    // hardcoded, and covers the "template ignores enable_thinking" case.
    thinking: false,
    backends: ["cpu"],
    contextWindow: 8192,
  };
  const pinnedWithVariant: LocalModelEntry = {
    ...pinned,
    id: "fixture-pinned-variant",
    name: "Fixture Pinned With Variant",
    variants: [
      {
        vendor: "qualcomm",
        soc: "qualcomm-sm8750",
        runtime: "litert-lm",
        backends: ["npu"],
        url: "https://huggingface.co/litert-community/Fixture-Pinned/resolve/main/fixture-sm8750.litertlm",
        fileName: "fixture-sm8750.litertlm",
        sizeBytes: 999,
        sha256: "c".repeat(64),
        pinned: true,
      },
    ],
  };
  // Task 7: a pinned llama-cpp entry — the GGUF-runtime counterpart to
  // `pinned` above, needed to prove the provider threads `entry.runtime`
  // (and, for llama-cpp only, `entry.contextWindow` as `contextSize`) into
  // the `load_model` invoke, and that an UNSUPPORTED_PLATFORM rejection for
  // it is never mislabelled "On-device models require Android" (llama.cpp
  // DOES run on desktop).
  const pinnedGguf: LocalModelEntry = {
    id: "fixture-gguf",
    name: "Fixture GGUF Model",
    hfRepo: "acme/Fixture-GGUF",
    runtime: "llama-cpp",
    url: "https://huggingface.co/acme/Fixture-GGUF/resolve/main/fixture-Q4_K_M.gguf",
    fileName: "fixture-Q4_K_M.gguf",
    sizeBytes: 222222,
    sha256: "c".repeat(64),
    pinned: true,
    requiresHfToken: false,
    toolCalling: true,
    thinking: false,
    backends: ["cpu"],
    contextWindow: 4096,
  };
  // Task 9 review, fix round 1, Important 2: a litert-lm PARENT entry with a
  // llama-cpp VARIANT — the exact per-variant-runtime-differs-from-parent
  // shape Task 8's `runtimeForSlot` exists to resolve. Deliberately NOT
  // added to the shared `LOCAL_MODEL_CATALOG` mock array below (which would
  // perturb the "registers ... one models[] entry per catalog item" test's
  // exact-match array) — the tests that need it swap `LOCAL_MODEL_CATALOG`'s
  // contents locally instead, same pattern as the "load_model fires twice
  // when the same catalog id resolves to different runtimes" test already
  // uses below.
  const pinnedMixedRuntimeVariant: LocalModelEntry = {
    ...pinned,
    id: "fixture-mixed-runtime-variant",
    name: "Fixture Mixed Runtime Variant",
    runtime: "litert-lm",
    variants: [
      {
        vendor: "qualcomm",
        soc: "qualcomm-sm8750",
        runtime: "llama-cpp",
        backends: ["cpu"],
        url: "https://huggingface.co/acme/Fixture-GGUF/resolve/main/fixture-mixed-sm8750-Q4_K_M.gguf",
        fileName: "fixture-mixed-sm8750-Q4_K_M.gguf",
        sizeBytes: 333,
        sha256: "e".repeat(64),
        pinned: true,
      },
    ],
  };
  return {
    PINNED_ENTRY: pinned,
    PINNED_ENTRY_B: pinnedB,
    PINNED_ENTRY_WITH_VARIANT: pinnedWithVariant,
    UNPINNED_ENTRY: unpinned,
    PINNED_GGUF_ENTRY: pinnedGguf,
    PINNED_ENTRY_WITH_MIXED_RUNTIME_VARIANT: pinnedMixedRuntimeVariant,
  };
});

vi.mock("../src/local-llm/catalog", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../src/local-llm/catalog")>();
  return {
    ...actual,
    LOCAL_MODEL_CATALOG: [PINNED_ENTRY, PINNED_ENTRY_B, PINNED_ENTRY_WITH_VARIANT, UNPINNED_ENTRY, PINNED_GGUF_ENTRY],
  };
});

import { Channel } from "@tauri-apps/api/core";
import {
  localModelProviderFactory,
  sweepOrphanedModelFiles,
  LOCAL_LLM_PROVIDER_ID,
  LOCAL_LLM_API,
  DOWNLOAD_FIRST_MESSAGE,
  DESKTOP_UNSUPPORTED_MESSAGE,
  setLocalLlmConstrainedDecoding,
  setLocalLlmSpeculativeDecoding,
} from "../src/extensions-default/local-model-provider";
import type { ProviderConfig } from "@earendil-works/pi-coding-agent";
import type { LlmEvent, LocalLlmRequest } from "@pidroid/plugin-local-llm";
import { LOCAL_MODEL_CATALOG } from "../src/local-llm/catalog";

afterEach(() => {
  vi.restoreAllMocks();
});

/** Minimal capturing fake of `ExtensionAPI` — the factory only calls
 * `registerProvider`. */
function makeFakePi(): { registerProvider: ReturnType<typeof vi.fn>; config: ProviderConfig | undefined } {
  const state: { registerProvider: ReturnType<typeof vi.fn>; config: ProviderConfig | undefined } = {
    registerProvider: vi.fn(),
    config: undefined,
  };
  state.registerProvider.mockImplementation((_name: string, config: ProviderConfig) => {
    state.config = config;
  });
  return state;
}

function emptyContext(): Context {
  return { messages: [] };
}

/** A minimal `Model<any>` — the fields `event-adapter.ts`'s
 * `pumpEventsToStream` reads directly (`api`, `provider`, `id`) plus `cost`,
 * which pi-ai's `calculateCost` dereferences unconditionally on every
 * "usage" event (`model.cost.tiers`, `model.cost.input`, etc.) — a fixture
 * missing `cost` entirely would crash there, not in code this test is
 * meant to exercise. */
function makeModel(id: string): any {
  return {
    id,
    provider: LOCAL_LLM_PROVIDER_ID,
    api: LOCAL_LLM_API,
    cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
  };
}

/** Drains an AssistantMessageEventStream's async iterator into a plain array. */
async function collectEvents(stream: AsyncIterable<unknown>): Promise<unknown[]> {
  const events: unknown[] = [];
  for await (const event of stream) {
    events.push(event);
  }
  return events;
}

/**
 * Asserts the native model LOAD / GENERATE path was never invoked. Tolerates
 * the provider's own once-per-worker orphaned-file sweep, which fires when the
 * factory is constructed (`plugin:local-llm|get_device_soc` +
 * `plugin:file-downloader|sweep_orphaned_files`) — that is unrelated boot
 * cleanup, not the load path these short-circuit tests care about.
 */
const MODEL_LOAD_COMMANDS = [
  "plugin:local-llm|load_model",
  "plugin:local-llm|generate",
  "plugin:file-downloader|get_downloads_root",
];
function expectNoModelLoad(invoke: ReturnType<typeof vi.fn>): void {
  const loadCalls = invoke.mock.calls.map((c) => String(c[0])).filter((cmd) => MODEL_LOAD_COMMANDS.includes(cmd));
  expect(loadCalls, `no model load/generate invoke expected; saw: ${loadCalls.join(", ")}`).toEqual([]);
}

describe("localModelProviderFactory", () => {
  it("registers the pidroid-local provider with one models[] entry per catalog item", () => {
    const invoke = vi.fn();
    const pi = makeFakePi();

    localModelProviderFactory({ invoke, getPreferHardwareModels: () => false })(pi as any);

    expect(pi.registerProvider).toHaveBeenCalledTimes(1);
    expect(pi.registerProvider).toHaveBeenCalledWith(LOCAL_LLM_PROVIDER_ID, expect.any(Object));
    expect(pi.config?.api).toBe(LOCAL_LLM_API);
    expect(pi.config?.streamSimple).toBeInstanceOf(Function);
    // Unpinned entries ARE registered (brief: "so they appear in the picker").
    expect(pi.config?.models).toEqual([
      expect.objectContaining({ id: "fixture-pinned", name: "Fixture Pinned Model", contextWindow: 8192 }),
      expect.objectContaining({ id: "fixture-pinned-b", name: "Fixture Pinned Model B", contextWindow: 4096 }),
      expect.objectContaining({ id: "fixture-pinned-variant", name: "Fixture Pinned With Variant", contextWindow: 8192 }),
      expect.objectContaining({ id: "fixture-unpinned", name: "Fixture Unpinned Model", contextWindow: 8192 }),
      expect.objectContaining({ id: "fixture-gguf", name: "Fixture GGUF Model", contextWindow: 4096 }),
    ]);
    for (const model of pi.config?.models ?? []) {
      expect(model.cost).toEqual({ input: 0, output: 0, cacheRead: 0, cacheWrite: 0 });
    }
  });

  it("streamSimple: lazy-loads the model then generates, yielding adapted events", async () => {
    const invoke = vi.fn();
    let capturedLoadArgs: any;
    let capturedGenerateArgs: any;
    let channel: Channel<LlmEvent> | undefined;

    invoke.mockImplementation(async (cmd: string, args: any) => {
      if (cmd === "plugin:file-downloader|get_downloads_root") {
        return { path: "/data/downloads" };
      }
      if (cmd === "plugin:local-llm|load_model") {
        capturedLoadArgs = args;
        return { activeBackend: "cpu" };
      }
      if (cmd === "plugin:local-llm|generate") {
        capturedGenerateArgs = args;
        channel = args.onEvent as Channel<LlmEvent>;
        queueMicrotask(() => {
          channel!.onmessage!({ type: "text_delta", text: "hi" });
          channel!.onmessage!({ type: "usage", promptTokens: 3, completionTokens: 1 });
          channel!.onmessage!({ type: "done" });
        });
        return undefined;
      }
      throw new Error(`unexpected invoke: ${cmd}`);
    });

    const pi = makeFakePi();
    localModelProviderFactory({ invoke, getPreferHardwareModels: () => false })(pi as any);
    const streamSimple = pi.config!.streamSimple!;

    const stream = streamSimple(makeModel("fixture-pinned"), emptyContext(), undefined);
    const events = await collectEvents(stream as any);

    // loadModel invoked with the composed path + backend "auto" + the
    // entry's runtime; contextSize is omitted (undefined) for litert-lm.
    expect(capturedLoadArgs).toEqual({
      modelPath: "/data/downloads/models/fixture-pinned/portable/model.litertlm",
      backend: "auto",
      runtime: "litert-lm",
      contextSize: undefined,
      speculativeDecoding: "auto",
    });

    // generate invoked with a well-formed LocalLlmRequest.
    const request = capturedGenerateArgs as LocalLlmRequest & { onEvent: unknown };
    expect(typeof request.requestId).toBe("string");
    expect(request.requestId.length).toBeGreaterThan(0);
    expect(request.messages).toEqual([]);

    // Adapted events flowed through: start, text_start, text_delta, text_end, done.
    const types = events.map((e) => (e as { type: string }).type);
    expect(types).toEqual(["start", "text_start", "text_delta", "text_end", "done"]);
    const done = events[events.length - 1] as { type: "done"; message: { content: unknown[] } };
    expect(done.message.content).toEqual([{ type: "text", text: "hi" }]);
  });

  it("only invokes load_model on the FIRST generate call for a given model; a second call for the same model skips it", async () => {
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
    localModelProviderFactory({ invoke, getPreferHardwareModels: () => false })(pi as any);
    const streamSimple = pi.config!.streamSimple!;

    await collectEvents(streamSimple(makeModel("fixture-pinned"), emptyContext(), undefined) as any);
    await collectEvents(streamSimple(makeModel("fixture-pinned"), emptyContext(), undefined) as any);

    expect(loadCalls).toBe(1);
  });

  it("resetLoadedModel() forces the NEXT generate call to re-invoke load_model even for the same model (Task 7: cross-realm unload_model staleness)", async () => {
    // Simulates the Settings toggle's redownload flow calling
    // plugin:local-llm|unload_model directly from the main thread (a
    // DIFFERENT JS realm than this worker-side closure) — see
    // local-model-provider.ts's `resetLoadedModel` doc comment. Without the
    // reset, the second streamSimple call below would wrongly skip
    // load_model, believing the (just externally unloaded) model was still
    // loaded.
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
    const factory = localModelProviderFactory({ invoke, getPreferHardwareModels: () => false });
    factory(pi as any);
    const streamSimple = pi.config!.streamSimple!;

    await collectEvents(streamSimple(makeModel("fixture-pinned"), emptyContext(), undefined) as any);
    expect(loadCalls).toBe(1);

    factory.resetLoadedModel();

    await collectEvents(streamSimple(makeModel("fixture-pinned"), emptyContext(), undefined) as any);
    expect(loadCalls).toBe(2);
  });

  it("reloads on model switch: A -> B -> A each invoke load_model again with the right path (fix round 1, finding 2)", async () => {
    // The Kotlin host's load_model unloads whatever engine was previously
    // active, so the JS-side `loadedModelId` tracking a single scalar (not
    // a per-model cache) must trigger a fresh load_model call every time
    // the requested model id differs from the currently-loaded one —
    // including switching BACK to a model that was already loaded once.
    const invoke = vi.fn();
    const loadCalls: unknown[] = [];

    invoke.mockImplementation(async (cmd: string, args: any) => {
      if (cmd === "plugin:file-downloader|get_downloads_root") return { path: "/data/downloads" };
      if (cmd === "plugin:local-llm|load_model") {
        loadCalls.push(args);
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
    localModelProviderFactory({ invoke, getPreferHardwareModels: () => false })(pi as any);
    const streamSimple = pi.config!.streamSimple!;

    await collectEvents(streamSimple(makeModel("fixture-pinned"), emptyContext(), undefined) as any);
    await collectEvents(streamSimple(makeModel("fixture-pinned-b"), emptyContext(), undefined) as any);
    await collectEvents(streamSimple(makeModel("fixture-pinned"), emptyContext(), undefined) as any);

    expect(loadCalls).toEqual([
      {
        modelPath: "/data/downloads/models/fixture-pinned/portable/model.litertlm",
        backend: "auto",
        runtime: "litert-lm",
        contextSize: undefined,
        speculativeDecoding: "auto",
      },
      {
        modelPath: "/data/downloads/models/fixture-pinned-b/portable/model.litertlm",
        backend: "auto",
        runtime: "litert-lm",
        contextSize: undefined,
        speculativeDecoding: "auto",
      },
      {
        modelPath: "/data/downloads/models/fixture-pinned/portable/model.litertlm",
        backend: "auto",
        runtime: "litert-lm",
        contextSize: undefined,
        speculativeDecoding: "auto",
      },
    ]);
  });

  it("abort while model load is still in flight: generate is NEVER invoked; stream settles with reason \"aborted\" (fix round 1, finding 1)", async () => {
    const invoke = vi.fn();
    let resolveLoad!: (value: { activeBackend: string }) => void;
    const loadPending = new Promise<{ activeBackend: string }>((resolve) => {
      resolveLoad = resolve;
    });
    let generateInvoked = false;

    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "plugin:file-downloader|get_downloads_root") return { path: "/data/downloads" };
      if (cmd === "plugin:local-llm|load_model") return loadPending;
      if (cmd === "plugin:local-llm|generate") {
        generateInvoked = true;
        return undefined;
      }
      throw new Error(`unexpected invoke: ${cmd}`);
    });

    const pi = makeFakePi();
    localModelProviderFactory({ invoke, getPreferHardwareModels: () => false })(pi as any);
    const streamSimple = pi.config!.streamSimple!;

    const controller = new AbortController();
    const stream = streamSimple(makeModel("fixture-pinned"), emptyContext(), { signal: controller.signal });

    // Let the async IIFE reach (and start awaiting) ensureModelLoaded's
    // load_model invoke, which is hung on `loadPending`.
    await Promise.resolve();
    await Promise.resolve();
    controller.abort();
    // Now let the load resolve — streamSimple must re-check the (now
    // aborted) signal immediately afterward and skip generate entirely.
    resolveLoad({ activeBackend: "cpu" });

    const events = await collectEvents(stream as any);

    expect(generateInvoked).toBe(false);
    const errorEvent = events.find((e) => (e as { type: string }).type === "error") as
      | { type: "error"; reason: string }
      | undefined;
    expect(errorEvent).toBeDefined();
    expect(errorEvent!.reason).toBe("aborted");
  });

  it("abort BEFORE streamSimple even starts (signal already aborted): load_model is never invoked either", async () => {
    const invoke = vi.fn();
    invoke.mockImplementation(async (cmd: string) => {
      throw new Error(`unexpected invoke: ${cmd}`);
    });

    const pi = makeFakePi();
    localModelProviderFactory({ invoke, getPreferHardwareModels: () => false })(pi as any);
    const streamSimple = pi.config!.streamSimple!;

    const controller = new AbortController();
    controller.abort();
    const events = await collectEvents(
      streamSimple(makeModel("fixture-pinned"), emptyContext(), { signal: controller.signal }) as any,
    );

    expectNoModelLoad(invoke);
    const errorEvent = events.find((e) => (e as { type: string }).type === "error") as
      | { type: "error"; reason: string }
      | undefined;
    expect(errorEvent).toBeDefined();
    expect(errorEvent!.reason).toBe("aborted");
  });

  it("unpinned entry: yields a readable download-first error WITHOUT hitting the model-load path", async () => {
    const invoke = vi.fn();
    const pi = makeFakePi();
    localModelProviderFactory({ invoke, getPreferHardwareModels: () => false })(pi as any);
    const streamSimple = pi.config!.streamSimple!;

    const events = await collectEvents(streamSimple(makeModel("fixture-unpinned"), emptyContext(), undefined) as any);

    expectNoModelLoad(invoke);
    const errorEvent = events.find((e) => (e as { type: string }).type === "error") as
      | { type: "error"; error: { errorMessage?: string } }
      | undefined;
    expect(errorEvent).toBeDefined();
    expect(errorEvent!.error.errorMessage).toBe(DOWNLOAD_FIRST_MESSAGE);
  });

  it("rejection path: UNSUPPORTED_PLATFORM invoke rejection maps to the desktop-unsupported message", async () => {
    const invoke = vi.fn();
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "plugin:file-downloader|get_downloads_root") return { path: "/data/downloads" };
      if (cmd === "plugin:local-llm|load_model") {
        throw new Error("UNSUPPORTED_PLATFORM: local-llm is Android-only in v1");
      }
      throw new Error(`unexpected invoke: ${cmd}`);
    });

    const pi = makeFakePi();
    localModelProviderFactory({ invoke, getPreferHardwareModels: () => false })(pi as any);
    const streamSimple = pi.config!.streamSimple!;

    const events = await collectEvents(streamSimple(makeModel("fixture-pinned"), emptyContext(), undefined) as any);
    const errorEvent = events.find((e) => (e as { type: string }).type === "error") as
      | { type: "error"; error: { errorMessage?: string } }
      | undefined;
    expect(errorEvent).toBeDefined();
    expect(errorEvent!.error.errorMessage).toBe(DESKTOP_UNSUPPORTED_MESSAGE);
  });

  it("rejection path: any other invoke rejection (e.g. missing model file on disk) maps to the download-first message", async () => {
    const invoke = vi.fn();
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "plugin:file-downloader|get_downloads_root") return { path: "/data/downloads" };
      if (cmd === "plugin:local-llm|load_model") {
        throw new Error("native engine: file not found");
      }
      throw new Error(`unexpected invoke: ${cmd}`);
    });

    const pi = makeFakePi();
    localModelProviderFactory({ invoke, getPreferHardwareModels: () => false })(pi as any);
    const streamSimple = pi.config!.streamSimple!;

    const events = await collectEvents(streamSimple(makeModel("fixture-pinned"), emptyContext(), undefined) as any);
    const errorEvent = events.find((e) => (e as { type: string }).type === "error") as
      | { type: "error"; error: { errorMessage?: string } }
      | undefined;
    expect(errorEvent).toBeDefined();
    expect(errorEvent!.error.errorMessage).toBe(DOWNLOAD_FIRST_MESSAGE);
  });

  // -----------------------------------------------------------------------
  // Mid-decode abort, under PRODUCTION timing (fix round 2, finding C1).
  //
  // `LocalLlmPlugin.kt`'s `generate` command calls `invoke.resolve()` right
  // after *launching* the decode coroutine — its KDoc: "Resolves immediately:
  // `generate`'s result is the event stream, not a return value". So the
  // mocks below must resolve the generate invoke IMMEDIATELY and drive the
  // wire events through the captured Channel afterwards. The previous
  // version of these tests had the mock `await` a test-controlled promise
  // before returning, which made the invoke promise stand in for the whole
  // decode and therefore validated an INVERTED contract: it passed with the
  // abort listener detached in a `finally` around the invoke — exactly the
  // bug it was supposed to catch.
  // -----------------------------------------------------------------------

  /** Drains the ENTIRE microtask queue by yielding to a macrotask.
   *
   * Deliberately not `await Promise.resolve()` a couple of times: these tests
   * must prove the abort listener survives the point at which the async IIFE
   * in `streamSimple` has *resumed past* `await deps.invoke(generate)`. How
   * many microtask turns that takes is an implementation detail of the
   * awaited mock chain, and guessing too few turns silently makes the test
   * vacuous — a mutation that re-introduces the C1 detach-after-invoke bug
   * still passes, because the abort then races ahead of the detach. A
   * `setTimeout` yield gives a hard guarantee instead of a guess. */
  const flushMicrotasks = (): Promise<void> => new Promise<void>((resolve) => setTimeout(resolve, 0));

  /** Shared scaffolding for the two mid-decode-abort tests: a mock whose
   * `generate` resolves immediately (production timing) while exposing the
   * Channel so the test can drive wire events on its own schedule. */
  function makeImmediateGenerateInvoke() {
    const cancelCalls: string[] = [];
    let capturedRequestId: string | undefined;
    let channel: Channel<LlmEvent> | undefined;
    let markGenerateInvoked!: () => void;
    const generateInvoked = new Promise<void>((resolve) => {
      markGenerateInvoked = resolve;
    });

    const invoke = vi.fn();
    invoke.mockImplementation(async (cmd: string, args: any) => {
      if (cmd === "plugin:file-downloader|get_downloads_root") return { path: "/data/downloads" };
      if (cmd === "plugin:local-llm|load_model") return { activeBackend: "cpu" };
      if (cmd === "plugin:local-llm|cancel_generation") {
        cancelCalls.push(args.requestId);
        return undefined;
      }
      if (cmd === "plugin:local-llm|generate") {
        capturedRequestId = args.requestId;
        channel = args.onEvent as Channel<LlmEvent>;
        markGenerateInvoked();
        // Immediately, like the Kotlin host: the decode is now RUNNING and
        // its events will arrive on `channel` later.
        return undefined;
      }
      throw new Error(`unexpected invoke: ${cmd}`);
    });

    return {
      invoke,
      cancelCalls,
      generateInvoked,
      getRequestId: () => capturedRequestId,
      emit: (event: LlmEvent) => {
        if (!channel?.onmessage) throw new Error("generate channel not captured yet");
        channel.onmessage(event);
      },
    };
  }

  it("abort AFTER generate's invoke resolved but BEFORE any terminal event invokes cancel_generation with the SAME requestId (fix round 2, C1)", async () => {
    const { invoke, cancelCalls, generateInvoked, getRequestId, emit } = makeImmediateGenerateInvoke();

    const pi = makeFakePi();
    localModelProviderFactory({ invoke, getPreferHardwareModels: () => false })(pi as any);
    const streamSimple = pi.config!.streamSimple!;

    const controller = new AbortController();
    const stream = streamSimple(makeModel("fixture-pinned"), emptyContext(), { signal: controller.signal });

    await generateInvoked;
    // Let the IIFE resume past `await deps.invoke(generate)` — the exact
    // point the old `finally` detached the listener at.
    await flushMicrotasks();

    // The native decode is mid-flight: a partial token has already streamed.
    emit({ type: "text_delta", text: "par" });

    // User presses Stop. This is the real-world moment the listener MUST
    // still be attached for.
    controller.abort();
    // Let the abort listener's invoke() microtask run.
    await Promise.resolve();

    expect(cancelCalls).toEqual([getRequestId()]);

    // The Kotlin host's cancellation path terminates the stream with an
    // error event (LocalLlmPlugin.kt's CancellationException arm).
    emit({ type: "error", message: "cancelled" });

    const events = await collectEvents(stream as any);
    const errorEvent = events.find((e) => (e as { type: string }).type === "error") as
      | { type: "error"; reason: string }
      | undefined;
    // signal.aborted was true by the time the wire "error" event arrived, so
    // event-adapter.ts labels it "aborted" rather than "error".
    expect(errorEvent?.reason).toBe("aborted");
  });

  it("abort AFTER the stream already settled does NOT invoke cancel_generation (listener detaches on the terminal event)", async () => {
    const { invoke, cancelCalls, generateInvoked, emit } = makeImmediateGenerateInvoke();

    const pi = makeFakePi();
    localModelProviderFactory({ invoke, getPreferHardwareModels: () => false })(pi as any);
    const streamSimple = pi.config!.streamSimple!;

    const controller = new AbortController();
    const stream = streamSimple(makeModel("fixture-pinned"), emptyContext(), { signal: controller.signal });

    await generateInvoked;
    await flushMicrotasks();

    emit({ type: "text_delta", text: "done thinking" });
    emit({ type: "done" });

    const events = await collectEvents(stream as any);
    expect((events[events.length - 1] as { type: string }).type).toBe("done");

    // A late abort (e.g. the agent loop tearing down its controller after the
    // turn completed) must not fire a cancel for a generation that already
    // finished — the terminal event detached the listener.
    controller.abort();
    await Promise.resolve();
    expect(cancelCalls).toEqual([]);
  });
  it("cancels the still-running native decode when the model emits its own stop token as text", async () => {
    const { invoke, cancelCalls, generateInvoked, getRequestId, emit } = makeImmediateGenerateInvoke();

    const pi = makeFakePi();
    localModelProviderFactory({ invoke, getPreferHardwareModels: () => false })(pi as any);
    const streamSimple = pi.config!.streamSimple!;

    const stream = streamSimple(makeModel("fixture-pinned"), emptyContext(), undefined);

    await generateInvoked;
    await flushMicrotasks();

    // litert-community/Qwen3-0.6B: the artifact's stop-token set misses
    // `<|endoftext|>`, so it arrives as text and the decode keeps running.
    emit({ type: "text_delta", text: "The answer is 42.<|endoftext|>**read**" });
    await flushMicrotasks();

    // Nothing else would stop that decode — the user never pressed Stop, so
    // the abort listener is not involved.
    expect(cancelCalls).toEqual([getRequestId()]);

    const events = await collectEvents(stream as any);
    const done = events[events.length - 1] as { type: string; message: { content: unknown[] } };
    expect(done.type).toBe("done");
    expect(done.message.content).toEqual([{ type: "text", text: "The answer is 42." }]);
  });

  it("does not cancel anything when the turn ends normally", async () => {
    const { invoke, cancelCalls, generateInvoked, emit } = makeImmediateGenerateInvoke();

    const pi = makeFakePi();
    localModelProviderFactory({ invoke, getPreferHardwareModels: () => false })(pi as any);
    const streamSimple = pi.config!.streamSimple!;

    const stream = streamSimple(makeModel("fixture-pinned"), emptyContext(), undefined);

    await generateInvoked;
    await flushMicrotasks();
    emit({ type: "text_delta", text: "clean answer" });
    emit({ type: "done" });

    await collectEvents(stream as any);
    expect(cancelCalls).toEqual([]);
  });

  // -----------------------------------------------------------------------
  // Thinking level -> enable_thinking.
  //
  // pi-agent-core sets `SimpleStreamOptions.reasoning` to undefined exactly
  // when the session's thinking level is "off" (`agent.js`: `reasoning:
  // thinkingLevel === "off" ? undefined : thinkingLevel`), so that is the
  // signal this provider reads to drive LiteRT-LM's `enable_thinking`
  // prompt-template variable.
  // -----------------------------------------------------------------------

  /** Captures the args `generate` was invoked with. */
  function makeArgCapturingInvoke() {
    let capturedGenerateArgs: any;
    let markGenerateInvoked!: () => void;
    const generateInvoked = new Promise<void>((resolve) => {
      markGenerateInvoked = resolve;
    });
    const invoke = vi.fn();
    invoke.mockImplementation(async (cmd: string, args: any) => {
      if (cmd === "plugin:file-downloader|get_downloads_root") return { path: "/data/downloads" };
      if (cmd === "plugin:local-llm|load_model") return { activeBackend: "cpu" };
      if (cmd === "plugin:local-llm|generate") {
        capturedGenerateArgs = args;
        markGenerateInvoked();
        return undefined;
      }
      throw new Error(`unexpected invoke: ${cmd}`);
    });
    return { invoke, generateInvoked, getGenerateArgs: () => capturedGenerateArgs };
  }

  it("sends enableThinking: false when the session's thinking level is off", async () => {
    const { invoke, generateInvoked, getGenerateArgs } = makeArgCapturingInvoke();

    const pi = makeFakePi();
    localModelProviderFactory({ invoke, getPreferHardwareModels: () => false })(pi as any);
    const streamSimple = pi.config!.streamSimple!;

    // `reasoning` omitted === thinking level "off".
    streamSimple(makeModel("fixture-pinned"), emptyContext(), {});
    await generateInvoked;

    expect(getGenerateArgs().enableThinking).toBe(false);
  });

  it("sends enableThinking: true for any non-off thinking level", async () => {
    const { invoke, generateInvoked, getGenerateArgs } = makeArgCapturingInvoke();

    const pi = makeFakePi();
    localModelProviderFactory({ invoke, getPreferHardwareModels: () => false })(pi as any);
    const streamSimple = pi.config!.streamSimple!;

    streamSimple(makeModel("fixture-pinned"), emptyContext(), { reasoning: "medium" });
    await generateInvoked;

    expect(getGenerateArgs().enableThinking).toBe(true);
  });

  it("defaults constrainedDecoding to 'auto' so the Kotlin host keeps its tools-present heuristic", async () => {
    const { invoke, generateInvoked, getGenerateArgs } = makeArgCapturingInvoke();

    const pi = makeFakePi();
    localModelProviderFactory({ invoke, getPreferHardwareModels: () => false })(pi as any);
    pi.config!.streamSimple!(makeModel("fixture-pinned"), emptyContext(), undefined);
    await generateInvoked;

    expect(getGenerateArgs().constrainedDecoding).toBe("auto");
  });

  it("sends the constrained-decoding mode the UI last selected", async () => {
    const { invoke, generateInvoked, getGenerateArgs } = makeArgCapturingInvoke();

    setLocalLlmConstrainedDecoding("off");
    const pi = makeFakePi();
    localModelProviderFactory({ invoke, getPreferHardwareModels: () => false })(pi as any);
    pi.config!.streamSimple!(makeModel("fixture-pinned"), emptyContext(), undefined);
    await generateInvoked;

    expect(getGenerateArgs().constrainedDecoding).toBe("off");
    setLocalLlmConstrainedDecoding("auto");
  });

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
    localModelProviderFactory({ invoke, getPreferHardwareModels: () => false })(pi as any);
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
    localModelProviderFactory({ invoke, getPreferHardwareModels: () => false })(pi as any);
    await collectEvents(pi.config!.streamSimple!(makeModel("fixture-pinned"), emptyContext(), undefined) as any);

    expect(capturedLoadArgs.speculativeDecoding).toBe("on");
    setLocalLlmSpeculativeDecoding("auto");
  });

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

      const factory = localModelProviderFactory({ invoke, getPreferHardwareModels: () => false });
      factory(makeFakePi() as any);

      const result = await factory.loadEntryNow("fixture-pinned");

      expect(result).toEqual({ ok: true, activeBackend: "npu", supportsSpeculativeDecoding: true });
    });

    it("pins the full load_model invoke payload (Task 7 fix round 1, Important 1: this invoke had zero shape coverage before)", async () => {
      const invoke = vi.fn();
      let capturedLoadArgs: any;
      invoke.mockImplementation(async (cmd: string, args: any) => {
        if (cmd === "plugin:file-downloader|get_downloads_root") return { path: "/data/downloads" };
        if (cmd === "plugin:local-llm|load_model") {
          capturedLoadArgs = args;
          return { activeBackend: "npu", supportsSpeculativeDecoding: true };
        }
        throw new Error(`unexpected invoke: ${cmd}`);
      });

      const factory = localModelProviderFactory({ invoke, getPreferHardwareModels: () => false });
      factory(makeFakePi() as any);

      await factory.loadEntryNow("fixture-pinned");

      expect(capturedLoadArgs).toEqual({
        modelPath: "/data/downloads/models/fixture-pinned/portable/model.litertlm",
        backend: "auto",
        runtime: "litert-lm",
        contextSize: undefined,
        speculativeDecoding: "auto",
      });
    });

    it("returns ok:false for an unpinned entry without hitting the model-load path", async () => {
      const invoke = vi.fn();
      const factory = localModelProviderFactory({ invoke, getPreferHardwareModels: () => false });
      factory(makeFakePi() as any);

      const result = await factory.loadEntryNow("fixture-unpinned");

      expect(result).toEqual({ ok: false, error: "Model is not downloaded." });
      expectNoModelLoad(invoke);
    });

    it("returns ok:false for an unknown entry id without hitting the model-load path", async () => {
      const invoke = vi.fn();
      const factory = localModelProviderFactory({ invoke, getPreferHardwareModels: () => false });
      factory(makeFakePi() as any);

      const result = await factory.loadEntryNow("no-such-entry");

      expect(result).toEqual({ ok: false, error: "Model is not downloaded." });
      expectNoModelLoad(invoke);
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

      const factory = localModelProviderFactory({ invoke, getPreferHardwareModels: () => false });
      factory(makeFakePi() as any);

      const result = await factory.loadEntryNow("fixture-pinned");

      expect(result).toEqual({
        ok: false,
        error:
          'This model doesn\'t support MTP (multi-token prediction). Switch "Speculative decoding" to Auto or Off in Settings → Local model.',
      });
    });

    it("falls back to a 'Load failed' message (not the chat path's download-first message) for any other load_model rejection", async () => {
      // loadEntryNow is only ever called for a PINNED, already-downloaded
      // entry (the "Load now" button only renders once an entry is `ready`),
      // so telling the user to download it — DOWNLOAD_FIRST_MESSAGE, the
      // chat path's fallback — would be actively wrong here.
      const invoke = vi.fn();
      invoke.mockImplementation(async (cmd: string) => {
        if (cmd === "plugin:file-downloader|get_downloads_root") return { path: "/data/downloads" };
        if (cmd === "plugin:local-llm|load_model") throw new Error("native engine: file not found");
        throw new Error(`unexpected invoke: ${cmd}`);
      });

      const factory = localModelProviderFactory({ invoke, getPreferHardwareModels: () => false });
      factory(makeFakePi() as any);

      const result = await factory.loadEntryNow("fixture-pinned");

      expect(result).toEqual({ ok: false, error: "Load failed: native engine: file not found" });
    });

    it("does not claim desktop is unsupported for a llama-cpp entry (Task 7 fix round 1, Important 2)", async () => {
      // llama.cpp DOES run on desktop (see local-model-provider.ts's
      // describeLoadError doc comment) — an UNSUPPORTED_PLATFORM-prefixed
      // rejection for a llama-cpp "Load now" click must fall through to the
      // generic "Load failed" message, not DESKTOP_UNSUPPORTED_MESSAGE.
      const invoke = vi.fn();
      invoke.mockImplementation(async (cmd: string) => {
        if (cmd === "plugin:file-downloader|get_downloads_root") return { path: "/data/downloads" };
        if (cmd === "plugin:local-llm|load_model") {
          throw new Error("UNSUPPORTED_PLATFORM: nope");
        }
        throw new Error(`unexpected invoke: ${cmd}`);
      });

      const factory = localModelProviderFactory({ invoke, getPreferHardwareModels: () => false });
      factory(makeFakePi() as any);

      const result = await factory.loadEntryNow("fixture-gguf");

      expect(result).toEqual({ ok: false, error: "Load failed: UNSUPPORTED_PLATFORM: nope" });
    });

    it("sets loadedModelKey so a subsequent streamSimple call skips reloading", async () => {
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
      const factory = localModelProviderFactory({ invoke, getPreferHardwareModels: () => false });
      factory(pi as any);

      await factory.loadEntryNow("fixture-pinned");
      expect(loadCalls).toBe(1);

      await collectEvents(pi.config!.streamSimple!(makeModel("fixture-pinned"), emptyContext(), undefined) as any);
      expect(loadCalls).toBe(1); // streamSimple's ensureModelLoaded saw loadedModelKey already set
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
    localModelProviderFactory({ invoke, getPreferHardwareModels: () => false })(pi as any);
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

  it("registers a reasoning-capable catalog entry with reasoning: true so its thinking level is not clamped to off", () => {
    const pi = makeFakePi();
    localModelProviderFactory({ invoke: vi.fn(), getPreferHardwareModels: () => false })(pi as any);

    const models = pi.config!.models as Array<{ id: string; reasoning: boolean }>;
    // pi-ai's getSupportedThinkingLevels returns ["off"] for a model with
    // reasoning: false, and sdk.js clamps the session level against it — so
    // the Settings thinking-level control would be inert without this.
    expect(models.find((m) => m.id === "fixture-pinned")!.reasoning).toBe(true);
    expect(models.find((m) => m.id === "fixture-unpinned")!.reasoning).toBe(false);
  });

  it("collapses a reasoning-capable local model's thinking levels to off/medium, matching LiteRT-LM's boolean enable_thinking", () => {
    const pi = makeFakePi();
    localModelProviderFactory({ invoke: vi.fn(), getPreferHardwareModels: () => false })(pi as any);

    const models = pi.config!.models as Array<{ id: string; reasoning: boolean; thinkingLevelMap?: unknown }>;
    const reasoningModel = models.find((m) => m.id === "fixture-pinned")!;

    // getSupportedThinkingLevels is the same function SettingsView's
    // ModelInfo.thinkingLevels is computed from (see local-llm.md "The
    // Settings thinking-level control is model-driven") — asserting against
    // it directly proves what the picker will actually render, not just that
    // some map object was passed.
    expect(getSupportedThinkingLevels(reasoningModel as Model<Api>)).toEqual(["off", "medium"]);

    // A non-reasoning entry's thinkingLevelMap is irrelevant: reasoning: false
    // alone clamps getSupportedThinkingLevels to ["off"].
    const nonReasoningModel = models.find((m) => m.id === "fixture-unpinned")!;
    expect(getSupportedThinkingLevels(nonReasoningModel as Model<Api>)).toEqual(["off"]);
  });

  it("loads the hardware-variant path when the preference is on and the device SoC matches a pinned variant", async () => {
    const invoke = vi.fn();
    let capturedLoadArgs: any;

    invoke.mockImplementation(async (cmd: string, args: any) => {
      if (cmd === "plugin:file-downloader|get_downloads_root") return { path: "/data/downloads" };
      if (cmd === "plugin:local-llm|get_device_soc") {
        return { socManufacturer: "Qualcomm", socModel: "SM8750", hardware: null, board: null };
      }
      if (cmd === "plugin:local-llm|load_model") {
        capturedLoadArgs = args;
        return { activeBackend: "npu" };
      }
      if (cmd === "plugin:local-llm|generate") {
        const channel = args.onEvent as Channel<LlmEvent>;
        queueMicrotask(() => channel.onmessage!({ type: "done" }));
        return undefined;
      }
      throw new Error(`unexpected invoke: ${cmd}`);
    });

    const pi = makeFakePi();
    localModelProviderFactory({ invoke, getPreferHardwareModels: () => true })(pi as any);
    const streamSimple = pi.config!.streamSimple!;

    await collectEvents(streamSimple(makeModel("fixture-pinned-variant"), emptyContext(), undefined) as any);

    expect(capturedLoadArgs).toEqual({
      modelPath: "/data/downloads/models/fixture-pinned-variant/qualcomm-sm8750/model.litertlm",
      backend: "auto",
      runtime: "litert-lm",
      contextSize: undefined,
      speculativeDecoding: "auto",
    });
  });

  it("reloads when switching slots for the SAME entry (portable -> hardware variant), even though entry.id is unchanged", async () => {
    const invoke = vi.fn();
    let loadCalls = 0;
    let preferHardware = false;

    invoke.mockImplementation(async (cmd: string, args: any) => {
      if (cmd === "plugin:file-downloader|get_downloads_root") return { path: "/data/downloads" };
      if (cmd === "plugin:local-llm|get_device_soc") {
        return { socManufacturer: "Qualcomm", socModel: "SM8750", hardware: null, board: null };
      }
      if (cmd === "plugin:local-llm|load_model") {
        loadCalls++;
        return { activeBackend: "npu" };
      }
      if (cmd === "plugin:local-llm|generate") {
        const channel = args.onEvent as Channel<LlmEvent>;
        queueMicrotask(() => channel.onmessage!({ type: "done" }));
        return undefined;
      }
      throw new Error(`unexpected invoke: ${cmd}`);
    });

    const pi = makeFakePi();
    localModelProviderFactory({ invoke, getPreferHardwareModels: () => preferHardware })(pi as any);
    const streamSimple = pi.config!.streamSimple!;

    await collectEvents(streamSimple(makeModel("fixture-pinned-variant"), emptyContext(), undefined) as any);
    expect(loadCalls).toBe(1);

    preferHardware = true;
    await collectEvents(streamSimple(makeModel("fixture-pinned-variant"), emptyContext(), undefined) as any);
    expect(loadCalls).toBe(2); // reloaded: slot changed from portable to qualcomm-sm8750

    await collectEvents(streamSimple(makeModel("fixture-pinned-variant"), emptyContext(), undefined) as any);
    expect(loadCalls).toBe(2); // same slot again — no reload
  });

  // -----------------------------------------------------------------------
  // Task 7: runtime wiring. `runtime` became a REQUIRED wire field on
  // `load_model` in Task 3; these prove the provider actually threads
  // `entry.runtime` (and, for llama-cpp only, `entry.contextWindow` as
  // `contextSize`) into the invoke, and that `loadedModelKey` is keyed on
  // runtime too.
  // -----------------------------------------------------------------------
  describe("runtime wiring (Task 7)", () => {
    /** Scripted `invoke` that captures the `load_model` args and resolves
     * `generate` immediately with a `done` event — same shape as the other
     * happy-path mocks in this file. */
    function makeLoadCapturingInvoke() {
      let capturedLoadArgs: any;
      const invoke = vi.fn();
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
      return { invoke, getLoadArgs: () => capturedLoadArgs };
    }

    it("passes the entry's runtime and context size to load_model for a llama-cpp entry", async () => {
      const { invoke, getLoadArgs } = makeLoadCapturingInvoke();
      const pi = makeFakePi();
      localModelProviderFactory({ invoke, getPreferHardwareModels: () => false })(pi as any);

      await collectEvents(pi.config!.streamSimple!(makeModel("fixture-gguf"), emptyContext(), undefined) as any);

      expect(invoke).toHaveBeenCalledWith(
        "plugin:local-llm|load_model",
        expect.objectContaining({
          runtime: "llama-cpp",
          contextSize: 4096,
          modelPath: expect.stringContaining("model.gguf"),
        }),
      );
      expect(getLoadArgs().modelPath).toBe("/data/downloads/models/fixture-gguf/portable/model.gguf");
    });

    it("omits contextSize for a litert-lm entry", async () => {
      // n_ctx is a llama.cpp load parameter; a .litertlm artifact bakes its
      // cache_length in at conversion time, so sending one would imply a
      // knob that does not exist.
      const { invoke } = makeLoadCapturingInvoke();
      const pi = makeFakePi();
      localModelProviderFactory({ invoke, getPreferHardwareModels: () => false })(pi as any);

      await collectEvents(pi.config!.streamSimple!(makeModel("fixture-pinned"), emptyContext(), undefined) as any);

      expect(invoke).toHaveBeenCalledWith(
        "plugin:local-llm|load_model",
        expect.objectContaining({ runtime: "litert-lm", contextSize: undefined }),
      );
    });

    it("does not claim desktop is unsupported for a llama-cpp entry", async () => {
      // llama.cpp DOES run on desktop, so an UNSUPPORTED_PLATFORM rejection
      // for a GGUF entry means something else went wrong and must not be
      // mislabelled as "On-device models require Android".
      const invoke = vi.fn();
      invoke.mockImplementation(async (cmd: string) => {
        if (cmd === "plugin:file-downloader|get_downloads_root") return { path: "/data/downloads" };
        if (cmd === "plugin:local-llm|load_model") {
          throw new Error("UNSUPPORTED_PLATFORM: nope");
        }
        throw new Error(`unexpected invoke: ${cmd}`);
      });

      const pi = makeFakePi();
      localModelProviderFactory({ invoke, getPreferHardwareModels: () => false })(pi as any);

      const events = await collectEvents(pi.config!.streamSimple!(makeModel("fixture-gguf"), emptyContext(), undefined) as any);
      const text = JSON.stringify(events);
      expect(text).not.toContain(DESKTOP_UNSUPPORTED_MESSAGE);
      expect(text).toContain(DOWNLOAD_FIRST_MESSAGE);
    });

    it("load_model fires twice when the same catalog id resolves to different runtimes, proving loadedModelKey includes the runtime", async () => {
      // The catalog can never literally hold two entries with the SAME id
      // (streamSimple resolves `entry` via `LOCAL_MODEL_CATALOG.find(id)`,
      // which would only ever reach the first match) — so this simulates a
      // "same id, same soc, different runtime" second load by mutating the
      // (mocked, in-test-only) catalog array's contents between the two
      // streamSimple calls, all while reusing the SAME extension-factory
      // session (same `loadedModelKey` closure). If `loadedModelKey` were
      // still keyed only on `id:soc` (pre-Task-7), the second call would
      // wrongly believe the model was already loaded and skip load_model.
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
      localModelProviderFactory({ invoke, getPreferHardwareModels: () => false })(pi as any);
      const streamSimple = pi.config!.streamSimple!;

      const sharedId = "fixture-shared-id";
      const litertVariant: LocalModelEntry = { ...PINNED_ENTRY, id: sharedId };
      const llamaVariant: LocalModelEntry = { ...PINNED_GGUF_ENTRY, id: sharedId };
      const originalEntries = [...LOCAL_MODEL_CATALOG];

      try {
        LOCAL_MODEL_CATALOG.length = 0;
        LOCAL_MODEL_CATALOG.push(litertVariant);
        await collectEvents(streamSimple(makeModel(sharedId), emptyContext(), undefined) as any);
        expect(loadCalls).toBe(1);

        // Same id, same "portable" soc (preferHardware is false), different
        // runtime — a stale id:soc-only key would treat this as "already
        // loaded" and skip the second load_model call.
        LOCAL_MODEL_CATALOG.length = 0;
        LOCAL_MODEL_CATALOG.push(llamaVariant);
        await collectEvents(streamSimple(makeModel(sharedId), emptyContext(), undefined) as any);
        expect(loadCalls).toBe(2);
      } finally {
        LOCAL_MODEL_CATALOG.length = 0;
        LOCAL_MODEL_CATALOG.push(...originalEntries);
      }
    });

    // -------------------------------------------------------------------
    // Fix round 1 (Task 9 review, Important 2): the payload's `runtime`
    // (and the `contextSize` gate, and `loadedModelKey`) must come from the
    // SAME per-slot resolution (`runtimeForSlot`) as `modelPath` — not from
    // `entry.runtime`. Before this fix, a llama-cpp variant under a
    // litert-lm parent shipped `modelPath` ending in `.gguf` together with
    // `runtime: "litert-lm"`, which fails the engine's magic-byte assertion
    // at load. `PINNED_ENTRY_WITH_MIXED_RUNTIME_VARIANT` (litert-lm parent,
    // llama-cpp `qualcomm-sm8750` variant) is the only fixture in this file
    // where the two runtimes genuinely differ.
    // -------------------------------------------------------------------
    describe("per-slot runtime resolution (Task 9 review fix round 1, Important 2)", () => {
      function withMixedRuntimeVariantInCatalog<T>(run: () => Promise<T>): Promise<T> {
        const originalEntries = [...LOCAL_MODEL_CATALOG];
        LOCAL_MODEL_CATALOG.length = 0;
        LOCAL_MODEL_CATALOG.push(PINNED_ENTRY_WITH_MIXED_RUNTIME_VARIANT);
        return run().finally(() => {
          LOCAL_MODEL_CATALOG.length = 0;
          LOCAL_MODEL_CATALOG.push(...originalEntries);
        });
      }

      it("streamSimple: the VARIANT's own runtime (llama-cpp), not the litert-lm parent's, drives the load_model payload", async () => {
        await withMixedRuntimeVariantInCatalog(async () => {
          const invoke = vi.fn();
          let capturedLoadArgs: any;
          invoke.mockImplementation(async (cmd: string, args: any) => {
            if (cmd === "plugin:file-downloader|get_downloads_root") return { path: "/data/downloads" };
            if (cmd === "plugin:local-llm|get_device_soc") {
              return { socManufacturer: "Qualcomm", socModel: "SM8750", hardware: null, board: null };
            }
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
          localModelProviderFactory({ invoke, getPreferHardwareModels: () => true })(pi as any);

          await collectEvents(
            pi.config!.streamSimple!(makeModel("fixture-mixed-runtime-variant"), emptyContext(), undefined) as any,
          );

          // Exact-match, not objectContaining: this is the wire shape a
          // wrong `entry.runtime` read would silently corrupt (runtime +
          // contextSize would read "litert-lm"/undefined instead of
          // "llama-cpp"/8192 while modelPath still correctly ends in
          // .gguf) — a loose matcher on one field at a time would not have
          // caught that combination.
          expect(capturedLoadArgs).toEqual({
            modelPath: "/data/downloads/models/fixture-mixed-runtime-variant/qualcomm-sm8750/model.gguf",
            backend: "auto",
            runtime: "llama-cpp",
            contextSize: 8192, // entry.contextWindow — inherited from the `pinned` base fixture
            speculativeDecoding: "auto",
          });
        });
      });

      it("loadEntryNow: same per-slot resolution as streamSimple for the explicit 'Load now' path", async () => {
        await withMixedRuntimeVariantInCatalog(async () => {
          const invoke = vi.fn();
          let capturedLoadArgs: any;
          invoke.mockImplementation(async (cmd: string, args: any) => {
            if (cmd === "plugin:file-downloader|get_downloads_root") return { path: "/data/downloads" };
            if (cmd === "plugin:local-llm|get_device_soc") {
              return { socManufacturer: "Qualcomm", socModel: "SM8750", hardware: null, board: null };
            }
            if (cmd === "plugin:local-llm|load_model") {
              capturedLoadArgs = args;
              return { activeBackend: "cpu" };
            }
            throw new Error(`unexpected invoke: ${cmd}`);
          });

          const factory = localModelProviderFactory({ invoke, getPreferHardwareModels: () => true });
          factory(makeFakePi() as any);

          const result = await factory.loadEntryNow("fixture-mixed-runtime-variant");

          expect(result).toEqual({ ok: true, activeBackend: "cpu" });
          expect(capturedLoadArgs).toEqual({
            modelPath: "/data/downloads/models/fixture-mixed-runtime-variant/qualcomm-sm8750/model.gguf",
            backend: "auto",
            runtime: "llama-cpp",
            contextSize: 8192,
            speculativeDecoding: "auto",
          });
        });
      });

      it("loadedModelKey is keyed on the SLOT's runtime: switching between the litert-lm portable slot and the llama-cpp variant of the SAME entry always reloads", async () => {
        // Sanity-check from the review: does modelKey need to key on the
        // per-slot runtime, or is `soc` alone always enough to force a
        // reload? For this fixture, "portable" and "qualcomm-sm8750" are
        // already two different `soc` values, so a stale
        // `${id}:${soc}:${entry.runtime}` key (constant `entry.runtime`
        // component) would ALSO reload correctly here purely because `soc`
        // changes — this test does not distinguish the two key shapes. It
        // exists to pin the observable behavior (always reloads on a
        // portable<->variant switch within one entry) as a regression
        // guard, not to prove the key fix was load-bearing by itself.
        // `runtimeForSlot(entry, soc)` is a pure function of static catalog
        // data, so for a fixed entry `(id, soc)` already determines the
        // effective runtime deterministically — meaning the key fix cannot
        // be distinguished from the old `entry.runtime` version by ANY
        // production scenario (only the separately-covered "same id, same
        // soc='portable', catalog mutated between calls" test above can),
        // but it is still the semantically correct value to key on, since
        // it is literally what the payload just sent.
        await withMixedRuntimeVariantInCatalog(async () => {
          const invoke = vi.fn();
          let loadCalls = 0;
          let preferHardware = false;
          invoke.mockImplementation(async (cmd: string, args: any) => {
            if (cmd === "plugin:file-downloader|get_downloads_root") return { path: "/data/downloads" };
            if (cmd === "plugin:local-llm|get_device_soc") {
              return { socManufacturer: "Qualcomm", socModel: "SM8750", hardware: null, board: null };
            }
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
          localModelProviderFactory({ invoke, getPreferHardwareModels: () => preferHardware })(pi as any);
          const streamSimple = pi.config!.streamSimple!;
          const model = makeModel("fixture-mixed-runtime-variant");

          preferHardware = false; // portable slot -> litert-lm
          await collectEvents(streamSimple(model, emptyContext(), undefined) as any);
          expect(loadCalls).toBe(1);

          preferHardware = true; // qualcomm-sm8750 slot -> llama-cpp
          await collectEvents(streamSimple(model, emptyContext(), undefined) as any);
          expect(loadCalls).toBe(2);

          preferHardware = false; // back to portable -> litert-lm
          await collectEvents(streamSimple(model, emptyContext(), undefined) as any);
          expect(loadCalls).toBe(3);
        });
      });
    });

    // -------------------------------------------------------------------
    // Final-fix wave (Fix 4): the fourth and last instance of the
    // per-slot-runtime bug family — `describeLoadError`/`toReadableStreamError`
    // (via `streamSimple`'s catch) and `loadEntryNow`'s catch block both used
    // to gate their UNSUPPORTED_PLATFORM handling on `entry.runtime` (the
    // PARENT's runtime) instead of the resolved SLOT runtime. Unlike the
    // other three instances this doesn't corrupt the wire payload — it only
    // mislabels the error message — which is why it was deferred, but the
    // same `PINNED_ENTRY_WITH_MIXED_RUNTIME_VARIANT` fixture (litert-lm
    // parent, llama-cpp `qualcomm-sm8750` variant) proves it: llama.cpp DOES
    // run on desktop, so an UNSUPPORTED_PLATFORM rejection for the variant's
    // SLOT must never be mislabelled "On-device models require Android"
    // (`DESKTOP_UNSUPPORTED_MESSAGE`), even though the PARENT entry's own
    // `runtime` field says "litert-lm".
    // -------------------------------------------------------------------
    describe("error-message runtime resolution (final-fix wave, Fix 4)", () => {
      function withMixedRuntimeVariantInCatalog<T>(run: () => Promise<T>): Promise<T> {
        const originalEntries = [...LOCAL_MODEL_CATALOG];
        LOCAL_MODEL_CATALOG.length = 0;
        LOCAL_MODEL_CATALOG.push(PINNED_ENTRY_WITH_MIXED_RUNTIME_VARIANT);
        return run().finally(() => {
          LOCAL_MODEL_CATALOG.length = 0;
          LOCAL_MODEL_CATALOG.push(...originalEntries);
        });
      }

      it("streamSimple: an UNSUPPORTED_PLATFORM rejection for the llama-cpp VARIANT is not mislabelled desktop-unsupported (the litert-lm PARENT's runtime must not gate this)", async () => {
        await withMixedRuntimeVariantInCatalog(async () => {
          const invoke = vi.fn();
          invoke.mockImplementation(async (cmd: string) => {
            if (cmd === "plugin:file-downloader|get_downloads_root") return { path: "/data/downloads" };
            if (cmd === "plugin:local-llm|get_device_soc") {
              return { socManufacturer: "Qualcomm", socModel: "SM8750", hardware: null, board: null };
            }
            if (cmd === "plugin:local-llm|load_model") {
              throw new Error("UNSUPPORTED_PLATFORM: nope");
            }
            throw new Error(`unexpected invoke: ${cmd}`);
          });

          const pi = makeFakePi();
          localModelProviderFactory({ invoke, getPreferHardwareModels: () => true })(pi as any);

          const events = await collectEvents(
            pi.config!.streamSimple!(makeModel("fixture-mixed-runtime-variant"), emptyContext(), undefined) as any,
          );
          const errorEvent = events.find((e) => (e as { type: string }).type === "error") as
            | { type: "error"; error: { errorMessage?: string } }
            | undefined;
          expect(errorEvent).toBeDefined();
          // Old (pre-Fix-4) behavior: `entry.runtime === "litert-lm"` gated
          // this to DESKTOP_UNSUPPORTED_MESSAGE. Correct behavior: the SLOT
          // that actually failed to load is llama-cpp, so this falls through
          // to the generic DOWNLOAD_FIRST_MESSAGE fallback instead.
          expect(errorEvent!.error.errorMessage).toBe(DOWNLOAD_FIRST_MESSAGE);
        });
      });

      it("loadEntryNow: an UNSUPPORTED_PLATFORM rejection for the llama-cpp VARIANT is not mislabelled desktop-unsupported (the litert-lm PARENT's runtime must not gate this)", async () => {
        await withMixedRuntimeVariantInCatalog(async () => {
          const invoke = vi.fn();
          invoke.mockImplementation(async (cmd: string) => {
            if (cmd === "plugin:file-downloader|get_downloads_root") return { path: "/data/downloads" };
            if (cmd === "plugin:local-llm|get_device_soc") {
              return { socManufacturer: "Qualcomm", socModel: "SM8750", hardware: null, board: null };
            }
            if (cmd === "plugin:local-llm|load_model") {
              throw new Error("UNSUPPORTED_PLATFORM: nope");
            }
            throw new Error(`unexpected invoke: ${cmd}`);
          });

          const factory = localModelProviderFactory({ invoke, getPreferHardwareModels: () => true });
          factory(makeFakePi() as any);

          const result = await factory.loadEntryNow("fixture-mixed-runtime-variant");

          // Old (pre-Fix-4) behavior: `entry.runtime === "litert-lm"` gated
          // this to `{ ok: false, error: DESKTOP_UNSUPPORTED_MESSAGE }`.
          // Correct behavior: the SLOT that actually failed to load is
          // llama-cpp, so this falls through to the generic "Load failed"
          // message instead.
          expect(result).toEqual({ ok: false, error: "Load failed: UNSUPPORTED_PLATFORM: nope" });
        });
      });
    });
  });
});

describe("sweepOrphanedModelFiles", () => {
  // Mocked LOCAL_MODEL_CATALOG (above): fixture-pinned (portable),
  // fixture-pinned-b (portable), fixture-pinned-variant (portable +
  // qualcomm-sm8750), fixture-unpinned (not selectable → contributes nothing).
  const qualcommSoc = { socManufacturer: "Qualcomm", socModel: "SM8750", hardware: "sun", board: "sun" };

  it("resolves the device SoC and sweeps the models/ dir with the catalog keep-set (both variants of the hardware entry)", async () => {
    const invoke = vi.fn(async (cmd: string, _payload?: unknown) => {
      if (cmd === "plugin:local-llm|get_device_soc") return qualcommSoc;
      if (cmd === "plugin:file-downloader|sweep_orphaned_files") return { deleted: 2 };
      throw new Error(`unexpected invoke: ${cmd}`);
    });

    await sweepOrphanedModelFiles({ invoke: invoke as never });

    const sweepCall = invoke.mock.calls.find((c) => c[0] === "plugin:file-downloader|sweep_orphaned_files");
    expect(sweepCall, "sweep_orphaned_files must be invoked").toBeDefined();
    const args = sweepCall![1] as { relativeDir: string; keepPaths: string[] };
    expect(args.relativeDir, "the local-model extension sweeps its own models/ dir").toBe("models");
    // Each kept artifact also keeps its `.pidroid-update-staged` sibling so the
    // plugin's generic sweep can't delete a completed-but-unpromoted update.
    expect(new Set(args.keepPaths)).toEqual(
      new Set(
        [
          "models/fixture-pinned/portable/model.litertlm",
          "models/fixture-pinned-b/portable/model.litertlm",
          "models/fixture-pinned-variant/qualcomm-sm8750/model.litertlm",
          "models/fixture-pinned-variant/portable/model.litertlm",
          "models/fixture-gguf/portable/model.gguf",
        ].flatMap((p) => [p, `${p}.pidroid-update-staged`]),
      ),
    );
  });

  it("uses portable-only keep paths when get_device_soc RESOLVES null (non-Android / low API)", async () => {
    const invoke = vi.fn(async (cmd: string, _payload?: unknown) => {
      if (cmd === "plugin:local-llm|get_device_soc") return null;
      if (cmd === "plugin:file-downloader|sweep_orphaned_files") return { deleted: 0 };
      throw new Error(`unexpected invoke: ${cmd}`);
    });

    await sweepOrphanedModelFiles({ invoke: invoke as never });

    const sweepCall = invoke.mock.calls.find((c) => c[0] === "plugin:file-downloader|sweep_orphaned_files");
    const keepPaths: string[] = (sweepCall![1] as { keepPaths: string[] }).keepPaths;
    // A resolved null legitimately means "no hardware variant" → portable slots only.
    // Each artifact still keeps its `.pidroid-update-staged` sibling.
    expect(new Set(keepPaths)).toEqual(
      new Set(
        [
          "models/fixture-pinned/portable/model.litertlm",
          "models/fixture-pinned-b/portable/model.litertlm",
          "models/fixture-pinned-variant/portable/model.litertlm",
          "models/fixture-gguf/portable/model.gguf",
        ].flatMap((p) => [p, `${p}.pidroid-update-staged`]),
      ),
    );
  });

  it("SKIPS the sweep (fail-safe) when the get_device_soc probe REJECTS — never deletes on a degraded keep-set", async () => {
    const invoke = vi.fn(async (cmd: string, _payload?: unknown) => {
      if (cmd === "plugin:local-llm|get_device_soc") throw new Error("plugin unavailable");
      if (cmd === "plugin:file-downloader|sweep_orphaned_files") return { deleted: 7 };
      throw new Error(`unexpected invoke: ${cmd}`);
    });

    await sweepOrphanedModelFiles({ invoke: invoke as never });

    // The whole point: a failed probe must NOT reach the sweep with a
    // portable-only keep-set (which would reclaim a still-valid hardware variant).
    const sweepCall = invoke.mock.calls.find((c) => c[0] === "plugin:file-downloader|sweep_orphaned_files");
    expect(sweepCall, "sweep_orphaned_files must NOT be invoked when the SoC probe fails").toBeUndefined();
  });

  it("swallows a sweep_orphaned_files rejection without throwing", async () => {
    const invoke = vi.fn(async (cmd: string, _payload?: unknown) => {
      if (cmd === "plugin:local-llm|get_device_soc") return null;
      throw new Error("engine not bound");
    });
    await expect(sweepOrphanedModelFiles({ invoke: invoke as never })).resolves.toBeUndefined();
  });
});
