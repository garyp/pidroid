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
import http from "node:http";
import { spawn } from "node:child_process";

const work = fs.mkdtempSync(path.join(os.tmpdir(), "providers-test-"));
const bundled = path.join(work, "providers.mjs");
const modelsBundled = path.join(work, "models.mjs");
for (const [entry, outfile] of [["src/providers.ts", bundled], ["@earendil-works/pi-ai/models", modelsBundled]]) {
  await build({ entryPoints: [entry], outfile, bundle: true, format: "esm", platform: "node", logLevel: "silent" });
}
const { BUILTIN_FACTORIES, ProviderSet, chatModels, customModel, customProvider, resolveChoice } = await import(pathToFileURL(bundled).href);
const { createModels, createProvider } = await import(pathToFileURL(modelsBundled).href);
const stubsBundled = path.join(work, "oauth-stubs.mjs");
// One bundle holds the stubs and pi-ai's loaders, so the loaders are the module instance the stubs registered on.
await build({
  stdin: {
    contents: `export * from "./src/oauth-stubs.ts"; export * from "./node_modules/@earendil-works/pi-ai/dist/auth/oauth/load.js";`,
    resolveDir: path.resolve("."),
  },
  outfile: stubsBundled,
  bundle: true,
  format: "esm",
  platform: "node",
  logLevel: "silent",
});
const stubs = await import(pathToFileURL(stubsBundled).href);
const { SIGN_IN_ELSEWHERE, installOAuthStubs } = stubs;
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
    const models = provider.getAllModels?.() ?? provider.getModels();
    assert.ok(models.length > 0, `${row.id} has models`);
    // A factory without a base URL of its own (OpenCode) is placed by its models' origin, checked below.
    if (provider.baseUrl) assert.equal(new URL(provider.baseUrl).origin, row.origin, `${row.id} origin`);
    const { asked, result } = await resolveAuth(provider, { [row.env]: `pidroid-secret:provider-${row.id}` });
    assert.ok(asked.includes(row.env), `${row.id} asks ${row.env}: ${asked}`);
    assert.equal(result?.auth?.apiKey, `pidroid-secret:provider-${row.id}`, `${row.id} sends the placeholder as its key`);
    // Each model's API, of every type, is one the row lists (so its header slots cover it), and on the row's origin.
    for (const m of models) {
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
    // The other divergence (Phase 2i): the model names its provider in the tag header.
    assert.deepEqual(m.headers, { "x-pidroid-provider": c.providerId }, `${c.label}: headers`);
    // The one divergence (spec Caps table): maxTokens is cut to the context window.
    assert.equal(m.maxTokens, Math.min(c.upstream.maxTokens, c.upstream.contextWindow), `${c.label}: maxTokens`);
  }
});

test("custom_model_carries_tag", async () => {
  const set = new ProviderSet();
  const keyed = { id: "custom-k", kind: "custom", name: "k", baseUrl: "http://192.168.1.20:8080/v1", env: "PIDROID_PROVIDER_6B", placeholder: "pidroid-secret:provider-custom-k", models: [{ id: "m" }] };
  const keyless = { id: "custom-n", kind: "custom", name: "n", baseUrl: "http://192.168.1.20:8081/v1", models: [{ id: "m" }] };
  set.apply([keyed, keyless]);
  for (const id of ["custom-k", "custom-n"]) {
    const model = set.models.getModel(id, "m");
    const { auth } = await set.models.getAuth(model);
    assert.equal(auth.headers["x-pidroid-provider"], id, `${id}: the tag rides on the request headers`);
    if (id === "custom-n") assert.equal(auth.headers.Authorization, null, "keyless keeps its Authorization removal");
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

/** The runtime bundle's resolution (build.mjs L18–25, L190–198): Node built-ins are aliased to src/node-shims, so a `node:` import left in the output is one the runtime would not have. */
const SHIMS = Object.fromEntries(
  fs.readdirSync("src/node-shims").filter(f => f.endsWith(".ts") && !f.startsWith("_")).flatMap(f => {
    const n = f.slice(0, -3).replace(/__/g, "/");
    const p = path.resolve("src/node-shims", f);
    return [[`node:${n}`, p], [n, p]];
  }),
);
const RUNTIME_LIKE = {
  platform: "neutral",
  mainFields: ["module", "main"],
  conditions: ["import", "default"],
  alias: SHIMS,
  inject: ["src/node-shims/buffer-inject.ts"],
};

const OPENAI_OAUTH = { id: "openai", kind: "builtin", env: "OPENAI_API_KEY", placeholder: "pidroid-secret:provider-openai", credential: "oauth" };

test("oauth_stub_flows_load_no_node_module", async () => {
  // One bundle of the stubs and the providers, so the spawned process imports only what the runtime would.
  const script = path.join(work, "oauth-turn.mjs");
  await build({
    ...RUNTIME_LIKE,
    stdin: {
      contents: `
        import { ProviderSet, chatModels } from "${path.resolve("src/providers.ts")}";
        import { installOAuthStubs } from "${path.resolve("src/oauth-stubs.ts")}";
        Object.defineProperty(process.versions, "node", { value: nodeVersion, configurable: true });
        installOAuthStubs();
        const set = new ProviderSet();
        set.apply([${JSON.stringify(OPENAI_OAUTH)}]);
        const classifiers = chatModels(set.models).filter(m => m.provider === "openai" && /classifier/i.test(m.id));
        const model = set.models.getModels("openai").find(m => m.type === undefined || m.type === "chat");
        const base = process.argv[2];
        const out = { classifiers: classifiers.length, model: model.id };
        try {
          const stream = set.models.streamSimple({ ...model, baseUrl: base }, { messages: [{ role: "user", content: "hi", timestamp: 0 }] });
          const msg = await stream.result();
          out.stop = msg.stopReason;
          out.error = msg.errorMessage;
        } catch (e) { out.thrown = String(e); }
        console.log(JSON.stringify(out));
      `,
      resolveDir: path.resolve("."),
      loader: "ts",
    },
    outfile: script,
    bundle: true,
    format: "esm",
    logLevel: "silent",
    // QuickJS has no \`process.versions.node\`; pi-ai's env-api-keys then skips its Node-only fs/os/path imports. Hide it
    // while the bundle's modules initialise (they run before the body), so the log shows only what the OAuth path imports.
    banner: { js: "const nodeVersion = process.versions.node; Object.defineProperty(process.versions, 'node', { value: undefined, configurable: true });" },
  });
  const seen = [];
  const server = http.createServer((req, res) => {
    seen.push(req.headers.authorization);
    req.resume();
    req.on("end", () => {
      res.writeHead(200, { "content-type": "text/event-stream" });
      const ev = o => res.write(`event: ${o.type}\ndata: ${JSON.stringify(o)}\n\n`);
      const resp = { id: "r1", object: "response", status: "completed", model: "m", output: [{ type: "message", id: "m1", role: "assistant", status: "completed", content: [{ type: "output_text", text: "ok", annotations: [] }] }], usage: { input_tokens: 1, output_tokens: 1, total_tokens: 2 } };
      ev({ type: "response.created", response: { ...resp, status: "in_progress", output: [] } });
      ev({ type: "response.output_item.added", output_index: 0, item: { type: "message", id: "m1", role: "assistant", status: "in_progress", content: [] } });
      ev({ type: "response.content_part.added", output_index: 0, item_id: "m1", content_index: 0, part: { type: "output_text", text: "", annotations: [] } });
      ev({ type: "response.output_text.delta", output_index: 0, item_id: "m1", content_index: 0, delta: "ok" });
      ev({ type: "response.output_item.done", output_index: 0, item: resp.output[0] });
      ev({ type: "response.completed", response: resp });
      res.end();
    });
  });
  await new Promise(r => server.listen(0, "127.0.0.1", r));
  const log = path.join(work, "specifiers.log");
  fs.writeFileSync(log, "");
  try {
    const out = await new Promise((resolve, reject) => {
      const child = spawn(process.execPath, ["--import", "./test/fixtures/oauth-hook.mjs", script, `http://127.0.0.1:${server.address().port}/v1`], {
        env: { ...process.env, PIDROID_RESOLVE_LOG: log },
      });
      let stdout = "";
      let stderr = "";
      child.stdout.on("data", d => (stdout += d));
      child.stderr.on("data", d => (stderr += d));
      child.on("error", reject);
      child.on("close", code => (code === 0 ? resolve(stdout) : reject(new Error(`exit ${code}: ${stderr}`))));
    });
    const result = JSON.parse(out.trim().split("\n").pop());
    assert.equal(result.thrown, undefined);
    assert.equal(result.error, undefined, "the turn raised no error (the stub's throwing refresh was not reached)");
    assert.equal(result.stop, "stop");
    assert.equal(result.classifiers, 0, "no classifier model for an oauth openai");
    assert.deepEqual(seen, ["Bearer pidroid-secret:provider-openai"]);
    const specifiers = fs.readFileSync(log, "utf8").split("\n").filter(Boolean);
    assert.ok(specifiers.length > 0, "the hook recorded imports");
    const bad = specifiers.filter(s => /auth\/oauth\/(?!load)/.test(s) || s.startsWith("node:"));
    assert.deepEqual(bad, [], "no flow module and no node: module was imported");
  } finally {
    server.close();
  }
});

test("stub_login_refresh_throw", async () => {
  const { loadOpenAIChatGPTOAuth } = stubs;
  installOAuthStubs();
  const flow = await loadOpenAIChatGPTOAuth();
  assert.equal(flow.name, "OpenAI (ChatGPT subscription)");
  await assert.rejects(flow.login(), { message: SIGN_IN_ELSEWHERE });
  await assert.rejects(flow.refresh({}), { message: SIGN_IN_ELSEWHERE });
  assert.deepEqual(await flow.toAuth({ access: "pidroid-secret:provider-openai" }), { apiKey: "pidroid-secret:provider-openai" });
});

test("other_stub_throws", async () => {
  const load = stubs;
  installOAuthStubs();
  const keys = { loadAnthropicOAuth: "anthropic", loadOpenAICodexOAuth: "openaiCodex", loadGitHubCopilotOAuth: "githubCopilot", loadOpenRouterOAuth: "openrouter", loadKimiCodingOAuth: "kimiCoding", loadMetaOAuth: "meta", loadXaiOAuth: "xai", loadRadiusOAuth: "radius" };
  for (const [fn, key] of Object.entries(keys)) {
    const flow = await load[fn]({ name: "n", gateway: "g" });
    for (const method of ["login", "refresh", "toAuth"]) {
      await assert.rejects(flow[method]({}), { message: `no sign-in flow ${key} in PiDroid` }, `${key}.${method}`);
    }
  }
});

test("bad_credential_refused", () => {
  const set = new ProviderSet();
  assert.throws(() => set.apply([{ ...OPENAI_OAUTH, credential: "token" }]), /^Error: invalid: bad credential for openai$/);
  assert.equal(set.models.getProvider("openai"), undefined, "a bad entry changes nothing");
});

test("api_key_credential_unchanged", async () => {
  const set = new ProviderSet();
  set.apply([{ ...OPENAI_OAUTH, credential: undefined }, { ...OPENAI_OAUTH, id: "anthropic", placeholder: "pidroid-secret:provider-anthropic", credential: "api_key" }]);
  assert.deepEqual(await set.credentials.read("openai"), { type: "api_key", key: "pidroid-secret:provider-openai" });
  assert.deepEqual(await set.credentials.read("anthropic"), { type: "api_key", key: "pidroid-secret:provider-anthropic" });
  assert.deepEqual(await set.credentials.list(), [
    { providerId: "openai", type: "api_key" },
    { providerId: "anthropic", type: "api_key" },
  ]);
});

test("oauth_credential_reads_placeholder_never_expiring", async () => {
  const set = new ProviderSet();
  set.apply([OPENAI_OAUTH]);
  assert.deepEqual(await set.credentials.read("openai"), { type: "oauth", access: "pidroid-secret:provider-openai", refresh: "", expires: Number.MAX_SAFE_INTEGER });
  assert.deepEqual(await set.credentials.list(), [{ providerId: "openai", type: "oauth" }]);
});
