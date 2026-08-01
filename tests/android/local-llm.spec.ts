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
// check.
//
// MODEL CHOICE (fix round 1, plan-owner decision): the default test model is
// the smallest real litert-community SmolLM-class instruct conversion
// (~135M params, ~100-140 MB — see MODEL_REPO in global-setup.ts), chosen
// over the originally-planned Qwen3-0.6B to keep the CI download size down.
// Qwen3-0.6B remains the documented ESCALATION PATH — set
// PIDROID_LOCAL_LLM_MODEL_REPO=litert-community/Qwen3-0.6B (and, if needed,
// PIDROID_LOCAL_LLM_MODEL_FILENAME) before running this suite if SmolLM
// proves too unreliable for whatever you're investigating (most likely:
// tool-calling coverage — see the TOOL-CALLING/CAPABILITY note below). The
// exact SmolLM repo id is an educated guess, not independently verified —
// see the MODEL CHOICE comment in global-setup.ts and task-5-report.md for
// both candidate ids and why.
//
// Cached at $HOME/.cache/pidroid-test-models by global-setup.ts's
// ensureLocalLlmModelCached() (see that file for why the exact filename and
// sha256 could not be hardcoded as source constants from this implementation
// sandbox — huggingface.co is unreachable from here — and how the pinning
// degrades gracefully to trust-on-first-download instead).
//
// PROVISIONING TIMING: the model is downloaded onto the device from THIS
// spec's own beforeAll, after clearAppData() and after the app is running —
// not from global-setup.ts. `pm clear` wipes the app's external
// app-specific directory (/storage/emulated/0/Android/data/<pkg>/...) the
// same way it wipes app_data_dir, so provisioning done once in global setup
// would be silently undone before any test ran; the download also needs the
// app's own Tauri IPC, which only exists once it's started. See
// modelFixtureUrl()'s doc comment in global-setup.ts for why this is a real
// download through tauri-plugin-file-downloader rather than an adb push.
//
// TIMEOUTS: generous throughout, but reduced from this spec's first draft
// (which was sized for Qwen3-0.6B) now that the default is the much smaller
// SmolLM-135M-Instruct — a smaller download/push and a materially faster CPU
// decode. `Engine.initialize()` is documented at up to ~10 s; the emulator's
// x86_64 CPU backend is the only one that can come up (no NPU/GPU in
// emulation — see task-4 report risk #4). These numbers are still untested
// estimates, not measured — tune the `it(...)` timeout arguments below if a
// real run needs more headroom, and if you escalate to Qwen3-0.6B via the
// env overrides above, budget MORE time everywhere (especially the
// `beforeAll` push and the long-generation tests) than what's set here.
// Timeouts are independent of vitest.android.config.ts's global 180_000
// default.
//
// CAPABILITY vs PLUMBING (fix round 1, plan-owner decision): a ~135M
// instruct model may not reliably follow multi-step formatting instructions
// ("count 1..40") or ever emit a tool call, more so than the originally
// planned 0.6B model. Every assertion in this file is therefore labelled as
// one of:
//   - PLUMBING: must hold on ANY configured model (SmolLM default or Qwen
//     escalation) — event wire shapes, no-events-after-terminal, the
//     stale-cancel no-op guard, the incremental-vs-cumulative chunk
//     heuristic, a generation reaching a terminal event at all. A failure
//     here is a real regression regardless of which model is configured.
//   - CAPABILITY-DEPENDENT: depends on the configured model's instruction-
//     following or tool-use skill (counting compliance, tool-call
//     emission). A failure here is evidence about the CURRENT MODEL, not
//     necessarily the plugin — see each such assertion's own comment for
//     what a failure specifically means on SmolLM vs. on the Qwen
//     escalation, and never fails the suite silently: every capability gap
//     is logged loudly (console.error/console.warn) even when tolerated.
// No event is ever synthesized or faked to make a capability-dependent
// check pass.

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
import { bundleGuestModule, GUEST_MODULE_GLOBAL } from "./helpers/guest-module";
import { ensureLocalLlmModelCached, modelFixtureUrl, modelRelativePath } from "./global-setup";
import { LOCAL_MODEL_CATALOG } from "../../src/local-llm/catalog";
import { STOP_MARKERS } from "../../src/agent/local-llm/response-text-scanner";
import { selectArtifact, type DeviceSoc } from "../../src/local-llm/select-variant";

const execFileAsync = promisify(execFile);

const GUEST_JS_PATH = resolve(
  process.cwd(),
  "src-tauri/plugins/tauri-plugin-local-llm/guest-js/index.ts",
);

// The APP-SIDE request mapper. Bundled and injected alongside the plugin's
// guest-js so the "real request shape" tests below can build their request the
// way production does — `toLocalLlmRequest` is the SOLE producer of the wire
// `LocalLlmRequest` (src/extensions-default/local-model-provider.ts calls
// nothing else), so a field it emits that the Kotlin host silently drops is
// invisible everywhere except here.
const REQUEST_MAPPING_PATH = resolve(
  process.cwd(),
  "src/agent/local-llm/request-mapping.ts",
);
const REQUEST_MAPPING_GLOBAL = "window.__pidroidRequestMapping";

// tauri-plugin-file-downloader's guest-js, injected alongside the local-llm
// plugin's own guest-js (a third bundle in the same page, on its own global —
// see bundleGuestModule's globalName param) so beforeAll can provision the
// model via a REAL download instead of an adb push. See modelFixtureUrl's doc
// comment in global-setup.ts for why: adb push (and its run-as-cp fallback)
// into the app's own Android/data/<pkg>/ directory turned out to be
// unreliable on the nightly CI emulator, while this is the exact mechanism
// file-downloader.spec.ts already exercises successfully every night.
const DOWNLOADER_GUEST_JS_PATH = resolve(
  process.cwd(),
  "src-tauri/plugins/tauri-plugin-file-downloader/guest-js/index.ts",
);
const DOWNLOADER_MODULE_GLOBAL = "window.__pidroidDownloaderModule";

// The APP-SIDE response scanner. Bundled alongside the mapper above so the
// append-fast-path regression test below can reproduce, faithfully, what
// production actually replays back to the engine on the NEXT turn: this test
// harness calls the plugin's guest-js directly (bypassing event-adapter.ts),
// so without running turn 1's raw text_delta stream through the real scanner,
// a synthetic turn 2 built from the raw wire text would still contain any
// inline <think> block the model produced — silently failing to exercise the
// bug this test exists to catch (LiteRtLmEngineHost.kt's
// `IngestedEntry.EngineTurn.rawText` check / `isAppendPrefixMismatch`
// backstop, both driven by exactly this text/thinking split).
const RESPONSE_SCANNER_PATH = resolve(
  process.cwd(),
  "src/agent/local-llm/response-text-scanner.ts",
);
const RESPONSE_SCANNER_GLOBAL = "window.__pidroidResponseScanner";

// The guest-js module, esbuild-bundled into an injectable IIFE and evaluated
// once in beforeAll. Page scripts reference window.__pidroidGuestModule
// (GUEST_MODULE_GLOBAL) instead of `import()`-ing it — see helpers/guest-module.ts.
let guestBundle = "";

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
    case "thinking_delta":
      // Native thought-channel thinking, only emitted by a jinja-preserving
      // artifact (see LiteRtLmEngineHost.kt's THOUGHT_CHANNEL and
      // docs/architecture/local-llm.md). Stripped-template artifacts (the
      // default SmolLM/community Qwen) never produce it — this arm exists so
      // the shape check does not throw "unknown LlmEvent type" if the suite is
      // pointed at a jinja artifact via PIDROID_LOCAL_LLM_MODEL_REPO.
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
 *
 * CAVEAT — the 0.6 threshold below is a HEURISTIC, not an empirically
 * validated constant: it has never been run against a real LiteRT-LM
 * stream. A legitimately incremental stream that happens to end with one
 * unusually large trailing flush (e.g. the engine batches its last few
 * tokens, or emits a long final sentence as one chunk) could trip a false
 * positive here.
 *
 * IF THIS FAILS ON THE FIRST REAL DEVICE RUN: do not assume a regression —
 * TUNE THE THRESHOLD FIRST. The failure message prints the full
 * chunk-length sequence; inspect it:
 *   - Cumulative (real bug): lengths grow roughly monotonically across the
 *     WHOLE sequence (e.g. `[1, 2, 3, 4, ..., N]`) — each chunk contains
 *     everything the previous one did, plus a little more.
 *   - Incremental with a large trailing flush (false positive): lengths are
 *     small and roughly flat/noisy for most of the sequence, with only the
 *     last one or two entries standing out as unusually large (e.g.
 *     `[3, 2, 4, 3, 2, 3, 41]`).
 * If the printed sequence looks like the second case, raise the 0.6
 * multiplier (and/or compare the last chunk against the sum of the OTHER
 * chunks instead of the grand total) rather than treating the red as a
 * real regression. See the same triage note in task-5-report.md's
 * EMULATOR RUN INSTRUCTIONS pass-criteria section.
 *
 * LIKELIEST FALSE-POSITIVE SITE (fix round 2, re-reviewer observation): the
 * "generate: incremental text_delta events..." test's short, closed-ended
 * prompt ("Reply with exactly: pidroid") is the call in this file MOST
 * likely to produce very few chunks whose last one is a large fraction of
 * the total — e.g. two chunks of similar size trip a false positive far more
 * easily than the long, multi-chunk streams in the long-generation stress
 * test. If that specific test is the one that goes red on this check,
 * treat it as the tuning candidate before anything else.
 */
function assertDeltasLookIncremental(deltaTexts: string[]): void {
  if (deltaTexts.length < 2) return; // nothing to compare a single chunk against
  const lengths = deltaTexts.map((t) => t.length);
  const concatenatedLength = lengths.reduce((a, b) => a + b, 0);
  const lastLength = lengths[lengths.length - 1];
  expect(
    lastLength,
    `text_delta chunks look CUMULATIVE, not incremental: the last chunk alone ` +
      `(${lastLength} chars) is implausibly close to the naive concatenation of all ` +
      `${deltaTexts.length} chunks (${concatenatedLength} chars). Each delta must carry ` +
      `only the NEW text — see LiteRtLmEngineHost.kt's runGeneration comment and task-4 report risk #11. ` +
      `TUNE THE THRESHOLD FIRST if this looks like a false positive (see this function's doc ` +
      `comment) — do not assume a regression. Chunk-length sequence (in emission order): ` +
      `[${lengths.join(", ")}]`,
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
      `number ${n} appeared before number ${n - 1} in the reply — possible dropped or reordered ` +
        `text_delta chunk (task-4 report risks #11/#12). This check finds each number's FIRST ` +
        `occurrence in position order; it does not, by itself, detect a duplicated chunk whose ` +
        `repeated text doesn't disturb that order. Full reply:\n${text}`,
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

function importAndCollect(): string {
  // Shared prologue: bind the guest-js module that beforeAll injected into the
  // page as window.__pidroidGuestModule (see helpers/guest-module.ts for why
  // it's inlined rather than `import()`-ed). Interpolated at the top of every
  // script below.
  return `const mod = ${GUEST_MODULE_GLOBAL};`;
}

/**
 * Downloads the model via the REAL tauri-plugin-file-downloader plugin (see
 * DOWNLOADER_MODULE_GLOBAL's doc comment for why) and returns its on-device
 * absolutePath plus an on-device sha256, so beforeAll can verify it against
 * the host-side hash from ensureLocalLlmModelCached — belt-and-suspenders in
 * place of the old run-as-stat check, using the plugin's own `sha256` command
 * (the same one file-downloader.spec.ts already trusts) rather than an
 * ad hoc adb one.
 */
function makeDownloadModelScript(opts: { url: string; relativePath: string; timeoutMs: number }): string {
  return `
(async () => {
  const mod = ${DOWNLOADER_MODULE_GLOBAL};
  const events = [];
  const start = await mod.startDownload(
    { url: ${JSON.stringify(opts.url)}, relativePath: ${JSON.stringify(opts.relativePath)} },
    (e) => events.push(e),
  );
  const isTerminal = (e) => e && (e.status === "complete" || e.status === "failed");
  const deadline = Date.now() + ${opts.timeoutMs};
  let finalEvent = events.find(isTerminal);
  while (!finalEvent && Date.now() < deadline) {
    await new Promise((r) => setTimeout(r, 200));
    finalEvent = events.find(isTerminal);
  }
  if (!finalEvent) {
    throw new Error(
      "model download did not reach a terminal status within ${opts.timeoutMs}ms. events=" + JSON.stringify(events),
    );
  }
  if (finalEvent.status !== "complete") {
    throw new Error("model download failed: " + JSON.stringify(finalEvent));
  }
  const hashResult = await mod.sha256(finalEvent.absolutePath);
  return JSON.stringify({ absolutePath: finalEvent.absolutePath, sha256: hashResult.hex });
})()
`.trim();
}

function makeLoadModelScript(opts: { modelPath: string }): string {
  return `
(async () => {
  ${importAndCollect()}
  const result = await mod.loadModel({ modelPath: ${JSON.stringify(opts.modelPath)}, backend: "cpu", runtime: "litert-lm" });
  return JSON.stringify({ result });
})()
`.trim();
}

/** Runs one generate() call to completion (done/error), polling since
 * generate() itself resolves as soon as the stream is registered, not when
 * it finishes (see LocalLlmPlugin.kt's `generate` KDoc). */
function makeGenerateToCompletionScript(opts: {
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
 * Like makeGenerateToCompletionScript, but bounds the call's total
 * wall-clock cost even if the model NEVER reaches a natural terminal event
 * on its own — which is a real risk for the open-ended/long-form prompts
 * this is used for (fix round 2, design-risk fix): `maxTokens` is
 * documented-ignored by the plugin (`LiteRtLmEngineHost.kt` / the plugin
 * README's "Deliberate gaps"), and `EngineConfig.maxNumTokens` caps the
 * whole KV-cache size, not per-request output length — so a small,
 * non-tool-tuned model asked for a "long, detailed story" or to "count to
 * N" can in principle ramble past any prompt-side ask without ever emitting
 * EOS. Hard-gating "reached done within deadlineMs" would therefore make a
 * CAPABILITY fact (this model didn't stop) look like a PLUMBING failure,
 * and would leave the call's true worst-case wall-clock time unbounded
 * except by vitest's own generic (undiagnostic) test timeout.
 *
 * Behaviour: waits up to `deadlineMs` for a natural terminal (done/error)
 * event, same as the plain version. If the deadline expires without one,
 * falls back to `cancelGeneration()` and waits a further, SHORT, bounded
 * `postCancelSettleMs` for the cancel's own terminal event — then takes one
 * more brief quiet-window snapshot to check nothing arrives after it. This
 * doubles as extra task-4 risk-#14 coverage (cancel must still stop an
 * open-ended, still-running decode) and caps the call's total wall-clock
 * cost at roughly `deadlineMs + postCancelSettleMs + 2s`, independent of
 * model behaviour — which is what lets the OUTER `it(...)` timeout stay a
 * fixed, comfortably-bounded number instead of depending on whether this
 * particular model happens to emit EOS.
 *
 * The caller is expected to treat `reachedNaturalTerminal: false` as a
 * CAPABILITY-tier soft observation (log it, don't fail on it), while still
 * hard-asserting `terminalReachedAfterCancel` and an empty
 * `eventsAfterTerminal` in that branch — those two are genuine plumbing
 * facts (cancel must work) regardless of why the fallback was needed.
 */
function makeStreamWithForcedCancelFallbackScript(opts: {
  requestId: string;
  text: string;
  systemPrompt?: string;
  deadlineMs: number;
  postCancelSettleMs: number;
}): string {
  const request = {
    requestId: opts.requestId,
    messages: [{ role: "user", text: opts.text }],
    ...(opts.systemPrompt ? { systemPrompt: opts.systemPrompt } : {}),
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
  const reachedNaturalTerminal = events.some(isTerminal);

  let forcedCancel = false;
  let terminalReachedAfterCancel = null;
  let eventsAfterTerminal = [];
  if (!reachedNaturalTerminal) {
    forcedCancel = true;
    await mod.cancelGeneration(${JSON.stringify(opts.requestId)});
    const cancelDeadline = Date.now() + ${opts.postCancelSettleMs};
    while (!events.some(isTerminal) && Date.now() < cancelDeadline) {
      await new Promise((r) => setTimeout(r, 200));
    }
    terminalReachedAfterCancel = events.some(isTerminal);
    if (terminalReachedAfterCancel) {
      // Brief quiet window so a decode that ignored the cancel (the exact
      // risk-#14 regression this doubles as coverage for) has a chance to
      // leak an extra event before we snapshot "events after terminal".
      await new Promise((r) => setTimeout(r, 2000));
      const terminalIdx = events.findIndex(isTerminal);
      eventsAfterTerminal = events.slice(terminalIdx + 1);
    }
  }

  return JSON.stringify({
    events,
    reachedNaturalTerminal,
    forcedCancel,
    terminalReachedAfterCancel,
    eventsAfterTerminal,
  });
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
  requestId: string;
  prompt: string;
  minDeltasBeforeCancel: number;
  firstDeltasTimeoutMs: number;
}): string {
  return `
(async () => {
  ${importAndCollect()}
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
  staleRequestId: string;
  freshRequestId: string;
  modelPath: string;
  freshDeadlineMs: number;
}): string {
  return `
(async () => {
  ${importAndCollect()}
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
  const loadResult = await mod.loadModel({ modelPath: ${JSON.stringify(opts.modelPath)}, backend: "cpu", runtime: "litert-lm" });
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
// ---------------------------------------------------------------------------
// Script builders for the enable_thinking / constrained-decoding coverage.
// ---------------------------------------------------------------------------

/**
 * Builds the request through the APP'S OWN mapper, then generates with it.
 *
 * The point is the mapper, not the prompt: `toLocalLlmRequest` is production's
 * only producer of a `LocalLlmRequest`, so this is the only place a field it
 * emits can be checked against what the native host actually accepts. The
 * request is returned alongside the events so the caller can assert the fields
 * were present on the way OUT as well as tolerated on the way in — a mapper
 * that silently stopped emitting them would otherwise make this test pass for
 * the wrong reason.
 */
function makeMappedRequestScript(opts: {
  requestId: string;
  prompt: string;
  enableThinking: boolean;
  constrainedDecoding: "auto" | "on" | "off";
  deadlineMs: number;
}): string {
  return `
(async () => {
  ${importAndCollect()}
  const mapper = ${REQUEST_MAPPING_GLOBAL};
  const request = mapper.toLocalLlmRequest(
    { messages: [{ role: "user", content: ${JSON.stringify(opts.prompt)} }] },
    {
      requestId: ${JSON.stringify(opts.requestId)},
      enableThinking: ${opts.enableThinking},
      constrainedDecoding: ${JSON.stringify(opts.constrainedDecoding)},
    },
  );
  const events = [];
  await mod.generate(request, (e) => events.push(e));
  const isTerminal = (e) => e && (e.type === "done" || e.type === "error");
  const deadline = Date.now() + ${opts.deadlineMs};
  while (!events.some(isTerminal) && Date.now() < deadline) {
    await new Promise((r) => setTimeout(r, 200));
  }
  const text = events.filter((e) => e.type === "text_delta").map((e) => e.text).join("");
  return JSON.stringify({ request, events, text, timedOut: !events.some(isTerminal) });
})()
`.trim();
}

/**
 * Regression script for the native "does not start with the previous rendered
 * template string" field report — LiteRtLmEngineHost.kt's
 * `IngestedEntry.EngineTurn.rawText` + `hadChannelContent` checks, backstopped
 * by `isAppendPrefixMismatch`.
 *
 * Runs two turns through the app's own mapper: turn 1 rebuilds (no live
 * conversation yet); turn 2's history extends turn 1's, so `appendPlan` takes
 * the fast path — exactly the position where turn 1's reasoning (however the
 * loaded artifact packages it — see docs/architecture/local-llm.md's
 * "Thinking surfaces two ways") makes LiteRT-LM's own KV-cache content for
 * turn 1 diverge from what turn 2's history re-describes it as, regardless of
 * `enableThinking`'s value.
 *
 * Turn 1's raw text_delta stream is run through the REAL
 * `response-text-scanner.ts` (not a hand-rolled regex) to build turn 2's
 * assistant history entry — this test harness calls the plugin's guest-js
 * directly, bypassing `event-adapter.ts`, so without this step a synthetic
 * turn 2 built from the untouched wire text would still contain any inline
 * `<think>` block and never exercise the stripped-template half of this
 * divergence. Whatever the scanner puts on its "text" channel is exactly what
 * `request-mapping.ts`'s `mapAssistantMessage` would have received as
 * `AssistantMessage.content`'s `TextContent`, and thinking content the
 * scanner instead puts on its "thinking" channel — which a real session would
 * carry as a separate `ThinkingContent` block — is dropped, matching
 * `mapAssistantMessage`'s own "no marker" mapping decision for it. The
 * jinja-preserving half needs no equivalent handling here: that reasoning
 * arrives as `thinking_delta` events (from LiteRT-LM's separate "thought"
 * channel), which this script already never folds into turn 2's history,
 * since only `text_delta` events feed the scanner above.
 *
 * Which half a given run actually exercises depends on the configured model:
 * the default (SmolLM) and `litert-community/Qwen3-0.6B` are stripped-template
 * (exercises `rawText`); `gbpeck/Qwen3-0.6B-litertlm-jinja` — PiDroid's own
 * shipped Qwen3 0.6B catalog entry (`src/local-llm/catalog.ts`) — is
 * jinja-preserving (exercises `hadChannelContent`). Escalate via
 * `PIDROID_LOCAL_LLM_MODEL_REPO` to whichever half needs checking.
 */
function makeAppendAfterThinkingTurnScript(opts: {
  requestId1: string;
  requestId2: string;
  prompt1: string;
  prompt2: string;
  enableThinking: boolean;
  deadlineMs: number;
}): string {
  return `
(async () => {
  ${importAndCollect()}
  const mapper = ${REQUEST_MAPPING_GLOBAL};
  const scanner = ${RESPONSE_SCANNER_GLOBAL};
  const isTerminal = (e) => e && (e.type === "done" || e.type === "error");

  async function runToCompletion(context, requestId) {
    const request = mapper.toLocalLlmRequest(context, {
      requestId,
      enableThinking: ${JSON.stringify(opts.enableThinking)},
      constrainedDecoding: "auto",
    });
    const events = [];
    await mod.generate(request, (e) => events.push(e));
    const deadline = Date.now() + ${opts.deadlineMs};
    while (!events.some(isTerminal) && Date.now() < deadline) {
      await new Promise((r) => setTimeout(r, 200));
    }
    return { request, events, timedOut: !events.some(isTerminal) };
  }

  const turn1Context = { messages: [{ role: "user", content: ${JSON.stringify(opts.prompt1)} }] };
  const turn1 = await runToCompletion(turn1Context, ${JSON.stringify(opts.requestId1)});

  // Replay turn 1's raw text_delta stream through the real scanner, exactly
  // as event-adapter.ts does, to get the same split production would have
  // produced (see this function's doc comment).
  const scan = scanner.createResponseTextScanner();
  let turn1AnswerText = "";
  let turn1ThinkingText = "";
  for (const e of turn1.events) {
    if (e.type !== "text_delta") continue;
    const result = scan.push(e.text);
    for (const segment of result.segments) {
      if (segment.channel === "thinking") turn1ThinkingText += segment.text;
      else turn1AnswerText += segment.text;
    }
  }
  const flushed = scan.flush();
  for (const segment of flushed.segments) {
    if (segment.channel === "thinking") turn1ThinkingText += segment.text;
    else turn1AnswerText += segment.text;
  }

  const turn2Context = {
    messages: [
      ...turn1Context.messages,
      { role: "assistant", content: [{ type: "text", text: turn1AnswerText }] },
      { role: "user", content: ${JSON.stringify(opts.prompt2)} },
    ],
  };
  const turn2 = await runToCompletion(turn2Context, ${JSON.stringify(opts.requestId2)});

  return JSON.stringify({ turn1, turn2, turn1AnswerText, turn1ThinkingText });
})()
`.trim();
}

/** Raw generate with an explicit constrainedDecoding mode; PLUMBING only. */
function makeConstrainedDecodingScript(opts: {
  requestId: string;
  mode: "auto" | "on" | "off";
  deadlineMs: number;
}): string {
  const request = {
    requestId: opts.requestId,
    messages: [{ role: "user", text: "Say hello." }],
    tools: [
      {
        name: "get_time",
        description: "Get current time",
        parametersJsonSchema: '{"type":"object","properties":{}}',
      },
    ],
    constrainedDecoding: opts.mode,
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

function makeStatusProbeScript(): string {
  return `
(async () => {
  ${importAndCollect()}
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
    const fixtureUrl = await modelFixtureUrl(model);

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

    // Inject the bundled guest-js once so page scripts can reference
    // window.__pidroidGuestModule (see helpers/guest-module.ts).
    guestBundle = await bundleGuestModule(GUEST_JS_PATH);
    await evaluateInTarget(cdpPort, "page", guestBundle);

    // Second module, distinct global (see REQUEST_MAPPING_PATH above).
    const requestMappingBundle = await bundleGuestModule(
      REQUEST_MAPPING_PATH,
      REQUEST_MAPPING_GLOBAL,
    );
    await evaluateInTarget(cdpPort, "page", requestMappingBundle);

    // Third module, distinct global (see DOWNLOADER_MODULE_GLOBAL above) —
    // provisions the model via a real download AFTER clearAppData() (which
    // wipes the app's external app-specific directory, same as any push
    // would have been wiped by) and AFTER the app is running (the download
    // goes through the app's own Tauri IPC, not adb).
    const downloaderBundle = await bundleGuestModule(
      DOWNLOADER_GUEST_JS_PATH,
      DOWNLOADER_MODULE_GLOBAL,
    );
    await evaluateInTarget(cdpPort, "page", downloaderBundle);
    const raw = (await evaluateInTarget(
      cdpPort,
      "page",
      makeDownloadModelScript({
        url: fixtureUrl,
        relativePath: modelRelativePath(model.filename),
        timeoutMs: 300_000,
      }),
    )) as string;
    const downloaded = JSON.parse(raw) as { absolutePath: string; sha256: string };
    if (downloaded.sha256 !== model.sha256) {
      throw new Error(
        `model downloaded to ${downloaded.absolutePath} but its on-device sha256 ` +
          `(${downloaded.sha256}) does not match the cached host file's sha256 ` +
          `(${model.sha256}) — corrupted download or a stale fixture symlink`,
      );
    }
    devicePath = downloaded.absolutePath;

    // Fourth module, distinct global (see RESPONSE_SCANNER_PATH above).
    const responseScannerBundle = await bundleGuestModule(
      RESPONSE_SCANNER_PATH,
      RESPONSE_SCANNER_GLOBAL,
    );
    await evaluateInTarget(cdpPort, "page", responseScannerBundle);
  }, 600_000); // generous: first-ever run may still be downloading the model file (reduced
  // from an earlier 900_000 now that the default model is the much smaller SmolLM-135M-Instruct
  // rather than Qwen3-0.6B — raise this back if you escalate via PIDROID_LOCAL_LLM_MODEL_REPO)

  afterAll(async () => {
    await forceStopApp();
  });

  it(
    "loadModel resolves with activeBackend \"cpu\" (no NPU/GPU on the x86_64 emulator — task-4 risk #4)",
    async () => {
      const raw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeLoadModelScript({ modelPath: devicePath }),
      )) as string;
      const { result } = JSON.parse(raw) as { result: { activeBackend: string } };
      expect(result.activeBackend).toBe("cpu");
    },
    90_000,
  );

  it(
    "generate: incremental text_delta events, a done event, non-empty concatenated text, valid usage",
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
    120_000,
  );

  it(
    "tools: declaring a tool set does not break generation (PLUMBING, task-4 risks #7/#8); " +
      "tool-call round-trip when the configured model complies (CAPABILITY-DEPENDENT, task-4 risk #6, " +
      "not asserted as required)",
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
      const plumbingTerminal = terminalEvent(plumbing.events);
      expect(
        plumbingTerminal?.type,
        `declaring a tool set must not itself fail generation (task-4 risks #7/#8); got ` +
          `${JSON.stringify(plumbingTerminal)}`,
      ).toBe("done");

      // (b) CAPABILITY-DEPENDENT best-effort round trip. Nudges the model to
      // call get_time; only if it actually does do we validate the
      // tool_call shape and drive the toolResult follow-up (the
      // prefix-delta fast path). Never fakes a tool_call — see this file's
      // header comment.
      //
      // Escalation guidance: SmolLM-135M-Instruct (the default — see
      // MODEL_REPO in global-setup.ts) is NOT a tool-tuned model and is
      // expected to rarely or never comply here, more so than the
      // originally-planned Qwen3-0.6B (which itself wasn't guaranteed to,
      // per task-4 report risk #6). A miss here on SmolLM is close to
      // certain and NOT worth chasing. If you specifically need real
      // tool-call coverage, escalate via
      // PIDROID_LOCAL_LLM_MODEL_REPO=litert-community/Qwen3-0.6B (see this
      // file's header comment) — and if even Qwen doesn't reliably comply,
      // that points at LiteRT-LM's own tool-calling recommendation
      // (FunctionGemma/Gemma3 builds, per docs/api/kotlin/getting_started.md
      // — out of scope for this spec to switch to).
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
        const followUpTerminal = terminalEvent(roundTrip.secondEvents!);
        expect(followUpTerminal?.type).toBe("done");
        expect(
          roundTrip.secondEvents!.some((e) => e.type === "text_delta"),
          "toolResult follow-up (prefix-delta fast path) should produce at least one text_delta",
        ).toBe(true);
      } else {
        // CAPABILITY GAP, not a plumbing failure — check (a) above already
        // rules that out. Do not fake the event; just record loudly (never
        // a silent pass) that this run's configured model did not call the
        // tool for this prompt. See the escalation guidance above this
        // script's construction for what to do if real tool-call coverage
        // is actually needed.
        console.warn(
          "[local-llm.spec.ts] CAPABILITY GAP (not a plumbing failure): the configured model did not " +
            "emit a tool_call for the nudged prompt. Expected/tolerated on SmolLM-135M-Instruct (the " +
            "default — not a tool-tuned model); escalate via PIDROID_LOCAL_LLM_MODEL_REPO if you need " +
            "real tool-call coverage — see this test's comments above. See the deterministic plumbing " +
            "check earlier in this test for what WOULD indicate a real regression.",
        );
        const firstTerminal = terminalEvent(roundTrip.firstEvents);
        expect(
          firstTerminal,
          `even without a tool call, the stream must still terminate cleanly; events=` +
            `${JSON.stringify(roundTrip.firstEvents)}`,
        ).toBeDefined();
      }
    },
    // Outer-vs-internal budget (fix round 2): this test makes TWO
    // evaluateInTarget calls in sequence, each with its own internal
    // polling deadline that evaluateInTarget itself does not bound —
    // (a) the plumbing check (deadlineMs 90_000) and (b) the round-trip
    // check, whose script waits up to its OWN deadlineMs (90_000) TWICE
    // sequentially (once for the tool-nudged call, again for the
    // toolResult follow-up only if a tool call happened) — so (b)'s
    // worst case alone is 180_000. Worst-case total: 90_000 + 180_000 =
    // 270_000. The outer gate below must exceed that plus round-trip/JSON
    // overhead, or a slow-but-healthy run dies as a generic "Test timed
    // out" instead of this test's own diagnostic messages.
    360_000,
  );

  it(
    "long generation stress test: no dropped/reordered text_delta chunks (PLUMBING, task-4 " +
      "risks #11/#12), plus a best-effort counting-compliance check (CAPABILITY-DEPENDENT)",
    async () => {
      // Shared bound for both phases' forced-cancel fallback — see
      // makeStreamWithForcedCancelFallbackScript's doc comment. Kept short
      // relative to deadlineMs: cancelGeneration itself must resolve <2s
      // (risk #13) and its terminal event should follow promptly, so 15s is
      // generous margin, not a tight budget.
      const postCancelSettleMs = 15_000;
      const phaseDeadlineMs = 240_000;

      // --- Phase 1: mostly PLUMBING (hard gate, model-agnostic) ---
      //
      // An open-ended creative prompt, deliberately NOT a precise-formatting
      // task like "count 1..40" or "call this tool". Any functioning causal
      // LM — regardless of instruction-following skill, and regardless of
      // whether the configured model is SmolLM-135M-Instruct or the Qwen
      // escalation — will happily keep producing tokens for this; small
      // instruct models are frequently BAD at precise short/structured
      // output but perfectly willing to ramble at length on an open prompt.
      // That's what lets the wire-shape/no-gap/incremental-chunk checks
      // below be genuinely capability-independent: a failure THERE means
      // the PLUGIN is broken, not that "this model isn't smart enough."
      //
      // What is NOT capability-independent (fix round 2 design-risk fix):
      // whether the model reaches a natural "done" AT ALL within the
      // deadline. `maxTokens` is documented-ignored by the plugin and
      // `EngineConfig.maxNumTokens` bounds KV-cache size, not output length
      // — so a small, non-tool-tuned model can in principle ramble on an
      // open-ended prompt without ever emitting EOS. Hard-gating "reached
      // done in time" would turn that capability fact into a false plumbing
      // failure. makeStreamWithForcedCancelFallbackScript handles this: if
      // the deadline expires, it force-cancels and reports that separately,
      // which is treated as CAPABILITY-tier soft below — the cancel itself
      // working is still a hard, and bonus risk-#14, assertion.
      const streamRaw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeStreamWithForcedCancelFallbackScript({
          requestId: "long-stream-1",
          text: "Write a long, detailed story about a robot exploring an overgrown garden.",
          // Generous, but reduced from an earlier 600_000 now that the
          // default model (SmolLM-135M-Instruct) decodes much faster than
          // the originally-planned Qwen3-0.6B — raise this back if you
          // escalate via PIDROID_LOCAL_LLM_MODEL_REPO.
          deadlineMs: phaseDeadlineMs,
          postCancelSettleMs,
        }),
      )) as string;
      const streamResult = JSON.parse(streamRaw) as {
        events: LlmEventLike[];
        reachedNaturalTerminal: boolean;
        forcedCancel: boolean;
        terminalReachedAfterCancel: boolean | null;
        eventsAfterTerminal: LlmEventLike[];
      };

      // HARD, PLUMBING: wire shapes for whatever arrived, regardless of
      // whether the stream ended naturally or via the forced-cancel
      // fallback.
      for (const e of streamResult.events) assertEventShape(e);

      const streamDeltaTexts = streamResult.events
        .filter((e) => e.type === "text_delta")
        .map((e) => e.text as string);
      expect(
        streamDeltaTexts.length,
        "expected at least some text_delta output from an open-ended prompt — zero output from a " +
          "loaded model is an engine-level failure, not a capability gap",
      ).toBeGreaterThan(0);
      assertDeltasLookIncremental(streamDeltaTexts);

      if (streamResult.reachedNaturalTerminal) {
        expect(terminalEvent(streamResult.events)?.type).toBe("done");
      } else {
        // CAPABILITY-tier soft observation, not a plumbing failure by
        // itself — see the design-risk comment above this call.
        console.warn(
          `[local-llm.spec.ts] CAPABILITY OBSERVATION (not necessarily a plumbing failure): the ` +
            `configured model did not reach a natural "done" within ${phaseDeadlineMs}ms on an ` +
            `open-ended prompt, so a cancelGeneration() fallback was used instead. Expected/tolerated: ` +
            `maxTokens is documented-ignored (see the plugin README's "Deliberate gaps"), so a small ` +
            `model can ramble past any deadline without emitting EOS. This is only a real problem if ` +
            `the hard assertions immediately below (the fallback cancel actually working) also fail.`,
        );

        // HARD, and bonus task-4 risk-#14 coverage: the forced cancel must
        // still produce a terminal event, and nothing may arrive after it.
        // If either of these fails, it's a genuine plumbing regression
        // (an unstoppable decode), not a capability gap.
        expect(
          streamResult.terminalReachedAfterCancel,
          "cancelGeneration() fallback must still produce a terminal event within the post-cancel " +
            "settle window — false here means the decode may be unstoppable (task-4 risk #14), a real " +
            "plumbing failure regardless of model capability",
        ).toBe(true);
        expect(
          streamResult.eventsAfterTerminal,
          "no event may arrive after the forced-cancel's terminal event (task-4 risk #14)",
        ).toEqual([]);
      }

      // Informational only: whether this run actually stress-tested the
      // 64-element trySend buffer (task-4 risk #12) at all. Not a hard gate
      // — forcing a small model past 64 chunks without depending on
      // instruction-following ("write AT LEAST N words" is itself a
      // following-instructions task) isn't guaranteed, so a short count here
      // just means this specific run didn't exercise that edge, not that
      // anything is wrong.
      if (streamDeltaTexts.length < 64) {
        console.warn(
          `[local-llm.spec.ts] this run only produced ${streamDeltaTexts.length} text_delta chunks — ` +
            "fewer than the 64-element trySend buffer (task-4 risk #12), so this run did not stress-test " +
            "that specific overflow scenario. Not a failure; re-run or escalate to a larger/chattier " +
            "model (PIDROID_LOCAL_LLM_MODEL_REPO) if you specifically need to exercise it.",
        );
      }

      // Soft, best-effort, MODEL-AGNOSTIC gap heuristic (task-4 risk #12):
      // if a `usage` event arrived, cross-check the number of text_delta
      // events we actually received against the turn's completionTokens
      // (the KV-cache growth this turn — a raw engine-reported token count,
      // not dependent on what the model said). A wholesale chunk-drop would
      // show up as a low ratio here regardless of content. Soft because
      // `usage` itself is best-effort (risk #10) and the chunks-per-token
      // ratio isn't guaranteed 1:1 (a chunk may bundle more than one token),
      // so this is a loud diagnostic, not a hard assertion.
      const streamUsage = streamResult.events.find((e) => e.type === "usage");
      if (streamUsage) {
        const completionTokens = streamUsage.completionTokens as number;
        if (completionTokens > 0) {
          const ratio = streamDeltaTexts.length / completionTokens;
          if (ratio < 0.3) {
            console.error(
              `[local-llm.spec.ts] POSSIBLE DROPPED text_delta CHUNKS (task-4 risk #12, model-agnostic ` +
                `signal): received only ${streamDeltaTexts.length} text_delta events for a turn that grew ` +
                `the KV cache by ${completionTokens} tokens (ratio ${ratio.toFixed(2)}). This does not ` +
                `depend on model content — investigate the 64-element trySend buffer in ` +
                `Conversation.sendMessageAsync / LiteRtLmEngineHost.kt.`,
            );
          }
        }
      }

      // --- Phase 2: CAPABILITY-DEPENDENT (best-effort, never a hard gate) ---
      //
      // Counting to N is a precise-formatting instruction-following task,
      // substantially harder than phase 1's open-ended prompt, AND shares
      // phase 1's same "may never emit EOS" risk — so this also uses the
      // forced-cancel fallback script, with the identical PLUMBING-vs-
      // CAPABILITY split for "reached done naturally." A miss on the
      // counting CONTENT (not the termination path) is expected/tolerated
      // on SmolLM-135M-Instruct (the default) and is NOT, by itself,
      // evidence of a plumbing regression — phase 1 above already covers
      // that. If you need real content-level confirmation of risk #12 (not
      // just the model-agnostic ratio heuristic above), escalate to
      // Qwen3-0.6B via PIDROID_LOCAL_LLM_MODEL_REPO, which is more likely
      // (though still not guaranteed) to comply. Never silently skipped: a
      // miss is always logged loudly (console.error) with the full actual
      // reply, even though it does not fail the test.
      const upTo = 40;
      const countingRaw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeStreamWithForcedCancelFallbackScript({
          requestId: "counting-1",
          text: `Count from 1 to ${upTo}. Write each number on its own line, digits only, nothing else.`,
          systemPrompt: "You are a terse assistant that follows formatting instructions exactly.",
          deadlineMs: phaseDeadlineMs,
          postCancelSettleMs,
        }),
      )) as string;
      const countingResult = JSON.parse(countingRaw) as {
        events: LlmEventLike[];
        reachedNaturalTerminal: boolean;
        forcedCancel: boolean;
        terminalReachedAfterCancel: boolean | null;
        eventsAfterTerminal: LlmEventLike[];
      };

      // The PLUMBING half of this second call is still a hard gate — wire
      // shapes and the incremental-chunk check apply to whatever arrived,
      // regardless of prompt or termination path.
      for (const e of countingResult.events) assertEventShape(e);
      assertDeltasLookIncremental(
        countingResult.events.filter((e) => e.type === "text_delta").map((e) => e.text as string),
      );

      if (countingResult.reachedNaturalTerminal) {
        expect(terminalEvent(countingResult.events)?.type).toBe("done");
      } else {
        console.warn(
          `[local-llm.spec.ts] CAPABILITY OBSERVATION (not necessarily a plumbing failure): the ` +
            `configured model did not reach a natural "done" within ${phaseDeadlineMs}ms while counting ` +
            `1..${upTo}, so a cancelGeneration() fallback was used. Same tolerated cause as phase 1 ` +
            `above (maxTokens is documented-ignored).`,
        );
        expect(
          countingResult.terminalReachedAfterCancel,
          "cancelGeneration() fallback must still produce a terminal event (task-4 risk #14) — a real " +
            "plumbing failure regardless of counting compliance",
        ).toBe(true);
        expect(countingResult.eventsAfterTerminal, "no event may arrive after the forced-cancel's terminal event").toEqual(
          [],
        );
      }

      // ONLY this content-level check is soft — including when the
      // fallback had to cancel a still-rambling generation, in which case a
      // partial/incomplete count is expected and this will simply (and
      // correctly) log a miss rather than pass or fail silently.
      try {
        assertCountingSequencePresent(concatenatedText(countingResult.events), upTo);
      } catch (err) {
        console.error(
          `[local-llm.spec.ts] CAPABILITY GAP (not a plumbing failure): the configured model did not ` +
            `reliably count 1..${upTo} in order (task-4 risk #12's content-level probe). Tolerated on ` +
            `SmolLM-135M-Instruct; see phase 1's model-agnostic ratio heuristic above for the check that ` +
            `still gates on ANY model. Escalate via PIDROID_LOCAL_LLM_MODEL_REPO for a model more likely ` +
            `to comply. Assertion detail: ${String(err)}`,
        );
      }
    },
    // Outer-vs-internal budget (fix round 2): each phase now has a HARD
    // wall-clock ceiling of deadlineMs + postCancelSettleMs (+ ~2s quiet
    // window) thanks to the forced-cancel fallback, i.e. ~257s per phase
    // worst case, run sequentially = ~514s, plus evaluateInTarget/JSON
    // overhead. The outer gate must exceed that comfortably, or a
    // slow-but-healthy run (or a model that never emits EOS) dies as a
    // generic "Test timed out" instead of this test's own diagnostics.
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
      // deltas, then cancel it. PLUMBING test — this only needs SOME tokens
      // streaming for a while so there's something to reliably cancel
      // mid-stream; it does not need (and deliberately does not use) a
      // precise-formatting task like counting, so this is capability-
      // independent regardless of which model is configured. An open-ended
      // creative prompt is at least as likely (if not more so, per task-4
      // risk #12's phase-1 comment above) to keep a small instruct model
      // generating for a while as a "count to N" prompt would be.
      const phase1Raw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeCancelPhase1Script({
          requestId: staleRequestId,
          prompt: "Write a very long, detailed story about a robot exploring an overgrown garden.",
          minDeltasBeforeCancel: 3,
          // Reduced from an earlier 120_000 now that the default model
          // (SmolLM-135M-Instruct) starts decoding much faster than the
          // originally-planned Qwen3-0.6B — raise this back if you
          // escalate via PIDROID_LOCAL_LLM_MODEL_REPO.
          firstDeltasTimeoutMs: 60_000,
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
          staleRequestId,
          freshRequestId,
          modelPath: devicePath,
          freshDeadlineMs: 90_000,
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

      // (2) Delta flow ceases PROMPTLY after cancel. cancelGeneration is async:
      // phase 1 snapshots deltaCountAtCancel and *then* awaits cancelGeneration,
      // so tokens already decoded and queued in the native -> JNI -> Channel
      // pipeline at that instant are still delivered before the cancel takes
      // effect. A prompt cancel therefore lets a SMALL, bounded number of
      // in-flight deltas through (observed: 1) — it does not freeze the count at
      // the exact snapshot. The hard runaway guards are elsewhere and stay
      // strict: the terminal event must be "error" (a decode that ignored cancel
      // runs to natural completion and ends in "done", checked above) and no
      // event may follow the terminal (assertion (1)). This bound only asserts
      // cessation was prompt: a slow-cancel regression would let many more than
      // this through over the 3s settle (SmolLM decodes ~10 tok/s), while a
      // healthy cancel ceases within a couple hundred ms.
      const MAX_INFLIGHT_DELTAS_AFTER_CANCEL = 3;
      const deltaCountAfterSettle = phase2.eventsAfterSettle.filter((e) => e.type === "text_delta").length;
      const inFlightOvershoot = deltaCountAfterSettle - phase1.deltaCountAtCancel;
      expect(
        inFlightOvershoot,
        `text_delta count grew from ${phase1.deltaCountAtCancel} to ${deltaCountAfterSettle} ` +
          `(+${inFlightOvershoot}) during the ${settleMs}ms settle window after cancelGeneration() — ` +
          `more than ${MAX_INFLIGHT_DELTAS_AFTER_CANCEL} in-flight tokens means the decode did not stop ` +
          `promptly (task-4 risk #14). A small overshoot is the expected async-cancel race.`,
      ).toBeLessThanOrEqual(MAX_INFLIGHT_DELTAS_AFTER_CANCEL);
      expect(
        inFlightOvershoot,
        `text_delta count went backwards (${phase1.deltaCountAtCancel} -> ${deltaCountAfterSettle}); ` +
          `events should only accumulate`,
      ).toBeGreaterThanOrEqual(0);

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
    // Outer-vs-internal budget (fix round 2 recheck): this test's only
    // open-ended internal wait is firstDeltasTimeoutMs (60_000, phase 1,
    // bounded) plus freshDeadlineMs (90_000, phase 2's post-cancel
    // generation — same short "Reply with exactly: pidroid" shape as the
    // basic-generate test, not the open-ended/counting prompts that needed
    // fix round 2's forced-cancel-fallback treatment, so a plain bounded
    // wait is still appropriate here). Everything else (unloadModel,
    // loadModel, status, the Node-side settle sleep + adb CPU sampling,
    // dumpLogcat) is either already hard-bounded by its own assertion
    // (unloadMs < 15_000) or a fast one-shot call. Worst case sums to
    // roughly 60_000 + 3_000 + 90_000 + 15_000 + ~60_000 (generous reload
    // margin) + overhead ≈ 230-245s; reduced from an earlier 600_000 (sized
    // for Qwen3-0.6B) but kept at a healthier margin than a bare
    // sum-plus-a-little, per the same "recheck every test" pass that fixed
    // tests 3 and 4's undersized gates. Raise this back if you escalate via
    // PIDROID_LOCAL_LLM_MODEL_REPO.
    360_000,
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
  ${importAndCollect()}
  window.__localLlmStatusProbeEvents = [];
  // Deliberately not awaited to completion — fire and let it run in the
  // background page context while the next evaluate() probes status().
  mod.generate(
    {
      requestId: "status-probe-1",
      messages: [{ role: "user", text: "Write a very long, detailed story about a robot exploring an overgrown garden." }],
    },
    (e) => window.__localLlmStatusProbeEvents.push(e),
  );
  return JSON.stringify({ started: true });
})()
`.trim(),
      );

      // Give the generation a moment to actually start decoding.
      await new Promise((r) => setTimeout(r, 1_000));

      const raw = (await evaluateInTarget(cdpPort, "page", makeStatusProbeScript())) as string;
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
  ${importAndCollect()}
  await mod.cancelGeneration("status-probe-1");
  return JSON.stringify({});
})()
`.trim(),
      );
    },
    60_000,
  );

  it(
    "get_device_soc returns Build fields; emulator SoC selects the portable build (per-SoC model " +
      "selection, Task 9 — CI's emulator is CPU-only and matches no real vendor SoC, so the " +
      "hardware-accelerated Tensor/NPU selection+load path is a deferred manual Pixel 10 Pro step; " +
      "see docs/dev/local-llm-emulator-runsheet.md)",
    async () => {
      // (a) native getDeviceSoc(), driven through the page context exactly
      // like every other call in this spec — see the brief's ambiguity
      // resolution for why this half runs in-page while (b) below runs in
      // plain Node against the pure selectArtifact() function.
      const raw = (await evaluateInTarget(
        cdpPort,
        "page",
        `
(async () => {
  ${importAndCollect()}
  const soc = await mod.getDeviceSoc();
  return JSON.stringify(soc);
})()
`.trim(),
      )) as string;
      const soc = JSON.parse(raw) as DeviceSoc;
      expect(Object.keys(soc).sort()).toEqual(["board", "hardware", "socManufacturer", "socModel"]);
      // Recorded for the run-sheet — the emulator's actual Build field
      // values (typically all null or generic "goldfish"/"ranchu" strings on
      // the x86_64 AVD image, never a real vendor SoC).
      console.log("[local-llm.spec] device SoC:", raw);

      // (b) Pure-function check (Node-side, no page/CDP round trip needed):
      // with preferHardwareAcceleratedModels ON, selectArtifact() for THIS
      // emulator's real SoC values must resolve to "portable" for a catalog
      // entry that DOES carry hardware variants (gemma-4-e2b-it, which pins
      // google/intel/qualcomm SKUs — see catalog-data.json). This proves
      // selection never blocks on the emulator (constraint: NEVER block) and
      // never mis-picks a vendor SKU the emulator doesn't actually have
      // (constraint: NEVER pick a wrong vendor SKU) — the emulator's
      // synthetic Build fields must not spuriously match a real vendor
      // family regex in deviceVendor().
      const gemmaEntry = LOCAL_MODEL_CATALOG.find((e) => e.id === "gemma-4-e2b-it");
      expect(gemmaEntry, "gemma-4-e2b-it must exist in the catalog with hardware variants").toBeDefined();
      expect(
        (gemmaEntry!.variants ?? []).length,
        "this check is only meaningful against an entry that actually HAS hardware variants to " +
          "wrongly pick from",
      ).toBeGreaterThan(0);

      const resolved = selectArtifact(gemmaEntry!, soc, /* preferHardware */ true);
      expect(
        resolved?.soc,
        `expected the emulator's SoC (${raw}) to fall back to "portable" with preferHardware=true ` +
          `(no real vendor SoC in CI); got ${JSON.stringify(resolved)} — either the emulator's Build ` +
          `fields spuriously matched a vendor family regex in deviceVendor(), or portable fallback ` +
          `itself regressed`,
      ).toBe("portable");
    },
    60_000,
  );

  // -------------------------------------------------------------------------
  // enable_thinking / constrainedDecoding — the fields the app adds on top of
  // the plugin's original wire shape.
  //
  // These exist because compilation cannot prove any of it. The Kotlin side
  // deserializes with Jackson configured to IGNORE unknown properties, so a
  // name that fails to bind is dropped in silence: generation still succeeds,
  // the setting simply does nothing. There is no readback API to assert
  // against either, so each test below pins the strongest OBSERVABLE
  // consequence it can rather than inspecting host state.
  // -------------------------------------------------------------------------

  it(
    "PLUMBING: a request built by the app's own mapper — enableThinking + constrainedDecoding included — is accepted by the native host",
    async () => {
      const raw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeMappedRequestScript({
          requestId: "mapped-request-1",
          prompt: "Say hello in one short sentence.",
          enableThinking: false,
          constrainedDecoding: "off",
          deadlineMs: 120_000,
        }),
      )) as string;
      const out = JSON.parse(raw) as {
        request: Record<string, unknown>;
        events: LlmEventLike[];
        timedOut: boolean;
      };

      // Guard against passing for the wrong reason: if the mapper ever stops
      // emitting these, the host would accept the request trivially.
      expect(
        out.request["enableThinking"],
        `toLocalLlmRequest dropped enableThinking; request=${JSON.stringify(out.request)}`,
      ).toBe(false);
      expect(
        out.request["constrainedDecoding"],
        `toLocalLlmRequest dropped constrainedDecoding; request=${JSON.stringify(out.request)}`,
      ).toBe("off");

      expect(
        out.timedOut,
        `mapper-built generate never reached a terminal event; events=${JSON.stringify(out.events)}`,
      ).toBe(false);
      for (const e of out.events) assertEventShape(e);
      expect(
        terminalEvent(out.events)?.type,
        `the app's real request shape must not fail generation — a rejection here is a wire-shape ` +
          `mismatch between request-mapping.ts, models.rs and LocalLlmPlugin.kt's @InvokeArg ` +
          `fields; got ${JSON.stringify(terminalEvent(out.events))}`,
      ).toBe("done");
    },
    180_000,
  );

  it(
    "PLUMBING: every constrainedDecoding mode (auto|on|off) completes a generation",
    async () => {
      // Tools are declared in all three, so "auto" resolves to ON via the
      // host's tools-present heuristic and the modes genuinely differ.
      for (const mode of ["auto", "on", "off"] as const) {
        const raw = (await evaluateInTarget(
          cdpPort,
          "page",
          makeConstrainedDecodingScript({
            requestId: `constrained-${mode}`,
            mode,
            deadlineMs: 120_000,
          }),
        )) as string;
        const out = JSON.parse(raw) as { events: LlmEventLike[]; timedOut: boolean };

        expect(
          out.timedOut,
          `constrainedDecoding="${mode}" never reached a terminal event; ` +
            `events=${JSON.stringify(out.events)}`,
        ).toBe(false);
        for (const e of out.events) assertEventShape(e);
        expect(
          terminalEvent(out.events)?.type,
          `constrainedDecoding="${mode}" must not fail generation. "on" forcing an unsupported ` +
            `grammar would surface here as an error event; got ` +
            `${JSON.stringify(terminalEvent(out.events))}`,
        ).toBe("done");
      }
    },
    360_000,
  );

  it(
    "CAPABILITY-DEPENDENT: enableThinking=false suppresses the reasoning block that enableThinking=true produces",
    async () => {
      const runOne = async (enableThinking: boolean) => {
        const raw = (await evaluateInTarget(
          cdpPort,
          "page",
          makeMappedRequestScript({
            requestId: `thinking-${enableThinking}`,
            prompt: "What is 2 + 2? Answer with just the number.",
            enableThinking,
            constrainedDecoding: "auto",
            deadlineMs: 120_000,
          }),
        )) as string;
        return JSON.parse(raw) as { events: LlmEventLike[]; text: string; timedOut: boolean };
      };

      // PLUMBING half: both values must complete regardless of model.
      const withThinking = await runOne(true);
      const withoutThinking = await runOne(false);
      expect(withThinking.timedOut, "enableThinking=true never terminated").toBe(false);
      expect(withoutThinking.timedOut, "enableThinking=false never terminated").toBe(false);

      // CAPABILITY half: only a model whose template reads `enable_thinking`
      // can show a difference. On the default SmolLM (not a thinking model)
      // neither run has a <think> block and this proves nothing — which is
      // exactly why it is logged rather than asserted.
      const opensThinking = (t: string) => /<think>|<thinking>/.test(t);
      if (!opensThinking(withThinking.text)) {
        console.warn(
          "[capability] enableThinking=true produced no <think> block — the configured model is " +
            "probably not a reasoning model, so this test proved nothing about extraContext " +
            "reaching the prompt template. Re-run with " +
            "PIDROID_LOCAL_LLM_MODEL_REPO=litert-community/Qwen3-0.6B to make it meaningful. " +
            `text=${JSON.stringify(withThinking.text.slice(0, 400))}`,
        );
        return;
      }

      // The model DOES reason, so `false` failing to suppress it is real
      // evidence that extraContext never reached the template — i.e. the
      // enableThinking wire field is being dropped somewhere between
      // request-mapping.ts and ConversationConfig/sendMessageAsync.
      expect(
        opensThinking(withoutThinking.text),
        "enableThinking=false did not suppress the reasoning block on a model that emits one. " +
          "That means the `enable_thinking` extraContext variable is not reaching the prompt " +
          "template — check LiteRtLmEngineHost.extraContext() and that LocalLlmPlugin's " +
          "@InvokeArg `enableThinking` actually binds. " +
          `text=${JSON.stringify(withoutThinking.text.slice(0, 400))}`,
      ).toBe(false);
    },
    420_000,
  );

  it(
    "PLUMBING (regression): the append fast path after a turn whose answer opened with thinking " +
      "(inline text or the separate thought channel) must not surface LiteRT-LM's native \"does " +
      "not start with the previous rendered template string\" error (field report reproduced at " +
      "enableThinking=true / thinking level \"medium\")",
    async () => {
      // enableThinking=true (not false): the field report reproduced with the
      // session's thinking level set to "medium", which is what makes this
      // NOT an enableThinking-specific bug — see this file's header comment
      // on makeAppendAfterThinkingTurnScript and docs/architecture/local-llm.md.
      const raw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeAppendAfterThinkingTurnScript({
          requestId1: "prefix-mismatch-turn1",
          requestId2: "prefix-mismatch-turn2",
          prompt1: "Say hello in one short sentence.",
          prompt2: "Now say goodbye in one short sentence.",
          enableThinking: true,
          deadlineMs: 120_000,
        }),
      )) as string;
      const { turn1, turn2, turn1ThinkingText } = JSON.parse(raw) as {
        turn1: { events: LlmEventLike[]; timedOut: boolean };
        turn2: { events: LlmEventLike[]; timedOut: boolean };
        turn1AnswerText: string;
        turn1ThinkingText: string;
      };

      expect(turn1.timedOut, `turn 1 (rebuild) never reached a terminal event; events=${JSON.stringify(turn1.events)}`).toBe(false);
      for (const e of turn1.events) assertEventShape(e);
      expect(terminalEvent(turn1.events)?.type, `turn 1 must complete with "done"; got ${JSON.stringify(terminalEvent(turn1.events))}`).toBe("done");

      // Either mechanism counts as "exercised" — see this file's header
      // comment on makeAppendAfterThinkingTurnScript for which artifact
      // produces which.
      const sawThoughtChannel = turn1.events.some((e) => e.type === "thinking_delta");
      if (turn1ThinkingText.length === 0 && !sawThoughtChannel) {
        console.warn(
          "[local-llm.spec.ts] CAPABILITY OBSERVATION: turn 1 produced no inline <think>/<thinking> " +
            "text AND no thinking_delta (thought-channel) events, so this run did not actually " +
            "exercise the divergence this regression test targets (the configured model may not be " +
            "a thinking-capable Qwen3 conversion, or chose not to emit even an empty think stub for " +
            "this prompt). The assertions below still hold trivially in that case — re-run with " +
            "PIDROID_LOCAL_LLM_MODEL_REPO=litert-community/Qwen3-0.6B (stripped-template) or " +
            "PIDROID_LOCAL_LLM_MODEL_REPO=gbpeck/Qwen3-0.6B-litertlm-jinja (jinja-preserving, " +
            "PiDroid's own shipped catalog entry) for a meaningful check.",
        );
      }

      expect(turn2.timedOut, `turn 2 (append fast path) never reached a terminal event; events=${JSON.stringify(turn2.events)}`).toBe(false);
      for (const e of turn2.events) assertEventShape(e);
      const turn2Terminal = terminalEvent(turn2.events);
      expect(
        turn2Terminal?.type,
        `turn 2 (the append fast path immediately following a turn with thinking content) must ` +
          `complete with "done", not "error" — an "error" here would mean LiteRtLmEngineHost.kt's ` +
          `EngineTurn.rawText/hadChannelContent checks failed to force a rebuild AND its ` +
          `isAppendPrefixMismatch backstop failed to absorb the resulting native rejection; got ` +
          `${JSON.stringify(turn2Terminal)}`,
      ).toBe("done");
    },
    300_000,
  );

  it(
    "PLUMBING: any chat-template token the model leaks as text is one response-text-scanner.ts knows",
    async () => {
      // The premise of the app-side stop-marker table: some .litertlm
      // artifacts mis-declare their stop tokens, so the token reaches us as
      // literal text and decoding runs past the end of the turn. This test
      // does not assert that happens — it asserts that IF it happens, the
      // token is one STOP_MARKERS would have caught. An unknown token here is
      // the failure mode that put a stray "<|endoftext|>" in front of a user.
      const raw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeMappedRequestScript({
          requestId: "special-token-scan",
          prompt: "Write one short sentence about the sea.",
          enableThinking: false,
          constrainedDecoding: "auto",
          deadlineMs: 120_000,
        }),
      )) as string;
      const out = JSON.parse(raw) as { text: string; events: LlmEventLike[]; timedOut: boolean };
      expect(out.timedOut, "special-token scan generation never terminated").toBe(false);

      // Two families: ChatML/Llama-style <|...|> and Gemma-style <..._of_turn>.
      const found = [
        ...(out.text.match(/<\|[^|>\s]{1,40}\|>/g) ?? []),
        ...(out.text.match(/<\/?[a-z_]{1,32}_of_turn>/g) ?? []),
      ];
      const unknown = found.filter((token) => !STOP_MARKERS.includes(token));

      expect(
        unknown,
        `the model emitted chat-template token(s) response-text-scanner.ts does not know: ` +
          `${JSON.stringify(unknown)}. Add them to STOP_MARKERS — until then they render as ` +
          `literal text in the assistant's reply and decoding continues past the turn boundary. ` +
          `Full text=${JSON.stringify(out.text.slice(0, 600))}`,
      ).toEqual([]);

      if (found.length > 0) {
        console.warn(
          `[observation] this model leaks chat-template tokens as text (${JSON.stringify(found)}) ` +
            "— the artifact's own stop-token set is incomplete, which is exactly what the " +
            "app-side STOP_MARKERS enforcement exists to absorb.",
        );
      }
    },
    180_000,
  );

});
