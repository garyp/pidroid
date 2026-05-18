// Named page-script constants for Android spec evaluateInTarget() calls.
// Only scripts longer than ~5 lines live here; short one-liners stay inline.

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
