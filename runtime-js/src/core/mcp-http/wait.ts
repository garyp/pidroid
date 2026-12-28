// When the `mcp-http` built-in tries servers that are not connected again (plan 2e Task 6, decision 5): the wait of
// `tool_search` and `codemode` (upstream's `tool_call` wait, pi-coding-agent 1.8.0 `dist/extensions/mcp/index.js`
// L1042–1069, `waitForServers` L503–524, `DEFAULT_STARTUP_WAIT_MS` L40) and the background reconnect when the
// `mcp_servers` section renders. Apart from the servers it is given, it reads only `Date.now()` and `setTimeout`, so a
// Node test can drive it with fake timers (test/mcp-http.test.mjs).

/** How long `tool_search` or `codemode` waits for a server that is not connected (upstream `DEFAULT_STARTUP_WAIT_MS`). */
export const MCP_WAIT_MS = 10_000;
/** Least time between two waits for one server, and between background reconnects of a failed one. */
export const MCP_RETRY_GAP_MS = 30_000;

/** A listed server as the wait sees it. */
export type WaitTarget = {
  /** The connection's state: `connecting`, `connected`, `failed` or `closed`. */
  readonly state: string;
  /** When the last connect attempt started (`Date.now()`). */
  lastAttempt: number;
  /** When a reaching tool last waited for it. */
  lastWait: number;
  /** Starts a connect attempt, or joins the one in progress; resolves or rejects when it ends. */
  attempt(): Promise<void>;
};

/**
 * Each server that is not connected, and was not waited for in the last `MCP_RETRY_GAP_MS`, gets one more attempt,
 * waited for at most `MCP_WAIT_MS` or until `signal` aborts. A server that stays down does not block the caller.
 */
export async function waitForServers(servers: Iterable<WaitTarget>, signal: AbortSignal | undefined): Promise<void> {
  const now = Date.now();
  const attempts: Promise<void>[] = [];
  for (const s of servers) {
    if (s.state === "connected" || now - s.lastWait < MCP_RETRY_GAP_MS) continue;
    s.lastWait = now;
    attempts.push(s.attempt().catch(() => {}));
  }
  if (attempts.length === 0 || signal?.aborted) return;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let onAbort: (() => void) | undefined;
  await Promise.race([
    Promise.all(attempts),
    new Promise<void>(resolve => {
      timer = setTimeout(resolve, MCP_WAIT_MS);
    }),
    new Promise<void>(resolve => {
      onAbort = resolve;
      signal?.addEventListener("abort", onAbort, { once: true });
    }),
  ]);
  clearTimeout(timer);
  if (onAbort) signal?.removeEventListener("abort", onAbort);
}

/** Servers that failed, with their last attempt more than `MCP_RETRY_GAP_MS` ago, try again in the background. */
export function reconnectFailed(servers: Iterable<WaitTarget>): void {
  const now = Date.now();
  for (const s of servers) {
    if (s.state === "failed" && now - s.lastAttempt >= MCP_RETRY_GAP_MS) void s.attempt().catch(() => {});
  }
}
