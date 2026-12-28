// The only JS module that encodes/decodes host-boundary values. A host message is JSON plus an ordered list of
// byte buffers: bytes -> {"$buf": index}, bigint -> {"$bigint"}, undefined dropped. No base64 crosses.

// `JSON.stringify` calls `toJSON` before the replacer sees a value, and a `Buffer`'s turns it into an array of
// numbers, many times its size on the heap. So such a view is swapped for a plain one over the same bytes first.
function plain(v: unknown): unknown {
  return v instanceof Uint8Array && typeof (v as { toJSON?: unknown }).toJSON === "function"
    ? new Uint8Array(v.buffer, v.byteOffset, v.byteLength)
    : v;
}

/** `value` as `[json, bufs]`: each `Uint8Array` (any view) or `ArrayBuffer` becomes `{"$buf": i}`, in first-seen order. */
export function encode(value: unknown): [string, Uint8Array[]] {
  const bufs: Uint8Array[] = [];
  const json = JSON.stringify(plain(value), function (this: any, key: string, v: unknown) {
    const raw = this[key];
    if (raw instanceof Uint8Array) return { $buf: bufs.push(raw) - 1 };
    if (raw instanceof ArrayBuffer) return { $buf: bufs.push(new Uint8Array(raw)) - 1 };
    if (typeof raw === "bigint") return { $bigint: raw.toString() };
    if (!v || typeof v !== "object") return v;
    // The replacer sees a container before its children, so this is where they can be swapped, in a copy.
    let copy: any;
    for (const k of Object.keys(v)) {
      const child = (v as any)[k];
      const p = plain(child);
      if (p !== child) (copy ??= Array.isArray(v) ? v.slice() : { ...v })[k] = p;
    }
    return copy ?? v;
  });
  return [json, bufs];
}

/**
 * The value of `[json, bufs]`. `{"$buf": i}` is `bufs[i]` only when it is the object's one key, `i` is an index into
 * `bufs` and no earlier tag of the message took it; anything else stays a plain object.
 */
export function decode(json: string, bufs: readonly Uint8Array[] = []): any {
  const taken = new Set<number>();
  return JSON.parse(json, (_k, v) => {
    if (v && typeof v === "object" && !Array.isArray(v)) {
      const keys = Object.keys(v);
      if (keys.length === 1) {
        const i = v.$buf;
        if (keys[0] === "$buf" && Number.isInteger(i) && i >= 0 && i < bufs.length && !taken.has(i)) {
          taken.add(i);
          return bufs[i];
        }
        if (keys[0] === "$bigint" && typeof v.$bigint === "string") return BigInt(v.$bigint);
      }
    }
    return v;
  });
}
