import test from "node:test";
import assert from "node:assert/strict";
import { build } from "esbuild";
import { pathToFileURL } from "node:url";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { installFakeHost, useHost } from "./fake-host.mjs";

const dir = fs.mkdtempSync(path.join(os.tmpdir(), "host-"));
const out = path.join(dir, "host.mjs");
await build({ entryPoints: ["src/host.ts"], outfile: out, format: "esm", bundle: true, platform: "neutral" });
installFakeHost();
const { hostCall } = await import(pathToFileURL(out).href);

test("hostCall encodes args and decodes the result", async () => {
  let seen;
  useHost({ echo: async (json, bufs) => { seen = [json, bufs]; return [json, bufs]; } });
  const b = new Uint8Array([0, 255]);
  const v = await hostCall("echo", { b, n: 5n, u: undefined, more: [new Uint8Array([1])] });
  assert.equal(seen[0], '{"b":{"$buf":0},"n":{"$bigint":"5"},"more":[{"$buf":1}]}');
  assert.equal(seen[1].length, 2);
  assert.equal(seen[1][0], b);
  assert.deepEqual(v, { b: new Uint8Array([0, 255]), n: 5n, more: [new Uint8Array([1])] });
});

test("hostCall propagates host rejections", async () => {
  useHost({ fail: async () => { throw new Error("SqlError: x"); } });
  await assert.rejects(hostCall("fail", null), { message: "SqlError: x" });
});

test("host.ts takes the host table off globalThis as it loads", () => {
  assert.equal("__host" in globalThis, false);
});

test("hostCall rejects unknown host functions", async () => {
  useHost({});
  await assert.rejects(hostCall("nope", null), /BadHandle/);
});
