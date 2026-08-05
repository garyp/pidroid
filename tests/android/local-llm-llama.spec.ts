// tauri-plugin-local-llm — Android emulator acceptance spec for the
// llama.cpp/GGUF runtime (Task 10 of
// .superpowers/sdd/2026-07-31-local-llm-llama-cpp/).
//
// Mirrors tests/android/local-llm.spec.ts's shape and helper patterns (same
// guest-js injection strategy, same page-context script builders, same
// event-shape assertion discipline) but scoped down to what Task 10's brief
// actually asks for: load a real GGUF, generate, assert text arrives, assert
// exactly one terminal event, assert cancellation stops the decode. It does
// NOT re-run every risk local-llm.spec.ts's Task 4 fix-round history covers
// (CPU-jiffy quiescence sampling, the counting-sequence drop detector, the
// full two-phase cancel harness with a stale-cancel guard probe) — those were
// regressions specific to the Kotlin/LiteRT-LM host's threading model
// (callbackFlow buffers, JNI callbacks). llama.cpp's engine is a from-scratch
// Rust implementation with its own cancellation design (a polled
// AtomicBool — see llama_cpp_engine.rs's `Jobs`), so its OWN risk surface is
// exercised here, not copy-pasted from the other engine's history.
//
// REAL MODEL, NEVER A FAKE FIXTURE — same reasoning as local-llm.spec.ts:
// `loadModel` calls into a real llama.cpp `llama_model_load`; a synthetic
// file would fail immediately and prove nothing about the decode loop this
// spec exists to check.
//
// MODEL CHOICE (Task 10 brief): the SAME model family as local-llm.spec.ts —
// SmolLM2-135M — so the two engine specs are directly comparable and the
// download stays small. Provisioned by global-setup.ts's
// ensureLocalLlmLlamaModelCached() (unsloth/SmolLM2-135M-Instruct-GGUF,
// Q8_0, ~138 MiB, TOFU-sidecar-cached at $HOME/.cache/pidroid-test-models —
// see that function's doc comment for the exact mechanism and override env
// vars). The default repo/quant are the values
// docs/superpowers/decisions/2026-08-01-llama-cpp-model-catalog.md §7 locked
// from a REAL Hugging Face read (not a guess, unlike local-llm.spec.ts's
// litert-community default, which predates that verification pass).
//
// PROVISIONING TIMING AND MECHANISM: the GGUF is DOWNLOADED onto the device,
// from THIS spec's own beforeAll, after clearAppData() and after the app is
// running — it is not `adb push`ed, and it is not provisioned from
// global-setup.ts. This spec originally pushed; PR #103 had already moved the
// LiteRT-LM spec off `adb push` because both halves of that strategy (a direct
// push, and the `run-as <pkg> cp` fallback) are unreliable on the nightly CI
// emulator image — a push reports success while writing through a
// scoped-storage view the app's own FUSE mount never observes, and `run-as`
// gets the app's UID but not its mount namespace. See
// helpers/model-download.ts's header for the full evidence. Note the shape of
// that bug: it is green locally and red on nightly CI, so a passing local run
// of the old push path was never evidence it worked. `pm clear` also wipes the
// app's external app-specific directory, so provisioning must happen after
// clearAppData(), and the download needs the app's own Tauri IPC, so it must
// happen after startApp().
//
// TOOL-CALLING CAVEAT — stronger than local-llm.spec.ts's. That spec's
// default model MIGHT comply with a tool nudge (SmolLM's litert conversion
// carries a template with no tool section either, but that fact was
// discovered empirically, not verified from the artifact itself). HERE it is
// a verified, certain fact: the model catalog decision doc's §7 read
// SmolLM2-135M-Instruct-GGUF's embedded chat template directly — 368
// characters, ZERO occurrences of "tools"/"tool_call"/"enable_thinking"/
// "<think>". So the tool-call sub-check below is not "unlikely to pass" —
// it is DETERMINISTICALLY certain to hit the capability-gap path on every
// run, regardless of prompt or sampling. That is fine here (this spec exists
// to prove the plumbing: real GGUF load, real decode, real cancellation on a
// real Android WebView), and it is NOT what verifies real tool-calling — that
// is llama_cpp_engine.rs's own `a_tool_tuned_model_emits_a_structured_tool_call`
// cargo test (env-gated on PIDROID_GGUF_TEST_MODEL_TOOLS, a Qwen3.5-0.8B
// GGUF), which has run successfully against a real model on this branch's
// development host — see task-10-report.md for that run's output. It has
// NEVER run on an Android device or emulator; see this spec's own
// "what remains unverified" note in task-10-report.md.
//
// CONSTRAINED DECODING / GGML_ASSERT NOTE: because this model's template has
// no grammar to apply (see above), `constrained_decoding_enabled`'s check in
// generate.rs (`!applied.grammar.is_empty() && …`) never even reaches the
// grammar sampler for this model — the newly-live
// `GGML_ASSERT(!stacks.empty())` abort path (see AGENTS.md and
// docs/architecture/local-llm.md) can only be exercised by a tool-tuned
// model's grammar, which this spec does not load. That is precisely why it
// is documented as unverified on-device rather than closed out here.

import { stat } from "node:fs/promises";
import { resolve } from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import {
  clearAppData,
  clearLogcat,
  dumpLogcat,
  forceStopApp,
  forwardWebViewCdp,
  evaluateInTarget,
  listDevices,
  startApp,
  waitFor,
} from "./helpers/emulator";
import { bundleGuestModule, GUEST_MODULE_GLOBAL } from "./helpers/guest-module";
// The downloader guest-js bundle + the page-context download script + the
// on-device sha256 verification, SHARED with local-llm.spec.ts (see
// helpers/model-download.ts's header for why shared rather than duplicated).
import { downloadTimeoutForModel, provisionModelByDownload } from "./helpers/model-download";
import {
  ensureLocalLlmLlamaModelCached,
  modelFixtureUrl,
  modelRelativePathLlama,
} from "./global-setup";

const GUEST_JS_PATH = resolve(
  process.cwd(),
  "src-tauri/plugins/tauri-plugin-local-llm/guest-js/index.ts",
);

const APP_PACKAGE = "app.pidroid";

let guestBundle = "";

// ---------------------------------------------------------------------------
// Wire-shape types — deliberately re-declared here rather than imported, for
// the SAME reason as local-llm.spec.ts's LlmEventLike: the wire `LlmEvent`
// union is engine-agnostic (Task 3's whole point — event-adapter.ts and
// request-mapping.ts need no per-runtime edits), so this spec asserting on
// its own independent copy of the shape is what would catch a future
// llama.cpp-only wire regression that both specs' shared assumption papered
// over.
// ---------------------------------------------------------------------------

interface LlmEventLike {
  type: string;
  text?: unknown;
  id?: unknown;
  name?: unknown;
  argsJson?: unknown;
  promptTokens?: unknown;
  completionTokens?: unknown;
  message?: unknown;
}

function assertEventShape(e: unknown): asserts e is LlmEventLike {
  expect(e, "event must be an object").toBeTypeOf("object");
  expect(e).not.toBeNull();
  const ev = e as Record<string, unknown>;
  expect(ev.type, `event missing "type": ${JSON.stringify(ev)}`).toBeTypeOf("string");
  switch (ev.type) {
    case "text_delta":
      expect(Object.keys(ev).sort(), JSON.stringify(ev)).toEqual(["text", "type"]);
      expect(ev.text).toBeTypeOf("string");
      break;
    case "thinking_delta":
      // Not expected from SmolLM2 (no `<think>` in its template — see this
      // file's header comment), but not rejected either: an override via
      // PIDROID_LOCAL_LLM_LLAMA_MODEL_REPO could point at a thinking model.
      expect(Object.keys(ev).sort(), JSON.stringify(ev)).toEqual(["text", "type"]);
      expect(ev.text).toBeTypeOf("string");
      break;
    case "tool_call":
      expect(Object.keys(ev).sort(), JSON.stringify(ev)).toEqual(["argsJson", "id", "name", "type"]);
      expect(ev.id).toBeTypeOf("string");
      expect((ev.id as string).length, "tool_call id must be non-empty").toBeGreaterThan(0);
      expect(ev.name).toBeTypeOf("string");
      expect(ev.argsJson).toBeTypeOf("string");
      expect(() => JSON.parse(ev.argsJson as string), "argsJson must be valid JSON").not.toThrow();
      break;
    case "usage":
      expect(Object.keys(ev).sort(), JSON.stringify(ev)).toEqual(["completionTokens", "promptTokens", "type"]);
      expect(ev.promptTokens).toBeTypeOf("number");
      expect(ev.completionTokens).toBeTypeOf("number");
      expect(ev.promptTokens as number).toBeGreaterThanOrEqual(0);
      expect(ev.completionTokens as number).toBeGreaterThanOrEqual(0);
      break;
    case "done":
      expect(Object.keys(ev).sort(), JSON.stringify(ev)).toEqual(["type"]);
      break;
    case "error":
      expect(Object.keys(ev).sort(), JSON.stringify(ev)).toEqual(["message", "type"]);
      expect(ev.message).toBeTypeOf("string");
      break;
    default:
      throw new Error(`unknown LlmEvent type on the wire: ${JSON.stringify(ev)}`);
  }
}

/** Exactly one terminal ("done" or "error") event, and nothing after it —
 * the Task 10 brief's "exactly one terminal event" requirement. Distinct
 * from local-llm.spec.ts's terminalEvent() helper (which only finds the
 * first one): this asserts uniqueness, which is the actual property under
 * test here. */
function assertExactlyOneTerminalEvent(events: LlmEventLike[]): LlmEventLike {
  const terminalIdx = events.findIndex((e) => e.type === "done" || e.type === "error");
  expect(
    terminalIdx,
    `expected a terminal (done/error) event; events=${JSON.stringify(events)}`,
  ).toBeGreaterThanOrEqual(0);
  const rest = events.slice(terminalIdx + 1);
  expect(
    rest,
    `no event may arrive after the terminal event; events after it=${JSON.stringify(rest)}`,
  ).toEqual([]);
  return events[terminalIdx];
}

function concatenatedText(events: LlmEventLike[]): string {
  return events
    .filter((e) => e.type === "text_delta")
    .map((e) => e.text as string)
    .join("");
}

// ---------------------------------------------------------------------------
// Page-context scripts.
// ---------------------------------------------------------------------------

function importAndCollect(): string {
  return `const mod = ${GUEST_MODULE_GLOBAL};`;
}

/**
 * `runtime: "llama-cpp"` here is the field this whole spec exists to
 * exercise — and, per AGENTS.md's "known trap" for this task, it lives
 * inside an eval'd template string `tsc` never type-checks. Verified by hand
 * against guest-js/index.ts's `loadModel` signature (runtime is a REQUIRED
 * "litert-lm" | "llama-cpp" field) at write time — re-check this literal by
 * eye on every edit to this function, the compiler will not catch a typo.
 */
function makeLoadModelScript(opts: { modelPath: string }): string {
  return `
(async () => {
  ${importAndCollect()}
  const loadResult = await mod.loadModel({ modelPath: ${JSON.stringify(opts.modelPath)}, backend: "auto", runtime: "llama-cpp" });
  const statusResult = await mod.status();
  return JSON.stringify({ loadResult, statusResult });
})()
`.trim();
}

/** Same "runtime" trap as makeLoadModelScript above — verified by hand. */
function makeGenerateToCompletionScript(opts: {
  requestId: string;
  text: string;
  tools?: { name: string; description: string; parametersJsonSchema: string }[];
  deadlineMs: number;
}): string {
  const request = {
    requestId: opts.requestId,
    messages: [{ role: "user", text: opts.text }],
    ...(opts.tools ? { tools: opts.tools } : {}),
  };
  return `
(async () => {
  ${importAndCollect()}
  const events = [];
  await mod.generate(${JSON.stringify(request)}, (e) => events.push(e));
  const isTerminal = (e) => e && (e.type === "done" || e.type === "error");
  const deadline = Date.now() + ${opts.deadlineMs};
  while (!events.some(isTerminal) && Date.now() < deadline) {
    await new Promise((r) => setTimeout(r, 200));
  }
  return JSON.stringify({ events, timedOut: !events.some(isTerminal) });
})()
`.trim();
}

/**
 * Nudges the model to call `get_time`; because SmolLM2's template has no
 * tool section at all (see this file's header comment), this is expected to
 * NEVER produce a tool_call — the assertion on the Node side treats that as
 * a documented, certain capability gap, never a plumbing failure. Follows
 * up with the toolResult round trip only if a tool call somehow did happen
 * (e.g. under PIDROID_LOCAL_LLM_LLAMA_MODEL_REPO pointed at a different,
 * tool-tuned model), exactly mirroring local-llm.spec.ts's shape so both
 * specs stay comparable.
 */
function makeToolCallRoundTripScript(opts: {
  requestId1: string;
  requestId2: string;
  deadlineMs: number;
}): string {
  const tools = [
    {
      name: "get_time",
      description: "Get current time",
      parametersJsonSchema: '{"type":"object","properties":{}}',
    },
  ];
  const firstMessages = [{ role: "user", text: "Call the get_time tool." }];
  // Bound the turn. SmolLM2-135M has no tool section in its template (see this
  // file's header), so the "MUST use the tool" nudge below elicits an
  // open-ended prose ramble with no natural EOS. Without a cap, generate.rs's
  // budget falls back to the whole remaining context window (~4096 tokens):
  // measured on the emulator at ~37 tok/s, that turn runs ~111s and blows past
  // this test's 90s deadline — a false "did not reach a terminal event"
  // failure that has nothing to do with the plumbing under test. The real
  // worker path never hits this: it always sets maxTokens (worker.ts sends
  // 4096). 256 restores that parity, matches the cargo generate tests'
  // convention, and still exercises the full tool-declaration + terminal-event
  // + non-empty-text plumbing (a bounded turn still emits Usage + Done).
  const maxTokens = 256;
  const firstRequest = {
    requestId: opts.requestId1,
    messages: firstMessages,
    systemPrompt:
      "You are an assistant that MUST use the provided tools when the user asks you to. " +
      "When asked to call a tool, call it immediately using the tool-call mechanism — do not " +
      "describe the call in plain text.",
    tools,
    maxTokens,
  };
  return `
(async () => {
  ${importAndCollect()}
  const firstEvents = [];
  await mod.generate(${JSON.stringify(firstRequest)}, (e) => firstEvents.push(e));
  const isTerminal = (e) => e && (e.type === "done" || e.type === "error");
  const deadline1 = Date.now() + ${opts.deadlineMs};
  while (!firstEvents.some(isTerminal) && Date.now() < deadline1) {
    await new Promise((r) => setTimeout(r, 200));
  }

  const toolCall = firstEvents.find((e) => e.type === "tool_call");
  let secondEvents = null;
  if (toolCall) {
    const followUpMessages = [
      ...${JSON.stringify(firstMessages)},
      { role: "assistant", toolName: toolCall.name, argsJson: toolCall.argsJson },
      {
        role: "toolResult",
        toolCallId: toolCall.id,
        toolName: toolCall.name,
        resultJson: '{"time":"12:00"}',
      },
    ];
    secondEvents = [];
    await mod.generate(
      { requestId: ${JSON.stringify(opts.requestId2)}, messages: followUpMessages, maxTokens: ${maxTokens} },
      (e) => secondEvents.push(e),
    );
    const deadline2 = Date.now() + ${opts.deadlineMs};
    while (!secondEvents.some(isTerminal) && Date.now() < deadline2) {
      await new Promise((r) => setTimeout(r, 200));
    }
  }

  return JSON.stringify({
    firstEvents,
    timedOut1: !firstEvents.some(isTerminal),
    sawToolCall: !!toolCall,
    secondEvents,
    timedOut2: secondEvents ? !secondEvents.some(isTerminal) : null,
  });
})()
`.trim();
}

/**
 * Single-phase cancel script (unlike local-llm.spec.ts's two-phase
 * CPU-jiffy-sampling harness — see this file's header comment for why a
 * lighter version is appropriate for a DIFFERENT engine's OWN cancellation
 * design): starts a long generation, waits for a handful of deltas, cancels,
 * then waits a short settle window IN-PAGE before returning — so a decode
 * that ignored the cancel (llama.cpp's polled `AtomicBool` — see
 * llama_cpp_engine.rs's `Jobs`/`generate.rs`'s cancel check at the top of
 * the token loop) has a chance to leak an extra event before the snapshot.
 */
function makeCancelScript(opts: {
  requestId: string;
  prompt: string;
  minDeltasBeforeCancel: number;
  firstDeltasTimeoutMs: number;
  settleMs: number;
}): string {
  return `
(async () => {
  ${importAndCollect()}
  const events = [];
  await mod.generate(
    { requestId: ${JSON.stringify(opts.requestId)}, messages: [{ role: "user", text: ${JSON.stringify(opts.prompt)} }] },
    (e) => events.push(e),
  );

  const countDeltas = () => events.filter((e) => e.type === "text_delta").length;
  const deadline = Date.now() + ${opts.firstDeltasTimeoutMs};
  while (countDeltas() < ${opts.minDeltasBeforeCancel} && Date.now() < deadline) {
    await new Promise((r) => setTimeout(r, 100));
  }
  const deltaCountAtCancel = countDeltas();
  const reachedMinDeltas = deltaCountAtCancel >= ${opts.minDeltasBeforeCancel};

  const cancelStart = Date.now();
  await mod.cancelGeneration(${JSON.stringify(opts.requestId)});
  const cancelResolveMs = Date.now() - cancelStart;

  await new Promise((r) => setTimeout(r, ${opts.settleMs}));

  return JSON.stringify({ events, deltaCountAtCancel, reachedMinDeltas, cancelResolveMs });
})()
`.trim();
}

/** Same "runtime" trap as makeLoadModelScript above — verified by hand. */
function makeReloadAfterCancelScript(opts: { modelPath: string; requestId: string; deadlineMs: number }): string {
  return `
(async () => {
  ${importAndCollect()}
  const unloadStart = Date.now();
  await mod.unloadModel();
  const unloadMs = Date.now() - unloadStart;
  const loadResult = await mod.loadModel({ modelPath: ${JSON.stringify(opts.modelPath)}, backend: "auto", runtime: "llama-cpp" });

  const events = [];
  await mod.generate(
    { requestId: ${JSON.stringify(opts.requestId)}, messages: [{ role: "user", text: "Reply with exactly: pidroid" }] },
    (e) => events.push(e),
  );
  const isTerminal = (e) => e && (e.type === "done" || e.type === "error");
  const deadline = Date.now() + ${opts.deadlineMs};
  while (!events.some(isTerminal) && Date.now() < deadline) {
    await new Promise((r) => setTimeout(r, 200));
  }

  return JSON.stringify({ unloadMs, loadResult, events, timedOut: !events.some(isTerminal) });
})()
`.trim();
}

// ---------------------------------------------------------------------------
// Suite
// ---------------------------------------------------------------------------

let cdpPort = 0;
let devicePath = "";

/**
 * beforeAll's budget — a named constant precisely because it is passed BOTH to
 * `beforeAll` and to `downloadTimeoutForModel`, which refuses to hand back a
 * download deadline that would not fit inside it. A derived download budget
 * under a hardcoded hook cap crosses over at some model size and then fails
 * with vitest's generic "hook timed out" instead of the download script's own
 * diagnostic; routing both through one constant makes that impossible to
 * introduce silently.
 *
 * 40 minutes is a CEILING, not a cost: the CI default (~138 MiB) uses well
 * under a tenth of it in practice, and the in-page deadline — which is far
 * smaller for that model — is what actually fires on a stuck download, so a
 * hung default-model run does not burn 40 minutes. See
 * downloadTimeoutForModel's doc comment for the arithmetic this admits: about
 * 990 MiB, comfortably past this suite's largest env-gated escalation target
 * (~532 MiB) and past a 0.8B model at Q8.
 */
const BEFORE_ALL_TIMEOUT_MS = 2_400_000;

describe("local-llm plugin (llama.cpp on-device engine)", () => {
  beforeAll(async () => {
    const devices = await listDevices();
    if (devices.length === 0) {
      throw new Error("No emulator/device attached. Run `emulator -avd <name>` first.");
    }

    // Host-side cache (fast path if global-setup.ts already warmed it — see
    // ensureLocalLlmLlamaModelCached()'s doc comment). Lets this throw: an
    // unprovisionable model should fail THIS spec clearly, not the whole
    // global setup.
    const model = await ensureLocalLlmLlamaModelCached();
    // Symlinks the cached GGUF into tests/android/fixtures/ and returns the
    // `/@fs/<path>` URL Vite serves it from, reachable inside the emulator via
    // global-setup.ts's `adb reverse tcp:1420`. modelFixtureUrl is keyed on
    // model.filename, so this spec's `.gguf` and local-llm.spec.ts's
    // `.litertlm` coexist in that directory rather than clobbering each other.
    const fixtureUrl = await modelFixtureUrl(model);

    // Size the in-page download deadline from the artifact itself rather than
    // hardcoding one number: the CI default is SmolLM2-135M-Instruct-GGUF at
    // Q8_0 (~138 MiB), but PIDROID_LOCAL_LLM_LLAMA_MODEL_REPO/_QUANT accept an
    // arbitrary repo and quant, and that path has to provision exactly the same
    // way rather than quietly timing out. The rate, the fixed cushion, and the
    // "does this even fit in beforeAll" check all live in the shared helper —
    // see downloadTimeoutForModel for what the budget is and what evidence the
    // rate rests on. Throws here, at setup, if the configured model is too big
    // for BEFORE_ALL_TIMEOUT_MS.
    const modelSizeBytes = (await stat(model.path)).size;
    const downloadTimeoutMs = downloadTimeoutForModel({
      sizeBytes: modelSizeBytes,
      hookTimeoutMs: BEFORE_ALL_TIMEOUT_MS,
      label: model.filename,
    });

    await forceStopApp();
    await clearAppData();
    await clearLogcat();

    await startApp();
    cdpPort = await waitFor(
      0,
      async () => {
        try {
          return await forwardWebViewCdp();
        } catch {
          return undefined;
        }
      },
      { timeoutMs: 30_000, pollMs: 500, label: "WebView CDP socket" },
    );

    guestBundle = await bundleGuestModule(GUEST_JS_PATH);
    await evaluateInTarget(cdpPort, "page", guestBundle);

    // Second module, distinct global (bundled + injected inside
    // provisionModelByDownload, so it cannot clobber the local-llm guest-js
    // just injected above). Runs HERE — after clearAppData() and after the app
    // is up — for the ordering reasons in this file's header comment. The
    // helper verifies the on-device sha256 against the cached host file's hash
    // before returning, the same belt-and-suspenders check local-llm.spec.ts
    // gets, so a truncated or mis-served download fails here with a clear
    // message instead of as a baffling llama_model_load error later.
    devicePath = await provisionModelByDownload(cdpPort, {
      url: fixtureUrl,
      relativePath: modelRelativePathLlama(model.filename),
      expectedSha256: model.sha256,
      timeoutMs: downloadTimeoutMs,
    });
  }, BEFORE_ALL_TIMEOUT_MS); // NOT a literal: the same constant is fed to downloadTimeoutForModel
  // above, which refuses to return a deadline that would not fit inside it. See that constant's
  // doc comment. ensureLocalLlmLlamaModelCached()'s own curl budgets up to 1800s for a genuinely
  // slow link on a first-ever cold run — this timeout deliberately does NOT try to cover curl's
  // worst case, only a realistic slow-but-healthy one, exactly as before.

  afterAll(async () => {
    await forceStopApp();
  });

  it(
    "loadModel resolves with activeBackend \"cpu\" and status() reports runtime \"llama-cpp\" " +
      "(the dual-engine dispatch contract from Task 3's LocalLlmEngine trait)",
    async () => {
      const raw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeLoadModelScript({ modelPath: devicePath }),
      )) as string;
      const { loadResult, statusResult } = JSON.parse(raw) as {
        loadResult: { activeBackend: string };
        statusResult: { loaded: boolean; activeBackend?: string; runtime?: string };
      };
      // llama.cpp at the pinned version is CPU-only regardless of the
      // requested backend — see llama_cpp_engine.rs's ACTIVE_BACKEND
      // constant — so "cpu" is the only possible value, not a fact about
      // this specific x86_64 emulator lacking an NPU/GPU the way
      // local-llm.spec.ts's equivalent assertion is.
      expect(loadResult.activeBackend).toBe("cpu");
      expect(statusResult.loaded).toBe(true);
      expect(
        statusResult.runtime,
        "status() must report the resident engine's own runtime — LocalLlm::status() stamps this " +
          "from engine.runtime(), never from the request, so a wrong value here would mean the " +
          "wrong engine is actually resident",
      ).toBe("llama-cpp");
    },
    90_000,
  );

  it(
    "generate: incremental text_delta events, exactly one terminal event, non-empty text",
    async () => {
      const raw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeGenerateToCompletionScript({
          requestId: "simple-1",
          text: "Reply with exactly: pidroid",
          deadlineMs: 90_000,
        }),
      )) as string;
      const { events, timedOut } = JSON.parse(raw) as { events: LlmEventLike[]; timedOut: boolean };

      expect(timedOut, `generate did not reach a terminal event; events=${JSON.stringify(events)}`).toBe(false);
      for (const e of events) assertEventShape(e);

      const terminal = assertExactlyOneTerminalEvent(events);
      expect(terminal.type, `expected "done", got ${JSON.stringify(terminal)}`).toBe("done");

      const deltaTexts = events.filter((e) => e.type === "text_delta").map((e) => e.text as string);
      expect(deltaTexts.length, "expected at least one text_delta event").toBeGreaterThan(0);

      const text = concatenatedText(events);
      expect(text.length, `concatenated text must be non-empty; events=${JSON.stringify(events)}`).toBeGreaterThan(0);

      // Best-effort, mirroring local-llm.spec.ts: usage is only asserted on
      // shape/sign when one arrives, never required — see LlmEvent::Usage's
      // own construction in generate.rs for why it can legitimately be
      // skipped (a stream that ends via cancellation never gets there).
      const usage = events.find((e) => e.type === "usage");
      if (usage) {
        expect(usage.promptTokens as number).toBeGreaterThanOrEqual(0);
        expect(usage.completionTokens as number).toBeGreaterThanOrEqual(0);
      }
    },
    120_000,
  );

  it(
    "tools: declaring a tool set does not break generation (PLUMBING); tool-call round trip is a " +
      "DETERMINISTIC capability gap on SmolLM2-135M-Instruct-GGUF (its template has no tool section " +
      "at all — see this file's header comment), never asserted as required",
    async () => {
      // (a) Deterministic plumbing check: tools declared, but the prompt
      // doesn't ask for one. Exercises the chat-shim's tool-declaration JSON
      // path (chat_shim.cpp's pidroid_chat_templates_apply) independent of
      // whether the model ever calls anything — SmolLM2's template simply
      // never renders the (nonexistent) tools block, so this must behave
      // identically to the no-tools case.
      const plumbingRaw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeGenerateToCompletionScript({
          requestId: "tools-plumbing-1",
          text: "Reply with exactly: pidroid",
          tools: [
            {
              name: "get_time",
              description: "Get current time",
              parametersJsonSchema: '{"type":"object","properties":{}}',
            },
          ],
          deadlineMs: 90_000,
        }),
      )) as string;
      const plumbing = JSON.parse(plumbingRaw) as { events: LlmEventLike[]; timedOut: boolean };
      expect(
        plumbing.timedOut,
        `generate with tools declared did not reach a terminal event; events=${JSON.stringify(plumbing.events)}`,
      ).toBe(false);
      for (const e of plumbing.events) assertEventShape(e);
      const plumbingTerminal = assertExactlyOneTerminalEvent(plumbing.events);
      expect(
        plumbingTerminal.type,
        `declaring a tool set must not itself fail generation; got ${JSON.stringify(plumbingTerminal)}`,
      ).toBe("done");
      // A "done" terminal alone doesn't prove the prompt actually rendered:
      // the chat-shim can produce an empty parse (e.g. a broken tools JSON
      // path silently yielding no content) and still emit Usage + Done — see
      // generate.rs's end-of-turn emission, which runs regardless of whether
      // anything was actually parsed out. Non-empty text is the real "tools
      // declared didn't break generation" proof.
      expect(
        concatenatedText(plumbing.events).length,
        `declaring a tool set must not silently empty the response; events=${JSON.stringify(plumbing.events)}`,
      ).toBeGreaterThan(0);

      // (b) CERTAIN capability gap, not a plumbing failure — check (a)
      // above already rules that out. Run anyway (rather than skipped) so
      // this spec stays structurally comparable to local-llm.spec.ts, and
      // so a FUTURE PIDROID_LOCAL_LLM_LLAMA_MODEL_REPO override pointed at
      // a tool-tuned GGUF gets real coverage here without editing this file.
      const roundTripRaw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeToolCallRoundTripScript({
          requestId1: "tools-roundtrip-1",
          requestId2: "tools-roundtrip-2",
          deadlineMs: 90_000,
        }),
      )) as string;
      const roundTrip = JSON.parse(roundTripRaw) as {
        firstEvents: LlmEventLike[];
        timedOut1: boolean;
        sawToolCall: boolean;
        secondEvents: LlmEventLike[] | null;
        timedOut2: boolean | null;
      };

      expect(
        roundTrip.timedOut1,
        `tool-nudged generate did not reach a terminal event; events=${JSON.stringify(roundTrip.firstEvents)}`,
      ).toBe(false);
      for (const e of roundTrip.firstEvents) assertEventShape(e);

      if (roundTrip.sawToolCall) {
        const toolCall = roundTrip.firstEvents.find((e) => e.type === "tool_call")!;
        expect(toolCall.name).toBe("get_time");
        expect(roundTrip.secondEvents, "tool-call follow-up must have run").not.toBeNull();
        expect(
          roundTrip.timedOut2,
          `toolResult follow-up did not reach a terminal event; events=${JSON.stringify(roundTrip.secondEvents)}`,
        ).toBe(false);
        for (const e of roundTrip.secondEvents!) assertEventShape(e);
        expect(assertExactlyOneTerminalEvent(roundTrip.secondEvents!).type).toBe("done");
      } else {
        // Expected on every run against the default model — see this file's
        // header comment for why this is CERTAIN, not merely likely, unlike
        // local-llm.spec.ts's equivalent (probabilistic) branch.
        console.warn(
          "[local-llm-llama.spec.ts] CAPABILITY GAP (not a plumbing failure, and EXPECTED on the " +
            "default SmolLM2-135M-Instruct-GGUF model — its chat template has no tool-calling " +
            "support at all; see docs/superpowers/decisions/2026-08-01-llama-cpp-model-catalog.md " +
            "§7). Real tool-calling verification is llama_cpp_engine.rs's own cargo test " +
            "(a_tool_tuned_model_emits_a_structured_tool_call, PIDROID_GGUF_TEST_MODEL_TOOLS) — " +
            "see task-10-report.md for that test's real, passing, on-host output. It has never run " +
            "on an Android device or emulator.",
        );
        const firstTerminal = assertExactlyOneTerminalEvent(roundTrip.firstEvents);
        expect(firstTerminal.type).toBe("done");
        // Same reasoning as the plumbing check above: a terminal "done" is
        // not proof the model actually produced a reply. Without a tool
        // call, the nudge prompt still expects SOME text back — an empty
        // stream here would mean the tool-nudge system prompt broke
        // generation entirely, not just failed to elicit a tool call.
        expect(
          concatenatedText(roundTrip.firstEvents).length,
          `no tool call AND no text at all; events=${JSON.stringify(roundTrip.firstEvents)}`,
        ).toBeGreaterThan(0);
      }
    },
    // Same outer-vs-internal budget reasoning as local-llm.spec.ts's
    // equivalent test: two evaluateInTarget calls, the second of which can
    // itself wait up to 2x its own deadlineMs (nudge + toolResult follow-up)
    // if a tool call ever does happen.
    360_000,
  );

  it(
    "cancelGeneration stops the decode: exactly one terminal (error) event, no events after it, " +
      "in-flight delta overshoot is small and bounded, no ANR, and the engine is usable again " +
      "afterward (cancel-then-unload-then-reload-then-generate)",
    async () => {
      await clearLogcat();

      const cancelRaw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeCancelScript({
          requestId: "cancel-long-1",
          prompt: "Write a very long, detailed story about a robot exploring an overgrown garden.",
          minDeltasBeforeCancel: 3,
          firstDeltasTimeoutMs: 60_000,
          settleMs: 3_000,
        }),
      )) as string;
      const cancel = JSON.parse(cancelRaw) as {
        events: LlmEventLike[];
        deltaCountAtCancel: number;
        reachedMinDeltas: boolean;
        cancelResolveMs: number;
      };

      expect(
        cancel.reachedMinDeltas,
        `did not observe enough text_delta events before the cancel-timeout budget elapsed ` +
          `(got ${cancel.deltaCountAtCancel}); the model may be unusually slow to start decoding on ` +
          `this device — tune firstDeltasTimeoutMs if this is a slow-but-healthy run`,
      ).toBe(true);

      // cancelGeneration is fire-and-forget by contract on this engine too:
      // Jobs::cancel only flips an AtomicBool and returns — the decode loop
      // notices it on its NEXT poll (generate.rs, top of the token loop), it
      // does not join anything. A slow resolve would indicate a regression
      // to synchronous cancel-and-wait.
      expect(
        cancel.cancelResolveMs,
        "cancelGeneration() must resolve promptly (Jobs::cancel only flips an AtomicBool and " +
          "returns) — a slow resolve suggests a regression to synchronous cancel-and-wait",
      ).toBeLessThan(2_000);

      for (const e of cancel.events) assertEventShape(e);

      // --- Task 10 brief's core requirement: cancellation stops the decode ---
      const terminal = assertExactlyOneTerminalEvent(cancel.events);
      expect(
        terminal.type,
        `cancel's terminal event should be "error" per llama_cpp_engine.rs's ` +
          `a_cancelled_generation_settles_with_an_error contract (Error::Cancelled, "Generation ` +
          `cancelled"); got ${JSON.stringify(terminal)}`,
      ).toBe("error");
      expect(
        (terminal.message as string).toLowerCase(),
        `cancellation's error message should mention cancellation; got ${JSON.stringify(terminal)}`,
      ).toContain("cancel");

      // In-flight overshoot bound — same reasoning as local-llm.spec.ts's
      // equivalent assertion: cancelGeneration() is async, so tokens already
      // decoded and queued in the native → Tauri Channel pipeline at the
      // instant of the snapshot are still delivered before the poll notices
      // the flag. A prompt cancel lets a SMALL, bounded number through; a
      // slow-cancel regression would let many more through over the 3s
      // settle window this script waited in-page before returning.
      //
      // 8, not local-llm.spec.ts's 3: that constant was explicitly sized
      // against LiteRT-LM's SmolLM-135M decoding at "~10 tok/s" on the
      // emulator's CPU backend (see that file's own comment). Overshoot
      // scales with decode rate × (cancel-IPC round trip + channel queue
      // depth), and llama.cpp's native decode loop for the SAME model on the
      // SAME hardware is plausibly several times faster — a tighter bound
      // copied verbatim from the other engine would risk a false-red flake
      // in a nightly job nobody can reproduce locally, for zero real safety:
      // the hard guards just above (terminal MUST be "error", NOTHING after
      // it, the message MUST mention "cancel") already catch a genuine
      // slow-cancel regression on their own. This bound only needs to be
      // loose enough to stay quiet on a healthy-but-fast cancel.
      const MAX_INFLIGHT_DELTAS_AFTER_CANCEL = 8;
      const deltaCountAfterSettle = cancel.events.filter((e) => e.type === "text_delta").length;
      const inFlightOvershoot = deltaCountAfterSettle - cancel.deltaCountAtCancel;
      expect(
        inFlightOvershoot,
        `text_delta count grew from ${cancel.deltaCountAtCancel} to ${deltaCountAfterSettle} ` +
          `(+${inFlightOvershoot}) after cancelGeneration() — more than ` +
          `${MAX_INFLIGHT_DELTAS_AFTER_CANCEL} in-flight tokens means the decode did not stop ` +
          `promptly. A small overshoot is the expected async-cancel race.`,
      ).toBeLessThanOrEqual(MAX_INFLIGHT_DELTAS_AFTER_CANCEL);
      expect(
        inFlightOvershoot,
        `text_delta count went backwards (${cancel.deltaCountAtCancel} -> ${deltaCountAfterSettle}); ` +
          `events should only accumulate`,
      ).toBeGreaterThanOrEqual(0);

      const logcat = await dumpLogcat();
      expect(
        logcat.includes(`ANR in ${APP_PACKAGE}`),
        "cancellation must never produce an ANR — a stuck join on the decode thread (see " +
          "llama_cpp_engine.rs's release()/RELEASE_JOIN_TIMEOUT) blocking the main thread would " +
          "show up here",
      ).toBe(false);

      // --- End state must stay usable: cancel-then-unload-then-reload-then-generate ---
      const reloadRaw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeReloadAfterCancelScript({
          modelPath: devicePath,
          requestId: "cancel-after-1",
          deadlineMs: 90_000,
        }),
      )) as string;
      const reload = JSON.parse(reloadRaw) as {
        unloadMs: number;
        loadResult: { activeBackend: string };
        events: LlmEventLike[];
        timedOut: boolean;
      };

      // unload() joins any in-flight decode thread before releasing the
      // model (llama_cpp_engine.rs's `release()`, bounded by
      // RELEASE_JOIN_TIMEOUT) — it may legitimately take a moment, but not
      // an unreasonable one.
      expect(
        reload.unloadMs,
        "unloadModel() after a cancel should not hang for an unreasonable time",
      ).toBeLessThan(15_000);
      expect(reload.loadResult.activeBackend).toBe("cpu");
      expect(
        reload.timedOut,
        `fresh generation after cancel-then-unload-then-reload did not complete; ` +
          `events=${JSON.stringify(reload.events)}`,
      ).toBe(false);
      for (const e of reload.events) assertEventShape(e);
      expect(assertExactlyOneTerminalEvent(reload.events).type).toBe("done");
      expect(
        concatenatedText(reload.events).length,
        "fresh generation after cancel-then-unload-then-reload must still produce non-empty text " +
          "(no corruption left over from the cancelled decode)",
      ).toBeGreaterThan(0);
    },
    // Worst case: firstDeltasTimeoutMs (60s) + settleMs (3s) + reload's
    // unloadMs bound (15s) + reload's own generate deadline (90s) + overhead
    // ≈ 170s. Generous margin on top, matching local-llm.spec.ts's pattern
    // of not cutting timeouts close to the computed worst case.
    300_000,
  );
});
