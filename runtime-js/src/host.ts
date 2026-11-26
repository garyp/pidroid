// Typed access to the Rust host functions installed as
// globalThis.__host.<name>(json, bufs): Promise<[json, bufs]>. Arguments and results cross the boundary as one
// message (JSON plus raw byte buffers), encoded by boundary.ts.
import { decode, encode } from "./boundary.ts";

type HostTable = Record<string, (json: string, bufs: Uint8Array[]) => Promise<[string, Uint8Array[]]>>;

export async function hostCall<T>(name: string, args: unknown): Promise<T> {
  const host = (globalThis as { __host?: HostTable }).__host;
  const fn = host?.[name];
  if (typeof fn !== "function") throw new Error(`BadHandle: unknown host function ${name}`);
  const [json, bufs] = await fn(...encode(args));
  return decode(json, bufs) as T;
}
