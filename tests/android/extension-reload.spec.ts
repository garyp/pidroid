// Android emulator verification for Phase 4's `/reload` activation +
// requested-capabilities-on-the-approval-sheet (Task 7 — see
// .superpowers/sdd/task-7-brief.md).
//
// Exercises the REAL production paths end to end through a real Android
// WebView + real Tauri IPC + the real Rust ExtensionPinStore
// (src-tauri/src/extension_pins.rs) — no mocks:
//
//   - src/agent/pi-rpc-server.ts's "reload_extensions" case: the busy guard
//     (`!currentSession.isIdle` -> `{status:"busy"}`), the upstream in-place
//     `currentSession.reload({ beforeSessionStart: ... })` call, and the
//     per-extension `extension_error` re-emission for reload-time refusals
//     (spec §17.6/§17.7, added in commit 26a2abe).
//   - src/agent/opfs-resource-loader.ts's `OPFSResourceLoader.reload()`
//     (commit daacde8), which re-runs `loadExtensionsAsync()` for the last
//     cwd so the fail-closed pin check (`checkPin`) re-examines every bundle
//     on disk, not just the ones present at the original worker boot.
//   - The `window.__pidroidTest.reloadExtensions()` seam (Task 6, src/App.tsx
//     + src/test-seam.ts), which calls the exact same `client.reloadExtensions()`
//     method ChatView's `/reload` slash-command case calls
//     (src/ui/ChatView.tsx's "reload_extensions" case) — the seam is the
//     production entry point, not a bypass.
//   - src/ui/ApprovalSheet.tsx's "Requested capabilities" row / `.approval-
//     capabilities` element, rendered when `capabilities` is a non-empty
//     array — threaded from the bundle's `@pidroid-manifest` comment, parsed
//     by LayerDispatcher.writeFile BEFORE the write-approval gate fires
//     (Task 5, commit 91263ab).
//
// Mirrors:
//   - tests/e2e/extension-reload.spec.ts's happy/busy/refusal scenarios
//     (commit c77b716), adapted to Android's IPC/CDP mechanics. The
//     Playwright spec drives everything through the real write tool (a
//     `[MOCK_TOOL_USE:write:...]` sentinel); this spec instead writes +
//     pins bundles directly via the worker-routed `writeOPFS` test seam +
//     a real `pin_extension` invoke — the same trick
//     tests/android/extension-pin.spec.ts and extension-capabilities.spec.ts
//     use — because the point of THIS scenario is `AgentSession.reload()`
//     and the pin-check refusal path, not the write-approval flow (that is
//     covered separately below, scenario 3, via the real write tool, since
//     that is the only way to reach the approval sheet at all).
//   - tests/e2e/extension-capabilities-sheet.spec.ts's "Requested
//     capabilities" row scenario, adapted to Android's real write-tool /
//     approval-sheet driving mechanism from
//     tests/android/extension-write-gate.spec.ts's `makeSendToolUseScript` /
//     `runToolUse` (submit a `[MOCK_TOOL_USE:write:...]` sentinel through the
//     real chat editor, decide each real `ApprovalSheet` in order).
//   - tests/android/session-resume.spec.ts's credential-seed +
//     SYSTEM_ALERT_WINDOW-deny boot recipe (needed here because scenario 1's
//     busy-path leg, and scenario 3 entirely, both require the mock LLM to
//     actually run a turn, which requires a credential in AuthStorage —
//     see that spec's boot() comment for why).
//
// UNVERIFIED ON-DEVICE: authored without a local Android emulator available
// in this environment (no adb/SDK/emulator on PATH — `$HOME/Android/Sdk`
// does not exist here). Statically checked (`npx tsc --noEmit`) and
// cross-referenced line-by-line against the real Rust command signatures,
// the real `reload_extensions` RPC case, the real refusal message text in
// opfs-resource-loader.ts, and the real ApprovalSheet markup, but never run
// against a real device. Must be run in CI (or manually against an
// emulator) before being trusted.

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
  removeAllForwards,
  startApp,
  waitFor,
} from "./helpers/emulator";
import { SEAM_WIRED_EXPR } from "./fixtures/page-scripts";

const execAsync = promisify(execFile);

async function adb(...args: string[]): Promise<string> {
  const { stdout } = await execAsync(adbBin(), args, { maxBuffer: 8 * 1024 * 1024 });
  return stdout;
}

// ---------------------------------------------------------------------------
// Fixture bundles.
// ---------------------------------------------------------------------------

// Declares "register-command" (Phase 3 capability scoping) and registers
// "/reload-probe-cmd". Written + pinned AFTER the clean boot below, so this
// command must be ABSENT until a real /reload picks it up — proving the
// in-place AgentSession.reload() (not a boot-time load) is what surfaced it.
const RELOAD_PROBE_JS = `
/* @pidroid-manifest {"capabilities":["register-command"]} */
module.exports = function(pi) {
  pi.registerCommand("reload-probe-cmd", {
    description: "Pinned bundle written mid-session; must appear only after /reload",
    handler: async function() {}
  });
};
`.trim();

// Written to OPFS but NEVER pinned (no pin_extension call for this name).
// The real fail-closed checkPin() in opfs-resource-loader.ts must refuse it
// when /reload re-reads extensions, producing a named extension_error.
const UNPINNED_RELOAD_JS = `
/* @pidroid-manifest {"capabilities":["register-command"]} */
module.exports = function(pi) {
  pi.registerCommand("unpinned-reload-cmd", {
    description: "Never pinned; /reload must skip this and surface a diagnostic",
    handler: async function() {}
  });
};
`.trim();

// Declares "ui" and "network" — the two capabilities the write-approval
// sheet must display, joined as "ui, network"
// (ApprovalSheet.tsx's `capabilities.join(", ")`). Registers a command so a
// subsequent /reload can prove the sheet's displayed capabilities are the
// SAME ones actually recorded into the pin + enforced by the loader, not
// just UI-only text.
const UI_NETWORK_EXTENSION_JS = `
/* @pidroid-manifest {"capabilities":["ui","network"]} */
module.exports = function(pi) {
  pi.registerCommand("ui-net-cmd", {
    description: "declares ui + network",
    handler: async function() {}
  });
};
`.trim();

// Long echo prompt (mirrors tests/e2e/extension-reload.spec.ts's busy-path
// scenario): the mock LLM streams a reply word-by-word with a per-chunk
// delay (src/stubs/llm-fetch-mock.ts), so 150 words keeps a real turn
// genuinely in flight long enough to race reload_extensions against it.
const LONG_PROMPT = Array.from({ length: 150 }, (_, i) => `word${i}`).join(" ");

// ---------------------------------------------------------------------------
// Boot helper — clean boot + SYSTEM_ALERT_WINDOW deny (forces the in-process
// worker path with full Pi RPC support, per session-resume.spec.ts /
// extension-write-gate.spec.ts) + a seeded API key (required for the mock
// LLM's MOCK_TOOL_USE sentinel AND plain-prompt echo path to ever reach the
// worker's agent loop — without it, sendPrompt hangs on "agent is
// thinking..." forever; see extension-write-gate.spec.ts's bootApp comment).
// ---------------------------------------------------------------------------

async function waitForWebView(): Promise<number> {
  await removeAllForwards();
  return waitFor(
    0,
    async () => {
      try {
        return await forwardWebViewCdp();
      } catch {
        return undefined;
      }
    },
    { timeoutMs: 60_000, pollMs: 500, label: "WebView CDP socket" },
  );
}

async function waitForTestSeam(port: number): Promise<void> {
  await waitFor(
    port,
    async (p) => {
      const has = (await evaluateInTarget(p, "page", SEAM_WIRED_EXPR)) as boolean;
      return has ? true : undefined;
    },
    { timeoutMs: 60_000, label: "test seam wired (writeOPFS/sendPrompt routed to worker)" },
  );
}

async function waitForWorkerBoot(): Promise<void> {
  await waitFor(
    0,
    async () => {
      const log = await dumpLogcat();
      return log.includes(AGENT_WORKER_BOOT_MARKER) ? true : undefined;
    },
    { timeoutMs: 30_000, label: "agent worker boot marker" },
  );
}

async function bootApp(): Promise<number> {
  await forceStopApp();
  await clearAppData();
  await clearLogcat();
  // Deny SYSTEM_ALERT_WINDOW so AgentService cannot create its hidden
  // WebView — forces App.tsx onto the in-process worker path, which has
  // full Pi RPC support for every command used here (session-resume.spec.ts
  // / extension-write-gate.spec.ts do the same for the same reason).
  await adb("shell", "appops", "set", "app.pidroid", "SYSTEM_ALERT_WINDOW", "deny");
  await startApp();
  const port = await waitForWebView();
  await waitForTestSeam(port);
  await waitForWorkerBoot();

  // Seed a fake credential so the mock LLM's echo/MOCK_TOOL_USE paths reach
  // the worker's agent loop (see the boot comment above).
  await evaluateInTarget(
    port,
    "page",
    `window.__pidroidTest.setProviderApiKey("anthropic", ${JSON.stringify(`sk-test-reload-${Date.now()}`)})`,
  );

  return port;
}

/**
 * Write a bundle into the worker's OPFS extensions directory via the
 * worker-routed `writeOPFS` test-seam helper (mirrors extension-pin.spec.ts /
 * extension-capabilities.spec.ts) — NOT Tauri fs_bridge, since
 * OPFSResourceLoader reads user bundles from the OPFS-backed
 * src/stubs/node-fs.ts, not the real filesystem.
 */
async function writeExtensionBundle(port: number, filename: string, content: string): Promise<void> {
  await evaluateInTarget(
    port,
    "page",
    `window.__pidroidTest.writeOPFS(
      ['home', 'user', '.pi', 'resources', 'extensions', ${JSON.stringify(filename)}],
      ${JSON.stringify(content)}
    )`,
  );
}

/**
 * Record a pin against the REAL Rust ExtensionPinStore via a genuine
 * `pin_extension` invoke, computing the SHA-256 in-page over the exact bundle
 * text using the same algorithm as src/agent/extension-hash.ts's sha256Hex
 * (Web Crypto SHA-256 over UTF-8 bytes -> lowercase hex). Verbatim copy of
 * extension-pin.spec.ts's pinExtension() helper.
 */
async function pinExtension(
  port: number,
  name: string,
  content: string,
  capabilities: string[] = [],
): Promise<void> {
  await evaluateInTarget(
    port,
    "page",
    `(async () => {
      const encoded = new TextEncoder().encode(${JSON.stringify(content)});
      const hashBuffer = await crypto.subtle.digest('SHA-256', encoded);
      const hash = Array.from(new Uint8Array(hashBuffer))
        .map((b) => b.toString(16).padStart(2, '0'))
        .join('');
      await window.__TAURI_INTERNALS__.invoke('pin_extension', {
        name: ${JSON.stringify(name)},
        hash,
        capabilities: ${JSON.stringify(capabilities)},
        approvedAtMs: Date.now(),
      });
    })()`,
  );
}

// Script that calls get_commands via the test seam and returns the serialised
// list, polling until __pidroidTest.getCommands resolves — same shape as
// extension-pin.spec.ts's POLL_GET_COMMANDS.
const POLL_GET_COMMANDS = `
(async () => {
  const deadline = Date.now() + 20000;
  while (Date.now() < deadline) {
    if (typeof window.__pidroidTest?.getCommands === 'function') {
      try {
        const cmds = await window.__pidroidTest.getCommands();
        return JSON.stringify(cmds);
      } catch (e) {
        await new Promise(r => setTimeout(r, 300));
        continue;
      }
    }
    await new Promise(r => setTimeout(r, 300));
  }
  return 'timeout';
})()
`.trim();

async function getCommandNames(port: number): Promise<string[]> {
  const raw = (await evaluateInTarget(port, "page", POLL_GET_COMMANDS)) as string;
  expect(raw, "get_commands timed out waiting for worker to be ready").not.toBe("timeout");
  const commands = JSON.parse(raw) as { name: string }[];
  return commands.map((c) => c.name);
}

/**
 * Call the production `reload_extensions` Pi RPC command directly via the
 * `window.__pidroidTest.reloadExtensions()` seam (Task 6) — the exact method
 * ChatView's `/reload` slash-command case calls
 * (src/ui/ChatView.tsx's "reload_extensions" case ->
 * `client.reloadExtensions()`). Using the seam instead of literal `/reload`
 * keystrokes avoids the slash-dropdown's exact-match-vs-Enter-key ambiguity
 * (see tests/e2e/extension-reload.spec.ts's runReloadCommand doc comment) and
 * lets the busy-path leg race a real in-flight turn deterministically.
 */
async function reloadExtensions(
  port: number,
): Promise<{ status: "busy" } | { status: "reloaded"; errors: Array<{ source: string; message: string }> }> {
  const raw = (await evaluateInTarget(
    port,
    "page",
    `window.__pidroidTest.reloadExtensions().then((r) => JSON.stringify(r))`,
  )) as string;
  return JSON.parse(raw) as
    | { status: "busy" }
    | { status: "reloaded"; errors: Array<{ source: string; message: string }> };
}

/** Poll `.chat`'s `data-agent-settled` attribute until it matches `settled`. */
async function waitForAgentSettled(port: number, settled: boolean, timeoutMs: number): Promise<void> {
  await waitFor(
    port,
    async (p) => {
      const value = (await evaluateInTarget(
        p,
        "page",
        `document.querySelector('.chat')?.getAttribute('data-agent-settled') ?? null`,
      )) as string | null;
      return value === String(settled) ? true : undefined;
    },
    { timeoutMs, pollMs: 200, label: `.chat[data-agent-settled="${settled}"]` },
  );
}

/**
 * Navigate to the Diagnostics tab (src/App.tsx's <nav className="tab-bar">,
 * src/ui/DiagnosticsView.tsx) and read back every `.extension-error-item`
 * entry, expanding each to capture its `.diag-detail` message text. Verbatim
 * copy of extension-pin.spec.ts's READ_EXTENSION_DIAGNOSTICS /
 * readExtensionDiagnostics.
 */
const READ_EXTENSION_DIAGNOSTICS = `
(async () => {
  const sleep = (ms) => new Promise(r => setTimeout(r, ms));

  const diagTab = await (async () => {
    const deadline = Date.now() + 10000;
    while (Date.now() < deadline) {
      const btn = [...document.querySelectorAll('button.tab')]
        .find(b => b.textContent.trim() === 'Diagnostics');
      if (btn) return btn;
      await sleep(200);
    }
    throw new Error('Diagnostics tab button not found');
  })();
  diagTab.click();

  const deadline = Date.now() + 8000;
  while (Date.now() < deadline) {
    if (document.querySelector('.diagnostics')) break;
    await sleep(200);
  }

  const items = [...document.querySelectorAll('.extension-error-item')];
  const out = [];
  for (const item of items) {
    const source = item.querySelector('.diag-name')?.textContent || '';
    item.click(); // expand — .diag-detail only renders once expandedErrors has this index
    await sleep(100);
    const detail = item.querySelector('.diag-detail')?.textContent || '';
    out.push({ source, detail });
  }
  return JSON.stringify(out);
})()
`.trim();

interface ExtensionDiagEntry {
  source: string;
  detail: string;
}

async function readExtensionDiagnostics(port: number): Promise<ExtensionDiagEntry[]> {
  const raw = (await evaluateInTarget(port, "page", READ_EXTENSION_DIAGNOSTICS)) as string;
  return JSON.parse(raw) as ExtensionDiagEntry[];
}

// ---------------------------------------------------------------------------
// Scenario 3's write-tool + approval-sheet driving mechanism, copied from
// tests/android/extension-write-gate.spec.ts's makeSendToolUseScript /
// runToolUse, extended to also capture the sheet's `.approval-capabilities`
// text (write-gate's version only needed action/description text).
// ---------------------------------------------------------------------------

interface ToolRunResult {
  status: "ok" | "error" | null;
  /** Concatenated "description || action" text read off each decided sheet, in order. */
  sheetTexts: string[];
  /** `.approval-capabilities` textContent for each decided sheet, or null if absent. */
  sheetCapabilities: Array<string | null>;
  strayDialogAfterDecisions: boolean;
}

function makeSendToolUseScript(
  toolName: string,
  input: Record<string, unknown>,
  decisions: Array<{ titleSubstr: string; button: string }>,
): string {
  const sentinel = `[MOCK_TOOL_USE:${toolName}:${JSON.stringify(input)}]`;
  return `
(async () => {
  const sleep = (ms) => new Promise(r => setTimeout(r, ms));
  const sentinel = ${JSON.stringify(sentinel)};
  const decisions = ${JSON.stringify(decisions)};
  const toolName = ${JSON.stringify(toolName)};

  const editor = await (async () => {
    const findDeadline = Date.now() + 15000;
    while (Date.now() < findDeadline) {
      const found = [...document.querySelectorAll('textarea')]
        .find(t => (t.placeholder || '').startsWith('Type a message'));
      if (found) return found;
      await sleep(200);
    }
    throw new Error('chat editor (textarea[placeholder^="Type a message"]) not found after 15s');
  })();

  const setter = Object.getOwnPropertyDescriptor(
    window.HTMLTextAreaElement.prototype, 'value'
  )?.set;
  if (!setter) throw new Error('HTMLTextAreaElement value setter unavailable');
  setter.call(editor, sentinel);
  editor.dispatchEvent(new Event('input', { bubbles: true }));
  await sleep(100);
  editor.dispatchEvent(new KeyboardEvent('keydown', {
    key: 'Enter', code: 'Enter', keyCode: 13, which: 13, bubbles: true,
  }));

  async function decideSheet(titleSubstr, decisionLabel, timeoutMs) {
    const deadline = Date.now() + timeoutMs;
    let sheet;
    while (Date.now() < deadline) {
      const candidate = document.querySelector('[role="dialog"].approval-sheet');
      if (candidate) {
        const titleText = candidate.querySelector('#approval-sheet-title')?.textContent || '';
        if (titleText.includes(titleSubstr)) { sheet = candidate; break; }
      }
      await sleep(100);
    }
    if (!sheet) {
      const dialogTitles = [...document.querySelectorAll('[role="dialog"]')].map(
        el => el.querySelector('#approval-sheet-title')?.textContent || null,
      );
      throw new Error(
        'ApprovalSheet titled "' + titleSubstr + '" did not appear. dialogTitles=' + JSON.stringify(dialogTitles) +
        ' bodyText=' + JSON.stringify((document.body.innerText || '').slice(0, 500)),
      );
    }
    const actionText = sheet.querySelector('.approval-detail')?.textContent || '';
    const descriptionText = sheet.querySelector('.approval-description')?.textContent || '';
    const capabilitiesText = sheet.querySelector('.approval-capabilities')?.textContent ?? null;
    const button = [...sheet.querySelectorAll('button')]
      .find(b => b.textContent.trim() === decisionLabel);
    if (!button) throw new Error('ApprovalSheet button not found: ' + decisionLabel + ' (sheet titled "' + titleSubstr + '")');
    button.click();
    const goneDeadline = Date.now() + 8000;
    while (document.body.contains(sheet) && Date.now() < goneDeadline) {
      await sleep(50);
    }
    return { text: descriptionText + ' || ' + actionText, capabilitiesText };
  }

  const sheetTexts = [];
  const sheetCapabilities = [];
  for (const d of decisions) {
    const r = await decideSheet(d.titleSubstr, d.button, 30000);
    sheetTexts.push(r.text);
    sheetCapabilities.push(r.capabilitiesText);
  }

  await sleep(1500);
  const strayDialogAfterDecisions = !!document.querySelector('[role="dialog"]');

  let status = null;
  {
    const deadline = Date.now() + 90000;
    while (Date.now() < deadline) {
      const blocks = [...document.querySelectorAll('.msg-tool-call')]
        .filter(b => (b.querySelector('.tool-name')?.textContent || '').trim() === toolName);
      const block = blocks[blocks.length - 1];
      if (block) {
        status = block.querySelector('.tool-status')?.textContent || null;
        if (status && status !== 'pending') break;
      }
      await sleep(250);
    }
  }
  return JSON.stringify({ status, sheetTexts, sheetCapabilities, strayDialogAfterDecisions });
})()
`.trim();
}

async function runToolUse(
  cdpPort: number,
  toolName: string,
  input: Record<string, unknown>,
  decisions: Array<{ titleSubstr: string; button: string }>,
): Promise<ToolRunResult> {
  const raw = (await evaluateInTarget(
    cdpPort,
    "page",
    makeSendToolUseScript(toolName, input, decisions),
  )) as string;
  return JSON.parse(raw) as ToolRunResult;
}

describe("extension /reload activation + capabilities on the approval sheet (Android, real IPC)", () => {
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
    "a pinned bundle written mid-session becomes available after /reload; an unpinned bundle is skipped " +
      "with a real extension_error diagnostic; a mid-turn reload_extensions call reports {status:\"busy\"} " +
      "and does not reload",
    async () => {
      const port = await bootApp();

      // Write + pin the well-formed bundle, and write (but never pin) the
      // second bundle. Both are written AFTER the clean boot, so neither
      // command should be visible yet — the running session's extension
      // runner was already built before either file existed.
      await writeExtensionBundle(port, "reload-probe.js", RELOAD_PROBE_JS);
      await pinExtension(port, "reload-probe", RELOAD_PROBE_JS, ["register-command"]);
      await writeExtensionBundle(port, "unpinned-reload.js", UNPINNED_RELOAD_JS);
      // Deliberately NOT pinned.

      const namesBeforeReload = await getCommandNames(port);
      expect(namesBeforeReload).not.toContain("/reload-probe-cmd");
      expect(namesBeforeReload).not.toContain("/unpinned-reload-cmd");

      // ── Busy-path guard: race reload_extensions against a real in-flight
      //    turn. The Editor's textarea is `disabled` while isStreaming, so a
      //    real user cannot literally type /reload mid-turn — the seam
      //    exercises the same production reload_extensions RPC a caller
      //    other than the disabled keyboard path could reach concurrently. ──

      await waitForAgentSettled(port, true, 5_000);

      await evaluateInTarget(
        port,
        "page",
        `window.__pidroidTest.sendPrompt(${JSON.stringify(LONG_PROMPT)})`,
      );
      await waitForAgentSettled(port, false, 5_000);

      const busyResult = await reloadExtensions(port);
      expect(busyResult).toEqual({ status: "busy" });

      // Session NOT reloaded while busy: the pinned bundle's command is
      // still absent immediately after the busy result.
      const namesWhileBusy = await getCommandNames(port);
      expect(namesWhileBusy).not.toContain("/reload-probe-cmd");

      // Let the turn settle back to idle before retrying.
      await waitForAgentSettled(port, true, 30_000);

      // ── Idle reload: picks up the pinned bundle, skips the unpinned one. ──

      const result = await reloadExtensions(port);
      expect(result.status).toBe("reloaded");
      if (result.status !== "reloaded") throw new Error("unreachable");
      expect(result.errors).toHaveLength(1);
      expect(result.errors[0]!.source).toContain("unpinned-reload.js");
      expect(result.errors[0]!.message).toMatch(/not approved/i);

      const namesAfterReload = await getCommandNames(port);
      expect(
        namesAfterReload,
        `expected /reload-probe-cmd after pin+reload; got ${JSON.stringify(namesAfterReload)}`,
      ).toContain("/reload-probe-cmd");
      expect(namesAfterReload).not.toContain("/unpinned-reload-cmd");

      // Diagnostics: exactly the unpinned bundle surfaces a named
      // extension_error; the pinned one does not.
      const diagnostics = await readExtensionDiagnostics(port);
      const unpinnedDiag = diagnostics.find((e) => e.source.includes("unpinned-reload.js"));
      expect(
        unpinnedDiag,
        `expected a Diagnostics entry for unpinned-reload.js; got ${JSON.stringify(diagnostics)}`,
      ).toBeDefined();
      // Matches opfs-resource-loader.ts's exact refusal wording: "... is not
      // approved for this content (unpinned or modified since approval; ...)".
      expect(unpinnedDiag!.detail).toMatch(/not approved/i);
      expect(diagnostics.some((e) => e.source.includes("reload-probe.js"))).toBe(false);
    },
    // One clean boot (60s CDP wait + 30s worker-boot wait) + a real streamed
    // turn (~150 chunks * a few ms, plus CDP overhead) + polling. 240s is
    // generous headroom.
    240_000,
  );

  it(
    "the write-approval sheet shows a Requested capabilities row for a manifest-bearing write, matching " +
      "exactly what the real Rust ExtensionPinStore records",
    async () => {
      const port = await bootApp();

      const dir = "/home/user/.pi/resources/extensions";
      const path = `${dir}/ui-net.js`;

      // Three sheets in order (mirrors extension-write-gate.spec.ts /
      // tests/e2e/extension-capabilities-sheet.spec.ts):
      //   1. "Approve tool call" — the GATED_TOOLS tool-call gate for "write".
      //   2. "Permission required" for mkdir(dirname(path)) — the parent
      //      DIRECTORY target. mkdir never parses a manifest, so this sheet
      //      must carry NO capabilities row. Granted "once" (not "session")
      //      so the session-scoped grant it would record does NOT also cover
      //      the writeFile call below by prefix match — a "session" grant
      //      here would make gate 3 never fire, hiding the very sheet under
      //      test (see extension-capabilities-sheet.spec.ts's docstring for
      //      the full rationale).
      //   3. "Permission required" for writeFile(path) — the FILE target.
      //      This is the one whose capabilities were parsed from the
      //      manifest before the approval request (layer-dispatcher.ts's
      //      writeFile: `extInfo.caps` computed BEFORE `ensureApproved`).
      const writeResult = await runToolUse(port, "write", { path, content: UI_NETWORK_EXTENSION_JS }, [
        { titleSubstr: "Approve tool call", button: "Allow once" },
        { titleSubstr: "Permission required", button: "Allow once" },
        { titleSubstr: "Permission required", button: "Always for this session" },
      ]);
      console.log("[extension-reload.spec] write result:", JSON.stringify(writeResult));

      expect(writeResult.sheetTexts).toHaveLength(3);
      expect(writeResult.sheetCapabilities).toHaveLength(3);

      // Gate 1 (tool-call gate) never carries capabilities.
      expect(writeResult.sheetCapabilities[0]).toBeNull();
      // Gate 2 (mkdir, parent directory) never carries capabilities either —
      // mkdir's ensureApproved call is never passed a capabilities argument.
      expect(writeResult.sheetTexts[1]).toContain(dir);
      expect(writeResult.sheetCapabilities[1]).toBeNull();
      // Gate 3 (writeFile, the file itself) shows the manifest's declared
      // capabilities, joined as "ui, network"
      // (ApprovalSheet.tsx's `capabilities.join(", ")`).
      expect(writeResult.sheetTexts[2]).toContain(path);
      expect(writeResult.sheetCapabilities[2]).toBe("ui, network");

      expect(writeResult.strayDialogAfterDecisions).toBe(false);
      expect(writeResult.status).toBe("ok");

      // Cross-check against the REAL Rust ExtensionPinStore: the sheet's
      // displayed capabilities are exactly what got recorded and would be
      // enforced (this is display-only UX transparency, not enforcement
      // itself — see docs/architecture/security.md's Phase 4 note — but the
      // two must still agree). LayerDispatcher.writeFile derives the pin
      // name from the filename without its extension
      // (EXT_BUNDLE_RE in src/agent/mount/layer-dispatcher.ts), so
      // "ui-net.js" pins as "ui-net".
      const checkRaw = (await evaluateInTarget(
        port,
        "page",
        `(async () => {
          const encoded = new TextEncoder().encode(${JSON.stringify(UI_NETWORK_EXTENSION_JS)});
          const hashBuffer = await crypto.subtle.digest('SHA-256', encoded);
          const hash = Array.from(new Uint8Array(hashBuffer))
            .map((b) => b.toString(16).padStart(2, '0'))
            .join('');
          const result = await window.__TAURI_INTERNALS__.invoke('check_extension_pin', {
            name: 'ui-net',
            hash,
          });
          return JSON.stringify(result);
        })()`,
      )) as string;
      const checkResult = JSON.parse(checkRaw) as { approved: boolean; capabilities: string[] };
      expect(checkResult.approved).toBe(true);
      expect(checkResult.capabilities).toEqual(["ui", "network"]);
    },
    240_000,
  );
});
