// Typed access to the Rust host functions, which Rust installs as
// globalThis.__host.<name>(json, bufs): Promise<[json, bufs]>. Arguments and results cross the boundary as one
// message (JSON plus raw byte buffers), encoded by boundary.ts.
//
// This module takes the table off `globalThis` as it loads, which is while the bundle loads, before any extension:
// later code reaches the host only through the bundle's modules (Rust checks at start that `__host` is gone). JS is
// not a hard boundary until the Phase 4 process split; Rust still authorizes every host call.
import { decode, encode } from "./boundary.ts";

type HostTable = Record<string, (json: string, bufs: Uint8Array[]) => Promise<[string, Uint8Array[]]>>;

const HOST = (globalThis as { __host?: HostTable }).__host;
delete (globalThis as { __host?: HostTable }).__host;

export async function hostCall<T>(name: string, args: unknown): Promise<T> {
  const fn = HOST?.[name];
  if (typeof fn !== "function") throw new Error(`BadHandle: unknown host function ${name}`);
  const [json, bufs] = await fn(...encode(args));
  return decode(json, bufs) as T;
}

/**
 * `hostCall`, rejecting with `signal`'s reason as soon as `signal` aborts. A host call of a tool call may wait on the
 * user's approval card in Rust (plan 2c Task 4); an aborted call (Stop, the runtime closing) must not wait for that.
 * Rust ends the wait itself when the call ends; a result that arrives later is dropped.
 */
export async function hostCallUntil<T>(name: string, args: unknown, signal: AbortSignal | undefined): Promise<T> {
  if (signal === undefined) return hostCall<T>(name, args);
  signal.throwIfAborted();
  const call = hostCall<T>(name, args);
  return new Promise<T>((resolve, reject) => {
    const onAbort = () => reject(signal.reason);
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
