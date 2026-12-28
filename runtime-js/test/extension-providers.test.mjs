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
    'export { ProviderSet, isProvider, customProvider, BUILTIN_FACTORIES } from "./src/providers.ts";\n' +
    'export { installBuiltin } from "./src/builtins/install.ts";\n' +
    'export { Stamp } from "./src/builtins/stamp/index.ts";\n' +
    'export { createRegistry, defineExtension, defineTool } from "@earendil-works/pi-durable";\n' +
    'export { envApiKeyAuth } from "@earendil-works/pi-ai";\n' +
    'export { createProvider } from "@earendil-works/pi-ai/models";\n' +
    'export { definePiDroidExtension } from "./src/pidroid/extension.ts";\n' +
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
const giving = (name, providers) => ({ default: m.definePiDroidExtension({ name, providers }) });
const entryNamed = (name, id, opts) => giving(name, [provider(id, opts)]);
const entry = (name, ...ids) => giving(name, ids.map(id => provider(id)));
const listed = (id, ext, extra = {}) => ({ id, kind: "extension", ext, name: id, ...extra });

/** A booted registry and provider set. */
function boot() {
  const registry = m.createRegistry();
  registry.install(m.Stamp);
  m.bindRegistry(registry, [m.Stamp]);
  const set = new m.ProviderSet();
  m.bindProviders(set);
  return { registry, set };
}

const modelIds = set => set.models.getModels().map(x => `${x.provider}/${x.id}`);

test("provider_exports_must_match_manifest", async () => {
  const { registry, set } = boot();
  set.apply([listed("ext-a", "demo")]);
  assert.deepEqual(await m.installExtension("demo", "1.0.0", [entry("demo", "ext-a")], {}, ["ext-a"]), { tools: [], providers: ["ext-a"] });
  assert.deepEqual(modelIds(set), ["ext-a/m1"]);
  const refused = [
    [[entry("demo")], ["ext-a"], /declares provider "ext-a" but does not give it in `providers`/],
    [[entry("demo", "ext-a", "ext-b")], ["ext-a"], /gives provider "ext-b" in `providers`, which its manifest does not declare/],
    [[entry("demo", "ext-a", "ext-a")], ["ext-a"], /more than once/],
    [[entry("demo", "ext-a")], [], /gives provider "ext-a" in `providers`, which its manifest does not declare/],
  ];
  for (const [entries, ids, message] of refused) {
    await assert.rejects(() => m.installExtension("demo", "2.0.0", entries, {}, ids), { message: message });
  }
  // The refused versions changed nothing: 1.0.0's provider is still the one registered.
  assert.deepEqual(modelIds(set), ["ext-a/m1"]);
  assert.equal(set.models.getProvider("ext-a").name, "ext-a");
  assert.equal(registry.snapshot().extension("demo") !== undefined, true);
});

test("extension_provider_registered_only_when_listed", async () => {
  const { set } = boot();
  await m.installExtension("demo", "1.0.0", [entry("demo", "ext-a")], {}, ["ext-a"]);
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

test("disable_drops_provider_and_routes", async () => {
  const { set } = boot();
  await m.installExtension("demo", "1.0.0", [entry("demo", "ext-a")], {}, ["ext-a"]);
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

test("replacing_an_extension_swaps_its_provider", async () => {
  const { set } = boot();
  set.apply([listed("ext-a", "demo"), listed("ext-b", "demo")]);
  await m.installExtension("demo", "1.0.0", [entry("demo", "ext-a")], {}, ["ext-a"]);
  await m.installExtension("demo", "2.0.0", [entry("demo", "ext-b")], {}, ["ext-b"]);
  assert.deepEqual(modelIds(set), ["ext-b/m1"]);
});

test("extension_provider_gets_placeholder_credential", async () => {
  const { set } = boot();
  await m.installExtension("demo", "1.0.0", [entry("demo", "ext-a")], {}, ["ext-a"]);
  set.apply([listed("ext-a", "demo", { placeholder: "pidroid-secret:provider-ext-a" })]);
  const auth = await set.models.getAuth("ext-a");
  assert.equal(auth?.auth?.apiKey, "pidroid-secret:provider-ext-a");
  // A bad placeholder refuses the whole list.
  assert.throws(() => set.apply([listed("ext-a", "demo", { placeholder: "real-key" })]), /bad placeholder/);
  // Without a stored key, none resolves.
  set.apply([listed("ext-a", "demo")]);
  assert.equal(await set.models.getAuth("ext-a"), undefined);
});

test("builtin_providers_are_offered_and_checked", async () => {
  const { registry, set } = boot();
  const pkg = ids => ({ version: "1.0.0", pidroid: { providers: Object.fromEntries(ids.map(id => [id, {}])) } });
  const ns = { Fixture: extension("fixture"), p: provider("ext-fixture") };
  m.installBuiltin(registry, "fixture", pkg(["ext-fixture"]), { extension: ns.Fixture, providers: [ns.p] });
  set.apply([listed("ext-fixture", "fixture")]);
  assert.deepEqual(modelIds(set), ["ext-fixture/m1"]);
  assert.throws(() => m.installBuiltin(registry, "fixture2", pkg(["ext-fixture2"]), extension("fixture2")), /does not give it in `providers`/);
  assert.throws(() => m.installBuiltin(registry, "fixture3", pkg([]), { extension: extension("fixture3"), providers: [provider("ext-x")] }), /does not declare/);
});

test("is_provider_checks_shape", async () => {
  assert.equal(m.isProvider(provider("ext-a")), true);
  assert.equal(m.isProvider(extension("x")), false);
  assert.equal(m.isProvider(null), false);
  assert.equal(m.isProvider({ id: "x", name: "x" }), false);
});

test("reinstall_registers_the_new_object", async () => {
  const { set } = boot();
  set.apply([listed("ext-a", "demo")]);
  await m.installExtension("demo", "1.0.0", [entryNamed("demo", "ext-a", { name: "one" })], {}, ["ext-a"]);
  assert.equal(set.models.getProvider("ext-a").name, "one");
  await m.installExtension("demo", "2.0.0", [entryNamed("demo", "ext-a", { name: "two" })], {}, ["ext-a"]);
  assert.equal(set.models.getProvider("ext-a").name, "two");
});

test("registration_never_replaces_another_kind", async () => {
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

test("models_of_another_provider_are_dropped", async () => {
  const { set } = boot();
  set.apply([listed("ext-a", "demo")]);
  const mixed = provider("ext-a", { modelProvider: "anthropic", modelId: "claude-x" });
  set.offerExtension("demo", [mixed]);
  assert.deepEqual(modelIds(set), []);
});

/** A dynamic provider `id` whose `fetchModels` answers `fetched` (a function of the call count, may reject). */
function dynamic(id, fetched) {
  const calls = { n: 0 };
  const model = (provider, mid) => ({
    id: mid,
    name: mid,
    api: "openai-completions",
    provider,
    baseUrl: "https://enclave.example",
    reasoning: false,
    input: ["text"],
    cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
    contextWindow: 4096,
    maxTokens: 1024,
  });
  const p = m.createProvider({
    id,
    name: id,
    baseUrl: "https://enclave.example",
    auth: { apiKey: m.envApiKeyAuth(id, ["UNUSED_KEY"]) },
    models: [],
    fetchModels: async ({ signal }) => {
      calls.n++;
      return fetched(calls.n, signal).then(ids => ids.map(([provider, mid]) => model(provider, mid)));
    },
    api: { stream: () => { throw new Error("not called"); }, streamSimple: () => { throw new Error("not called"); } },
  });
  return { p, calls };
}

/** `set` with `models.refresh` counting its calls. */
function countRefreshes(set) {
  const real = set.models.refresh.bind(set.models);
  const seen = [];
  set.models.refresh = options => {
    seen.push(options.providers);
    return real(options);
  };
  return seen;
}

const KEY = id => `pidroid-secret:provider-${id}`;

test("registering_an_extension_provider_refreshes_it_once", async () => {
  const { set } = boot();
  const { p, calls } = dynamic("ext-dyn", async () => [["ext-dyn", "a"], ["ext-dyn", "b"], ["ext-other", "stray"]]);
  const refreshes = countRefreshes(set);
  set.apply([listed("ext-dyn", "demo", { placeholder: KEY("ext-dyn") })]);
  assert.deepEqual(refreshes, [], "nothing offered yet");
  await m.installExtension("demo", "1.0.0", [giving("demo", [p])], {}, ["ext-dyn"]);
  assert.deepEqual(refreshes, [["ext-dyn"]]);
  await set.refreshSettled("ext-dyn", 5000);
  assert.equal(calls.n, 1);
  // The wrapper passes the refresh through and still cuts the list to the provider's own models.
  assert.deepEqual(modelIds(set), ["ext-dyn/a", "ext-dyn/b"]);

  // An unchanged apply refreshes nothing; a changed key does (a new key makes a keyless provider fetchable).
  set.apply([listed("ext-dyn", "demo", { placeholder: KEY("ext-dyn") })]);
  assert.equal(refreshes.length, 1);
  set.apply([listed("ext-dyn", "demo")]);
  assert.equal(refreshes.length, 2);
  set.apply([listed("ext-dyn", "demo")]);
  assert.equal(refreshes.length, 2);
  set.apply([listed("ext-dyn", "demo", { placeholder: KEY("ext-dyn") })]);
  assert.equal(refreshes.length, 3);
  await set.refreshSettled("ext-dyn", 5000);
  assert.equal(calls.n, 2, "the keyless refresh made no request");

  // Dropping the provider from Rust's list cancels nothing that matters and starts nothing.
  set.apply([]);
  assert.equal(refreshes.length, 3);
  assert.deepEqual(modelIds(set), []);
});

test("a_provider_without_refresh_is_not_refreshed", async () => {
  const { set } = boot();
  const refreshes = countRefreshes(set);
  set.apply([listed("ext-a", "demo", { placeholder: KEY("ext-a") })]);
  await m.installExtension("demo", "1.0.0", [entry("demo", "ext-a")], {}, ["ext-a"]);
  assert.deepEqual(refreshes, []);
});

test("a_builtin_provider_with_a_dynamic_list_is_refreshed_when_its_key_changes", async () => {
  // Built-ins are refreshed like extension providers. pi-ai's shipped built-ins are static today, so registering one
  // starts no refresh; a dynamic provider stood in under the same id is refreshed when its key changes.
  const id = Object.keys(m.BUILTIN_FACTORIES)[0];
  const { set } = boot();
  const refreshes = countRefreshes(set);
  set.apply([{ id, kind: "builtin", name: id }]);
  assert.deepEqual(refreshes, [], "a static built-in has nothing to refresh");
  const { p, calls } = dynamic(id, async () => [[id, "fresh"]]);
  set.models.setProvider(p);
  set.apply([{ id, kind: "builtin", name: id, placeholder: `pidroid-secret:provider-${id}` }]);
  assert.deepEqual(refreshes, [[id]], "refreshed when its key is set");
  await set.refreshSettled(id, 5000);
  assert.equal(calls.n, 1);
  assert.equal(set.models.getModel(id, "fresh")?.id, "fresh");
  set.apply([{ id, kind: "builtin", name: id, placeholder: `pidroid-secret:provider-${id}` }]);
  assert.equal(refreshes.length, 1, "an unchanged apply starts none");
});

test("refresh_settled_waits_for_the_list_within_a_bound", async () => {
  const { set } = boot();
  let release;
  const gate = new Promise(resolve => (release = resolve));
  const { p } = dynamic("ext-dyn", async () => {
    await gate;
    return [["ext-dyn", "late"]];
  });
  set.apply([listed("ext-dyn", "demo", { placeholder: KEY("ext-dyn") })]);
  await m.installExtension("demo", "1.0.0", [giving("demo", [p])], {}, ["ext-dyn"]);
  // The boot race: the model is not listed yet.
  assert.equal(set.models.getModel("ext-dyn", "late"), undefined);
  const started = Date.now();
  await set.refreshSettled("ext-dyn", 50);
  assert.ok(Date.now() - started < 1000, "bounded");
  assert.equal(set.models.getModel("ext-dyn", "late"), undefined, "still refreshing");
  const waiting = set.refreshSettled("ext-dyn", 5000);
  release();
  await waiting;
  assert.equal(set.models.getModel("ext-dyn", "late")?.id, "late");
  // Nothing in flight, or no such provider: returns at once.
  await set.refreshSettled("ext-dyn", 5000);
  await set.refreshSettled("ext-none", 5000);
});

test("refresh_now_fetches_the_list_again_and_reports_a_failure", async () => {
  const { set } = boot();
  const { p, calls } = dynamic("ext-dyn", async n => {
    if (n === 3) throw new Error("network down");
    return n === 1 ? [["ext-dyn", "a"]] : [["ext-dyn", "a"], ["ext-dyn", "b"]];
  });
  set.apply([listed("ext-dyn", "demo", { placeholder: KEY("ext-dyn") })]);
  await m.installExtension("demo", "1.0.0", [giving("demo", [p])], {}, ["ext-dyn"]);
  await set.refreshSettled("ext-dyn", 5000);
  assert.deepEqual(modelIds(set), ["ext-dyn/a"]);
  // An explicit refresh asks again, and has the new list when it resolves.
  await set.refreshNow("ext-dyn");
  assert.equal(calls.n, 2);
  assert.deepEqual(modelIds(set), ["ext-dyn/a", "ext-dyn/b"]);
  // A failure rejects with the provider's message, and the list stays.
  await assert.rejects(set.refreshNow("ext-dyn"), /network down/);
  assert.deepEqual(modelIds(set), ["ext-dyn/a", "ext-dyn/b"]);
  // No key stored: pi-ai runs no refresh for a provider that is not configured, and nothing fails.
  set.apply([listed("ext-dyn", "demo")]);
  await set.refreshNow("ext-dyn");
  assert.equal(calls.n, 3);
});

test("a_refresh_superseded_by_another_is_not_an_error", async () => {
  const { set } = boot();
  const { p } = dynamic("ext-dyn", async n => {
    if (n > 1) await new Promise(r => setTimeout(r, 20));
    return n === 1 ? [["ext-dyn", "a"]] : [["ext-dyn", "a"], ["ext-dyn", "b"]];
  });
  set.apply([listed("ext-dyn", "demo", { placeholder: KEY("ext-dyn") })]);
  await m.installExtension("demo", "1.0.0", [giving("demo", [p])], {}, ["ext-dyn"]);
  await set.refreshSettled("ext-dyn", 5000);
  // Two taps in a row: both resolve, and the list is the newer one's.
  await Promise.all([set.refreshNow("ext-dyn"), set.refreshNow("ext-dyn")]);
  assert.deepEqual(modelIds(set), ["ext-dyn/a", "ext-dyn/b"]);
});

test("refreshable_lists_the_providers_with_a_dynamic_list", async () => {
  const { set } = boot();
  const { p } = dynamic("ext-dyn", async () => [["ext-dyn", "a"]]);
  set.apply([listed("ext-dyn", "demo"), listed("ext-static", "demo")]);
  await m.installExtension("demo", "1.0.0", [giving("demo", [p, provider("ext-static")])], {}, ["ext-dyn", "ext-static"]);
  assert.deepEqual(set.refreshable(), ["ext-dyn"]);
});

test("refresh_now_refuses_a_provider_with_no_model_list", async () => {
  const { set } = boot();
  set.apply([listed("ext-static", "demo", { placeholder: KEY("ext-static") })]);
  await m.installExtension("demo", "1.0.0", [giving("demo", [provider("ext-static")])], {}, ["ext-static"]);
  await assert.rejects(set.refreshNow("ext-static"), /^Error: invalid: ext-static has no model list to refresh/);
  await assert.rejects(set.refreshNow("ext-unknown"), /^Error: invalid: ext-unknown has no model list to refresh/);
});

test("a_failed_refresh_is_logged_and_keeps_the_list", async () => {
  const { set } = boot();
  const { p } = dynamic("ext-dyn", async n => {
    if (n > 1) throw new Error("network down");
    return [["ext-dyn", "a"]];
  });
  const logged = [];
  const real = console.error;
  console.error = (...a) => logged.push(a.join(" "));
  try {
    set.apply([listed("ext-dyn", "demo", { placeholder: KEY("ext-dyn") })]);
    await m.installExtension("demo", "1.0.0", [giving("demo", [p])], {}, ["ext-dyn"]);
    await set.refreshSettled("ext-dyn", 5000);
    assert.deepEqual(logged, []);
    // A removed then re-added key refreshes, and that one fails.
    set.apply([listed("ext-dyn", "demo")]);
    set.apply([listed("ext-dyn", "demo", { placeholder: KEY("ext-dyn") })]);
    await set.refreshSettled("ext-dyn", 5000);
    assert.equal(logged.length, 1);
    assert.match(logged[0], /ext-dyn.*network down/);
    assert.deepEqual(modelIds(set), ["ext-dyn/a"]);
  } finally {
    console.error = real;
  }
});

test("keyless_extension_provider_resolves_its_auth", async () => {
  const { set } = boot();
  const id = "ext-free";
  const model = {
    id: "m1", name: "M1", api: "openai-completions", provider: id, baseUrl: "https://enclave.example",
    reasoning: false, input: ["text"], cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
    contextWindow: 4096, maxTokens: 1024, headers: { "x-pidroid-provider": id },
  };
  const keyless = m.createProvider({
    id,
    name: "Free",
    baseUrl: "https://enclave.example",
    auth: { apiKey: { name: "Free", resolve: async () => ({ auth: { apiKey: "keyless", headers: { Authorization: null } } }) } },
    models: [model],
    api: { stream: () => { throw new Error("not called"); }, streamSimple: () => { throw new Error("not called"); } },
  });
  await m.installExtension("demo", "1.0.0", [giving("demo", [keyless])], {}, [id]);
  set.apply([listed(id, "demo")]);
  assert.deepEqual(modelIds(set), ["ext-free/m1"]);
  // No key is stored, and the provider still resolves: the fixed non-secret key, no Authorization header, and the tag.
  const resolved = await set.models.getAuth(set.models.getModel(id, "m1"));
  assert.equal(resolved?.auth?.apiKey, "keyless");
  assert.equal(resolved?.auth?.headers?.Authorization, null);
  assert.equal(set.models.getModel(id, "m1").headers["x-pidroid-provider"], id);
});
