// Hand-rolled base64<->bytes and UTF-8<->string codecs for the QuickJS guest,
// which lacks atob/btoa/TextEncoder/TextDecoder. Pure functions — unit-tested
// directly in Node (tests/fetch-guest-codecs.test.ts) and bundled into the
// guest payload by the `?guest` esbuild plugin (see vite.config.ts). Logic is
// preserved verbatim from the original injected source; only types were added.

const B64 = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const B64_REVERSE: Record<string, number> = (() => {
  const m: Record<string, number> = {};
  for (let i = 0; i < B64.length; i++) m[B64[i]] = i;
  return m;
})();

export function bytesToBase64(bytes: Uint8Array): string {
  let out = "";
  for (let i = 0; i < bytes.length; i += 3) {
    const b0 = bytes[i],
      b1 = bytes[i + 1],
      b2 = bytes[i + 2];
    out += B64[b0 >> 2];
    out += B64[((b0 & 3) << 4) | (b1 === undefined ? 0 : b1 >> 4)];
    out += b1 === undefined ? "=" : B64[((b1 & 15) << 2) | (b2 === undefined ? 0 : b2 >> 6)];
    out += b2 === undefined ? "=" : B64[b2 & 63];
  }
  return out;
}

export function base64ToBytes(str: string): Uint8Array {
  const s = str.replace(/[^A-Za-z0-9+/]/g, "");
  const out = new Uint8Array((s.length * 3) >> 2);
  let p = 0;
  for (let i = 0; i < s.length; i += 4) {
    const c0 = B64_REVERSE[s[i]],
      c1 = B64_REVERSE[s[i + 1]],
      c2 = B64_REVERSE[s[i + 2]],
      c3 = B64_REVERSE[s[i + 3]];
    out[p++] = (c0 << 2) | (c1 >> 4);
    if (s[i + 2] !== undefined) out[p++] = ((c1 & 15) << 4) | (c2 >> 2);
    if (s[i + 3] !== undefined) out[p++] = ((c2 & 3) << 6) | c3;
  }
  return out.subarray(0, p);
}

export function utf8Encode(str: string): Uint8Array {
  const bytes: number[] = [];
  for (let i = 0; i < str.length; i++) {
    let c = str.charCodeAt(i);
    if (c >= 0xd800 && c <= 0xdbff && i + 1 < str.length) {
      const c2 = str.charCodeAt(i + 1);
      if (c2 >= 0xdc00 && c2 <= 0xdfff) {
        c = 0x10000 + ((c - 0xd800) << 10) + (c2 - 0xdc00);
        i++;
      }
    }
    if (c < 0x80) bytes.push(c);
    else if (c < 0x800) bytes.push(0xc0 | (c >> 6), 0x80 | (c & 0x3f));
    else if (c < 0x10000) bytes.push(0xe0 | (c >> 12), 0x80 | ((c >> 6) & 0x3f), 0x80 | (c & 0x3f));
    else
      bytes.push(
        0xf0 | (c >> 18),
        0x80 | ((c >> 12) & 0x3f),
        0x80 | ((c >> 6) & 0x3f),
        0x80 | (c & 0x3f),
      );
  }
  return new Uint8Array(bytes);
}

/**
 * Strict UTF-8 decode for fs.readFile(path, "utf8"): throws TypeError on any
 * malformed sequence (continuation errors, overlong forms, surrogates,
 * > U+10FFFF) instead of producing mojibake — matching web_fetch's
 * reject-non-UTF-8 policy (binary-bridge design § 4.4). utf8Decode (lossy)
 * remains for the WHATWG fetch text() surface.
 */
export function utf8DecodeStrict(bytes: Uint8Array): string {
  const fail = (at: number): never => {
    throw new TypeError(
      "invalid UTF-8 at byte offset " + at + " — read the file without an encoding to get its raw bytes",
    );
  };
  let out = "";
  let i = 0;
  while (i < bytes.length) {
    const start = i;
    const b0 = bytes[i++];
    if (b0 < 0x80) {
      out += String.fromCharCode(b0);
      continue;
    }
    let cp: number;
    let need: number;
    let min: number;
    if ((b0 & 0xe0) === 0xc0) { cp = b0 & 0x1f; need = 1; min = 0x80; }
    else if ((b0 & 0xf0) === 0xe0) { cp = b0 & 0x0f; need = 2; min = 0x800; }
    else if ((b0 & 0xf8) === 0xf0) { cp = b0 & 0x07; need = 3; min = 0x10000; }
    else return fail(start);
    if (i + need > bytes.length) return fail(start);
    for (let k = 0; k < need; k++) {
      const b = bytes[i++];
      if ((b & 0xc0) !== 0x80) return fail(start);
      cp = (cp << 6) | (b & 0x3f);
    }
    if (cp < min || cp > 0x10ffff || (cp >= 0xd800 && cp <= 0xdfff)) return fail(start);
    if (cp > 0xffff) {
      const v = cp - 0x10000;
      out += String.fromCharCode(0xd800 + (v >> 10), 0xdc00 + (v & 0x3ff));
    } else {
      out += String.fromCharCode(cp);
    }
  }
  return out;
}

export function utf8Decode(bytes: Uint8Array): string {
  let out = "",
    i = 0;
  while (i < bytes.length) {
    const b = bytes[i++];
    let cp: number;
    if (b < 0x80) cp = b;
    else if (b < 0xe0) cp = ((b & 0x1f) << 6) | (bytes[i++] & 0x3f);
    else if (b < 0xf0) cp = ((b & 0x0f) << 12) | ((bytes[i++] & 0x3f) << 6) | (bytes[i++] & 0x3f);
    else
      cp =
        ((b & 0x07) << 18) |
        ((bytes[i++] & 0x3f) << 12) |
        ((bytes[i++] & 0x3f) << 6) |
        (bytes[i++] & 0x3f);
    if (cp > 0xffff) {
      cp -= 0x10000;
      out += String.fromCharCode(0xd800 + (cp >> 10), 0xdc00 + (cp & 0x3ff));
    } else out += String.fromCharCode(cp);
  }
  return out;
}
