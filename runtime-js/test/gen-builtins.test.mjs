// The built-in table generator (plan 2g Task 5, spec C23): scripts/gen-builtins.mjs reads pi-ai 1.8.0's provider
// factories and writes the JS factories, the Rust table and the fixtures. Here: the checked-in files are what it writes
// now, its rules on fake factories, and the shipped and skipped lists against pi-ai's own registry.
import test from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import { pathToFileURL } from "node:url";
import path from "node:path";
import { REASONS, byName, generate, isReason, judge, readOverrides } from "../scripts/gen-builtins.mjs";
import os from "node:os";

const TABLE = JSON.parse(fs.readFileSync("test/fixtures/providers/builtin-table.json", "utf8"));
const MODELS = JSON.parse(fs.readFileSync("test/fixtures/providers/builtin-models.json", "utf8"));
const SKIPPED = JSON.parse(fs.readFileSync("test/fixtures/providers/builtin-skipped.json", "utf8"));

test("generated_files_up_to_date", () => {
  const r = spawnSync(process.execPath, ["scripts/gen-builtins.mjs", "--check"], { encoding: "utf8" });
  assert.equal(r.status, 0, `gen-builtins --check: ${r.stderr}`);
});

/** A fake pi-ai provider: chat models `models` ({api, baseUrl}), `baseUrl`, and an api-key auth (or none). */
function fake({ id = "fake", baseUrl = "https://api.fake.example/v1", models, apiKey }) {
  return {
    id,
    name: "Fake",
    baseUrl,
    auth: apiKey === undefined ? { oauth: { name: "Fake (subscription)" } } : { apiKey },
    getModels: () => models.map((m, i) => ({ id: `m${i}`, input: ["text"], ...m })),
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
      "base URL needs account settings",
    ],
    ["no base URL of its own", fake({ baseUrl: null, models: [ok], apiKey: envKey("FAKE_API_KEY") }), "several origins"],
    [
      "plain http",
      fake({ baseUrl: "http://api.fake.example/v1", models: [{ api: "openai-completions", baseUrl: "http://api.fake.example/v1" }], apiKey: envKey("FAKE_API_KEY") }),
      "not https",
    ],
    ["OAuth-only auth", fake({ models: [ok] }), "auth is not an env API key"],
    // A provider with a base URL but no chat models (pi-ai's `typesafe` lists only a classifier).
    ["no chat models", fake({ models: [], apiKey: envKey("FAKE_API_KEY") }), "no chat models"],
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
  // One origin, one owner (C3; final review M2): no two shipped rows share an origin, and a row skipped for it
  // names a shipped owner of the same origin.
  const origins = TABLE.map(r => r.origin);
  assert.deepEqual(origins.filter((o, i) => origins.indexOf(o) !== i), [], "shared origins");
  for (const s of SKIPPED) {
    const owner = /^origin already owned by (\S+)$/.exec(s.reason)?.[1];
    if (owner !== undefined) assert.ok(shipped.includes(owner), `${s.id}: its owner ${owner} ships`);
  }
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
  assert.equal(readOverrides()["github-copilot"]?.skip, "base URL needs account settings");
  assert.ok(!TABLE.some(r => r.id === "github-copilot"));
  assert.deepEqual(SKIPPED.find(s => s.id === "github-copilot"), { id: "github-copilot", reason: "base URL needs account settings" });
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
  assert.equal(REASONS.none, "no chat models");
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
