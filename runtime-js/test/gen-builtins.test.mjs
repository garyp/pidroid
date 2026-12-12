// The built-in table generator (plan 2g Task 5, spec C23): scripts/gen-builtins.mjs reads pi-ai 1.8.0's provider
// factories and writes the JS factories, the Rust table and the fixtures. Here: the checked-in files are what it writes
// now, its rules on fake factories, and the shipped and skipped lists against pi-ai's own registry.
import test from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import { pathToFileURL } from "node:url";
import path from "node:path";
import { REASONS, byName, generate, isReason, judge, oauthCfgs, readOverrides } from "../scripts/gen-builtins.mjs";
import os from "node:os";

const TABLE = JSON.parse(fs.readFileSync("test/fixtures/providers/builtin-table.json", "utf8"));
const MODELS = JSON.parse(fs.readFileSync("test/fixtures/providers/builtin-models.json", "utf8"));
const SKIPPED = JSON.parse(fs.readFileSync("test/fixtures/providers/builtin-skipped.json", "utf8"));

test("generated_files_up_to_date", () => {
  const r = spawnSync(process.execPath, ["scripts/gen-builtins.mjs", "--check"], { encoding: "utf8" });
  assert.equal(r.status, 0, `gen-builtins --check: ${r.stderr}`);
});

/**
 * A fake pi-ai provider: models `models` ({api, baseUrl, type?}; no `type` is a chat model, as pi-ai's `getModelType`),
 * `baseUrl`, and an api-key auth (or none). `getModels()` lists the chat models, `getAllModels()` every model (pi-ai
 * 1.8.0 `dist/models.d.ts` L98).
 */
function fake(opts) {
  const { id = "fake", models, apiKey } = opts;
  // An explicit `baseUrl: undefined` means no base URL of its own (a destructuring default would replace it).
  const baseUrl = "baseUrl" in opts ? opts.baseUrl : "https://api.fake.example/v1";
  const all = models.map((m, i) => ({ id: `m${i}`, input: ["text"], ...m }));
  return {
    id,
    name: "Fake",
    baseUrl,
    auth: apiKey === undefined ? { oauth: { name: "Fake (subscription)" } } : { apiKey },
    getModels: () => all.filter(m => (m.type ?? "chat") === "chat"),
    getAllModels: () => all,
  };
}

/** pi-ai's `envApiKeyAuth` shape (dist/auth/helpers.js): the first env name set resolves the key. */
function envKey(...names) {
  return {
    name: "Fake API key",
    resolve: async ({ ctx }) => {
      for (const n of names) {
        const v = await ctx.env(n);
        if (v) return { auth: { apiKey: v }, source: n };
      }
      return undefined;
    },
  };
}

test("rules_table", async () => {
  const ok = { api: "openai-completions", baseUrl: "https://api.fake.example/v1" };
  const cases = [
    ["an unsupported api", fake({ models: [ok, { api: "x", baseUrl: ok.baseUrl }], apiKey: envKey("FAKE_API_KEY") }), "api x not supported"],
    [
      "models on two origins",
      fake({ models: [ok, { api: "openai-completions", baseUrl: "https://other.example/v1" }], apiKey: envKey("FAKE_API_KEY") }),
      "several origins",
    ],
    [
      "a base URL with an account placeholder",
      fake({
        baseUrl: "https://{account}.x.com/v1",
        models: [{ api: "openai-completions", baseUrl: "https://{account}.x.com/v1" }],
        apiKey: envKey("FAKE_API_KEY"),
      }),
      "account settings in a later phase",
    ],
    // No base URL of its own counts no origin (spec "Generator and table", A11): its models' origins decide.
    [
      "no base URL, models on two origins",
      fake({ baseUrl: undefined, models: [ok, { api: "openai-completions", baseUrl: "https://other.example/v1" }], apiKey: envKey("FAKE_API_KEY") }),
      "several origins",
    ],
    // Every model is judged, of every type (A21): a classifier on an unsupported API skips the row.
    [
      "a classifier on an unsupported api",
      fake({ models: [ok, { api: "z-classify", baseUrl: ok.baseUrl, type: "classifier" }], apiKey: envKey("FAKE_API_KEY") }),
      "api z-classify not supported",
    ],
    [
      "plain http",
      fake({ baseUrl: "http://api.fake.example/v1", models: [{ api: "openai-completions", baseUrl: "http://api.fake.example/v1" }], apiKey: envKey("FAKE_API_KEY") }),
      "not https",
    ],
    ["OAuth-only auth", fake({ models: [ok] }), "auth is not an env API key"],
    ["no models", fake({ models: [], apiKey: envKey("FAKE_API_KEY") }), "no models"],
    [
      "a key only as a Bearer header",
      fake({
        models: [ok],
        apiKey: { resolve: async ({ ctx }) => ((await ctx.env("FAKE_TOKEN")) ? { auth: { headers: { Authorization: "Bearer t" } } } : undefined) },
      }),
      "auth is not an env API key",
    ],
  ];
  for (const [label, provider, reason] of cases) {
    const got = await judge(provider);
    assert.deepEqual(got, { reason }, label);
    assert.ok(isReason(reason), `${label}: one of the reasons`);
  }
  const shipped = await judge(fake({ models: [ok, { ...ok, api: "anthropic-messages" }], apiKey: envKey("FAKE_API_KEY", "FAKE_KEY") }));
  assert.deepEqual(shipped.row, {
    id: "fake",
    name: "Fake",
    origin: "https://api.fake.example",
    env: "FAKE_API_KEY",
    apis: ["anthropic-messages", "openai-completions"],
  });
  assert.deepEqual(shipped.keyEnvs, ["FAKE_API_KEY", "FAKE_KEY"]);
  // No base URL of its own, models on one origin: ships on that origin.
  const noBase = await judge(fake({ baseUrl: undefined, models: [ok], apiKey: envKey("FAKE_API_KEY") }));
  assert.equal(noBase.row?.origin, "https://api.fake.example");
  // A classifier-only provider on a supported API ships (a key-only row), listing its classifier's API.
  const classifier = { api: "typesafe-system-one", baseUrl: ok.baseUrl, type: "classifier" };
  const keyOnly = await judge(fake({ models: [classifier], apiKey: envKey("FAKE_API_KEY") }));
  assert.deepEqual(keyOnly.row?.apis, ["typesafe-system-one"]);
  // Every model's API is listed, sorted, of every type.
  const mixed = await judge(fake({ models: [ok, classifier, { api: "openrouter-images", baseUrl: ok.baseUrl, type: "image" }], apiKey: envKey("FAKE_API_KEY") }));
  assert.deepEqual(mixed.row?.apis, ["openai-completions", "openrouter-images", "typesafe-system-one"]);
  // An override picks another of the row's key env names, and only one of them.
  assert.equal((await judge(fake({ models: [ok], apiKey: envKey("FAKE_API_KEY", "FAKE_KEY") }), "FAKE_KEY")).row.env, "FAKE_KEY");
  await assert.rejects(judge(fake({ models: [ok], apiKey: envKey("FAKE_API_KEY") }), "OTHER"), /not one of its key env names/);
  await assert.rejects(judge(fake({ id: "custom-x", models: [ok], apiKey: envKey("FAKE_API_KEY") })), /custom provider ids/);
  assert.equal(REASONS.api("y"), "api y not supported");
});

test("skips_have_reasons", async () => {
  const shipped = TABLE.map(r => r.id);
  const skipped = SKIPPED.map(s => s.id);
  for (const s of SKIPPED) {
    assert.deepEqual(Object.keys(s), ["id", "reason"]);
    assert.ok(isReason(s.reason), `${s.id}: ${s.reason}`);
  }
  assert.deepEqual(skipped, [...skipped].sort(), "skipped ids sorted");
  assert.deepEqual(shipped.filter(id => skipped.includes(id)), [], "no id both shipped and skipped");
  // The Values table's eight skips, each reason naming the phase that owns the row (plan Decision P1). Rows may share an
  // origin (Phase 2i), so no row is skipped for another's.
  const account = "account settings in a later phase";
  const signin = "sign-in flow in Phase 2j";
  assert.deepEqual(SKIPPED, [
    { id: "amazon-bedrock", reason: account },
    { id: "azure", reason: account },
    { id: "cloudflare-ai-gateway", reason: account },
    { id: "cloudflare-workers-ai", reason: account },
    { id: "github-copilot", reason: signin },
    { id: "google-vertex", reason: account },
    { id: "openai-codex", reason: signin },
    { id: "radius", reason: signin },
  ]);
  for (const s of SKIPPED) assert.doesNotMatch(s.reason, /origin already owned/, s.id);
  // Every factory pi-ai registers (dist/providers/all.js `builtinProviders()`) is shipped or skipped.
  const { builtinProviders } = await import(
    pathToFileURL(path.resolve("node_modules/@earendil-works/pi-ai/dist/providers/all.js")).href
  );
  const all = builtinProviders().map(p => p.id).sort();
  assert.deepEqual([...shipped, ...skipped].sort(), all);
  // The table is sorted by name, ignoring case (C21), and each row has its per-API models in the same order.
  assert.deepEqual([...TABLE].sort(byName), TABLE);
  assert.deepEqual(MODELS.map(m => m.id), shipped);
  for (const { id, models } of MODELS) {
    const row = TABLE.find(r => r.id === id);
    assert.deepEqual(models.map(m => m.api).sort(), row.apis, `${id}: one model per API`);
    for (const m of models) assert.equal(new URL(m.baseUrl).origin, row.origin, `${id} ${m.id}`);
  }
});

// The five rows Phase 2i ships (spec "Generator and table"; Values table "New rows").
test("new_rows_ship", () => {
  const ids = TABLE.map(r => r.id);
  for (const id of ["opencode", "opencode-go", "qwen-token-plan-individual", "qwen-token-plan-individual-cn", "typesafe"]) {
    assert.ok(ids.includes(id), `${id} ships`);
  }
  const opencode = TABLE.find(r => r.id === "opencode");
  assert.deepEqual(opencode.apis, [
    "anthropic-messages",
    "google-generative-ai",
    "openai-completions",
    "openai-responses",
    "typesafe-system-one",
  ]);
  assert.equal(opencode.origin, "https://opencode.ai");
  const typesafe = TABLE.find(r => r.id === "typesafe");
  assert.deepEqual(typesafe.apis, ["typesafe-system-one"]);
  assert.equal(typesafe.origin, "https://api.typesafe.ai");
  assert.equal(typesafe.env, "TYPESAFE_API_KEY");
  assert.equal(TABLE.length, 35);
});

// A21: each row lists every model's API, of every type, and the models fixture one model per API with its type, chat
// models first, so a row's first entry is a chat model when it has one.
test("non_chat_apis_listed", async () => {
  const { builtinProviders } = await import(
    pathToFileURL(path.resolve("node_modules/@earendil-works/pi-ai/dist/providers/all.js")).href
  );
  const providers = new Map(builtinProviders().map(p => [p.id, p]));
  const ORDER = ["chat", "classifier", "image"];
  for (const row of TABLE) {
    const provider = providers.get(row.id);
    const all = provider.getAllModels?.() ?? provider.getModels();
    assert.deepEqual(row.apis, [...new Set(all.map(m => m.api))].sort(), `${row.id}: apis`);
    const { models } = MODELS.find(m => m.id === row.id);
    assert.deepEqual(models.map(m => m.api).sort(), row.apis, `${row.id}: one model per API`);
    for (const m of models) {
      assert.deepEqual(Object.keys(m), ["api", "type", "id", "baseUrl", "images"], `${row.id} ${m.id}: shape`);
      const upstream = all.find(x => x.id === m.id && x.api === m.api);
      assert.ok(upstream, `${row.id} ${m.id} is a pi-ai model`);
      assert.equal(m.type, upstream.type ?? "chat", `${row.id} ${m.id}: type`);
    }
    const ranks = models.map(m => ORDER.indexOf(m.type));
    assert.ok(!ranks.includes(-1), `${row.id}: known types`);
    assert.deepEqual(ranks, [...ranks].sort((a, b) => a - b), `${row.id}: chat first, then classifier, then image`);
  }
});

test("google_ships", () => {
  const google = TABLE.find(r => r.id === "google");
  assert.ok(google, "google is a row");
  assert.deepEqual(google.apis, ["google-generative-ai"]);
});

test("overrides_name_shipped_rows", () => {
  const overrides = readOverrides();
  const shipped = TABLE.map(r => r.id);
  for (const [id, o] of Object.entries(overrides)) {
    if (o.skip !== undefined) {
      assert.deepEqual(SKIPPED.find(s => s.id === id), { id, reason: o.skip }, `${id} is skipped for its override's reason`);
      continue;
    }
    assert.ok(shipped.includes(id), `${id} ships`);
    if (o.env !== undefined) assert.equal(TABLE.find(r => r.id === id).env, o.env, `${id}: the override's env`);
  }
  // Task 2's seven hints, Google's included.
  assert.deepEqual(Object.keys(overrides).filter(id => overrides[id].keyHint).sort(), [
    "anthropic",
    "google",
    "groq",
    "mistral",
    "openai",
    "openrouter",
    "xai",
  ]);
  assert.equal(overrides.google.keyHint, "aistudio.google.com");
});

// GitHub Copilot's endpoint is per account in practice (pi-ai 1.8.0 `dist/providers/github-copilot.js` L12–14: "The
// login replaces the catalog base URL with the account's endpoint"), so an override skips it.
test("github_copilot_skipped", () => {
  assert.equal(readOverrides()["github-copilot"]?.skip, "sign-in flow in Phase 2j");
  assert.ok(!TABLE.some(r => r.id === "github-copilot"));
  assert.deepEqual(SKIPPED.find(s => s.id === "github-copilot"), { id: "github-copilot", reason: "sign-in flow in Phase 2j" });
});

test("isReason", () => {
  assert.equal(REASONS.signin, "sign-in flow in Phase 2j");
  assert.equal(REASONS.account, "account settings in a later phase");
  assert.ok(isReason(REASONS.signin));
  assert.ok(isReason(REASONS.account));
  assert.ok(!isReason("origin already owned by qwen-token-plan"));
  assert.equal(REASONS.shared, undefined);
});

test("override_skip_honored_and_checked", async () => {
  const shipping = TABLE.find(r => !Object.hasOwn(readOverrides(), r.id)).id;
  const files = await generate({ overrides: { [shipping]: { skip: REASONS.account } } });
  const table = JSON.parse(files["test/fixtures/providers/builtin-table.json"]);
  const skipped = JSON.parse(files["test/fixtures/providers/builtin-skipped.json"]);
  assert.ok(!table.some(r => r.id === shipping), `${shipping} no longer ships`);
  assert.deepEqual(skipped.find(s => s.id === shipping), { id: shipping, reason: REASONS.account });
  assert.ok(!files["src/providers.generated.ts"].includes(`"${shipping}"`));
  // A skip names a known reason, stands alone, and names a provider pi-ai has.
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "overrides-"));
  const write = o => {
    const f = path.join(dir, "o.json");
    fs.writeFileSync(f, JSON.stringify(o));
    return f;
  };
  assert.throws(() => readOverrides(write({ x: { skip: "because" } })), /bad skip reason/);
  assert.throws(() => readOverrides(write({ x: { skip: REASONS.account, keyHint: "x.example" } })), /skip stands alone/);
  await assert.rejects(generate({ overrides: { "no-such-provider": { skip: REASONS.account } } }), /no-such-provider/);
  fs.rmSync(dir, { recursive: true, force: true });
  assert.ok(isReason(REASONS.none));
  assert.equal(REASONS.none, "no models");
});

// Plan 2h Task 1: an override's `oauth` lists method constants `oauth.rs` exports; they come first in the row.
test("oauth_override_emits_methods_first", async () => {
  const files = await generate({ overrides: { openai: { oauth: ["CHATGPT"] } } });
  const rs = files["../core/pidroid-core/src/providers/builtin_table.rs"];
  assert.match(rs, /use super::\{[^}]*oauth[^}]*\}|use super::oauth;/);
  const row = rs.slice(rs.indexOf('id: "openai",'), rs.indexOf('id: "openrouter",'));
  const oauth = row.indexOf("AuthMethod::OAuth(oauth::CHATGPT)");
  assert.ok(oauth >= 0, "the OAuth method is listed");
  assert.ok(oauth < row.indexOf("AuthMethod::ApiKey("), "OAuth methods come before the API key");
  // The shipped overrides give exactly these two rows a method.
  const shipped = readOverrides();
  assert.deepEqual(shipped.openrouter.oauth, ["OPENROUTER_OAUTH"]);
  assert.deepEqual(shipped.openai.oauth, ["CHATGPT"]);
});

// Phase 4b Task 1 (Decision 17, F17): a method const compiled in only under a `cfg` is listed under the same one.
test("oauth_entry_copies_const_cfg", async () => {
  const cfgs = oauthCfgs();
  assert.equal(cfgs.get("CHATGPT"), '#[cfg(any(feature = "test-hooks", pidroid_siwc))]');
  assert.equal(cfgs.has("OPENROUTER_OAUTH"), false);
  const rs = (await generate())["../core/pidroid-core/src/providers/builtin_table.rs"];
  assert.match(
    rs,
    /\n {12}#\[cfg\(any\(feature = "test-hooks", pidroid_siwc\)\)\]\n {12}AuthMethod::OAuth\(oauth::CHATGPT\),/,
  );
  assert.match(rs, /\n {8}auth_methods: &\[\n {12}AuthMethod::OAuth\(oauth::OPENROUTER_OAUTH\),/);
  const src = "/// A.\n#[cfg(foo)]\n#[cfg(bar)]\npub const X: OAuthMethod = OAuthMethod {";
  assert.throws(() => oauthCfgs(src), /X has more than one #\[cfg\]/);
});

test("unknown_oauth_const_refused", async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "overrides-"));
  const f = path.join(dir, "o.json");
  fs.writeFileSync(f, JSON.stringify({ openai: { oauth: ["NOPE"] } }));
  assert.throws(() => readOverrides(f), /builtin-overrides\.json openai: unknown oauth method NOPE/);
  fs.writeFileSync(f, JSON.stringify({ openai: { oauth: "CHATGPT" } }));
  assert.throws(() => readOverrides(f), /bad field oauth/);
  fs.rmSync(dir, { recursive: true, force: true });
});

test("oauth_on_skipped_row_refused", async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "overrides-"));
  const f = path.join(dir, "o.json");
  fs.writeFileSync(f, JSON.stringify({ "github-copilot": { skip: REASONS.account, oauth: ["CHATGPT"] } }));
  assert.throws(() => readOverrides(f), /skip stands alone/);
  fs.rmSync(dir, { recursive: true, force: true });
  // An oauth override for a row the rules skip stops the generator.
  const skippedId = SKIPPED.find(x => x.id !== "github-copilot").id;
  await assert.rejects(generate({ overrides: { [skippedId]: { oauth: ["CHATGPT"] } } }), new RegExp(`${skippedId}.*does not ship`));
});
