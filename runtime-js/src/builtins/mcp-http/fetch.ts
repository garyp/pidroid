// The call-naming fetch (plan 2e Task 5, decision 3). A `fetch` names the tool call it belongs to by its `signal` (plan
// 2c, owner answer 8; the shim follows an `AbortSignal.any`'s sources to the one bound call, `globals.js` L1286–1330),
// but pi-mcp sends every request with its transport's own signal (`streamable-http.js` L344–346; `client.js` L544), so
// a `tools/call` would name no call. This wrapper adds the calling tool's signal to the `tools/call` request whose tool
// and arguments match a call in progress. It only names the call to Rust: Rust parses the body itself and checks the
// `tools/call` as `call /mcp/<server>/<tool>` with its real arguments (Task 4), whatever this names. pi-coding-agent has no
// equivalent: its permission checks run in-process.
import type { McpFetch } from "@earendil-works/pi-mcp";

/** The key of a call: its tool and its arguments as JSON (pi-mcp sends `JSON.stringify` of the same object). */
const keyOf = (tool: string, args: unknown): string => `${tool}\0${JSON.stringify(args)}`;

/** The key of the `tools/call` request `body` is, if it is one. */
function toolsCallKey(body: string): string | undefined {
  let msg: unknown;
  try {
    msg = JSON.parse(body);
  } catch {
    return undefined;
  }
  if (msg === null || typeof msg !== "object" || Array.isArray(msg)) return undefined;
  const { method, params } = msg as { method?: unknown; params?: { name?: unknown; arguments?: unknown } };
  if (method !== "tools/call" || params === null || typeof params !== "object" || typeof params.name !== "string") {
    return undefined;
  }
  return keyOf(params.name, params.arguments ?? {});
}

export function createCallNamingFetch(base: McpFetch): {
  fetch: McpFetch;
  during<T>(tool: string, args: object, signal: AbortSignal, run: () => Promise<T>): Promise<T>;
} {
  /** The signals of the calls in progress, by key, oldest first. */
  const calls = new Map<string, AbortSignal[]>();
  /** Stands in for a missing `init.signal`; never aborts. */
  const never = new AbortController().signal;
  return {
    fetch(input, init) {
      const key = typeof init?.body === "string" ? toolsCallKey(init.body) : undefined;
      // Two calls in progress with the same tool and arguments: the oldest is named (either asks for the same thing).
      const registered = key === undefined ? undefined : calls.get(key)?.[0];
      if (registered === undefined) return base(input, init);
      return base(input, { ...init, signal: AbortSignal.any([init?.signal ?? never, registered]) });
    },
    async during(tool, args, signal, run) {
      const key = keyOf(tool, args);
      const list = calls.get(key) ?? [];
      list.push(signal);
      calls.set(key, list);
      try {
        return await run();
      } finally {
        list.splice(list.indexOf(signal), 1);
        if (list.length === 0 && calls.get(key) === list) calls.delete(key);
      }
    },
  };
}
