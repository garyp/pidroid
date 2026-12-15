import { sha256 } from "@noble/hashes/sha2.js";
import { bytesToHex } from "@noble/hashes/utils.js";
import { unavailable } from "./_u.ts";
const u = unavailable("crypto");
export const randomUUID = u;

const utf8 = new TextEncoder();

/**
 * `createHash("sha256").update(...).digest("hex")` only, for pi-mcp's `createMcpToolName` (`naming.js` L19), which hashes
 * long tool names synchronously. Anything else throws, as the other shims do.
 */
export function createHash(algorithm: "sha256"): { update(data: string | Uint8Array): ReturnType<typeof createHash>; digest(encoding: "hex"): string } {
  if (algorithm !== "sha256") throw new Error(`node:crypto createHash(${algorithm}) unavailable in PiDroid`);
  const hash = sha256.create();
  const h = {
    update(data: string | Uint8Array) {
      hash.update(typeof data === "string" ? utf8.encode(data) : data);
      return h;
    },
    digest(encoding: "hex") {
      if (encoding !== "hex") throw new Error(`node:crypto createHash(${encoding}) unavailable in PiDroid`);
      return bytesToHex(hash.digest());
    },
  };
  return h;
}

// ---- ECDSA P-256 verify (synchronous) ----
//
// TEE quote verifiers such as `@phala/dcap-qvl` (Intel TDX/SGX quotes) check about 34 ECDSA P-256 / SHA-256
// signatures per quote through `createVerify`, `createPublicKey` and `crypto.verify`, all synchronous, so
// `crypto.subtle` cannot serve them. These run over `ring` in Rust (`p256PointFromSpki`, `p256VerifyDer` in
// core/runtime/src/shims/webcrypto.rs). Signatures are DER (Node's default `dsaEncoding`); any other algorithm, curve or
// key type throws, as the rest of this shim does.

type Native = {
  p256PointFromSpki(der: Uint8Array): Uint8Array;
  p256VerifyDer(point: Uint8Array, data: Uint8Array, sig: Uint8Array): boolean;
};

/** The runtime's Rust natives (`globalThis.__native`, installed by core/runtime/src/shims); absent outside it. */
function native(): Native {
  const n = (globalThis as { __native?: Partial<Native> }).__native;
  if (typeof n?.p256VerifyDer !== "function" || typeof n.p256PointFromSpki !== "function") {
    throw new Error("node:crypto verify unavailable in PiDroid");
  }
  return n as Native;
}

/** The uncompressed point (`04 || x || y`) behind each public KeyObject. */
const points = new WeakMap<object, Uint8Array>();

export interface JsonWebKey {
  kty?: string;
  crv?: string;
  x?: string;
  y?: string;
  [k: string]: unknown;
}

/** An ECDSA P-256 public key, as `crypto.createPublicKey` returns it. */
export class KeyObject {
  readonly type = "public";
  readonly asymmetricKeyType = "ec";
  readonly asymmetricKeyDetails = { namedCurve: "prime256v1" };
  constructor(point: Uint8Array) {
    points.set(this, point);
  }
}

type BinaryLike = string | ArrayBufferView | ArrayBuffer;
const bytesOf = (data: BinaryLike, what: string): Uint8Array => {
  if (typeof data === "string") return utf8.encode(data);
  if (data instanceof ArrayBuffer) return new Uint8Array(data);
  if (ArrayBuffer.isView(data)) return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
  throw new TypeError(`node:crypto: ${what} must be a string, ArrayBuffer or ArrayBufferView`);
};

const fromBase64 = (b64: string, what: string): Uint8Array => {
  let bin: string;
  try {
    bin = atob(b64.replace(/-/g, "+").replace(/_/g, "/"));
  } catch {
    throw new TypeError(`node:crypto: ${what} is not valid base64`);
  }
  return Uint8Array.from(bin, (c) => c.charCodeAt(0));
};

/** The DER inside a single `-----BEGIN PUBLIC KEY-----` block. */
function pemToSpki(pem: string): Uint8Array {
  const m = /^\s*-----BEGIN ([A-Z ]+)-----([A-Za-z0-9+/=\s]*)-----END \1-----\s*$/.exec(pem);
  if (m === null) throw new TypeError("node:crypto createPublicKey: not a PEM block");
  if (m[1] !== "PUBLIC KEY") throw new Error(`node:crypto createPublicKey(${m[1]}) unavailable in PiDroid`);
  return fromBase64(m[2].replace(/\s+/g, ""), "the PEM body");
}

function pointFromJwk(jwk: JsonWebKey): Uint8Array {
  if (jwk.kty !== "EC" || jwk.crv !== "P-256" || typeof jwk.x !== "string" || typeof jwk.y !== "string") {
    throw new Error("node:crypto createPublicKey: only EC P-256 JWKs are available in PiDroid");
  }
  const x = fromBase64(jwk.x, "jwk.x");
  const y = fromBase64(jwk.y, "jwk.y");
  if (x.length !== 32 || y.length !== 32) throw new TypeError("node:crypto createPublicKey: bad P-256 JWK coordinates");
  const point = new Uint8Array(65);
  point[0] = 0x04;
  point.set(x, 1);
  point.set(y, 33);
  return point;
}

function pointFromSpki(der: Uint8Array): Uint8Array {
  try {
    return native().p256PointFromSpki(der);
  } catch (e) {
    const msg = e instanceof Error ? e.message : String(e);
    if (msg.includes("unavailable in PiDroid")) throw e;
    throw new Error(`node:crypto createPublicKey: invalid P-256 public key (${msg})`);
  }
}

/**
 * `createPublicKey` for an ECDSA P-256 key as SPKI (PEM text, or DER bytes) or JWK. `input` is the key itself or
 * Node's `{ key, format, type }` form; a `KeyObject` is returned as it is.
 */
export function createPublicKey(input: unknown): KeyObject {
  if (input instanceof KeyObject) return input;
  let key = input;
  let format: string | undefined;
  if (typeof input === "object" && input !== null && !ArrayBuffer.isView(input) && !(input instanceof ArrayBuffer)) {
    const o = input as { key?: unknown; format?: string; type?: string };
    if (o.key !== undefined) {
      key = o.key;
      format = o.format;
      if (o.type !== undefined && o.type !== "spki") throw new Error(`node:crypto createPublicKey(type ${o.type}) unavailable in PiDroid`);
    }
  }
  if (key instanceof KeyObject) return key;
  if (format === "jwk" || (format === undefined && typeof key === "object" && key !== null && !ArrayBuffer.isView(key) && !(key instanceof ArrayBuffer))) {
    if (typeof key !== "object" || key === null) throw new TypeError("node:crypto createPublicKey: a JWK must be an object");
    return new KeyObject(pointFromJwk(key as JsonWebKey));
  }
  if (typeof key === "string" || ArrayBuffer.isView(key) || key instanceof ArrayBuffer) {
    const bytes = bytesOf(key as BinaryLike, "key");
    // PEM text may follow ASCII whitespace; DER starts with 0x30.
    let start = 0;
    while (start < bytes.length && (bytes[start] === 0x20 || (bytes[start] >= 0x09 && bytes[start] <= 0x0d))) start++;
    const isPem = new TextDecoder().decode(bytes.subarray(start, start + 10)) === "-----BEGIN";
    if (format === "der" || (format === undefined && !isPem && typeof key !== "string")) return new KeyObject(pointFromSpki(bytes));
    if (format !== undefined && format !== "pem") throw new Error(`node:crypto createPublicKey(format ${format}) unavailable in PiDroid`);
    return new KeyObject(pointFromSpki(pemToSpki(typeof key === "string" ? key : new TextDecoder().decode(bytes))));
  }
  throw new TypeError("node:crypto createPublicKey: unsupported key");
}

/** The point of a key as `verify` takes it: a KeyObject, PEM or DER, a JWK, `{ key }`, or dcap-qvl's `{ _pem }` stand-in. */
function verifyKeyPoint(key: unknown): Uint8Array {
  if (key instanceof KeyObject) return points.get(key)!;
  if (typeof key === "object" && key !== null) {
    const o = key as { key?: unknown; _isCustomKey?: boolean; _pem?: unknown; dsaEncoding?: string; padding?: unknown; saltLength?: unknown };
    if (o.dsaEncoding !== undefined && o.dsaEncoding !== "der") {
      throw new Error(`node:crypto verify(dsaEncoding ${o.dsaEncoding}) unavailable in PiDroid`);
    }
    if (o.padding !== undefined || o.saltLength !== undefined) throw new Error("node:crypto verify(RSA options) unavailable in PiDroid");
    if (o._isCustomKey && typeof o._pem === "string") return points.get(createPublicKey(o._pem))!;
    if (o.key !== undefined) {
      const { dsaEncoding: _d, padding: _p, saltLength: _s, ...rest } = o;
      return points.get(createPublicKey(rest))!;
    }
  }
  return points.get(createPublicKey(key))!;
}

const sha256Name = /^(rsa-)?sha-?256$/i;
function requireSha256(algorithm: unknown, fn: string): void {
  if (typeof algorithm !== "string" || !sha256Name.test(algorithm)) {
    throw new Error(`node:crypto ${fn}(${String(algorithm)}) unavailable in PiDroid`);
  }
}

function verifyDer(data: Uint8Array, key: unknown, signature: unknown): boolean {
  if (typeof signature === "string") throw new TypeError("node:crypto verify: the signature must be bytes");
  const point = verifyKeyPoint(key);
  return native().p256VerifyDer(point, data, bytesOf(signature as BinaryLike, "signature"));
}

/** `crypto.verify("sha256", data, key, signature)`: ECDSA P-256 over SHA-256 with a DER signature. No callback form. */
export function verify(algorithm: string, data: BinaryLike, key: unknown, signature: ArrayBufferView | ArrayBuffer): boolean {
  requireSha256(algorithm, "verify");
  if (arguments.length > 4) throw new Error("node:crypto verify with a callback unavailable in PiDroid");
  return verifyDer(bytesOf(data, "data"), key, signature);
}

export interface Verify {
  update(data: BinaryLike, inputEncoding?: string): Verify;
  verify(key: unknown, signature: ArrayBufferView | ArrayBuffer, signatureEncoding?: undefined): boolean;
}

/** `crypto.createVerify("SHA256")`: collects the signed bytes, then checks a DER ECDSA P-256 signature. */
export function createVerify(algorithm: string): Verify {
  requireSha256(algorithm, "createVerify");
  const chunks: Uint8Array[] = [];
  const v: Verify = {
    update(data, inputEncoding) {
      if (typeof data === "string" && inputEncoding !== undefined && inputEncoding !== "utf8" && inputEncoding !== "utf-8") {
        throw new Error(`node:crypto createVerify().update(${inputEncoding}) unavailable in PiDroid`);
      }
      chunks.push(bytesOf(data, "data").slice());
      return v;
    },
    verify(key, signature, signatureEncoding) {
      if (signatureEncoding !== undefined) throw new Error("node:crypto createVerify().verify(signatureEncoding) unavailable in PiDroid");
      let n = 0;
      for (const c of chunks) n += c.length;
      const all = new Uint8Array(n);
      let off = 0;
      for (const c of chunks) {
        all.set(c, off);
        off += c.length;
      }
      return verifyDer(all, key, signature);
    },
  };
  return v;
}

export default { randomUUID, createHash, createPublicKey, createVerify, verify, KeyObject };
