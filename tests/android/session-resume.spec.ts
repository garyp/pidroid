// Android session-resume persistence test.
//
// Regression guard for the May 2026 "Bug 4" class: every worker boot called
// SessionManager.create(VIRTUAL_CWD) which started a fresh session, silently
// discarding the user's message history on every app return.
//
// The fix (commit b1633bc): worker.ts now calls
// SessionManager.continueRecent(VIRTUAL_CWD), which resumes the most recent
// OPFS-backed session (or creates new on a fresh install). This test locks in
// that behaviour by:
//
//   1. Booting to a clean state.
//   2. Injecting an API key + setting the active model (real AuthStorage path).
//   3. Sending a prompt via the mock LLM (PIDROID_MOCK_LLM=1 set globally).
//   4. Waiting for the assistant reply (worker produces a streamed echo reply).
//   5. Capturing the session ID from the session_switched event.
//   6. Force-stopping the app WITHOUT clearing data (the persistence-cycle step).
//   7. Reopening the app and waiting for the worker to fully boot.
//   8. Asserting that the resumed session ID matches the pre-restart ID AND
//      that get_messages returns at least one message (the prior turn is live).
//
// The session ID comparison is the strongest assertion: a fresh create() call
// always allocates a new ID, so a match proves continueRecent() was called.
// The message-count check is the belt-and-suspenders: even if the ID happened
// to collide (impossible in practice), an empty message list would catch the
// regression.
//
// Flow drives PRODUCTION code paths:
//   sendPrompt → Pi RPC `prompt` → worker agentRuntime → mock LLM → OPFS JSONL
//   force-stop → SessionManager.continueRecent → same OPFS JSONL → get_messages
//
// The test seam helpers (sendPrompt, getSessionId) are entry points, not
// bypasses. The production path from ChatView → Pi RPC → worker is identical.
//
// Note on PIDROID_MOCK_LLM=1:
//   Set globally by tests/android/global-setup.ts. The mock returns an echo
//   reply ("Hello! You said: <prompt>") so we can confirm a real assistant
//   turn was persisted without any network calls.

import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import {
  adbBin,
  AGENT_WORKER_BOOT_MARKER,
  clearAppData,
  clearLogcat,
  dumpLogcat,
  evaluateInTarget,
  forceStopApp,
  forwardWebViewCdp,
  listDevices,
  startApp,
  waitFor,
} from "./helpers/emulator";
import { SEAM_WIRED_EXPR } from "./fixtures/page-scripts";

const execAsync = promisify(execFile);

async function adb(...args: string[]): Promise<string> {
  const { stdout } = await execAsync(adbBin(), args, { maxBuffer: 8 * 1024 * 1024 });
  return stdout;
}

// Canary marker emitted by the OpfsDriver (src/agent/fs-drivers/opfs.ts) on any
// "handle not primed" miss. In correct operation this NEVER appears — every read
// of a prior-session file is primed first. It fires even when the throw is
// swallowed by a caller's try/catch (e.g. upstream readSessionHeader), so its
// presence across a boot/resume cycle means a priming regression degraded
// silently. Keep in sync with OPFS_NOT_PRIMED_MARKER in opfs.ts.
const OPFS_NOT_PRIMED_MARKER = "[pidroid] OPFS handle-not-primed miss";

// ---------------------------------------------------------------------------
// Boot helpers (mirror settings-persistence.spec.ts)
// ---------------------------------------------------------------------------

/**
 * Boot the app to a known clean state (force-stop + clear data + start).
 * Returns the CDP port.
 */
async function bootAppClean(): Promise<number> {
  await forceStopApp();
  await clearAppData();
  await clearLogcat();
  // Deny SYSTEM_ALERT_WINDOW so AgentService cannot create its hidden WebView.
  // Forces App.tsx to use the in-process worker path, which has full Pi RPC
  // support for all commands used in this spec.
  await adb("shell", "appops", "set", "app.pidroid", "SYSTEM_ALERT_WINDOW", "deny");
  await startApp();
  return waitForWorkerReady();
}

/**
 * Restart the app WITHOUT clearing app data (the persistence-cycle step).
 * Force-stops to flush in-memory state, then reboots.
 * Returns a fresh CDP port.
 */
async function restartApp(): Promise<number> {
  await forceStopApp();
  await clearLogcat();
  await adb("shell", "appops", "set", "app.pidroid", "SYSTEM_ALERT_WINDOW", "deny");
  await startApp();
  return waitForWorkerReady();
}

/**
 * Wait for the WebView CDP socket and then for the agent worker boot marker
 * in logcat. The boot marker confirms that SessionManager.continueRecent()
 * has completed and the worker is ready to handle Pi RPC commands.
 *
 * Timeout 90s: accommodates the 15s AgentService fallback path in App.tsx
 * (service mode timeout + in-process worker boot ≈ 20s worst case).
 */
async function waitForWorkerReady(): Promise<number> {
  const cdpPort = await waitFor(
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

  await waitFor(
    cdpPort,
    async () => {
      const log = await dumpLogcat();
      return log.includes(AGENT_WORKER_BOOT_MARKER) ? true : undefined;
    },
    { timeoutMs: 90_000, pollMs: 500, label: "agent worker boot marker" },
  );

  return cdpPort;
}

/**
 * Wait until sendPrompt and getSessionId are available (PiRpcClient wired up)
 * AND isWorkerReady() is true (first session_switched received).
 */
async function waitForTestSeam(cdpPort: number): Promise<void> {
  // Gate 1: PiRpcClient wired up (sendPrompt + getSessionId are our new helpers).
  await waitFor(
    cdpPort,
    async (p) => {
      const has = (await evaluateInTarget(
        p,
        "page",
        SEAM_WIRED_EXPR,
      )) as boolean;
      return has ? true : undefined;
    },
    { timeoutMs: 30_000, pollMs: 300, label: "test seam wired (sendPrompt + getSessionId routed to worker)" },
  );

  // Gate 2: Worker fully ready (session_switched received — get_messages will
  // return valid data and getSessionId() will be non-null).
  await waitFor(
    cdpPort,
    async (p) => {
      const ready = (await evaluateInTarget(
        p,
        "page",
        "window.__pidroidTest?.isWorkerReady() === true",
      )) as boolean;
      return ready ? true : undefined;
    },
    { timeoutMs: 30_000, pollMs: 300, label: "worker ready (session_switched received)" },
  );
}

// ---------------------------------------------------------------------------
// Suite
// ---------------------------------------------------------------------------

describe("session resume across worker restart", () => {
  beforeAll(async () => {
    const devices = await listDevices();
    if (devices.length === 0) {
      throw new Error("No emulator/device attached. Run `emulator -avd <name>` first.");
    }
  }, 10_000);

  afterAll(async () => {
    await forceStopApp();
  });

  it(
    "session messages and ID persist across app force-stop (Bug-4 regression)",
    async () => {
      const PROVIDER = "anthropic";
      const MODEL = "claude-haiku-4-5";
      // Use a distinctive prompt so the echo reply is easy to identify if we
      // ever need to inspect logcat during a flake investigation.
      const PROMPT = "hello session resume";
      // The mock LLM echo reply: "Hello! You said: hello session resume"
      const EXPECTED_REPLY_PREFIX = "Hello! You said:";

      // ── Run 1: clean boot, send a prompt, capture session ID ─────────────

      const cdpPort1 = await bootAppClean();
      await waitForTestSeam(cdpPort1);

      // Inject an API key so the worker has a credential in AuthStorage.
      // Routes through Pi RPC → set_provider_api_key → AuthStorage (same path
      // SettingsView.handleSave uses). Required for sendPrompt to reach the LLM.
      const FAKE_KEY = `sk-test-session-resume-${Date.now()}`;
      await evaluateInTarget(
        cdpPort1,
        "page",
        `(async () => {
          await window.__pidroidTest.setProviderApiKey(${JSON.stringify(PROVIDER)}, ${JSON.stringify(FAKE_KEY)});
        })()`,
      );

      // Set the active model via set_model Pi RPC (same path SettingsView uses).
      await evaluateInTarget(
        cdpPort1,
        "page",
        `(async () => {
          await window.__pidroidTest.sendSetModel(${JSON.stringify(PROVIDER)}, ${JSON.stringify(MODEL)});
        })()`,
      );

      // Capture session ID from session_switched before sending any prompt.
      // getSessionId() was populated by the initial session_switched event that
      // isWorkerReady() waited for, so it is non-null here.
      const sessionIdBeforePrompt = (await evaluateInTarget(
        cdpPort1,
        "page",
        "window.__pidroidTest.getSessionId()",
      )) as string | null;

      expect(
        sessionIdBeforePrompt,
        "session ID must be set after isWorkerReady() (populated by first session_switched event)",
      ).toBeTruthy();

      // Send a prompt through the production Pi RPC path.
      // PIDROID_MOCK_LLM=1 (set by global-setup.ts) means the worker calls
      // the mock LLM which returns an echo reply without any network I/O.
      await evaluateInTarget(
        cdpPort1,
        "page",
        `(async () => {
          await window.__pidroidTest.sendPrompt(${JSON.stringify(PROMPT)});
        })()`,
      );

      // Wait for the assistant reply to appear in get_messages.
      // Poll until both a user message AND an assistant message are present.
      // The mock reply arrives quickly (a few synthetic SSE chunks with 3ms delay
      // each), but we give 30s headroom for slow emulators.
      await waitFor(
        cdpPort1,
        async (p) => {
          const result = (await evaluateInTarget(
            p,
            "page",
            `(async () => {
              const msgs = await window.__pidroidTest.getMessages();
              return JSON.stringify(msgs);
            })()`,
          )) as string;
          const msgs = JSON.parse(result) as Array<{ role?: string }>;
          const hasUser = msgs.some((m) => m.role === "user");
          const hasAssistant = msgs.some((m) => m.role === "assistant");
          return hasUser && hasAssistant ? true : undefined;
        },
        { timeoutMs: 30_000, pollMs: 500, label: "user + assistant messages in session" },
      );

      // Verify the session ID hasn't changed (sanity: still the same session).
      const sessionIdAfterPrompt = (await evaluateInTarget(
        cdpPort1,
        "page",
        "window.__pidroidTest.getSessionId()",
      )) as string | null;

      expect(sessionIdAfterPrompt).toBe(sessionIdBeforePrompt);
      const preRestartSessionId = sessionIdAfterPrompt!;

      // Brief settle so OPFS sync-handle writes are flushed before force-stop.
      await new Promise((r) => setTimeout(r, 500));

      // ── Run 2: restart WITHOUT clearing data, verify session resumes ──────

      const cdpPort2 = await restartApp();
      await waitForTestSeam(cdpPort2);

      // Assert 1: the resumed session ID matches the pre-restart ID.
      //
      // A fresh SessionManager.create() call always produces a new ID.
      // A successful SessionManager.continueRecent() call reopens the existing
      // OPFS session file and uses its stored ID. ID equality is the strongest
      // proof that continueRecent() ran — this is what Bug 4 would break.
      const sessionIdAfterRestart = (await evaluateInTarget(
        cdpPort2,
        "page",
        "window.__pidroidTest.getSessionId()",
      )) as string | null;

      expect(
        sessionIdAfterRestart,
        "session ID must be non-null after restart (populated by session_switched on boot)",
      ).toBeTruthy();

      expect(
        sessionIdAfterRestart,
        `session ID must survive force-stop + restart: expected "${preRestartSessionId}", ` +
          `got "${sessionIdAfterRestart}". ` +
          `This is the Bug-4 regression: worker.ts called SessionManager.create() on every ` +
          `boot instead of SessionManager.continueRecent(), producing a fresh session each time.`,
      ).toBe(preRestartSessionId);

      // Assert 2: the resumed session still has both messages (belt and
      // suspenders — proves the JSONL was read back, not just the ID matched).
      const messagesAfterRestart = (await evaluateInTarget(
        cdpPort2,
        "page",
        `(async () => {
          const msgs = await window.__pidroidTest.getMessages();
          return JSON.stringify(msgs);
        })()`,
      )) as string;
      const msgs = JSON.parse(messagesAfterRestart) as Array<{ role?: string; content?: unknown }>;

      const userMsgs = msgs.filter((m) => m.role === "user");
      const assistantMsgs = msgs.filter((m) => m.role === "assistant");

      expect(
        userMsgs.length,
        `resumed session must have at least 1 user message; got ${userMsgs.length}. ` +
          `Possible cause: OPFS JSONL was not read back, or wrong session was resumed.`,
      ).toBeGreaterThanOrEqual(1);

      expect(
        assistantMsgs.length,
        `resumed session must have at least 1 assistant message; got ${assistantMsgs.length}. ` +
          `Possible cause: prompt was not persisted before force-stop, or OPFS read failed. ` +
          `Check that the mock reply started with "${EXPECTED_REPLY_PREFIX}".`,
      ).toBeGreaterThanOrEqual(1);

      // Assert 3 (priming canary): no "handle not primed" miss occurred across
      // either boot. This catches a SWALLOWED regression — e.g. continueRecent's
      // readSessionHeader miss returning null instead of crashing — that Asserts
      // 1–2 would only catch if it happened to change the resumed session. A read
      // path that primes incorrectly but degrades quietly still trips this.
      const logAfterResume = await dumpLogcat();
      expect(
        logAfterResume.includes(OPFS_NOT_PRIMED_MARKER),
        `OPFS "handle not primed" miss detected in logcat — a read hit an unprimed ` +
          `handle. Even if session resume still passed, some read path skipped its ` +
          `primeSyncHandle(). See AGENTS.md "OPFS sync-handle priming".`,
      ).toBe(false);
    },
    // Two full boot cycles (90s budget each) + CDP overhead + polling + 500ms settle.
    // Realistic: ~40-50s total (two ~20-25s in-process boots). 300s is 6x headroom.
    300_000,
  );
});
