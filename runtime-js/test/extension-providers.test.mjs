// Extension model providers in the runtime: `installExtension`'s and `installBuiltin`'s Provider exports checked
// against the manifest's ids, and `ProviderSet` registering them only while Rust's list names them.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";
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
    'export { createModelsStore } from "./src/models-store.ts";\n' +
    'export { installBuiltin } from "./src/core/install.ts";\n' +
    'export { Stamp } from "./src/core/stamp/index.ts";\n' +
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

/** A booted registry and provider set, made with `options` (`ProviderSet`'s). */
function boot(options) {
  const registry = m.createRegistry();
  registry.install(m.Stamp);
  m.bindRegistry(registry, [m.Stamp]);
  const set = new m.ProviderSet(options);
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
  const { set } = boot({ retryDelaysMs: [] });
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

/** Runs `body` with `console.error` recorded; returns what it logged. */
async function logging(body) {
  const logged = [];
  const real = console.error;
  console.error = (...a) => logged.push(a.join(" "));
  try {
    await body();
  } finally {
    console.error = real;
  }
  return logged;
}

/** Registers dynamic provider `ext-dyn`, with its key stored, in a set made with `options`. */
async function bootDynamic(fetched, options) {
  const { set } = boot(options);
  const { p, calls } = dynamic("ext-dyn", fetched);
  set.apply([listed("ext-dyn", "demo", { placeholder: KEY("ext-dyn") })]);
  await m.installExtension("demo", "1.0.0", [giving("demo", [p])], {}, ["ext-dyn"]);
  return { set, calls };
}

test("a_failed_refresh_is_tried_again_and_a_wait_gets_the_model", async () => {
  const logged = await logging(async () => {
    const { set, calls } = await bootDynamic(
      async n => {
        if (n < 3) throw new Error("network down");
        return [["ext-dyn", "a"]];
      },
      { retryDelaysMs: [5, 5, 5] },
    );
    assert.equal(await set.waitForModel("ext-dyn", "a", 5000), true);
    assert.equal(calls.n, 3);
    await set.refreshSettled("ext-dyn", 5000);
    assert.equal(calls.n, 3, "a success ends the retries");
  });
  assert.equal(logged.length, 2);
});

test("a_wait_starts_a_refresh_when_none_is_running", async () => {
  await logging(async () => {
    const { set, calls } = await bootDynamic(
      async n => {
        if (n === 1) throw new Error("network down");
        return [["ext-dyn", "a"]];
      },
      { retryDelaysMs: [] },
    );
    await set.refreshSettled("ext-dyn", 5000);
    assert.equal(calls.n, 1);
    assert.equal(await set.waitForModel("ext-dyn", "a", 5000), true);
    assert.equal(calls.n, 2);
    // A listed model asks for nothing; one the fresh list lacks is answered as soon as the list is there.
    assert.equal(await set.waitForModel("ext-dyn", "a", 5000), true);
    assert.equal(calls.n, 2);
    const started = Date.now();
    assert.equal(await set.waitForModel("ext-dyn", "gone", 60_000), false);
    assert.ok(Date.now() - started < 10_000);
    assert.equal(calls.n, 3);
  });
});

test("a_wait_is_bounded_and_ends_when_cancelled", async () => {
  let release;
  const { set } = await bootDynamic(() => new Promise(resolve => (release = () => resolve([["ext-dyn", "a"]]))));
  assert.equal(await set.waitForModel("ext-dyn", "a", 30), false);
  const controller = new AbortController();
  const waiting = set.waitForModel("ext-dyn", "a", 600_000, controller.signal);
  controller.abort();
  assert.equal(await waiting, false);
  // The refresh itself goes on.
  release();
  assert.equal(await set.waitForModel("ext-dyn", "a", 5000), true);
  // A provider with a fixed list, or none of that id, is answered at once.
  assert.equal(await set.waitForModel("ext-none", "a", 600_000), false);
});

test("a_removed_provider_is_not_tried_again", async () => {
  await logging(async () => {
    const { set, calls } = await bootDynamic(async () => Promise.reject(new Error("network down")), { retryDelaysMs: [20, 20, 20] });
    while (calls.n === 0) await new Promise(r => setTimeout(r, 1));
    set.apply([]);
    await new Promise(r => setTimeout(r, 80));
    assert.equal(calls.n, 1);
  });
});

/** An in-memory `SqliteDatabase` over node:sqlite with the calls `createModelsStore` makes. */
function memoryDb() {
  const db = new DatabaseSync(":memory:");
  return {
    exec: async sql => db.exec(sql),
    run: async (sql, ...params) => void db.prepare(sql).run(...params),
    get: async (sql, ...params) => db.prepare(sql).get(...params),
    close: async () => {},
    raw: db,
  };
}

test("a_stored_list_is_used_while_the_network_is_down", async () => {
  const db = memoryDb();
  const store = () => m.createModelsStore(async () => db).store;
  const first = await bootDynamic(async () => [["ext-dyn", "a"]], { modelsStore: store() });
  await first.set.refreshSettled("ext-dyn", 5000);
  await logging(async () => {
    // The next runtime: the fetch hangs, and the list is the stored one at once.
    const next = await bootDynamic(() => new Promise(() => {}), { modelsStore: store() });
    assert.equal(await next.set.waitForModel("ext-dyn", "a", 5000), true);
    next.set.close();
    const failing = await bootDynamic(async () => Promise.reject(new Error("network down")), { modelsStore: store(), retryDelaysMs: [] });
    await failing.set.refreshSettled("ext-dyn", 5000);
    assert.deepEqual(modelIds(failing.set), ["ext-dyn/a"]);
    // A fetched list replaces the stored one.
    const fresh = await bootDynamic(async () => [["ext-dyn", "b"]], { modelsStore: store() });
    await fresh.set.refreshSettled("ext-dyn", 5000);
    assert.deepEqual(modelIds(fresh.set), ["ext-dyn/b"]);
    const last = await bootDynamic(() => new Promise(() => {}), { modelsStore: store() });
    assert.equal(await last.set.waitForModel("ext-dyn", "b", 5000), true);
    assert.deepEqual(modelIds(last.set), ["ext-dyn/b"]);
    last.set.close();
  });
});

test("a_fetch_that_hangs_is_given_up_and_tried_again", async () => {
  const logged = await logging(async () => {
    const { set, calls } = await bootDynamic(n => (n === 1 ? new Promise(() => {}) : Promise.resolve([["ext-dyn", "a"]])), {
      retryDelaysMs: [5],
      refreshTimeoutMs: 30,
    });
    assert.equal(await set.waitForModel("ext-dyn", "a", 5000), true);
    assert.equal(calls.n, 2);
  });
  assert.equal(logged.length, 1);
  assert.match(logged[0], /ext-dyn failed: timed out/);
});

test("a_list_stored_for_another_base_url_is_not_used", async () => {
  const db = memoryDb();
  const options = { modelsStore: m.createModelsStore(async () => db).store, retryDelaysMs: [] };
  const at = async (baseUrl, fetched) => {
    const { set } = boot(options);
    const { p } = dynamic("ext-dyn", fetched);
    set.apply([listed("ext-dyn", "demo", { placeholder: KEY("ext-dyn") })]);
    await m.installExtension("demo", "1.0.0", [giving("demo", [{ ...p, baseUrl }])], {}, ["ext-dyn"]);
    await set.refreshSettled("ext-dyn", 5000);
    return modelIds(set);
  };
  const down = async () => Promise.reject(new Error("network down"));
  await logging(async () => {
    assert.deepEqual(await at("https://a.test/v1", async () => [["ext-dyn", "a"]]), ["ext-dyn/a"]);
    assert.deepEqual(await at("https://b.test/v1", down), []);
    assert.deepEqual(await at("https://a.test/v1", down), ["ext-dyn/a"]);
  });
});

test("a_store_that_fails_never_blocks_a_refresh", async () => {
  const broken = async () => Promise.reject(new Error("disk full"));
  const unreadable = memoryDb();
  const stores = [
    m.createModelsStore(broken),
    m.createModelsStore(async () => ({ exec: async () => {}, run: broken, get: broken, close: async () => {} })),
    m.createModelsStore(async () => unreadable),
  ];
  await stores[2].store.write("ext-dyn", { models: [] });
  for (const entry of ["not json", "null", '{"models":7}', '{"models":[null]}']) {
    unreadable.raw.prepare("UPDATE models SET entry = ?").run(entry);
    assert.equal(await stores[2].store.read("ext-dyn"), undefined, entry);
  }
  await logging(async () => {
    for (const { store, close } of stores) {
      const { set } = await bootDynamic(async () => [["ext-dyn", "a"]], { modelsStore: store, retryDelaysMs: [] });
      assert.equal(await set.waitForModel("ext-dyn", "a", 5000), true);
      await close();
    }
  });
});

test("a_stored_entry_a_picker_could_not_show_counts_as_absent", async () => {
  const db = memoryDb();
  const { store } = m.createModelsStore(async () => db);
  const chat = {
    id: "a", name: "A", api: "openai-completions", provider: "ext-dyn", baseUrl: "https://a.test", reasoning: false, input: ["text"],
    cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 }, contextWindow: 4096, maxTokens: 1024,
  };
  const { reasoning: _r, maxTokens: _m, ...rest } = chat;
  const classifier = { ...rest, id: "c", type: "classifier" };
  const good = { models: [{ ...chat, searchPrice: 1, headers: { a: "b" } }, { ...chat, id: "b", type: "chat" }, classifier] };
  await store.write("ext-dyn", good);
  assert.deepEqual(await store.read("ext-dyn"), good);
  const without = key => Object.fromEntries(Object.entries(chat).filter(([k]) => k !== key));
  const bad = [
    ...Object.keys(chat).map(without),
    { ...chat, input: "text" },
    { ...chat, input: [1] },
    { ...chat, contextWindow: "4096" },
    { ...chat, cost: { input: 0 } },
    { ...chat, thinkingLevelMap: 7 },
  ];
  for (const model of bad) {
    await store.write("ext-dyn", { models: [chat, model] });
    assert.equal(await store.read("ext-dyn"), undefined, JSON.stringify(model));
  }
});

test("a_store_that_did_not_open_is_opened_again", async () => {
  const db = memoryDb();
  let opens = 0;
  let closed = 0;
  const { store, close } = m.createModelsStore(async () => {
    opens++;
    if (opens === 1) throw new Error("busy");
    if (opens === 2) return { ...db, exec: async () => Promise.reject(new Error("locked")), close: async () => void closed++ };
    return { ...db, close: async () => void closed++ };
  });
  await logging(async () => {
    assert.equal(await store.read("ext-dyn"), undefined);
    assert.equal(await store.read("ext-dyn"), undefined);
    assert.equal(closed, 1, "a database that could not be prepared is closed");
  });
  await store.write("ext-dyn", { models: [] });
  assert.deepEqual(await store.read("ext-dyn"), { models: [] });
  assert.equal(opens, 3);
  await close();
  assert.equal(closed, 2);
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
