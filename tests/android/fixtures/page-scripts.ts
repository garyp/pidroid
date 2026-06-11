// Named page-script constants for Android spec evaluateInTarget() calls.
// Only scripts longer than ~5 lines live here; short one-liners stay inline.

/**
 * Page-script expression that is true once App.tsx has finished wiring the
 * worker-routed test-seam helpers (sendPrompt, sendBash, sendSetModel,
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
 * Run a bash command via Pi RPC through window.__pidroidTest.sendBash and
 * return JSON-serialised result: { stdout, stderr, exitCode, runId }.
 *
 * The test seam pre-installs sendBash as a stub that REJECTS with
 * "called before PiRpcClient was ready" until App.tsx swaps in the real
 * worker-routed implementation, so a `typeof === 'function'` poll passes
 * immediately and does not actually wait (nightly run #62 failed exactly
 * this way). Instead, call sendBash and retry on that specific rejection
 * until the real implementation is wired. Works in both in-process and
 * service-transport modes (unlike polling isWorkerReady, which only the
 * in-process path sets).
 *
 * Accepts a JSON-serialised { command, cwd? } object injected as the first
 * argument via template interpolation at the call site.
 */
export function makeSendBashScript(command: string, cwd?: string): string {
  const optsJson = JSON.stringify({ cwd });
  return `
(async () => {
  const deadline = Date.now() + 15000;
  const opts = ${optsJson};
  let lastErr;
  while (Date.now() < deadline) {
    if (typeof window.__pidroidTest?.sendBash !== 'function') {
      await new Promise(r => setTimeout(r, 100));
      continue;
    }
    try {
      const result = await window.__pidroidTest.sendBash(${JSON.stringify(command)}, opts.cwd ? { cwd: opts.cwd } : undefined);
      return JSON.stringify(result);
    } catch (err) {
      if (!String(err).includes('before PiRpcClient was ready')) throw err;
      lastErr = err;
      await new Promise(r => setTimeout(r, 200));
    }
  }
  throw new Error('sendBash still stubbed after 15s: ' + String(lastErr));
})()
`.trim();
}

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
