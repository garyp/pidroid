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
  assert.deepEqual(decode(encode(v)), v);
});

test("encode drops undefined", () => {
  assert.deepEqual(JSON.parse(encode({ a: 1, u: undefined })), { a: 1 });
  assert.deepEqual(JSON.parse(encode([1, undefined])), [1, null]);
});

test("$b64 decodes like Buffer at every tail length and refuses non-base64", () => {
  for (let len = 0; len <= 9; len++) {
    for (let v = 0; v < 256; v += 17) {
      const bytes = Uint8Array.from({ length: len }, (_, i) => (v + i * 85) & 255);
      const b64 = Buffer.from(bytes).toString("base64");
      assert.deepEqual(decode(JSON.stringify({ $b64: b64 })), bytes);
      assert.deepEqual(decode(JSON.stringify({ $b64: b64.replace(/=+$/, "") })), bytes);
    }
  }
  for (const bad of ["AB=C", "AÁBC", "ABŁC", "AB-C", "ABCÁ"]) {
    assert.throws(() => decode(JSON.stringify({ $b64: bad })), /invalid base64/, bad);
  }
});
