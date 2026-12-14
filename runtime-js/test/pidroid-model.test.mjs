// `pidroid:model`: `providerFetch` tags each request with the provider id egress attributes it by.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode, PIDROID_MODULES } from "../build-plugin.mjs";

async function loadModel() {
  const out = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-model-")), "out.mjs");
  await bundleNode({ contents: 'export { bind } from "./src/pidroid/model.ts";\n', out });
  return import(pathToFileURL(out).href);
}

/** Replaces the global fetch with a recorder for the duration of `fn`. */
async function withFetch(fn) {
  const real = globalThis.fetch;
  const seen = [];
  globalThis.fetch = async (input, init) => (seen.push({ input, init }), new Response("ok"));
  try {
    await fn(seen);
  } finally {
    globalThis.fetch = real;
  }
}

test("model_module_exports", () => {
  assert.deepEqual(PIDROID_MODULES.model, ["ext", "providerFetch"]);
});

test("provider_fetch_sets_tag", async () => {
  const { bind } = await loadModel();
  const m = bind("acme");
  assert.equal(m.ext, "acme");
  await withFetch(async seen => {
    const f = m.providerFetch("ext-acme");
    await f("https://api.example.com/v1", { method: "POST", headers: { authorization: "Bearer k", "x-pidroid-provider": "ext-other" }, body: "b" });
    await f(new Request("https://api.example.com/v2", { headers: { "x-keep": "1" } }));
    const [a, b] = seen.map(s => new Headers(s.init.headers));
    assert.equal(a.get("x-pidroid-provider"), "ext-acme");
    assert.equal(a.get("authorization"), "Bearer k");
    assert.equal(seen[0].init.method, "POST");
    assert.equal(seen[0].init.body, "b");
    assert.equal(b.get("x-pidroid-provider"), "ext-acme");
    assert.equal(b.get("x-keep"), "1");
  });
});

test("provider_fetch_refuses_non_ext_id", async () => {
  const { bind } = await loadModel();
  for (const id of ["tinfoil", "", "EXT-x", undefined]) assert.throws(() => bind("acme").providerFetch(id), TypeError);
});
