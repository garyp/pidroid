import test from "node:test";
import assert from "node:assert/strict";
import { build } from "esbuild";
import { pathToFileURL } from "node:url";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

// boundary.ts is TypeScript; transpile it on the fly so the test needs no extra tooling.
const dir = fs.mkdtempSync(path.join(os.tmpdir(), "boundary-"));
const out = path.join(dir, "boundary.mjs");
await build({ entryPoints: ["src/boundary.ts"], outfile: out, format: "esm", bundle: true, platform: "neutral" });
const { encode, decode } = await import(pathToFileURL(out).href);

test("roundtrip", () => {
  const v = { b: new Uint8Array([0, 255]), n: 2n ** 60n, s: "é", z: null };
  assert.deepEqual(decode(...encode(v)), v);
});

test("encode drops undefined", () => {
  assert.deepEqual(JSON.parse(encode({ a: 1, u: undefined })[0]), { a: 1 });
  assert.deepEqual(JSON.parse(encode([1, undefined])[0]), [1, null]);
});

test("encode collects buffers in first-seen order, views and ArrayBuffers alike", () => {
  const u8 = Uint8Array.from({ length: 256 }, (_, i) => i);
  const ab = new ArrayBuffer(3);
  const sub = u8.subarray(1, 3);
  const [json, bufs] = encode({ a: u8, b: [ab, sub], c: { d: u8 } });
  assert.equal(json, '{"a":{"$buf":0},"b":[{"$buf":1},{"$buf":2}],"c":{"d":{"$buf":3}}}');
  assert.equal(bufs.length, 4);
  assert.equal(bufs[0], u8);
  assert.ok(bufs[1] instanceof Uint8Array && bufs[1].buffer === ab);
  assert.equal(bufs[2], sub);
  assert.equal(bufs[3], u8);
  const back = decode(json, bufs);
  assert.deepEqual(back.b[1], new Uint8Array([1, 2]));
  assert.deepEqual(back.b[0], new Uint8Array(3));
});

test("buffer tag edge cases decode as plain objects", () => {
  const bufs = [new Uint8Array([7])];
  assert.deepEqual(decode('{"$buf":5}', bufs), { $buf: 5 });
  assert.deepEqual(decode('{"$buf":0,"x":1}', bufs), { $buf: 0, x: 1 });
  assert.deepEqual(decode('{"$buf":"0"}', bufs), { $buf: "0" });
  assert.deepEqual(decode('{"$buf":-1}', bufs), { $buf: -1 });
  assert.deepEqual(decode('{"$buf":0.5}', bufs), { $buf: 0.5 });
  assert.deepEqual(decode('[{"$buf":0},{"$buf":0}]', bufs), [new Uint8Array([7]), { $buf: 0 }]);
  assert.deepEqual(decode('{"$buf":0}'), { $buf: 0 });
});
