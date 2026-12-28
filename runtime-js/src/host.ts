// Typed access to the Rust host functions, which Rust installs as
// globalThis.__host.<name>(json, bufs): Promise<[json, bufs]>. Arguments and results cross the boundary as one
// message (JSON plus raw byte buffers), encoded by boundary.ts.
//
// This module takes the table off `globalThis` as it loads, which is while the bundle loads, before any extension:
// later code reaches the host only through the bundle's modules (Rust checks at start that `__host` is gone). JS is
// not a hard boundary until the Phase 4 process split; Rust still authorizes every host call.
import { decode, encode } from "./boundary.ts";

export type HostTable = Record<string, (json: string, bufs: Uint8Array[]) => Promise<[string, Uint8Array[]]>>;

let HOST = (globalThis as { __host?: HostTable }).__host;
delete (globalThis as { __host?: HostTable }).__host;

type TakeBody = (response: Response) => number | undefined;
const takeOpenBody = (globalThis as { __pidroidTakeBody?: TakeBody }).__pidroidTakeBody;
delete (globalThis as { __pidroidTakeBody?: TakeBody }).__pidroidTakeBody;

/**
 * The id of `response`'s body for a host function that reads it in Rust, and `response` then counts as read. The
 * signal of its `fetch` no longer closes it: the host call must take it, or `fetch_abort` close it. `undefined` when
 * `response` has no body of `fetch`'s that nobody has begun to read.
 */
export function takeBody(response: Response): number | undefined {
  return takeOpenBody?.(response);
}

/**
 * The smoke suite's seam (`src/smoke.ts`, in a sandbox runtime that has no host functions): replaces the table this
 * module calls and returns the one it had, so the suite can run the bundle's own `hostCall` against a recording host
 * and put the table back. Only code inside the bundle can reach it; Rust still authorizes every real host call.
 */
export function swapHost(table: HostTable | undefined): HostTable | undefined {
  const before = HOST;
  HOST = table;
  return before;
}

export async function hostCall<T>(name: string, args: unknown): Promise<T> {
  const fn = HOST?.[name];
  if (typeof fn !== "function") throw new Error(`BadHandle: unknown host function ${name}`);
  const [json, bufs] = await fn(...encode(args));
  return decode(json, bufs) as T;
}

/**
 * `hostCall`, rejecting with `signal`'s reason as soon as `signal` aborts. A host call of a tool call may wait on the
 * user's approval card in Rust (plan 2c Task 4); an aborted call (Stop, the runtime closing) must not wait for that.
 * The call carries an `abortId`, and an abort sends `broker_abort` with it: Rust stops waiting and cancels the card,
 * so a later answer runs nothing (while the runtime closes, Rust keeps the card for the call's rerun). `args` must be
 * a plain object.
 */
export async function hostCallUntil<T>(name: string, args: Record<string, unknown>, signal: AbortSignal | undefined): Promise<T> {
  if (signal === undefined) return hostCall<T>(name, args);
  signal.throwIfAborted();
  const abortId = crypto.randomUUID();
  const call = hostCall<T>(name, { ...args, abortId });
  return new Promise<T>((resolve, reject) => {
    const onAbort = () => {
      hostCall("broker_abort", { id: abortId }).catch(() => undefined);
      reject(signal.reason);
    };
    signal.addEventListener("abort", onAbort, { once: true });
    call.then(
      v => {
        signal.removeEventListener("abort", onAbort);
        resolve(v);
      },
      e => {
        signal.removeEventListener("abort", onAbort);
        reject(e);
      },
    );
  });
}
