// Named page-script constants for Android spec evaluateInTarget() calls.
// Only scripts longer than ~5 lines live here; short one-liners stay inline.

/**
 * Wait for window.__pidroidTest.sendBash to become available (App.tsx wires it
 * up after the PiRpcClient is constructed), then run a bash command via Pi RPC
 * and return JSON-serialised result: { stdout, stderr, exitCode, runId }.
 *
 * Accepts a JSON-serialised { command, cwd? } object injected as the first
 * argument via template interpolation at the call site.
 */
export function makeSendBashScript(command: string, cwd?: string): string {
  const optsJson = JSON.stringify({ cwd });
  return `
(async () => {
  const deadline = Date.now() + 15000;
  while (Date.now() < deadline) {
    if (typeof window.__pidroidTest?.sendBash === 'function') break;
    await new Promise(r => setTimeout(r, 100));
  }
  if (typeof window.__pidroidTest?.sendBash !== 'function') {
    throw new Error('window.__pidroidTest.sendBash not available after 15s');
  }
  const opts = ${optsJson};
  const result = await window.__pidroidTest.sendBash(${JSON.stringify(command)}, opts.cwd ? { cwd: opts.cwd } : undefined);
  return JSON.stringify(result);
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
