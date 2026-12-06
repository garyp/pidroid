// PiDroid's providers (plan 2g Tasks 1 and 5): `src/providers.ts`. The built-in table fixture (test/fixtures/providers/
// builtin-table.json, generated from pi-ai's catalog by scripts/gen-builtins.mjs, alphabetical by name) is what Rust's
// built-in table must equal; here every generated row is checked against the pi-ai factory the bundle ships. The
// custom-model defaults are compared with upstream's `modelFromJson`, recorded from pi-coding-agent 1.8.0 by
// `scripts/providers-parity.mjs` (see its header).
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";

const work = fs.mkdtempSync(path.join(os.tmpdir(), "providers-test-"));
const bundled = path.join(work, "providers.mjs");
const modelsBundled = path.join(work, "models.mjs");
for (const [entry, outfile] of [["src/providers.ts", bundled], ["@earendil-works/pi-ai/models", modelsBundled]]) {
  await build({ entryPoints: [entry], outfile, bundle: true, format: "esm", platform: "node", logLevel: "silent" });
}
const { BUILTIN_FACTORIES, ProviderSet, chatModels, customModel, customProvider, resolveChoice } = await import(pathToFileURL(bundled).href);
const { createModels, createProvider } = await import(pathToFileURL(modelsBundled).href);
test.after(() => fs.rmSync(work, { recursive: true, force: true }));

const TABLE = JSON.parse(fs.readFileSync("test/fixtures/providers/builtin-table.json", "utf8"));
const UPSTREAM = JSON.parse(fs.readFileSync("test/fixtures/providers/model-from-json-1.8.0.json", "utf8"));

/** Resolves `provider`'s api-key auth with an env that answers `answers` and records every name asked. */
async function resolveAuth(provider, answers = {}) {
  const asked = [];
  const ctx = {
    env: async n => {
      asked.push(n);
      return answers[n];
    },
    fileExists: async () => false,
  };
  const result = await provider.auth.apiKey.resolve({ ctx, credential: undefined, signal: new AbortController().signal });
  return { asked, result };
}

test("builtin_parity", async () => {
  assert.deepEqual(TABLE.map(r => r.id), Object.keys(BUILTIN_FACTORIES), "the table lists exactly the shipped factories, in order");
  for (const row of TABLE) {
    const provider = BUILTIN_FACTORIES[row.id]();
    assert.equal(provider.id, row.id);
    assert.ok(provider.getModels().length > 0, `${row.id} has chat models`);
    assert.equal(new URL(provider.baseUrl).origin, row.origin, `${row.id} origin`);
    const { asked, result } = await resolveAuth(provider, { [row.env]: `pidroid-secret:provider-${row.id}` });
    assert.ok(asked.includes(row.env), `${row.id} asks ${row.env}: ${asked}`);
    assert.equal(result?.auth?.apiKey, `pidroid-secret:provider-${row.id}`, `${row.id} sends the placeholder as its key`);
    // Each chat model's API is one the row lists (so its header slots cover it), and on the row's origin.
    for (const m of provider.getModels()) {
      assert.ok(row.apis.includes(m.api), `${row.id} model ${m.id} uses ${m.api}`);
      assert.equal(new URL(m.baseUrl).origin, row.origin, `${row.id} model ${m.id} origin`);
    }
  }
});

test("table_alphabetical", () => {
  // Display order only (C21): by name, ignoring case.
  const names = TABLE.map(r => r.name);
  assert.deepEqual(names, [...names].sort((a, b) => a.localeCompare(b, "en", { sensitivity: "base" })));
  for (const row of TABLE) assert.deepEqual(Object.keys(row), ["id", "name", "origin", "env", "apis"], `${row.id}: the fixture's shape`);
});

test("custom_model_defaults_match_upstream", () => {
  assert.equal(UPSTREAM.cases.length, 4);
  for (const c of UPSTREAM.cases) {
    const m = customModel(c.providerId, c.baseUrl, c.input);
    for (const f of ["id", "name", "api", "provider", "baseUrl", "reasoning", "input", "contextWindow", "cost"]) {
      assert.deepEqual(m[f], c.upstream[f], `${c.label}: ${f}`);
    }
    // The one divergence (spec Caps table): maxTokens is cut to the context window.
    assert.equal(m.maxTokens, Math.min(c.upstream.maxTokens, c.upstream.contextWindow), `${c.label}: maxTokens`);
  }
});

test("custom_provider_keyed_and_keyless", async () => {
  const models = [{ id: "qwen2.5-coder:7b" }, { id: "vision", input: ["text", "image"] }];
  const keyed = customProvider({ id: "custom-x", name: "x", baseUrl: "http://192.168.1.20:11434/v1", env: "PIDROID_PROVIDER_78", models });
  assert.equal(keyed.id, "custom-x");
  assert.deepEqual(keyed.getModels().map(m => [m.id, m.api, m.provider, m.baseUrl]), [
    ["qwen2.5-coder:7b", "openai-completions", "custom-x", "http://192.168.1.20:11434/v1"],
    ["vision", "openai-completions", "custom-x", "http://192.168.1.20:11434/v1"],
  ]);
  const k = await resolveAuth(keyed, { PIDROID_PROVIDER_78: "pidroid-secret:provider-custom-x" });
  assert.deepEqual(k.asked, ["PIDROID_PROVIDER_78"]);
  assert.equal(k.result.auth.apiKey, "pidroid-secret:provider-custom-x");

  const keyless = customProvider({ id: "custom-y", name: "y", baseUrl: "http://192.168.1.20:8080/v1", models });
  const n = await resolveAuth(keyless, { PIDROID_PROVIDER_79: "pidroid-secret:provider-custom-y" });
  assert.deepEqual(n.asked, [], "keyless asks no env name");
  // No key: the SDK's Authorization header is removed (src/providers.ts KEYLESS_AUTH); the fixed key is not a secret.
  assert.deepEqual(n.result.auth, { apiKey: "keyless", headers: { Authorization: null } });
});

/** A `Models` with custom providers `custom-a` (two models) and `custom-b` (one), and `pics`: one chat and one image model. */
function someModels() {
  const models = createModels({ authContext: { env: async () => undefined, fileExists: async () => false } });
  models.setProvider(customProvider({ id: "custom-a", name: "a", baseUrl: "http://192.168.1.20:11434/v1", models: [{ id: "m1" }, { id: "m2" }] }));
  models.setProvider(customProvider({ id: "custom-b", name: "b", baseUrl: "http://192.168.1.21:11434/v1", models: [{ id: "m1" }] }));
  const base = { provider: "pics", baseUrl: "https://pics.example", cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 } };
  models.setProvider(
    createProvider({
      id: "pics",
      baseUrl: "https://pics.example",
      auth: { apiKey: { name: "pics", resolve: async () => undefined } },
      models: [
        { ...base, type: "image", id: "painter", name: "Painter", api: "pics-images", input: ["text"], output: ["image"] },
        { ...base, id: "talker", name: "Talker", api: "openai-completions", reasoning: false, input: ["text"], contextWindow: 4096, maxTokens: 1024 },
      ],
      images: { "pics-images": { generateImages: async () => ({}) } },
      api: { stream: () => { throw new Error("not called"); }, streamSimple: () => { throw new Error("not called"); } },
    }),
  );
  return models;
}

test("chat_models_carry_provider_and_hide_non_chat", () => {
  const list = chatModels(someModels());
  assert.deepEqual(list.map(m => [m.provider, m.id]), [
    ["custom-a", "m1"],
    ["custom-a", "m2"],
    ["custom-b", "m1"],
    ["pics", "talker"],
  ]);
  const m1 = list[0];
  assert.equal(m1.name, "m1");
  assert.equal(m1.contextWindow, 128000);
  assert.deepEqual(m1.thinkingLevels, ["off"]);
});

test("resolve_choice_uses_choice_provider", () => {
  const models = someModels();
  // The same id on two providers: the choice's provider decides.
  assert.deepEqual(resolveChoice(models, { provider: "custom-b", modelId: "m1", thinkingLevel: "high" }), {
    model: { provider: "custom-b", modelId: "m1" },
    thinkingLevel: "off",
  });
  assert.deepEqual(resolveChoice(models, { provider: "custom-a", modelId: "m2", thinkingLevel: "off" }).model, {
    provider: "custom-a",
    modelId: "m2",
  });
  assert.throws(() => resolveChoice(models, { provider: "custom-b", modelId: "m2", thinkingLevel: "off" }), /^Error: UnknownModel: m2$/);
  assert.throws(() => resolveChoice(models, { provider: "custom-ghost", modelId: "m1", thinkingLevel: "off" }), /^Error: UnknownModel: m1$/);
  assert.throws(() => resolveChoice(models, { modelId: "m1", thinkingLevel: "off" }), /^Error: invalid: bad agent choice$/);
});

/** A built-in boot entry for table row `id`, keyed when `keyed` (its env and its own placeholder). */
function builtinEntry(id, keyed) {
  const row = TABLE.find(r => r.id === id);
  return keyed ? { id, kind: "builtin", env: row.env, placeholder: `pidroid-secret:provider-${id}` } : { id, kind: "builtin" };
}

test("provider_set_upsert_and_delete", () => {
  const set = new ProviderSet();
  const first = TABLE[0].id;
  const x = { id: "custom-x", kind: "custom", name: "x", baseUrl: "http://192.168.1.20:11434/v1", models: [{ id: "m1" }] };
  set.apply([builtinEntry(first, false), x]);
  assert.deepEqual(set.models.getProvider("custom-x").getModels().map(m => m.id), ["m1"]);
  const builtin = set.models.getProvider(first);
  assert.ok(builtin, "the built-in is registered");
  // A changed definition is upserted; an unchanged one is left as it is.
  set.apply([builtinEntry(first, true), { ...x, models: [{ id: "m1" }, { id: "m2", input: ["text", "image"] }] }]);
  assert.deepEqual(set.models.getProvider("custom-x").getModels().map(m => [m.id, m.input]), [
    ["m1", ["text"]],
    ["m2", ["text", "image"]],
  ]);
  assert.equal(set.models.getProvider(first), builtin, "a key change does not re-register a built-in");
  // A custom provider no longer listed is deleted.
  set.apply([builtinEntry(first, false)]);
  assert.equal(set.models.getProvider("custom-x"), undefined);
  assert.equal(set.models.getModel("custom-x", "m1"), undefined);
  // A bad list changes nothing.
  assert.throws(() => set.apply([x, { id: "no-such-row", kind: "builtin" }]), /^Error: invalid: no built-in provider no-such-row$/);
  assert.throws(() => set.apply([{ ...x, id: "x" }]), /^Error: invalid: /);
  assert.equal(set.models.getProvider("custom-x"), undefined);
});

test("env_answers_only_stored_keys", async () => {
  const set = new ProviderSet();
  const [a, b] = TABLE;
  const keyed = { id: "custom-k", kind: "custom", name: "k", baseUrl: "http://192.168.1.20:8080/v1", env: "PIDROID_PROVIDER_6B", placeholder: "pidroid-secret:provider-custom-k", models: [{ id: "m" }] };
  const needsKey = { id: "custom-n", kind: "custom", name: "n", baseUrl: "http://192.168.1.21:8080/v1", env: "PIDROID_PROVIDER_6E", models: [{ id: "m" }] };
  const keyless = { id: "custom-l", kind: "custom", name: "l", baseUrl: "http://192.168.1.22:8080/v1", models: [{ id: "m" }] };
  set.apply([builtinEntry(a.id, true), builtinEntry(b.id, false), keyed, needsKey, keyless]);
  const key = async id => (await set.models.getAuth(id))?.auth?.apiKey;
  assert.equal(await key(a.id), `pidroid-secret:provider-${a.id}`);
  assert.equal(await key(b.id), undefined, "a built-in without a stored key resolves nothing");
  assert.equal(await key("custom-k"), "pidroid-secret:provider-custom-k");
  assert.equal(await key("custom-n"), undefined, "a custom provider that takes a key and has none resolves nothing");
  assert.equal(await key("custom-l"), "keyless");
  // No ambient env: a provider's key env name answers nothing, whoever asks.
  for (const name of [a.env, b.env, keyed.env]) assert.equal(await set.env(name), undefined, name);
  assert.equal(set.placeholder(a.id), `pidroid-secret:provider-${a.id}`);
  assert.equal(set.placeholder(b.id), undefined);
  // Removing a key: the next resolution has none.
  set.apply([builtinEntry(a.id, false), builtinEntry(b.id, true), keyed, needsKey, keyless]);
  assert.equal(await key(a.id), undefined);
  assert.equal(await key(b.id), `pidroid-secret:provider-${b.id}`);
  // Keys are Rust's: pi-ai cannot store or delete one.
  await assert.rejects(set.models.logout(a.id), e => /read-only/.test(String(e.cause)));
});

test("shared_env_names_get_own_placeholders", async () => {
  // Rows that ask the same env name (moonshotai and moonshotai-cn both ask MOONSHOT_API_KEY in pi-ai 1.8.0), else a
  // synthetic pair of custom providers given one env name.
  const byEnv = new Map();
  for (const r of TABLE) byEnv.set(r.env, [...(byEnv.get(r.env) ?? []), r.id]);
  const pair = [...byEnv.values()].find(ids => ids.length > 1);
  const set = new ProviderSet();
  const entries = pair
    ? pair.slice(0, 2).map(id => builtinEntry(id, true))
    : ["p", "q"].map((n, i) => ({ id: `custom-${n}`, kind: "custom", name: n, baseUrl: `http://192.168.1.${30 + i}:8080/v1`, env: "SHARED", placeholder: `pidroid-secret:provider-custom-${n}`, models: [{ id: "m" }] }));
  set.apply(entries);
  for (const e of entries) {
    assert.equal((await set.models.getAuth(e.id))?.auth?.apiKey, e.placeholder, `${e.id} carries its own placeholder`);
  }
  // With only the first keyed, the second resolves nothing (never the first's placeholder).
  set.apply([entries[0], { ...entries[1], placeholder: undefined, ...(entries[1].kind === "builtin" ? { env: undefined } : {}) }]);
  assert.equal((await set.models.getAuth(entries[1].id))?.auth?.apiKey, undefined);
});
