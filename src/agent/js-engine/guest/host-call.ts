// Shared guest-side wrapper over the v2 host-call bridge installed by
// quickjs-engine.ts (installGlobals): metadata travels as JSON text, binary
// payloads as real ArrayBuffers. See the plan's "Wire formats".
export interface HostCallResult {
  meta: unknown;
  body?: ArrayBuffer;
}

type RawHostCall = (
  method: string,
  argsJson: string,
  ...buffers: ArrayBuffer[]
) => Promise<{ metaJson: string; body?: ArrayBuffer }>;

const RAW = (globalThis as unknown as { __pidroid_host_call: RawHostCall }).__pidroid_host_call;

export async function hostCall(
  method: string,
  args: unknown[],
  ...buffers: ArrayBuffer[]
): Promise<HostCallResult> {
  const res = await RAW(method, JSON.stringify(args), ...buffers);
  return { meta: JSON.parse(res.metaJson) as unknown, body: res.body };
}

/** Tight ArrayBuffer copy of any bytes-like value (for host-call buffer args). */
export function toTightArrayBuffer(data: Uint8Array): ArrayBuffer {
  return data.buffer.slice(data.byteOffset, data.byteOffset + data.byteLength) as ArrayBuffer;
}
