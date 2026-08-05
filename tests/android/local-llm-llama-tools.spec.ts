// tauri-plugin-local-llm — Android emulator TOOL-CALLING spec for the
// llama.cpp/GGUF runtime, OFF BY DEFAULT.
//
// Why a separate, gated spec (not part of local-llm-llama.spec.ts):
//   - local-llm-llama.spec.ts deliberately ships against SmolLM2-135M, whose
//     chat template has NO tool section — so it can only ever prove tool
//     PLUMBING (declaring tools doesn't break generation), never a real
//     structured tool_call. See that file's "TOOL-CALLING CAVEAT" header.
//   - Proving real tool calling needs a tool-tuned model (e.g. Qwen3.5-0.8B),
//     which is a ~532 MB download the default CI suite must not pull, and
//     which is a *thinking* model that would make the SmolLM-shaped tests in
//     that spec time out on their unbounded reasoning. So it lives here,
//     skipped unless explicitly enabled.
//
// This is the on-device (real Android WebView → Tauri IPC → llama.cpp →
// common_chat shim) counterpart to llama_cpp_engine.rs's on-host cargo test
// `a_tool_tuned_model_emits_a_structured_tool_call`. It runs the tool call
// through the NATURAL PEG-parse path with constrained decoding OFF (the
// llama-cpp default), so it carries zero GGML_ASSERT-abort risk (arming the
// grammar is a separate, still-unexercised-on-device concern — see
// generate.rs:285-303).
//
// ── HOW TO RUN ──────────────────────────────────────────────────────────────
// Requires a running emulator/device AND a tool-tuned GGUF, pointed at via the
// SAME provisioning vars local-llm-llama.spec.ts uses (they are module-level in
// global-setup.ts, so they must be real env vars, not set in-process):
//
//   PIDROID_LLAMA_TOOLS_TEST=1 \
//   PIDROID_LOCAL_LLM_LLAMA_MODEL_REPO=unsloth/Qwen3.5-0.8B-GGUF \
//   PIDROID_LOCAL_LLM_LLAMA_MODEL_QUANT=Q4_K_M \
//   PIDROID_LOCAL_LLM_LLAMA_MODEL_FILENAME=Qwen3.5-0.8B-Q4_K_M.gguf \
//     npx vitest run --config vitest.android.config.ts \
//       tests/android/local-llm-llama-tools.spec.ts
//
// PIDROID_LLAMA_TOOLS_TEST is the on/off gate; without it the whole describe is
// skipped and nothing is downloaded at all. The model vars must point at a
// TOOL-TUNED model — the SmolLM2-135M default cannot emit tool calls and would
// fail these assertions. If the GGUF is already in $HOME/.cache/pidroid-test-
// models with a matching sidecar (see ensureLocalLlmLlamaModelCached), the
// HOST-side provisioning takes the zero-network fast path.
//
// ON-DEVICE PROVISIONING: like local-llm-llama.spec.ts (and local-llm.spec.ts
// before it), the GGUF is DOWNLOADED into the app's own downloads root through
// tauri-plugin-file-downloader, from this spec's beforeAll, after
// clearAppData() and after startApp(). It is not `adb push`ed — see
// helpers/model-download.ts's header for the CI failure modes that make a push
// unreliable. This spec's ~532 MB tool-tuned model is the LARGEST artifact the
// Android suite can be pointed at, so the download budget below is derived from
// the file's actual size rather than hardcoded.

import { stat } from "node:fs/promises";
import { resolve } from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import {
  clearAppData,
  clearLogcat,
  forceStopApp,
  forwardWebViewCdp,
  evaluateInTarget,
  listDevices,
  startApp,
  waitFor,
} from "./helpers/emulator";
import { bundleGuestModule, GUEST_MODULE_GLOBAL } from "./helpers/guest-module";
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

// The on/off gate. Off by default → the whole describe skips, nothing is
// provisioned. Set to any non-empty value to enable (paired with a tool-tuned
// model via PIDROID_LOCAL_LLM_LLAMA_MODEL_*).
const TOOLS_TEST_ENABLED = !!process.env.PIDROID_LLAMA_TOOLS_TEST;

/**
 * beforeAll's budget. Same constant is passed to `downloadTimeoutForModel`,
 * which refuses to return a download deadline that would not fit inside it — so
 * the derived download budget and this cap can never cross silently. It matters
 * MORE here than in local-llm-llama.spec.ts: this spec is enabled by pointing
 * PIDROID_LOCAL_LLM_LLAMA_MODEL_* at an ARBITRARY tool-tuned repo and quant, so
 * the documented ~532 MB Qwen3.5-0.8B-Q4_K_M is an example, not a bound — a 1B
 * at Q8 or a 3B at Q4 is an entirely plausible escalation. Anything past about
 * 990 MiB now fails loudly at setup, naming the number and the fix, rather than
 * hitting a generic hook timeout partway through a transfer.
 */
const BEFORE_ALL_TIMEOUT_MS = 2_400_000;

interface LlmEventLike {
  type: string;
  id?: unknown;
  name?: unknown;
  argsJson?: unknown;
  text?: unknown;
}

// The tool the model is nudged to call, and the nudge itself. A tool-tuned
// model under this system prompt emits `<tool_call>{...}</tool_call>` (or its
// template's equivalent), which the common_chat shim's PEG parser lifts into a
// structured tool_call event — independent of whether the grammar sampler is
// armed (it is not here).
const GET_TIME_TOOL = {
  name: "get_time",
  description: "Get current time",
  parametersJsonSchema: '{"type":"object","properties":{}}',
};
const TOOL_SYSTEM_PROMPT =
  "You are an assistant that MUST use the provided tools when the user asks you to. " +
  "When asked to call a tool, call it immediately using the tool-call mechanism — do not " +
  "describe the call in plain text.";
const TOOL_USER_PROMPT = "Call the get_time tool.";

function makeLoadModelScript(modelPath: string): string {
  return `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  const loadResult = await mod.loadModel({ modelPath: ${JSON.stringify(modelPath)}, backend: "auto", runtime: "llama-cpp" });
  const statusResult = await mod.status();
  return JSON.stringify({ loadResult, statusResult });
})()
`.trim();
}

// One tool-nudged generation, collected in the page context until a terminal
// event or the deadline. temperature:0 makes the tool emission deterministic.
// constrainedDecoding defaults to unset (→ off for llama-cpp); pass "on" to arm
// the lazy grammar (the GGML_ASSERT-adjacent path — see generate.rs:285-303).
function makeToolGenerateScript(opts: {
  requestId: string;
  enableThinking: boolean;
  maxTokens: number;
  deadlineMs: number;
  constrainedDecoding?: "auto" | "on" | "off";
}): string {
  const request = {
    requestId: opts.requestId,
    messages: [{ role: "user", text: TOOL_USER_PROMPT }],
    systemPrompt: TOOL_SYSTEM_PROMPT,
    tools: [GET_TIME_TOOL],
    maxTokens: opts.maxTokens,
    temperature: 0,
    enableThinking: opts.enableThinking,
    ...(opts.constrainedDecoding ? { constrainedDecoding: opts.constrainedDecoding } : {}),
  };
  return `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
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

function assertToolCall(events: LlmEventLike[], timedOut: boolean): LlmEventLike {
  expect(timedOut, `generation did not reach a terminal event; events=${JSON.stringify(events)}`).toBe(
    false,
  );
  expect(
    events.some((e) => e.type === "done"),
    `expected a "done" terminal (not an error); events=${JSON.stringify(events)}`,
  ).toBe(true);
  const toolCall = events.find((e) => e.type === "tool_call");
  expect(toolCall, `expected a structured tool_call event; events=${JSON.stringify(events)}`).toBeTruthy();
  expect(toolCall!.name, "tool_call must name the declared tool").toBe("get_time");
  expect(toolCall!.id, "tool_call must carry a non-empty id").toBeTypeOf("string");
  expect((toolCall!.id as string).length).toBeGreaterThan(0);
  expect(toolCall!.argsJson, "tool_call argsJson must be a string").toBeTypeOf("string");
  expect(
    () => JSON.parse(toolCall!.argsJson as string),
    "tool_call argsJson must be valid JSON",
  ).not.toThrow();
  return toolCall!;
}

describe.skipIf(!TOOLS_TEST_ENABLED)(
  "local-llm plugin (llama.cpp on-device engine) — real tool calling (tool-tuned model, OFF BY DEFAULT)",
  () => {
    let cdpPort = 0;
    let devicePath = "";
    let guestBundle = "";

    beforeAll(async () => {
      const devices = await listDevices();
      if (devices.length === 0) {
        throw new Error("No emulator/device attached. Run `emulator -avd <name>` first.");
      }

      // Provisioning reads PIDROID_LOCAL_LLM_LLAMA_MODEL_* (see global-setup.ts).
      // Fails THIS spec clearly if the configured model is unprovisionable.
      const model = await ensureLocalLlmLlamaModelCached();
      const fixtureUrl = await modelFixtureUrl(model);
      // Derived, not hardcoded: the documented tool-tuned model is ~532 MB, ~4x
      // the default suite's SmolLM2, and the env vars admit larger. The rate,
      // the fixed cushion and the fit-inside-beforeAll check all live in the
      // shared helper — see downloadTimeoutForModel.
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

      // Download AFTER clearAppData() (pm clear wipes the external app dir the
      // GGUF lands in) and AFTER startApp() (the download goes through the
      // app's own Tauri IPC). The helper verifies the on-device sha256 against
      // the cached host file's hash before returning.
      devicePath = await provisionModelByDownload(cdpPort, {
        url: fixtureUrl,
        relativePath: modelRelativePathLlama(model.filename),
        expectedSha256: model.sha256,
        timeoutMs: downloadTimeoutMs,
      });
      // The hook cap is BEFORE_ALL_TIMEOUT_MS, the same constant
      // downloadTimeoutForModel checked the derived budget against above — see
      // its doc comment. Up from the adb-push version's 600_000, which never
      // had to cover a download at all.
    }, BEFORE_ALL_TIMEOUT_MS);

    afterAll(async () => {
      await forceStopApp();
    });

    // Each test loads the model fresh so the two turns can't contaminate each
    // other through the engine's resident KV/recurrent state — loadModel
    // releases the previous model first (see llama_cpp_engine.rs).
    it(
      "thinking DISABLED: emits a structured get_time tool_call directly, with no reasoning",
      async () => {
        await evaluateInTarget(cdpPort, "page", makeLoadModelScript(devicePath));
        const raw = (await evaluateInTarget(
          cdpPort,
          "page",
          makeToolGenerateScript({
            requestId: "tools-nothink",
            enableThinking: false,
            maxTokens: 256,
            deadlineMs: 90_000,
          }),
        )) as string;
        const { events, timedOut } = JSON.parse(raw) as { events: LlmEventLike[]; timedOut: boolean };
        // eslint-disable-next-line no-console
        console.log("[llama-tools:nothink] events:", JSON.stringify(events));
        assertToolCall(events, timedOut);
        expect(
          events.some((e) => e.type === "thinking_delta"),
          `enableThinking:false must suppress reasoning; events=${JSON.stringify(events)}`,
        ).toBe(false);
      },
      240_000,
    );

    it(
      "thinking ENABLED: reasons first (thinking_delta present), then emits the same get_time tool_call",
      async () => {
        await evaluateInTarget(cdpPort, "page", makeLoadModelScript(devicePath));
        const raw = (await evaluateInTarget(
          cdpPort,
          "page",
          makeToolGenerateScript({
            requestId: "tools-think",
            enableThinking: true,
            // Generous: the reasoning block precedes the call, so the budget
            // must cover both. Still bounded so a runaway ramble fails fast
            // rather than hanging.
            maxTokens: 1024,
            deadlineMs: 120_000,
          }),
        )) as string;
        const { events, timedOut } = JSON.parse(raw) as { events: LlmEventLike[]; timedOut: boolean };
        // eslint-disable-next-line no-console
        console.log("[llama-tools:think] events:", JSON.stringify(events));
        assertToolCall(events, timedOut);
        expect(
          events.some((e) => e.type === "thinking_delta"),
          `enableThinking:true must surface reasoning; events=${JSON.stringify(events)}`,
        ).toBe(true);
      },
      300_000,
    );

    // The GGML_ASSERT-adjacent path (generate.rs:285-303). With
    // constrainedDecoding:"on" the lazy grammar arms on the live decode thread;
    // if the model emits tool-call-shaped text the grammar then rejects,
    // llama.cpp's `GGML_ASSERT(!stacks.empty())` is a process abort() that
    // `catch_unwind` cannot intercept — it would take down the WebView, not
    // just the turn. Proven safe on-host by llama_cpp_engine.rs's
    // `a_tool_tuned_model_emits_a_structured_tool_call` (same "on"); this is its
    // on-device counterpart. A crash here surfaces as the CDP eval erroring or
    // an empty/terminal-less event stream, NOT a clean assertion failure.
    it(
      "constrained decoding ON: the lazy grammar arms on-device and still yields a structured get_time tool_call",
      async () => {
        await evaluateInTarget(cdpPort, "page", makeLoadModelScript(devicePath));
        const raw = (await evaluateInTarget(
          cdpPort,
          "page",
          makeToolGenerateScript({
            requestId: "tools-grammar",
            enableThinking: false,
            constrainedDecoding: "on",
            maxTokens: 256,
            deadlineMs: 90_000,
          }),
        )) as string;
        const { events, timedOut } = JSON.parse(raw) as { events: LlmEventLike[]; timedOut: boolean };
        // eslint-disable-next-line no-console
        console.log("[llama-tools:grammar] events:", JSON.stringify(events));
        assertToolCall(events, timedOut);
      },
      240_000,
    );
  },
);
