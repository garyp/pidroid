// Android verification for the layer-2 write-gate (Task 13, mandatory per
// AGENTS.md — this exercises the REAL Rust `ApprovalStore`
// (src-tauri/src/approval_policy.rs), the REAL `approval_enforce` Tauri
// command (src-tauri/src/lib.rs), and the REAL mount snapshot
// (src-tauri/src/mount/snapshot.rs) end to end. None of that is mocked here
// the way tests/e2e/fixtures/tauri-mock.ts fakes it for Playwright — on
// Android there is no tauri-mock in the loop at all; every `invoke(...)` call
// the worker makes is a genuine Tauri IPC hop into the compiled Rust backend.
//
// Mirrors tests/android/javascript.spec.ts / javascript-fetch.spec.ts's
// device lifecycle (bootApp: force-stop + clear-data + boot-marker +
// credential-seed) and driving mechanism (submit a
// [MOCK_TOOL_USE:<tool>:<inputJson>] sentinel through the real chat editor,
// then poll the resulting .msg-tool-call block) — see
// tests/android/fixtures/page-scripts.ts's makeSendJsToolScript doc comment
// for why the editor path is used over window.__pidroidTest helpers.
//
// Mirrors tests/e2e/extension-write-gate.spec.ts's two scenarios (same
// Phase-1 split of /home/user/.pi into per-category sub-mounts, each with its
// own layer-2 policy — src/agent/mount/layer-policy.ts's layer2FromEntry,
// applied by src/agent/mount/layer-dispatcher.ts's LayerDispatcher):
//   /home/user/.pi/resources     — read+write allowed, write gated behind
//                                   approval_enforce ("write_extensions").
//   /home/user/.pi/agent/sessions — DENY: neither reads nor writes reach the
//                                   dispatcher's underlying driver at all.
//
// Two approval layers are exercised for the write case, same as the
// Playwright spec:
//   1. permission-gate.ts's GATED_TOOLS tool-call gate ("write" is gated) —
//      an "Approve tool call" sheet (src/ui/ExtensionUIHost.tsx's
//      "gate_tool_call" case).
//   2. LayerDispatcher's per-mount write-approval gate — a "Permission
//      required" sheet driven by withApproval/invoke("approval_enforce", ...)
//      (src/agent/worker.ts's ensureApproved, src/ui/ExtensionUIHost.tsx's
//      "request_platform_approval" case).
// The write tool calls mkdir(dirname(path)) before writeFile(path) (see
// node_modules/@earendil-works/pi-coding-agent's write tool), so the first
// platform-approval prompt is for the parent directory. Granting "Always for
// this session" records a session-scoped grant that the REAL Rust
// ApprovalStore recognises as covering the subsequent writeFile call too
// (prefix match: ".../extensions/probe.js" is a descendant of
// ".../extensions") — so only ONE platform-approval sheet is expected, not
// two, exactly as in the Playwright spec.

import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import {
  adbBin,
  AGENT_WORKER_BOOT_MARKER,
  awaitInitialCdpSocket,
  clearAppData,
  clearLogcat,
  evaluateInTarget,
  forceStopApp,
  forwardWebViewCdp,
  listDevices,
  startApp,
  waitFor,
} from "./helpers/emulator";
import { SEAM_WIRED_EXPR, START_NEW_SESSION_SCRIPT } from "./fixtures/page-scripts";

const execAsync = promisify(execFile);

async function adb(...args: string[]): Promise<string> {
  const { stdout } = await execAsync(adbBin(), args, { maxBuffer: 8 * 1024 * 1024 });
  return stdout;
}

// Mirrors javascript.spec.ts's bootApp() — see that file for the detailed
// rationale of each step (SYSTEM_ALERT_WINDOW denial forces the in-process
// worker path; the boot-marker wait; the post-boot CDP re-forward; the fake
// credential seed required before the mock LLM will emit a tool_use stream).
async function bootApp(): Promise<number> {
  await forceStopApp();
  await clearAppData();
  await clearLogcat();
  await adb("shell", "appops", "set", "app.pidroid", "SYSTEM_ALERT_WINDOW", "deny");
  await startApp();
  await awaitInitialCdpSocket();
  await waitFor(
    0,
    async () => {
      const log = await adb("logcat", "-d");
      return log.includes(AGENT_WORKER_BOOT_MARKER) ? true : undefined;
    },
    { timeoutMs: 90_000, pollMs: 500, label: "agent worker boot marker" },
  );
  const cdpPort = await waitFor(
    0,
    async () => {
      try {
        return await forwardWebViewCdp();
      } catch {
        return undefined;
      }
    },
    { timeoutMs: 10_000, pollMs: 500, label: "WebView CDP socket (post-boot)" },
  );

  await waitFor(
    cdpPort,
    async (p) => {
      const has = (await evaluateInTarget(p, "page", SEAM_WIRED_EXPR)) as boolean;
      return has ? true : undefined;
    },
    { timeoutMs: 30_000, pollMs: 300, label: "test seam wired (sendPrompt routed to worker)" },
  );
  // A fake credential is REQUIRED for the mocked LLM's MOCK_TOOL_USE sentinel
  // to ever reach the worker's agent loop — see javascript.spec.ts's bootApp
  // comment for the full story (missing this leaves the UI stuck on "agent is
  // thinking…" forever).
  await evaluateInTarget(
    cdpPort,
    "page",
    `window.__pidroidTest.setProviderApiKey("anthropic", ${JSON.stringify(`sk-test-write-gate-${Date.now()}`)})`,
  );

  return cdpPort;
}

interface ToolRunResult {
  status: "ok" | "error" | null;
  output: string | null;
  /** Concatenated "action || target" text read off each decided sheet, in order. */
  sheetTexts: string[];
  /** True if a `[role="dialog"]` was still present ~1.5s after the last expected sheet was decided. */
  strayDialogAfterDecisions: boolean;
}

/**
 * Drive a `write`/`read` agent tool call end-to-end through the real agent
 * loop and real Tauri IPC: submit a MOCK_TOOL_USE sentinel through the real
 * Chat editor (same DOM-keystroke mechanism as
 * tests/android/fixtures/page-scripts.ts's makeSendJsToolScript), decide each
 * expected ApprovalSheet in order (both "Approve tool call" and "Permission
 * required" render through the same <ApprovalSheet role="dialog"
 * class="approval-sheet"> component — src/ui/ApprovalSheet.tsx — so sheets are
 * told apart by their #approval-sheet-title text, not by structure), then
 * poll the resulting `.msg-tool-call` block (src/ui/renderers/ToolCallBlock.tsx)
 * until its `.tool-status` leaves "pending".
 *
 * `decisions` must list every ApprovalSheet expected to appear, in the order
 * they appear. Pass `[]` for a tool call that should never be gated (e.g. a
 * plain `read`, or a call denied synchronously by layer-2 policy before any
 * approval flow starts).
 */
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

  // Locate the chat composer textarea by its placeholder (prefix match) —
  // same lookup as page-scripts.ts's makeSendJsToolScript.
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

  // Submit through the real editor: set value via React's native setter,
  // dispatch input, then Enter — same as makeSendJsToolScript.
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

  // Wait for an ApprovalSheet whose title text contains titleSubstr, read its
  // action/target text, click the button matching decisionLabel, then wait
  // for THAT sheet to be removed from the DOM before returning — without the
  // "wait for gone" step, a still-mounted (closing) reference to a PRIOR
  // sheet could be mistaken for the NEXT one by a subsequent decideSheet()
  // call, since both render through the identical
  // [role="dialog"].approval-sheet selector (same reasoning as
  // page-scripts.ts's makeSendJsToolFetchScript).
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
      const toolBlocks = [...document.querySelectorAll('.msg-tool-call')].map(b => ({
        name: b.querySelector('.tool-name')?.textContent || null,
        status: b.querySelector('.tool-status')?.textContent || null,
      }));
      const dialogTitles = [...document.querySelectorAll('[role="dialog"]')].map(
        el => el.querySelector('#approval-sheet-title')?.textContent || null,
      );
      throw new Error(
        'ApprovalSheet titled "' + titleSubstr + '" did not appear. toolBlocks=' + JSON.stringify(toolBlocks) +
        ' dialogTitles=' + JSON.stringify(dialogTitles) +
        ' bodyText=' + JSON.stringify((document.body.innerText || '').slice(0, 500)),
      );
    }
    const actionText = sheet.querySelector('.approval-detail')?.textContent || '';
    const descriptionText = sheet.querySelector('.approval-description')?.textContent || '';
    const button = [...sheet.querySelectorAll('button')]
      .find(b => b.textContent.trim() === decisionLabel);
    if (!button) throw new Error('ApprovalSheet button not found: ' + decisionLabel + ' (sheet titled "' + titleSubstr + '")');
    button.click();
    const goneDeadline = Date.now() + 8000;
    while (document.body.contains(sheet) && Date.now() < goneDeadline) {
      await sleep(50);
    }
    return descriptionText + ' || ' + actionText;
  }

  const sheetTexts = [];
  for (const d of decisions) {
    sheetTexts.push(await decideSheet(d.titleSubstr, d.button, 30000));
  }

  // No further dialogs should appear once every expected sheet has been
  // decided (or immediately, for a tool call expected to be ungated /
  // synchronously denied — decisions === []).
  await sleep(1500);
  const strayDialogAfterDecisions = !!document.querySelector('[role="dialog"]');

  // Poll the toolName tool-call block until it leaves "pending" — same
  // polling/extraction logic as makeSendJsToolScript, but filtered on an
  // EXACT tool-name match (ToolCallBlock.tsx's .tool-name renders the raw
  // tool name with no suffix), since "read" is a substring of nothing else
  // here but exactness is cheap insurance against future tool additions.
  let status = null;
  let block = null;
  {
    const deadline = Date.now() + 90000;
    while (Date.now() < deadline) {
      const blocks = [...document.querySelectorAll('.msg-tool-call')]
        .filter(b => (b.querySelector('.tool-name')?.textContent || '').trim() === toolName);
      block = blocks[blocks.length - 1];
      if (block) {
        status = block.querySelector('.tool-status')?.textContent || null;
        if (status && status !== 'pending') break;
      }
      await sleep(250);
    }
  }
  if (!block) {
    return JSON.stringify({ status: null, output: null, sheetTexts, strayDialogAfterDecisions });
  }

  // Expand the block (if collapsed) so .tool-output is in the DOM.
  const toggle = block.querySelector('button');
  if (toggle && toggle.getAttribute('aria-expanded') === 'false') {
    toggle.click();
    await sleep(100);
  }
  const output = block.querySelector('.tool-output')?.textContent ?? null;
  return JSON.stringify({ status, output, sheetTexts, strayDialogAfterDecisions });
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

async function startNewSession(cdpPort: number): Promise<void> {
  await evaluateInTarget(cdpPort, "page", START_NEW_SESSION_SCRIPT);
}

describe("layer-2 write-gate (Android): resources allow (with approval) + sessions deny", () => {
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
    "write to /home/user/.pi/resources/** triggers the approval sheet over real IPC, then the file reads back from real OPFS",
    async () => {
      const cdpPort = await bootApp();

      const dir = "/home/user/.pi/resources/extensions";
      const path = `${dir}/probe.js`;
      const content = "// probe extension file written by extension-write-gate.spec.ts (Android)";

      const writeResult = await runToolUse(cdpPort, "write", { path, content }, [
        // Gate 1: the "write" tool-call permission gate (GATED_TOOLS).
        { titleSubstr: "Approve tool call", button: "Allow once" },
        // Gate 2: the layer-2 write-approval sheet — LayerDispatcher.mkdir's
        // ensureApproved call for dirname(path), routed through the REAL
        // invoke("approval_enforce", ...) -> Rust ApprovalStore ->
        // "NeedsApproval:...:write_extensions:..." -> withApproval retry.
        { titleSubstr: "Permission required", button: "Always for this session" },
      ]);
      console.log("[extension-write-gate.spec] write result:", JSON.stringify(writeResult));

      // The second sheet's action/description must reference write_extensions
      // and the mkdir target (dirname(path)) — same assertions as the
      // Playwright spec, now against the REAL Rust-composed description
      // string (pi-rpc-server.ts's describeAction("write_extensions", dir)).
      expect(writeResult.sheetTexts).toHaveLength(2);
      expect(writeResult.sheetTexts[1]).toContain("write_extensions");
      expect(writeResult.sheetTexts[1]).toContain(dir);

      // No further dialogs: the writeFile call's own approval_enforce check
      // is covered by the session grant just recorded in the REAL Rust
      // ApprovalStore (prefix match: probe.js is a descendant of extensions/).
      expect(writeResult.strayDialogAfterDecisions).toBe(false);
      expect(writeResult.status).toBe("ok");

      // Start a fresh session before reading back — the mock LLM's
      // MOCK_TOOL_USE sentinel is single-use per conversation once ANY
      // tool_result exists in its transcript (llm-fetch-mock.ts's
      // hasToolResult guard); the write call above already left one. Real
      // OPFS (and therefore the file just written) persists across sessions
      // within the same app process, so this still reads back the real write
      // through the identical layer-2 dispatcher + real Rust fs_bridge path.
      await startNewSession(cdpPort);

      // Read the file back through the SAME layer-2 dispatcher path. "read"
      // is not in GATED_TOOLS and the resources mount allows reads without
      // approval, so no dialog should appear for this call.
      const readResult = await runToolUse(cdpPort, "read", { path }, []);
      console.log("[extension-write-gate.spec] read-back result:", JSON.stringify(readResult));

      expect(readResult.strayDialogAfterDecisions).toBe(false);
      expect(readResult.status).toBe("ok");
      expect(readResult.output ?? "").toContain(content);
    },
    240_000,
  );

  it(
    "read of /home/user/.pi/agent/sessions/*.jsonl is denied by real layer-2 policy (error surfaced, no content, no approval sheet)",
    async () => {
      const cdpPort = await bootApp();

      const path = "/home/user/.pi/agent/sessions/some-session.jsonl";
      // "read" is not gated by permission-gate.ts, and the sessions mount's
      // DENY policy (layer-policy.ts's layer2FromEntry / the sessions entry's
      // policy.layer2_read = false in the REAL mount snapshot built by
      // src-tauri/src/mount/snapshot.rs) throws synchronously from
      // LayerDispatcher.denyRead — there is no approval flow at all here, so
      // decisions is [] and no dialog should ever appear.
      const readResult = await runToolUse(cdpPort, "read", { path }, []);
      console.log("[extension-write-gate.spec] denied read result:", JSON.stringify(readResult));

      expect(readResult.strayDialogAfterDecisions).toBe(false);
      expect(readResult.status).toBe("error");
      expect(readResult.output ?? "").toContain("denied by layer-2 policy");
      // No JSONL session content ever reached the tool result.
      expect(readResult.output ?? "").not.toContain('"role"');
    },
    240_000,
  );
});
