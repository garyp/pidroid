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
