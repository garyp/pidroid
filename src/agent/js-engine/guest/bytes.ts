// Shared byte-concatenation helper for the guest Blob/FormData surface.
// Always allocates a fresh backing Uint8Array and copies every chunk into it
// — deliberately no single-chunk shortcut that would return a caller's chunk
// by reference. Blob construction relies on this to snapshot byte content at
// construction time (a Blob must not alias a caller's mutable
// ArrayBuffer/typed-array — see blob.ts). Pure function, unit-tested
// indirectly via blob.ts/formdata.ts's own tests, and bundled for QuickJS via
// the `?guest` esbuild plugin (see vite.config.ts) same as its callers.
export function concatBytes(chunks: Uint8Array[]): Uint8Array {
  let total = 0;
  for (const c of chunks) total += c.length;
  const out = new Uint8Array(total);
  let offset = 0;
  for (const c of chunks) {
    out.set(c, offset);
    offset += c.length;
  }
  return out;
}
