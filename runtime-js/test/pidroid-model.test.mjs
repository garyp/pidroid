// `pidroid:model`: `providerFetch` tags each request with the provider id egress attributes it by; `providerKey` gives
// an extension its own provider's key placeholder while the key is stored.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode, PIDROID_MODULES } from "../build-plugin.mjs";

async function loadModel() {
  const out = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-model-")), "out.mjs");
  await bundleNode({
    contents: 'export { bind, notifyKeys, setKeyLookup, setToolHost } from "./src/pidroid/model.ts";\nexport { ProviderSet } from "./src/providers.ts";\n',
    out,
  });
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
  assert.deepEqual(PIDROID_MODULES.model, ["ext", "providerFetch", "providerKey", "onKeyChange", "setTools"]);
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

test("provider_key_is_the_declaring_extensions_placeholder_while_stored", async () => {
  const { bind, setKeyLookup, ProviderSet } = await loadModel();
  const set = new ProviderSet();
  setKeyLookup((ext, id) => set.extensionPlaceholder(ext, id));
  const placeholder = "pidroid-secret:provider-ext-acme";
  const acme = bind("acme");
  assert.equal(acme.providerKey("ext-acme"), undefined, "nothing listed yet");
  set.apply([{ id: "ext-acme", kind: "extension", ext: "acme", name: "Acme", placeholder }]);
  assert.equal(acme.providerKey("ext-acme"), placeholder);
  // Another extension does not get it, nor a provider that is not declared.
  assert.equal(bind("other").providerKey("ext-acme"), undefined);
  assert.equal(acme.providerKey("ext-nope"), undefined);
  // The key removed: no placeholder.
  set.apply([{ id: "ext-acme", kind: "extension", ext: "acme", name: "Acme" }]);
  assert.equal(acme.providerKey("ext-acme"), undefined);
  assert.throws(() => acme.providerKey("openai"), TypeError);
});

test("onKeyChange_hears_the_boot_state_and_each_flip", async () => {
  const { bind, notifyKeys, setKeyLookup } = await loadModel();
  let has = false;
  setKeyLookup(() => (has ? "pidroid-secret:provider-ext-acme" : undefined));
  const heard = [];
  bind("acme").onKeyChange("ext-acme", v => heard.push(v));
  assert.throws(() => bind("acme").onKeyChange("acme", () => {}), TypeError);
  notifyKeys(true);
  notifyKeys(false);
  has = true;
  notifyKeys(false);
  notifyKeys(false);
  has = false;
  notifyKeys(false);
  notifyKeys(true);
  assert.deepEqual(heard, [false, true, false, false]);
  setKeyLookup(() => undefined);
});

test("setTools_hands_the_list_to_the_runtime_with_the_extension_name", async () => {
  const { bind, setToolHost } = await loadModel();
  const calls = [];
  setToolHost((ext, tools) => calls.push([ext, tools]));
  bind("acme").setTools([{ name: "t" }]);
  bind("acme").setTools([]);
  assert.deepEqual(calls, [["acme", [{ name: "t" }]], ["acme", []]]);
  setToolHost(() => undefined);
});
