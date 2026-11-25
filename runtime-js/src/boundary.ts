// The only JS module that encodes/decodes host-boundary values.
// bytes -> {"$b64"}, bigint -> {"$bigint"}, undefined dropped.
const B64 = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

function bytesToB64(b: Uint8Array): string {
  let out = "";
  for (let i = 0; i < b.length; i += 3) {
    const n = (b[i] << 16) | ((b[i + 1] ?? 0) << 8) | (b[i + 2] ?? 0);
    out += B64[(n >> 18) & 63] + B64[(n >> 12) & 63];
    out += i + 1 < b.length ? B64[(n >> 6) & 63] : "=";
    out += i + 2 < b.length ? B64[n & 63] : "=";
  }
  return out;
}

/** Base64 digit of each ASCII code, -1 for any other character. */
const B64_DIGIT = new Int8Array(128).fill(-1);
for (let i = 0; i < 64; i++) B64_DIGIT[B64.charCodeAt(i)] = i;

/**
 * Decodes four characters per step through `B64_DIGIT` (`charCodeAt`, no per-character `indexOf`): this runs in
 * the host-call CPU slice, at about 0.1 s per MiB in QuickJS. Trailing `=` are dropped; a final group of one
 * character yields no byte.
 */
function b64ToBytes(s: string): Uint8Array {
  let end = s.length;
  while (end > 0 && s.charCodeAt(end - 1) === 61) end--;
  const out = new Uint8Array(Math.floor((end * 6) / 8));
  const digit = B64_DIGIT;
  // `chars` collects every code: one above 127 indexes past `digit` (`undefined`) and is refused below.
  let bad = 0, chars = 0, j = 0, i = 0;
  for (const full = end - (end % 4); i < full; i += 4) {
    const c0 = s.charCodeAt(i), c1 = s.charCodeAt(i + 1), c2 = s.charCodeAt(i + 2), c3 = s.charCodeAt(i + 3);
    chars |= c0 | c1 | c2 | c3;
    const a = digit[c0], b = digit[c1], c = digit[c2], d = digit[c3];
    bad |= a | b | c | d;
    const n = (a << 18) | (b << 12) | (c << 6) | d;
    out[j++] = n >> 16;
    out[j++] = (n >> 8) & 255;
    out[j++] = n & 255;
  }
  let n = 0;
  for (let k = i; k < end; k++) {
    const code = s.charCodeAt(k);
    chars |= code;
    bad |= digit[code];
    n = (n << 6) | digit[code];
  }
  if (chars > 127) bad = -1;
  if (bad < 0) throw new Error("invalid base64");
  const rest = end - i;
  if (rest === 2) out[j] = n >> 4;
  if (rest === 3) {
    out[j] = n >> 10;
    out[j + 1] = (n >> 2) & 255;
  }
  return out;
}

export function encode(value: unknown): string {
  return JSON.stringify(value, function (this: any, key: string, v: unknown) {
    const raw = this[key];
    if (raw instanceof Uint8Array) return { $b64: bytesToB64(raw) };
    if (raw instanceof ArrayBuffer) return { $b64: bytesToB64(new Uint8Array(raw)) };
    if (typeof raw === "bigint") return { $bigint: raw.toString() };
    return v;
  });
}

export function decode(json: string): any {
  return JSON.parse(json, (_k, v) => {
    if (v && typeof v === "object" && !Array.isArray(v)) {
      const keys = Object.keys(v);
      if (keys.length === 1) {
        if (keys[0] === "$b64" && typeof v.$b64 === "string") return b64ToBytes(v.$b64);
        if (keys[0] === "$bigint" && typeof v.$bigint === "string") return BigInt(v.$bigint);
      }
    }
    return v;
  });
}
