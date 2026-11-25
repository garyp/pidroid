import test from "node:test";
import assert from "node:assert/strict";
import { build } from "esbuild";
import { pathToFileURL } from "node:url";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const dir = fs.mkdtempSync(path.join(os.tmpdir(), "host-"));
const out = path.join(dir, "host.mjs");
await build({ entryPoints: ["src/host.ts"], outfile: out, format: "esm", bundle: true, platform: "neutral" });
const { hostCall } = await import(pathToFileURL(out).href);

test("hostCall encodes args and decodes the result", async () => {
  let seen;
  globalThis.__host = { echo: async (json) => { seen = json; return json; } };
  const v = await hostCall("echo", { b: new Uint8Array([0, 255]), n: 5n, u: undefined });
  assert.equal(seen, '{"b":{"$b64":"AP8="},"n":{"$bigint":"5"}}');
  assert.deepEqual(v, { b: new Uint8Array([0, 255]), n: 5n });
});

test("hostCall propagates host rejections", async () => {
  globalThis.__host = { fail: async () => { throw new Error("SqlError: x"); } };
  await assert.rejects(hostCall("fail", null), { message: "SqlError: x" });
});

test("hostCall rejects unknown host functions", async () => {
  globalThis.__host = {};
  await assert.rejects(hostCall("nope", null), /BadHandle/);
});
