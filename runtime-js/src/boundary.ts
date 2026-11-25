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

function b64ToBytes(s: string): Uint8Array {
  const clean = s.replace(/=+$/, "");
  const out = new Uint8Array(Math.floor((clean.length * 6) / 8));
  let acc = 0, bits = 0, j = 0;
  for (const ch of clean) {
    const v = B64.indexOf(ch);
    if (v < 0) throw new Error("invalid base64");
    acc = (acc << 6) | v;
    bits += 6;
    if (bits >= 8) {
      bits -= 8;
      out[j++] = (acc >> bits) & 255;
      acc &= (1 << bits) - 1;
    }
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
