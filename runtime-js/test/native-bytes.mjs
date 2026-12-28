// The natives behind `pidroid:bytes` (core/runtime/src/shims/bytes.rs) for Node tests, over pako and `node:crypto`.
// The real ones are tested in the runtime, in core/pidroid-core/tests/bytes.rs.
import crypto from "node:crypto";
import { createRequire } from "node:module";
import zlib from "node:zlib";

const require = createRequire(import.meta.url);
const inflate = require("pako/lib/zlib/inflate.js");
const ZStream = require("pako/lib/zlib/zstream.js");

const PUSH_OUTPUT_MAX = 4 << 20;
const range = (b, start, end) => {
  if (![start, end].every(Number.isInteger) || start < 0 || start > end || end > b.length) throw new RangeError("bad range");
};

class NativeInflater {
  used = 0;
  done = false;
  #z = new ZStream();
  #closed = false;
  #bad;
  constructor(zlibHeader) {
    inflate.inflateInit2(this.#z, zlibHeader ? 15 : -15);
  }
  push(input, start, end, max) {
    this.used = 0;
    if (this.#closed) throw new TypeError("closed");
    range(input, start, end);
    if (!(max > 0) || (max !== Infinity && !Number.isInteger(max))) throw new RangeError("bad range");
    if (this.#bad) throw new TypeError(this.#bad);
    if (this.done) return new Uint8Array(0);
    const z = this.#z;
    const out = new Uint8Array(Math.min(max, PUSH_OUTPUT_MAX));
    Object.assign(z, { input, next_in: start, avail_in: end - start, output: out, next_out: 0, avail_out: out.length });
    for (let status = 0; !this.done && z.avail_out > 0; ) {
      const [had, room] = [z.avail_in, z.avail_out];
      status = inflate.inflate(z, 0);
      if (status === 1) this.done = true;
      else if (status !== 0 && status !== -5) {
        this.#bad = `inflate: ${z.msg || status}`;
        throw new TypeError(this.#bad);
      } else if (z.avail_in === had && z.avail_out === room) break;
    }
    this.used = z.next_in - start;
    return out.slice(0, z.next_out);
  }
  reset() {
    if (this.#closed) throw new TypeError("closed");
    inflate.inflateReset(this.#z);
    // pako's reset forgets the size of its window but not the window, and then uses it as one of no size.
    this.#z.state.window = null;
    this.done = false;
    this.used = 0;
    this.#bad = undefined;
  }
  close() {
    this.#closed = true;
    this.done = false;
    this.used = 0;
  }
}

class NativeHasher {
  #hash;
  constructor(algorithm) {
    if (algorithm !== "SHA-1" && algorithm !== "SHA-256") throw new TypeError(`unsupported digest algorithm: ${algorithm}`);
    this.#hash = crypto.createHash(algorithm.replace("-", ""));
  }
  update(data) {
    if (!this.#hash) throw new TypeError("closed");
    this.#hash.update(data);
  }
  finish() {
    if (!this.#hash) throw new TypeError("closed");
    const sum = new Uint8Array(this.#hash.digest());
    this.#hash = undefined;
    return sum;
  }
}

/** Puts them on `globalThis.__native`, beside what a test has there. */
export function installNativeBytes() {
  globalThis.__native = {
    ...globalThis.__native,
    inflater: zlibHeader => new NativeInflater(zlibHeader),
    hasher: algorithm => new NativeHasher(algorithm),
    crc32(data, start, end, seed) {
      range(data, start, end);
      return zlib.crc32(data.subarray(start, end), seed);
    },
  };
}
