// tauri-plugin-local-llm — Android emulator acceptance spec.
//
// This is the arbiter for Task 4's four fix rounds of concurrency work (see
// .superpowers/sdd/2026-07-24-local-llm-litert/task-4-report.md's "RISKS FOR
// TASK 5" list). It drives the plugin's guest-js API
// (@pidroid/plugin-local-llm, src-tauri/plugins/tauri-plugin-local-llm/guest-js/index.ts)
// directly from the app's main-thread page context, the same way
// file-downloader.spec.ts does (this plugin has no UI surface either) — see
// that file's header comment for why `/@fs/<abs-path>` dynamic import is used
// instead of a vite.config.ts alias.
//
// REAL MODEL, NEVER A FAKE FIXTURE. `loadModel` calls into an actual
// LiteRT-LM `Engine.initialize()`; a synthetic file would fail immediately
// and prove nothing about the concurrency/streaming work this spec exists to
// check. The model is litert-community/Qwen3-0.6B, cached at
// $HOME/.cache/pidroid-test-models by global-setup.ts's
// ensureLocalLlmModelCached() (see that file for why the exact filename and
// sha256 could not be hardcoded as source constants from this implementation
// sandbox — huggingface.co is unreachable from here — and how the pinning
// degrades gracefully to trust-on-first-download instead).
//
// PUSH TIMING: the model is pushed to the device from THIS spec's own
// beforeAll, after clearAppData() — not from global-setup.ts. `pm clear`
// wipes the app's external app-specific directory
// (/storage/emulated/0/Android/data/<pkg>/...) the same way it wipes
// app_data_dir, so a push done once in global setup would be silently undone
// before any test ran. See pushModelToDevice()'s doc comment in
// global-setup.ts.
//
// TIMEOUTS: generous throughout. `Engine.initialize()` is documented at up
// to ~10 s; the emulator's x86_64 CPU backend is the only one that can come
// up (no NPU/GPU in emulation — see task-4 report risk #4), and a CPU decode
// of even a 0.6B model on emulated hardware can take from several seconds to
// several minutes depending on the host machine. Tune the `it(...)` timeout
// arguments below if a real run needs more headroom; they're independent of
// vitest.android.config.ts's global 180_000 default.
//
// TOOL-CALLING: per the brief and task-4 report risk #6, a 0.6B model may not
// reliably emit tool calls even with prompt nudging and
// `enableConversationConstrainedDecoding` (which LlmEngineHost.kt already
// enables automatically whenever a request declares tools). Rather than
// asserting the model complies, the tool-call test is split into (a) a
// deterministic, model-behaviour-independent PLUMBING check — declaring a
// tool set must not break generation (task-4 risks #7/#8: `ToolException`
// from `tool(openApiTool)`, and Jackson deserialization of the nested
// `List<LlmToolDeclArg>`) — and (b) a best-effort round-trip that validates
// the tool_call wire shape and exercises the toolResult fast path WHEN the
// model complies, but does not fail the suite when it doesn't. This is the
// "relax to a plumbing-level assertion" option the brief explicitly permits;
// see that test's comments for exactly what is and isn't asserted. No event
// is ever synthesized or faked.

import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { resolve } from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import {
  adbBin,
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
import { ensureLocalLlmModelCached, pushModelToDevice } from "./global-setup";

const execFileAsync = promisify(execFile);

const GUEST_JS_PATH = resolve(
  process.cwd(),
  "src-tauri/plugins/tauri-plugin-local-llm/guest-js/index.ts",
);
const GUEST_JS_URL = `/@fs${GUEST_JS_PATH}`;

const APP_PACKAGE = "app.pidroid";

// ---------------------------------------------------------------------------
// Wire-shape types (mirrors guest-js's LlmEvent exactly — see
// src-tauri/plugins/tauri-plugin-local-llm/guest-js/index.ts and
// src/models.rs). Kept local rather than imported so a change to the wire
// shape that this spec doesn't know about shows up as a shape-assertion
// failure, not a silently-adjusted type.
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

/**
 * Validates one event's wire shape exactly — required keys, no more and no
 * fewer, right JS types. `LocalLlmPlugin.kt`'s `toJSObject()` hand-builds
 * these keys with no compile-time guard against Rust's `LlmEvent`/guest-js's
 * `LlmEvent` (see that function's KDoc), so this is the one place a typo'd
 * or missing key would otherwise slip through undetected.
 */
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
      // Task-4 report risk #10: assert monotonicity/non-negativity only —
      // exact token counts are not part of the contract.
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

/**
 * Task-4 report risk #11: the host forwards each native chunk's text as its
 * own `text_delta`, assuming chunks are INCREMENTAL. If the native layer
 * ever emitted CUMULATIVE (whole-reply-so-far) chunks instead, naively
 * concatenating every delta would reproduce the reply duplicated with
 * growing prefixes, and the LAST chunk alone would already contain
 * (approximately) the entire reply — making it nearly as long as the total
 * concatenation. That is a content-agnostic signature of the bug: under
 * genuine incremental streaming with >=2 chunks, the last chunk is just the
 * final fragment and is comfortably shorter than the whole.
 */
function assertDeltasLookIncremental(deltaTexts: string[]): void {
  if (deltaTexts.length < 2) return; // nothing to compare a single chunk against
  const concatenatedLength = deltaTexts.join("").length;
  const lastLength = deltaTexts[deltaTexts.length - 1].length;
  expect(
    lastLength,
    `text_delta chunks look CUMULATIVE, not incremental: the last chunk alone ` +
      `(${lastLength} chars) is implausibly close to the naive concatenation of all ` +
      `${deltaTexts.length} chunks (${concatenatedLength} chars). Each delta must carry ` +
      `only the NEW text — see LlmEngineHost.kt's runGeneration comment and task-4 report risk #11.`,
  ).toBeLessThan(Math.max(1, concatenatedLength) * 0.6);
}

/**
 * Task-4 report risk #12: `Conversation.sendMessageAsync`'s `callbackFlow`
 * publishes with `trySend` into a default 64-element buffer and silently
 * drops what doesn't fit — no exception, just missing text. A prompt with a
 * deterministic, checkable long-form answer (counting) makes a dropped or
 * reordered chunk detectable: every number from 1..upTo must appear, in
 * increasing position order, in the concatenated reply.
 */
function assertCountingSequencePresent(text: string, upTo: number): void {
  let lastIndex = -1;
  for (let n = 1; n <= upTo; n++) {
    const match = new RegExp(`(?<![0-9])${n}(?![0-9])`).exec(text);
    expect(
      match,
      `expected to find the number ${n} in the model's counting reply (possible dropped ` +
        `text_delta chunk — task-4 report risk #12). Full reply:\n${text}`,
    ).not.toBeNull();
    const idx = match!.index;
    expect(
      idx,
      `number ${n} appeared before number ${n - 1} in the reply — possible dropped, duplicated, ` +
        `or reordered text_delta chunk (task-4 report risks #11/#12). Full reply:\n${text}`,
    ).toBeGreaterThan(lastIndex);
    lastIndex = idx;
  }
}

function concatenatedText(events: LlmEventLike[]): string {
  return events
    .filter((e) => e.type === "text_delta")
    .map((e) => e.text as string)
    .join("");
}

function terminalEvent(events: LlmEventLike[]): LlmEventLike | undefined {
  return events.find((e) => e.type === "done" || e.type === "error");
}

// ---------------------------------------------------------------------------
// adb-level helpers specific to this spec (CPU-quiescence probe for the
// cancel test — see task-4 report risk #14's "Quiescence" bullet).
// ---------------------------------------------------------------------------

async function getAppPid(): Promise<string | null> {
  try {
    const { stdout } = await execFileAsync(adbBin(), ["shell", "pidof", APP_PACKAGE]);
    const pid = stdout.trim().split(/\s+/)[0];
    return pid || null;
  } catch {
    return null;
  }
}

/** Sum of utime+stime (jiffies) from /proc/<pid>/stat, or null if unreadable.
 * Best-effort/secondary signal only — see the cancel test's comment on why
 * this is not one of the hard-gating assertions. */
async function readCpuJiffies(pid: string): Promise<number | null> {
  try {
    const { stdout } = await execFileAsync(adbBin(), ["shell", "cat", `/proc/${pid}/stat`]);
    const fields = stdout.trim().split(/\s+/);
    const utime = Number(fields[13]);
    const stime = Number(fields[14]);
    if (Number.isNaN(utime) || Number.isNaN(stime)) return null;
    return utime + stime;
  } catch {
    return null;
  }
}

// ---------------------------------------------------------------------------
// Page-context scripts. Each returns a JSON-serialized result so a whole
// flow is one CDP round trip, matching file-downloader.spec.ts's pattern.
// ---------------------------------------------------------------------------

function importAndCollect(guestJsUrl: string): string {
  // Shared prologue: import the guest-js module and set up an event
  // collector. Interpolated at the top of every script below.
  return `const mod = await import(${JSON.stringify(guestJsUrl)});`;
}

function makeLoadModelScript(opts: { guestJsUrl: string; modelPath: string }): string {
  return `
(async () => {
  ${importAndCollect(opts.guestJsUrl)}
  const result = await mod.loadModel({ modelPath: ${JSON.stringify(opts.modelPath)}, backend: "cpu" });
  return JSON.stringify({ result });
})()
`.trim();
}

/** Runs one generate() call to completion (done/error), polling since
 * generate() itself resolves as soon as the stream is registered, not when
 * it finishes (see LocalLlmPlugin.kt's `generate` KDoc). */
function makeGenerateToCompletionScript(opts: {
  guestJsUrl: string;
  requestId: string;
  text: string;
  systemPrompt?: string;
  tools?: { name: string; description: string; parametersJsonSchema: string }[];
  deadlineMs: number;
}): string {
  const request = {
    requestId: opts.requestId,
    messages: [{ role: "user", text: opts.text }],
    ...(opts.systemPrompt ? { systemPrompt: opts.systemPrompt } : {}),
    ...(opts.tools ? { tools: opts.tools } : {}),
  };
  return `
(async () => {
  ${importAndCollect(opts.guestJsUrl)}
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
 * Tool-call round trip: nudges the model to call `get_time`, and — only if
 * it actually does — sends the required toolResult follow-up (exercising the
 * prefix-delta append fast path per task-4's "Prefix-delta implementation
 * notes"). Never fakes a tool_call: if the model doesn't produce one, the
 * script reports that plainly and the Node-side test treats it as a
 * documented, non-fatal model-compliance gap (task-4 report risk #6), not a
 * plumbing failure.
 */
function makeToolCallRoundTripScript(opts: {
  guestJsUrl: string;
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
  const firstRequest = {
    requestId: opts.requestId1,
    messages: firstMessages,
    systemPrompt:
      "You are an assistant that MUST use the provided tools when the user asks you to. " +
      "When asked to call a tool, call it immediately using the tool-call mechanism — do not " +
      "describe the call in plain text.",
    tools,
  };
  return `
(async () => {
  ${importAndCollect(opts.guestJsUrl)}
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
      { requestId: ${JSON.stringify(opts.requestId2)}, messages: followUpMessages },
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
 * Phase 1 of the cancel test. Stores state on `window` so a LATER, separate
 * CDP evaluate call (phase 2, after Node has done its own settle-window
 * waiting + CPU sampling) can read the same live objects — the two phases
 * must be separate round trips so Node can interleave adb-based CPU
 * sampling with the in-page settle window (see the "cancel" test below).
 */
function makeCancelPhase1Script(opts: {
  guestJsUrl: string;
  requestId: string;
  prompt: string;
  minDeltasBeforeCancel: number;
  firstDeltasTimeoutMs: number;
}): string {
  return `
(async () => {
  ${importAndCollect(opts.guestJsUrl)}
  const events = [];
  window.__localLlmCancelTest = { events };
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

  return JSON.stringify({ deltaCountAtCancel, reachedMinDeltas, cancelResolveMs, eventsAtCancel: events.slice() });
})()
`.trim();
}

/**
 * Phase 2 of the cancel test, run after Node's own settle-window wait (with
 * CPU sampling interleaved). Reads back the (still-live, same-page) event
 * array from phase 1, then runs the round-4 guard probe (a fresh generation
 * plus a REPEATED, now-stale cancelGeneration on the finished/cancelled
 * request) and the cancel-then-unload-then-reload sequence.
 */
function makeCancelPhase2Script(opts: {
  guestJsUrl: string;
  staleRequestId: string;
  freshRequestId: string;
  modelPath: string;
  freshDeadlineMs: number;
}): string {
  return `
(async () => {
  ${importAndCollect(opts.guestJsUrl)}
  const state = window.__localLlmCancelTest;
  const eventsAfterSettle = state.events.slice();

  // Round-4 guard probe: a fresh generation started right after the
  // cancelled one, plus a REPEATED cancelGeneration on the now-stale
  // requestId fired WHILE the fresh one streams. Must be a no-op for it
  // (task-4 report fix round 4, "FINDING 1").
  const freshEvents = [];
  await mod.generate(
    { requestId: ${JSON.stringify(opts.freshRequestId)}, messages: [{ role: "user", text: "Reply with exactly: pidroid" }] },
    (e) => freshEvents.push(e),
  );
  await mod.cancelGeneration(${JSON.stringify(opts.staleRequestId)});
  const isTerminal = (e) => e && (e.type === "done" || e.type === "error");
  const freshDeadline = Date.now() + ${opts.freshDeadlineMs};
  while (!freshEvents.some(isTerminal) && Date.now() < freshDeadline) {
    await new Promise((r) => setTimeout(r, 200));
  }

  // Cancel-then-unload-then-reload: task-4 report risk #13.
  const unloadStart = Date.now();
  await mod.unloadModel();
  const unloadMs = Date.now() - unloadStart;
  const loadResult = await mod.loadModel({ modelPath: ${JSON.stringify(opts.modelPath)}, backend: "cpu" });
  const statusAfterReload = await mod.status();

  return JSON.stringify({
    eventsAfterSettle,
    freshEvents,
    freshTimedOut: !freshEvents.some(isTerminal),
    unloadMs,
    loadResult,
    statusAfterReload,
  });
})()
`.trim();
}

/** A quick, isolated status() probe used to check it stays responsive and
 * lock-free even while a generation is in flight (task-4 report: "worth
 * asserting that status() stays responsive during a generation"). */
function makeStatusProbeScript(guestJsUrl: string): string {
  return `
(async () => {
  ${importAndCollect(guestJsUrl)}
  const start = Date.now();
  const result = await mod.status();
  return JSON.stringify({ result, elapsedMs: Date.now() - start });
})()
`.trim();
}

// ---------------------------------------------------------------------------
// Suite
// ---------------------------------------------------------------------------

let cdpPort = 0;
let devicePath = "";

describe("local-llm plugin (LiteRT-LM on-device engine)", () => {
  beforeAll(async () => {
    const devices = await listDevices();
    if (devices.length === 0) {
      throw new Error("No emulator/device attached. Run `emulator -avd <name>` first.");
    }

    // Host-side cache (fast path if global-setup.ts already warmed it — see
    // that file's ensureLocalLlmModelCached()). Lets this throw: an
    // unprovisionable model should fail THIS spec clearly, not the whole
    // global setup.
    const model = await ensureLocalLlmModelCached();

    await forceStopApp();
    await clearAppData();
    await clearLogcat();

    // Push AFTER clearAppData — see this file's header comment and
    // pushModelToDevice's doc comment in global-setup.ts for why.
    devicePath = await pushModelToDevice(model.path, model.filename);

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
  }, 900_000); // generous: first-ever run may still be downloading/pushing a large model file

  afterAll(async () => {
    await forceStopApp();
  });

  it(
    "loadModel resolves with activeBackend \"cpu\" (no NPU/GPU on the x86_64 emulator — task-4 risk #4)",
    async () => {
      const raw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeLoadModelScript({ guestJsUrl: GUEST_JS_URL, modelPath: devicePath }),
      )) as string;
      const { result } = JSON.parse(raw) as { result: { activeBackend: string } };
      expect(result.activeBackend).toBe("cpu");
    },
    120_000,
  );

  it(
    "generate: incremental text_delta events, a done event, non-empty concatenated text, valid usage",
    async () => {
      const raw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeGenerateToCompletionScript({
          guestJsUrl: GUEST_JS_URL,
          requestId: "simple-1",
          text: "Reply with exactly: pidroid",
          deadlineMs: 150_000,
        }),
      )) as string;
      const { events, timedOut } = JSON.parse(raw) as { events: LlmEventLike[]; timedOut: boolean };

      expect(timedOut, `generate did not reach a terminal event; events=${JSON.stringify(events)}`).toBe(false);
      for (const e of events) assertEventShape(e);

      const terminal = terminalEvent(events);
      expect(terminal?.type, `expected "done", got ${JSON.stringify(terminal)}`).toBe("done");

      const deltaTexts = events.filter((e) => e.type === "text_delta").map((e) => e.text as string);
      expect(deltaTexts.length, "expected at least one text_delta event").toBeGreaterThan(0);
      assertDeltasLookIncremental(deltaTexts);

      const text = concatenatedText(events);
      expect(text.length, `concatenated text must be non-empty; events=${JSON.stringify(events)}`).toBeGreaterThan(0);

      // usage is best-effort (task-4 risk #10 — Conversation.getTokenCount()
      // may throw and emitUsage() swallows that), so only assert shape/sign
      // when one arrives, never require it.
      const usage = events.find((e) => e.type === "usage");
      if (usage) {
        expect(usage.promptTokens as number).toBeGreaterThanOrEqual(0);
        expect(usage.completionTokens as number).toBeGreaterThanOrEqual(0);
      }
    },
    180_000,
  );

  it(
    "tools: declaring a tool set does not break generation (plumbing, task-4 risks #7/#8); " +
      "tool-call round-trip when the 0.6B model complies (task-4 risk #6, not asserted as required)",
    async () => {
      // (a) Deterministic plumbing check: tools declared, but the prompt
      // doesn't ask for one. This exercises Jackson deserialization of the
      // nested List<LlmToolDeclArg> and LiteRT-LM's tool(openApiTool) parse
      // inside createConversation, independent of whether the model ever
      // calls anything.
      const plumbingRaw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeGenerateToCompletionScript({
          guestJsUrl: GUEST_JS_URL,
          requestId: "tools-plumbing-1",
          text: "Reply with exactly: pidroid",
          tools: [
            {
              name: "get_time",
              description: "Get current time",
              parametersJsonSchema: '{"type":"object","properties":{}}',
            },
          ],
          deadlineMs: 150_000,
        }),
      )) as string;
      const plumbing = JSON.parse(plumbingRaw) as { events: LlmEventLike[]; timedOut: boolean };
      expect(
        plumbing.timedOut,
        `generate with tools declared did not reach a terminal event; events=${JSON.stringify(plumbing.events)}`,
      ).toBe(false);
      for (const e of plumbing.events) assertEventShape(e);
      const plumbingTerminal = terminalEvent(plumbing.events);
      expect(
        plumbingTerminal?.type,
        `declaring a tool set must not itself fail generation (task-4 risks #7/#8); got ` +
          `${JSON.stringify(plumbingTerminal)}`,
      ).toBe("done");

      // (b) Best-effort round trip. Nudges the model to call get_time; only
      // if it actually does do we validate the tool_call shape and drive
      // the toolResult follow-up (the prefix-delta fast path). Never fakes
      // a tool_call — see this file's header comment.
      const roundTripRaw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeToolCallRoundTripScript({
          guestJsUrl: GUEST_JS_URL,
          requestId1: "tools-roundtrip-1",
          requestId2: "tools-roundtrip-2",
          deadlineMs: 150_000,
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
        const followUpTerminal = terminalEvent(roundTrip.secondEvents!);
        expect(followUpTerminal?.type).toBe("done");
        expect(
          roundTrip.secondEvents!.some((e) => e.type === "text_delta"),
          "toolResult follow-up (prefix-delta fast path) should produce at least one text_delta",
        ).toBe(true);
      } else {
        // Documented, non-fatal model-compliance gap (task-4 report risk
        // #6) — NOT a plumbing failure, which check (a) above already rules
        // out. Do not fake the event; just record that this run's model did
        // not call the tool for this prompt.
        console.warn(
          "[local-llm.spec.ts] the 0.6B model did not emit a tool_call for the nudged prompt. " +
            "This is a documented, tolerated model-compliance gap (task-4 report risk #6), not a " +
            "plumbing failure — see the deterministic check earlier in this test.",
        );
        const firstTerminal = terminalEvent(roundTrip.firstEvents);
        expect(
          firstTerminal,
          `even without a tool call, the stream must still terminate cleanly; events=` +
            `${JSON.stringify(roundTrip.firstEvents)}`,
        ).toBeDefined();
      }
    },
    360_000,
  );

  it(
    "long deterministic generation: no dropped, duplicated, or reordered text_delta chunks " +
      "(task-4 risks #11/#12)",
    async () => {
      const upTo = 40;
      const raw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeGenerateToCompletionScript({
          guestJsUrl: GUEST_JS_URL,
          requestId: "counting-1",
          text: `Count from 1 to ${upTo}. Write each number on its own line, digits only, nothing else.`,
          systemPrompt: "You are a terse assistant that follows formatting instructions exactly.",
          // Generous: an emulated CPU decode of dozens of tokens can be slow.
          deadlineMs: 600_000,
        }),
      )) as string;
      const { events, timedOut } = JSON.parse(raw) as { events: LlmEventLike[]; timedOut: boolean };

      expect(
        timedOut,
        `counting generation did not complete in time (tune the deadline/prompt if this model is ` +
          `too slow or too verbose on the target hardware); events=${JSON.stringify(events).slice(0, 2000)}`,
      ).toBe(false);
      for (const e of events) assertEventShape(e);
      expect(terminalEvent(events)?.type).toBe("done");

      const deltaTexts = events.filter((e) => e.type === "text_delta").map((e) => e.text as string);
      assertDeltasLookIncremental(deltaTexts);

      const text = concatenatedText(events);
      assertCountingSequencePresent(text, upTo);
    },
    600_000,
  );

  it(
    "cancelGeneration actually stops the decode (task-4 risk #14); no ANR on cancel-then-unload " +
      "(risk #13); a stale cancel on a finished request is a no-op for a later one (fix-round-4 guard)",
    async () => {
      const staleRequestId = "cancel-long-1";
      const freshRequestId = "cancel-after-1";

      await clearLogcat();

      // Phase 1 (in-page): start a long generation, wait for a handful of
      // deltas, then cancel it.
      const phase1Raw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeCancelPhase1Script({
          guestJsUrl: GUEST_JS_URL,
          requestId: staleRequestId,
          // A long, open-ended count all but guarantees the generation is
          // still running when we cancel it after only a handful of deltas.
          prompt: "Count from 1 to 300. Write each number on its own line, digits only, nothing else.",
          minDeltasBeforeCancel: 3,
          firstDeltasTimeoutMs: 120_000,
        }),
      )) as string;
      const phase1 = JSON.parse(phase1Raw) as {
        deltaCountAtCancel: number;
        reachedMinDeltas: boolean;
        cancelResolveMs: number;
        eventsAtCancel: LlmEventLike[];
      };

      expect(
        phase1.reachedMinDeltas,
        `did not observe enough text_delta events before the cancel-timeout budget elapsed ` +
          `(got ${phase1.deltaCountAtCancel}); the model may be unusually slow to start decoding — ` +
          `tune firstDeltasTimeoutMs if this is a slow-but-healthy run`,
      ).toBe(true);

      // Risk #13: cancelGeneration is documented fire-and-forget and must
      // resolve promptly (it only captures + submits; the actual native
      // cancel runs on a separate executor — see LocalLlmPlugin.kt's
      // cancelGeneration KDoc). A regression to synchronous monitor-waiting
      // on the UI thread would show up here as a multi-second resolve.
      expect(
        phase1.cancelResolveMs,
        "cancelGeneration() must resolve promptly (it only captures+submits the native cancel; " +
          "see task-4 report risk #13) — a slow resolve suggests a regression to synchronous " +
          "monitor-waiting on the UI/main thread",
      ).toBeLessThan(2_000);

      // Node-side settle window, interleaved with a best-effort CPU-jiffies
      // sample (secondary signal only — /proc/<pid>/stat and its field
      // layout aren't guaranteed portable across every emulator image/API
      // level, unlike the primary signals below which are pure
      // application-level facts).
      const pid = await getAppPid();
      const jiffiesBeforeSettle = pid ? await readCpuJiffies(pid) : null;
      const settleMs = 3_000;
      await new Promise((r) => setTimeout(r, settleMs));
      const jiffiesAfterSettle = pid ? await readCpuJiffies(pid) : null;

      // Phase 2 (in-page): read back the same event array, run the
      // round-4 guard probe (fresh generation + a repeated stale cancel
      // fired mid-stream), then cancel-then-unload-then-reload.
      const phase2Raw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeCancelPhase2Script({
          guestJsUrl: GUEST_JS_URL,
          staleRequestId,
          freshRequestId,
          modelPath: devicePath,
          freshDeadlineMs: 150_000,
        }),
      )) as string;
      const phase2 = JSON.parse(phase2Raw) as {
        eventsAfterSettle: LlmEventLike[];
        freshEvents: LlmEventLike[];
        freshTimedOut: boolean;
        unloadMs: number;
        loadResult: { activeBackend: string };
        statusAfterReload: { loaded: boolean; activeBackend?: string };
      };

      for (const e of phase2.eventsAfterSettle) assertEventShape(e);

      // --- Primary risk-#14 assertions ---

      // (1) No text_delta (or any event) after the terminal event.
      const terminalIdx = phase2.eventsAfterSettle.findIndex((e) => e.type === "done" || e.type === "error");
      expect(
        terminalIdx,
        `expected a terminal (done/error) event after cancelling; events=` +
          `${JSON.stringify(phase2.eventsAfterSettle)}`,
      ).toBeGreaterThanOrEqual(0);
      const terminal = phase2.eventsAfterSettle[terminalIdx];
      expect(
        terminal.type,
        `cancel's terminal event should be "error" per LocalLlmPlugin.kt's CancellationException ` +
          `arm (message "cancelled"); got ${JSON.stringify(terminal)}`,
      ).toBe("error");
      const eventsAfterTerminal = phase2.eventsAfterSettle.slice(terminalIdx + 1);
      expect(
        eventsAfterTerminal,
        `no event (especially no text_delta) may arrive after the terminal event — a non-empty ` +
          `list here means the native decode kept running past cancellation (task-4 risk #14 / the ` +
          `round-2/round-3 regression this spec exists to catch)`,
      ).toEqual([]);

      // (2) Delta flow ceases promptly: count at cancel-request time vs.
      // after the settle window must not have grown.
      const deltaCountAfterSettle = phase2.eventsAfterSettle.filter((e) => e.type === "text_delta").length;
      expect(
        deltaCountAfterSettle,
        `text_delta count grew from ${phase1.deltaCountAtCancel} to ${deltaCountAfterSettle} during the ` +
          `${settleMs}ms settle window after cancelGeneration() — the decode did not stop`,
      ).toBe(phase1.deltaCountAtCancel);

      // (3) Quiescence — secondary/soft signal (see comment above).
      if (jiffiesBeforeSettle !== null && jiffiesAfterSettle !== null) {
        const jiffiesDelta = jiffiesAfterSettle - jiffiesBeforeSettle;
        if (jiffiesDelta > 50) {
          console.warn(
            `[local-llm.spec.ts] app process burned ~${jiffiesDelta} jiffies during the post-cancel ` +
              `settle window — informational only (proc/stat sampling is not a hard gate here), but ` +
              `worth checking manually if this test is otherwise green; see task-4 risk #14's ` +
              `"Quiescence" bullet.`,
          );
        }
      }

      // (4) Cancel then immediately reuse: a fresh generation right after
      // must still work coherently.
      expect(
        phase2.freshTimedOut,
        `fresh generation after cancel did not complete; events=${JSON.stringify(phase2.freshEvents)}`,
      ).toBe(false);
      for (const e of phase2.freshEvents) assertEventShape(e);
      expect(terminalEvent(phase2.freshEvents)?.type).toBe("done");
      expect(
        concatenatedText(phase2.freshEvents).length,
        "fresh generation after cancel must still produce non-empty text (no corruption from the " +
          "cancelled decode / freed handle)",
      ).toBeGreaterThan(0);

      // --- Fix-round-4 guard probe ---
      // The repeated, now-stale cancelGeneration(staleRequestId) fired
      // during the fresh generation above must NOT have killed it — this
      // is the direct probe for the strict-equality requestId guard added
      // in fix round 4 (task-4 report, "FINDING 1"). If the guard
      // regresses, freshEvents would show a premature "error" terminal
      // instead of "done" with real content — both checked above already.

      // --- Risk-#13 assertions: no ANR, promptness, usable end state ---
      expect(
        phase2.unloadMs,
        "unloadModel() after a cancel should not hang for an unreasonable time (task-4 risk #13); " +
          "it may legitimately wait for the cancel task to finish, but not for many seconds",
      ).toBeLessThan(15_000);

      expect(phase2.loadResult.activeBackend).toBe("cpu");
      expect(
        phase2.statusAfterReload.loaded,
        "the sequence must end in a usable state: reloading after cancel-then-unload must succeed",
      ).toBe(true);

      const logcat = await dumpLogcat();
      expect(
        logcat.includes(`ANR in ${APP_PACKAGE}`),
        "cancel-then-unload must never produce an ANR (task-4 risk #13) — see logcat above",
      ).toBe(false);
    },
    600_000,
  );

  it(
    "status() stays responsive during a generation (cheapest canary for lock creep — task-4 report)",
    async () => {
      // Kick off a generation but don't await its stream; probe status()
      // shortly after while it's presumably still running.
      await evaluateInTarget(
        cdpPort,
        "page",
        `
(async () => {
  ${importAndCollect(GUEST_JS_URL)}
  window.__localLlmStatusProbeEvents = [];
  // Deliberately not awaited to completion — fire and let it run in the
  // background page context while the next evaluate() probes status().
  mod.generate(
    { requestId: "status-probe-1", messages: [{ role: "user", text: "Count from 1 to 200, one per line." }] },
    (e) => window.__localLlmStatusProbeEvents.push(e),
  );
  return JSON.stringify({ started: true });
})()
`.trim(),
      );

      // Give the generation a moment to actually start decoding.
      await new Promise((r) => setTimeout(r, 1_000));

      const raw = (await evaluateInTarget(cdpPort, "page", makeStatusProbeScript(GUEST_JS_URL))) as string;
      const { result, elapsedMs } = JSON.parse(raw) as {
        result: { loaded: boolean; activeBackend?: string };
        elapsedMs: number;
      };

      expect(result.loaded).toBe(true);
      expect(
        elapsedMs,
        "status() must stay responsive (lock-free by design) even while a generation is in flight",
      ).toBeLessThan(2_000);

      // Clean up: cancel the background generation so it doesn't bleed into
      // the next test (afterAll force-stops the app regardless, but this
      // keeps logcat/behaviour easier to reason about if more tests are
      // added after this one).
      await evaluateInTarget(
        cdpPort,
        "page",
        `
(async () => {
  ${importAndCollect(GUEST_JS_URL)}
  await mod.cancelGeneration("status-probe-1");
  return JSON.stringify({});
})()
`.trim(),
      );
    },
    60_000,
  );
});
