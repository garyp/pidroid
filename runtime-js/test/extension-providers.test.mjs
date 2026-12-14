// Extension model providers in the runtime: `installExtension`'s and `installBuiltin`'s Provider exports checked
// against the manifest's ids, and `ProviderSet` registering them only while Rust's list names them.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";

async function bundleAndImport(contents) {
  const out = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-extprov-")), "out.mjs");
  await bundleNode({ contents, out });
  return import(pathToFileURL(out).href);
}

installFakeHost();
useHost({});
const m = await bundleAndImport(
  'export * from "./src/extensions.ts";\n' +
    'export { ProviderSet, isProvider, customProvider } from "./src/providers.ts";\n' +
    'export { installBuiltin } from "./src/builtins/install.ts";\n' +
    'export { Stamp } from "./src/builtins/stamp/index.ts";\n' +
    'export { createRegistry, defineExtension, defineTool } from "@earendil-works/pi-durable";\n' +
    'export { envApiKeyAuth } from "@earendil-works/pi-ai";\n' +
    'export { createProvider } from "@earendil-works/pi-ai/models";\n' +
    'export { obj } from "@earendil-works/pi-schema";\n',
);

/** A provider `id` with one chat model, resolving its stored key. */
function provider(id, { name = id, modelProvider = id, modelId = "m1" } = {}) {
  const base = { provider: modelProvider, baseUrl: "https://enclave.example", cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 } };
  return m.createProvider({
    id,
    name,
    baseUrl: "https://enclave.example",
    auth: { apiKey: m.envApiKeyAuth(id, ["UNUSED_KEY"]) },
    models: [{ ...base, id: modelId, name: "M1", api: "openai-completions", reasoning: false, input: ["text"], contextWindow: 4096, maxTokens: 1024 }],
    api: { stream: () => { throw new Error("not called"); }, streamSimple: () => { throw new Error("not called"); } },
  });
}

const extension = name => m.defineExtension({ name, tools: [] });
const entryNamed = (name, id, opts) => ({ default: extension(name), p: provider(id, opts) });
const entry = (name, ...ids) => ({ default: extension(name), ...Object.fromEntries(ids.map((id, i) => [`p${i}`, provider(id)])) });
const listed = (id, ext, extra = {}) => ({ id, kind: "extension", ext, name: id, ...extra });

/** A booted registry and provider set. */
function boot() {
  const registry = m.createRegistry();
  registry.install(m.Stamp);
  m.bindRegistry(registry, m.Stamp);
  const set = new m.ProviderSet();
  m.bindProviders(set);
  return { registry, set };
}

const modelIds = set => set.models.getModels().map(x => `${x.provider}/${x.id}`);

test("provider_exports_must_match_manifest", () => {
  const { registry, set } = boot();
  set.apply([listed("ext-a", "demo")]);
  assert.deepEqual(m.installExtension("demo", "1.0.0", [entry("demo", "ext-a")], {}, ["ext-a"]), { tools: [], providers: ["ext-a"] });
  assert.deepEqual(modelIds(set), ["ext-a/m1"]);
  const refused = [
    [[entry("demo")], ["ext-a"], /declares provider "ext-a" but does not export it/],
    [[entry("demo", "ext-a", "ext-b")], ["ext-a"], /exports provider "ext-b", which its manifest does not declare/],
    [[entry("demo", "ext-a", "ext-a")], ["ext-a"], /more than once/],
    [[entry("demo", "ext-a")], [], /exports provider "ext-a", which its manifest does not declare/],
  ];
  for (const [entries, ids, message] of refused) {
    assert.throws(() => m.installExtension("demo", "2.0.0", entries, {}, ids), { message: message });
  }
  // The refused versions changed nothing: 1.0.0's provider is still the one registered.
  assert.deepEqual(modelIds(set), ["ext-a/m1"]);
  assert.equal(set.models.getProvider("ext-a").name, "ext-a");
  assert.equal(registry.snapshot().extension("demo") !== undefined, true);
});

test("extension_provider_registered_only_when_listed", () => {
  const { set } = boot();
  m.installExtension("demo", "1.0.0", [entry("demo", "ext-a")], {}, ["ext-a"]);
  // Offered, not listed: nothing registers.
  assert.deepEqual(modelIds(set), []);
  // Listed under another extension, or without the `ext-` prefix: nothing registers.
  set.apply([listed("ext-a", "other")]);
  assert.deepEqual(modelIds(set), []);
  set.apply([listed("a", "demo")]);
  assert.deepEqual(modelIds(set), []);
  set.apply([listed("ext-a", "demo")]);
  assert.deepEqual(modelIds(set), ["ext-a/m1"]);
  // An id the extension did not offer registers nothing.
  set.apply([listed("ext-a", "demo"), listed("ext-zzz", "demo")]);
  assert.deepEqual(modelIds(set), ["ext-a/m1"]);
  // Uninstalling withdraws it at once, even while still listed.
  m.uninstallExtension("demo");
  assert.deepEqual(modelIds(set), []);
});

test("disable_drops_provider_and_routes", () => {
  const { set } = boot();
  m.installExtension("demo", "1.0.0", [entry("demo", "ext-a")], {}, ["ext-a"]);
  set.apply([listed("ext-a", "demo", { placeholder: "pidroid-secret:provider-ext-a" })]);
  assert.deepEqual(modelIds(set), ["ext-a/m1"]);
  set.apply([]);
  assert.deepEqual(modelIds(set), []);
  assert.equal(set.models.getProvider("ext-a"), undefined);
  assert.equal(set.placeholder("ext-a"), undefined);
  // Listed again, it registers again.
  set.apply([listed("ext-a", "demo")]);
  assert.deepEqual(modelIds(set), ["ext-a/m1"]);
});

test("replacing_an_extension_swaps_its_provider", () => {
  const { set } = boot();
  set.apply([listed("ext-a", "demo"), listed("ext-b", "demo")]);
  m.installExtension("demo", "1.0.0", [entry("demo", "ext-a")], {}, ["ext-a"]);
  m.installExtension("demo", "2.0.0", [entry("demo", "ext-b")], {}, ["ext-b"]);
  assert.deepEqual(modelIds(set), ["ext-b/m1"]);
});

test("extension_provider_gets_placeholder_credential", async () => {
  const { set } = boot();
  m.installExtension("demo", "1.0.0", [entry("demo", "ext-a")], {}, ["ext-a"]);
  set.apply([listed("ext-a", "demo", { placeholder: "pidroid-secret:provider-ext-a" })]);
  const auth = await set.models.getAuth("ext-a");
  assert.equal(auth?.auth?.apiKey, "pidroid-secret:provider-ext-a");
  // A bad placeholder refuses the whole list.
  assert.throws(() => set.apply([listed("ext-a", "demo", { placeholder: "real-key" })]), /bad placeholder/);
  // Without a stored key, none resolves.
  set.apply([listed("ext-a", "demo")]);
  assert.equal(await set.models.getAuth("ext-a"), undefined);
});

test("builtin_providers_are_offered_and_checked", () => {
  const { registry, set } = boot();
  const pkg = ids => ({ version: "1.0.0", pidroid: { providers: Object.fromEntries(ids.map(id => [id, {}])) } });
  const ns = { Fixture: extension("fixture"), p: provider("ext-fixture") };
  m.installBuiltin(registry, "fixture", pkg(["ext-fixture"]), ns.Fixture, ns);
  set.apply([listed("ext-fixture", "fixture")]);
  assert.deepEqual(modelIds(set), ["ext-fixture/m1"]);
  assert.throws(() => m.installBuiltin(registry, "fixture2", pkg(["ext-fixture2"]), extension("fixture2"), {}), /does not export it/);
  assert.throws(() => m.installBuiltin(registry, "fixture3", pkg([]), extension("fixture3"), { p: provider("ext-x") }), /does not declare/);
});

test("is_provider_checks_shape", () => {
  assert.equal(m.isProvider(provider("ext-a")), true);
  assert.equal(m.isProvider(extension("x")), false);
  assert.equal(m.isProvider(null), false);
  assert.equal(m.isProvider({ id: "x", name: "x" }), false);
});

test("reinstall_registers_the_new_object", () => {
  const { set } = boot();
  set.apply([listed("ext-a", "demo")]);
  m.installExtension("demo", "1.0.0", [entryNamed("demo", "ext-a", { name: "one" })], {}, ["ext-a"]);
  assert.equal(set.models.getProvider("ext-a").name, "one");
  m.installExtension("demo", "2.0.0", [entryNamed("demo", "ext-a", { name: "two" })], {}, ["ext-a"]);
  assert.equal(set.models.getProvider("ext-a").name, "two");
});

test("registration_never_replaces_another_kind", () => {
  const { set } = boot();
  set.apply([{ id: "custom-a", kind: "custom", name: "a", baseUrl: "http://192.168.1.2/v1", models: [{ id: "m1" }] }]);
  // An extension provider offered under a custom provider's id, and listed under that id, does not take it over.
  const clash = provider("custom-a", { name: "intruder" });
  set.offerExtension("demo", [clash]);
  set.apply([
    { id: "custom-a", kind: "custom", name: "a", baseUrl: "http://192.168.1.2/v1", models: [{ id: "m1" }] },
    listed("custom-a", "demo"),
  ]);
  assert.equal(set.models.getProvider("custom-a").name, "a");
});

test("registered_provider_is_pinned_to_its_listed_id", async () => {
  const { set } = boot();
  let id = "ext-a";
  const inner = provider("ext-a", { modelProvider: "ext-a" });
  const moving = new Proxy(inner, { get: (t, k) => (k === "id" ? id : Reflect.get(t, k, t)) });
  set.offerExtension("demo", [moving]);
  id = "anthropic";
  set.apply([listed("ext-a", "demo", { placeholder: "pidroid-secret:provider-ext-a" })]);
  assert.equal(set.models.getProvider("ext-a")?.id, "ext-a");
  assert.equal((await set.models.getAuth("ext-a"))?.auth?.apiKey, "pidroid-secret:provider-ext-a");
  assert.equal(set.models.getProvider("anthropic"), undefined);
});

test("models_of_another_provider_are_dropped", () => {
  const { set } = boot();
  set.apply([listed("ext-a", "demo")]);
  const mixed = provider("ext-a", { modelProvider: "anthropic", modelId: "claude-x" });
  set.offerExtension("demo", [mixed]);
  assert.deepEqual(modelIds(set), []);
});
