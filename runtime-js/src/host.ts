// Typed access to the Rust host functions installed as globalThis.__host.<name>(json): Promise<string>.
// Arguments and results cross the boundary as one JSON string, encoded by boundary.ts.
import { decode, encode } from "./boundary.ts";

type HostTable = Record<string, (json: string) => Promise<string>>;

export async function hostCall<T>(name: string, args: unknown): Promise<T> {
  const host = (globalThis as { __host?: HostTable }).__host;
  const fn = host?.[name];
  if (typeof fn !== "function") throw new Error(`BadHandle: unknown host function ${name}`);
  return decode(await fn(encode(args))) as T;
}
