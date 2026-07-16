// Named page-script constants for Android spec evaluateInTarget() calls.
// Only scripts longer than ~5 lines live here; short one-liners stay inline.

/**
 * Page-script expression that is true once App.tsx has finished wiring the
 * worker-routed test-seam helpers (sendPrompt, sendSetModel,
 * writeOPFS, getCommands, ...).
 *
 * Do NOT gate on `typeof window.__pidroidTest.<method> === 'function'`:
 * src/test-seam.ts pre-installs every worker-routed method as a stub
 * function that rejects with "called before PiRpcClient was ready", so a
 * typeof check passes before wiring and the subsequent call fails (nightly
 * runs #62/#63 failed exactly this way). `serviceMode` is absent from the
 * stub object and assigned (true/false) by both the service and in-process
 * wiring paths in App.tsx, so its presence is the wiring-complete signal
 * regardless of transport mode.
 */
export const SEAM_WIRED_EXPR =
  "typeof window.__pidroidTest?.serviceMode === 'boolean'";

/**
 * In-process WASM re-compile probe. Compiles the same module URL N times in a
 * row within a single WebView process (no app restart) and reports each
 * compile's wall-clock ms plus whether the underlying fetch was served from the
 * HTTP cache (via the Response's `headers`/timing is not exposed, so we only
 * time compile). If V8's in-memory code cache (and/or the HTTP cache) is
 * working for this serving path, run 2+ should be markedly faster than run 1.
 *
 * Runs in the main WebView's V8 isolate (the CDP "page" target), which is a
 * different isolate from the agent worker but shares the same process HTTP
 * cache and exercises the identical compileStreaming(fetch("/wasm/<name>"))
 * path. A no-speedup result here means the response is fundamentally not
 * cacheable on this WebView — so no persistent (cross-restart) cache is
 * possible either, regardless of headers.
 */
export function makeWasmRecompileProbe(name: string, runs = 3): string {
  return `
(async () => {
  const url = ${JSON.stringify(`/wasm/${name}`)};
  const times = [];
  for (let i = 0; i < ${runs}; i++) {
    const t0 = performance.now();
    await WebAssembly.compileStreaming(fetch(url));
    times.push(Number((performance.now() - t0).toFixed(1)));
  }
  return JSON.stringify({ url, times });
})()
`.trim();
}

/**
 * Clicks the Sessions tab and waits for the Pi RPC list_sessions response to
 * settle, then resolves with "no-sessions" or "has-sessions". Used by
 * boot.spec.ts to verify the Pi RPC round-trip without eval-inside-worker.
 */
export const POLL_FOR_SESSIONS_RESULT = `
(async () => {
  const findClient = () => {
    return new Promise((resolve, reject) => {
      const deadline = Date.now() + 8000;
      (function poll() {
        const sessionsBtn = [...document.querySelectorAll('button.tab')]
          .find(b => b.textContent.trim() === 'Sessions');
        if (sessionsBtn) { sessionsBtn.click(); return resolve(true); }
        if (Date.now() > deadline) return reject(new Error('Sessions tab not mounted'));
        setTimeout(poll, 100);
      })();
    });
  };
  await findClient();
  const deadline = Date.now() + 12000;
  while (Date.now() < deadline) {
    const text = document.body.innerText || '';
    if (text.includes('No sessions yet')) return 'no-sessions';
    if (document.querySelectorAll('.session-row').length > 0) return 'has-sessions';
    await new Promise(r => setTimeout(r, 200));
  }
  throw new Error('listSessions did not resolve');
})()
`.trim();

/**
 * Drive a `javascript` tool call end-to-end through the real agent loop:
 * submit a MOCK_TOOL_USE sentinel prompt through the real Chat editor (same
 * DOM-keystroke mechanism as a2ui-phase2.spec.ts's SUBMIT_SLASH_COMMAND, and
 * the same mechanism the browser E2E javascript-tool.spec.ts uses via
 * Playwright), wait for the permission-gate ApprovalSheet, decide it, then
 * poll the tool-call block (`.msg-tool-call` — see ToolCallBlock.tsx) until
 * its `.tool-status` leaves "pending", and return
 * `{ status, output, stdout, stderr, returnValue }`. `output` is the whole
 * `.tool-output` container's text once expanded (or `null` if the block never
 * settled); `stdout`/`stderr`/`returnValue` are the javascript tool's distinct
 * sub-sections (`.tool-stdout`/`.tool-stderr`/`.tool-returnvalue`), each `null`
 * when absent (e.g. the error path renders only flat text in `.tool-output`).
 *
 * `decision` matches ApprovalSheet's buttons: "Allow once" | "Always for
 * this session" | "Deny".
 *
 * Submits through the real editor (matching the browser E2E javascript-tool
 * spec's approach) rather than window.__pidroidTest.sendPrompt() — not
 * because sendPrompt is broken (it isn't: confirmed by a throwaway
 * experiment that sendPrompt + a credential set shows the exact same
 * ApprovalSheet with no editor interaction at all, and session-resume.spec.ts
 * uses it successfully) but because it's a more representative test: real
 * users always go through the editor, and this exercises that whole path
 * (keystroke → React state → Pi RPC) rather than skipping straight to the
 * RPC layer. An earlier debugging pass mistakenly attributed a "thinking
 * forever" hang to sendPrompt itself — the actual cause was a missing
 * provider credential (see bootApp() below), unrelated to which submission
 * path is used.
 */
export function makeSendJsToolScript(
  code: string,
  opts: { timeout?: number; decision?: "Allow once" | "Always for this session" | "Deny" } = {},
): string {
  const sentinel = `[MOCK_TOOL_USE:javascript:${JSON.stringify({ code, timeout: opts.timeout })}]`;
  const decision = opts.decision ?? "Allow once";
  return `
(async () => {
  const sleep = (ms) => new Promise(r => setTimeout(r, ms));
  const sentinel = ${JSON.stringify(sentinel)};
  const decisionLabel = ${JSON.stringify(decision)};

  // Locate the chat composer textarea by its placeholder (prefix match) —
  // same lookup as a2ui-phase2.spec.ts's FIND_EDITOR_SNIPPET.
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
  // dispatch input, then Enter — same as SUBMIT_SLASH_COMMAND.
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

  // Wait for the permission-gate ApprovalSheet and decide it.
  {
    const deadline = Date.now() + 30000;
    let sheet;
    while (Date.now() < deadline) {
      sheet = document.querySelector('[role="dialog"].approval-sheet');
      if (sheet) break;
      await sleep(100);
    }
    if (!sheet) {
      // Diagnostic-rich failure: did the tool run ungated already? What
      // dialogs/roles exist? Surfaces enough to root-cause without another
      // blind CI round-trip.
      const toolBlocks = [...document.querySelectorAll('.msg-tool-call')].map(b => ({
        name: b.querySelector('.tool-name')?.textContent || null,
        status: b.querySelector('.tool-status')?.textContent || null,
      }));
      const dialogs = [...document.querySelectorAll('[role]')].map(el => ({
        role: el.getAttribute('role'),
        className: el.className,
      }));
      throw new Error(
        'permission-gate ApprovalSheet did not appear. toolBlocks=' + JSON.stringify(toolBlocks) +
        ' dialogs=' + JSON.stringify(dialogs) +
        ' bodyText=' + JSON.stringify((document.body.innerText || '').slice(0, 500)),
      );
    }
    const button = [...sheet.querySelectorAll('button')]
      .find(b => b.textContent.trim() === decisionLabel);
    if (!button) throw new Error('ApprovalSheet button not found: ' + decisionLabel);
    button.click();
  }

  // Poll the javascript tool-call block until it leaves "pending".
  let status = null;
  let block = null;
  {
    const deadline = Date.now() + 90000;
    while (Date.now() < deadline) {
      const blocks = [...document.querySelectorAll('.msg-tool-call')]
        .filter(b => (b.querySelector('.tool-name')?.textContent || '').includes('javascript'));
      block = blocks[blocks.length - 1];
      if (block) {
        status = block.querySelector('.tool-status')?.textContent || null;
        if (status && status !== 'pending') break;
      }
      await sleep(250);
    }
  }
  if (!block) return JSON.stringify({ status: null, output: null, stdout: null, stderr: null, returnValue: null });

  // Expand the block (if collapsed) so .tool-output is in the DOM, then read it.
  const toggle = block.querySelector('button');
  if (toggle && toggle.getAttribute('aria-expanded') === 'false') {
    toggle.click();
    await sleep(100);
  }
  // Sub-sections drop their "stdout"/"stderr"/"return value" label (first
  // child div) so the caller gets just the channel's text.
  const sectionText = (sel) => {
    const el = block.querySelector(sel);
    if (!el) return null;
    const label = el.querySelector('div');
    if (label) label.remove();
    return el.textContent ?? null;
  };
  const output = block.querySelector('.tool-output')?.textContent ?? null;
  const stdout = sectionText('.tool-stdout');
  const stderr = sectionText('.tool-stderr');
  const returnValue = sectionText('.tool-returnvalue');
  return JSON.stringify({ status, output, stdout, stderr, returnValue });
})()
`.trim();
}

/**
 * Drive a `javascript` tool call end-to-end through the real agent loop,
 * INCLUDING a guest fetch() that crosses the net_fetch per-origin approval
 * gate — i.e. TWO sequential ApprovalSheet dialogs, not one:
 *   1. The javascript-tool gate ("Approve tool call") — same gate
 *      makeSendJsToolScript above decides, always "Allow once" here since
 *      the tool gate itself isn't this driver's subject.
 *   2. The net_fetch platform-approval gate ("Permission required"),
 *      surfaced mid-run when the guest's fetch() throws a NeedsApproval
 *      error (src/agent/pi-rpc-server.ts's withApproval). This sheet only
 *      appears because the guest program actually calls fetch(); a program
 *      with no fetch() never triggers it, which is why
 *      makeSendJsToolScript's single-gate handling is insufficient here.
 *
 * Both sheets render via the same <ApprovalSheet role="dialog"
 * class="approval-sheet"> component (see src/ui/ApprovalSheet.tsx) so they
 * are distinguished by their title text (#approval-sheet-title), not by
 * structure — mirrors how tests/e2e/javascript-fetch-journey.spec.ts tells
 * them apart via containText assertions on the Playwright side.
 *
 * `netDecision` matches ApprovalSheet's buttons and applies ONLY to the
 * second (net_fetch) sheet: "Allow once" | "Always for this session" |
 * "Deny".
 */
export function makeSendJsToolFetchScript(
  code: string,
  opts: { timeout?: number; netDecision: "Allow once" | "Always for this session" | "Deny" },
): string {
  const sentinel = `[MOCK_TOOL_USE:javascript:${JSON.stringify({ code, timeout: opts.timeout })}]`;
  const netDecisionLabel = opts.netDecision;
  return `
(async () => {
  const sleep = (ms) => new Promise(r => setTimeout(r, ms));
  const sentinel = ${JSON.stringify(sentinel)};
  const netDecisionLabel = ${JSON.stringify(netDecisionLabel)};

  // Locate the chat composer textarea by its placeholder (prefix match) —
  // same lookup as makeSendJsToolScript above.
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
  // dispatch input, then Enter — same as makeSendJsToolScript above.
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

  // Wait for an ApprovalSheet whose title text contains titleSubstr, click
  // the button matching decisionLabel, then wait for THAT sheet to be
  // removed from the DOM before returning. The "wait for gone" step matters:
  // without it, a still-mounted (closing) reference to the FIRST sheet could
  // be mistaken for the SECOND sheet by a subsequent decideSheet() call,
  // since both render through the identical [role="dialog"].approval-sheet
  // selector.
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
    const button = [...sheet.querySelectorAll('button')]
      .find(b => b.textContent.trim() === decisionLabel);
    if (!button) throw new Error('ApprovalSheet button not found: ' + decisionLabel + ' (sheet titled "' + titleSubstr + '")');
    button.click();
    const goneDeadline = Date.now() + 8000;
    while (document.body.contains(sheet) && Date.now() < goneDeadline) {
      await sleep(50);
    }
  }

  // Gate 1: the javascript-tool permission gate.
  await decideSheet('Approve tool call', 'Allow once', 30000);

  // Gate 2: the net_fetch per-origin platform-approval gate — only appears
  // because the guest program calls fetch().
  await decideSheet('Permission required', netDecisionLabel, 30000);

  // Poll the javascript tool-call block until it leaves "pending" — same
  // polling/extraction logic as makeSendJsToolScript above.
  let status = null;
  let block = null;
  {
    const deadline = Date.now() + 90000;
    while (Date.now() < deadline) {
      const blocks = [...document.querySelectorAll('.msg-tool-call')]
        .filter(b => (b.querySelector('.tool-name')?.textContent || '').includes('javascript'));
      block = blocks[blocks.length - 1];
      if (block) {
        status = block.querySelector('.tool-status')?.textContent || null;
        if (status && status !== 'pending') break;
      }
      await sleep(250);
    }
  }
  if (!block) return JSON.stringify({ status: null, output: null, stdout: null, stderr: null, returnValue: null });

  const toggle = block.querySelector('button');
  if (toggle && toggle.getAttribute('aria-expanded') === 'false') {
    toggle.click();
    await sleep(100);
  }
  const sectionText = (sel) => {
    const el = block.querySelector(sel);
    if (!el) return null;
    const label = el.querySelector('div');
    if (label) label.remove();
    return el.textContent ?? null;
  };
  const output = block.querySelector('.tool-output')?.textContent ?? null;
  const stdout = sectionText('.tool-stdout');
  const stderr = sectionText('.tool-stderr');
  const returnValue = sectionText('.tool-returnvalue');
  return JSON.stringify({ status, output, stdout, stderr, returnValue });
})()
`.trim();
}

/**
 * Start a fresh chat session by clicking the Sessions tab, then "+ New
 * session" (SessionsView.tsx), then waiting for navigation back to Chat
 * (the editor textarea reappearing).
 *
 * Required between two makeSendJsToolScript() calls in the same test: the
 * mock LLM's MOCK_TOOL_USE sentinel is single-use *per conversation* — once
 * any tool_result exists anywhere in the message history, later sentinels
 * are echoed instead of triggering a new tool_use (see
 * src/stubs/llm-fetch-mock.ts's hasToolResult check). A second sentinel in
 * the *same* session therefore never re-triggers the javascript tool. The
 * underlying JsEngineManager instance (keyed by cwd, not session id) is
 * unaffected by starting a new session — it's the same worker/manager the
 * agent worker already owns — so this still proves respawn "on the same
 * agent" per SC2's intent, just via a fresh conversation.
 */
export const START_NEW_SESSION_SCRIPT = `
(async () => {
  const sleep = (ms) => new Promise(r => setTimeout(r, ms));
  const findByText = (tag, text) =>
    [...document.querySelectorAll(tag)].find(el => el.textContent.trim() === text);

  const sessionsTab = await (async () => {
    const deadline = Date.now() + 10000;
    while (Date.now() < deadline) {
      const btn = findByText('button', 'Sessions');
      if (btn) return btn;
      await sleep(100);
    }
    throw new Error('Sessions tab button not found');
  })();
  sessionsTab.click();
  await sleep(300);

  const newSessionButton = await (async () => {
    const deadline = Date.now() + 10000;
    while (Date.now() < deadline) {
      const btn = [...document.querySelectorAll('button')]
        .find(b => b.textContent.includes('New session'));
      if (btn) return btn;
      await sleep(100);
    }
    throw new Error('"+ New session" button not found');
  })();
  newSessionButton.click();

  // Wait for navigation back to Chat (editor textarea reappears).
  const deadline = Date.now() + 10000;
  while (Date.now() < deadline) {
    const editor = [...document.querySelectorAll('textarea')]
      .find(t => (t.placeholder || '').startsWith('Type a message'));
    if (editor) return 'new-session-ready';
    await sleep(100);
  }
  throw new Error('did not navigate back to Chat after starting a new session');
})()
`.trim();
