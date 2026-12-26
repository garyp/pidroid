// Generates PiDroid's built-in provider table from the installed pi-ai's own catalog (spec C23; plan Decision 21).
//
// Usage, from runtime-js/: `node scripts/gen-builtins.mjs` (writes) or `node scripts/gen-builtins.mjs --check` (writes
// nothing; exits 1 naming each file that would change). `npm run gen:builtins` runs the first.
//
// It loads every provider factory pi-ai 1.12.0 registers (`dist/providers/all.js`: one `import { xProvider } from
// "./x.js"` per factory, and `builtinProviders()` calls each) and calls each one. Every model is judged, of every type
// (chat, classifier and image: `provider.getAllModels?.() ?? provider.getModels()`, pi-ai 1.8.0 `dist/models.d.ts`
// L98), since codemode reaches the classifier and image models of a shipped factory (spec "Models of every type").
// A provider ships when
//   - it has models (pi-ai's `typesafe` has only a classifier, and ships as a key-only row);
//   - every model's `api` is one PiDroid supports ([`SUPPORTED_APIS`]: each has a header preset in Rust,
//     `secrets/presets.rs` `ApiPreset::from_api`, and is bundled once the factory is imported);
//   - the provider's `baseUrl`, when it has one, and every model's share one `https` origin with no `{…}` placeholder
//     (a factory without a base URL of its own, such as OpenCode's, is placed by its models);
//   - its `auth.apiKey` resolves its key from one or more env names: each name the resolver asks is answered alone,
//     and those that come back as `auth.apiKey` are the row's key env names, in the order asked; the first is `env`
//     unless an override names another of them (other auth entries, such as `oauth`, are ignored: C20).
// Otherwise it is skipped with the first failing reason, in that order (see [`REASONS`]). Rows may share an origin
// (Phase 2i: egress attributes each request to its provider by key or tag), so no row is skipped because of another. An
// override's `skip` skips a provider with a reason that names the phase that owns it (plan Decision P1), where pi-ai's
// data would hit another rule first or the rules would ship it: `sign-in flow in Phase 2j` for GitHub Copilot (its
// login replaces the catalog base URL with the account's endpoint, pi-ai 1.8.0 `dist/providers/github-copilot.js`
// L12–14), OpenAI Codex (OAuth only) and Radius (its catalog depends on the credential); `account settings in a later
// phase` for the providers that need a region, resource, project or account value (Amazon Bedrock, Azure, Cloudflare
// Workers AI, Google Vertex; Cloudflare AI Gateway hits the account rule itself). A pi-ai id starting with `custom-`
// stops the generator: it would collide with PiDroid's custom provider ids.
//
// The rows `{id, name, origin, env, apis}` (`apis`: every model's API, sorted) are sorted by name (case-insensitive, by
// the lowercase name's code units, as Rust's `table_alphabetical` sorts; display order only, C21). It writes, through
// `write-if-changed.mjs`:
//   - src/providers.generated.ts: `BUILTIN_FACTORIES`, one import per row;
//   - test/fixtures/providers/builtin-table.json: the rows, which Rust's table must equal (`table_matches_fixture`);
//   - test/fixtures/providers/builtin-models.json: per row, one model per API, of every type (`{api, type, id, baseUrl,
//     images}`, the first of that API in catalog order; chat models first, then classifiers, then image models, so a
//     chat row's first entry is the model a boot on the row starts with), for the Rust spike's mocks;
//   - test/fixtures/providers/builtin-skipped.json: `[{id, reason}]`, sorted by id;
//   - ../core/pidroid-core/src/providers/builtin_table.rs: `BUILTINS`, with each row's `key_hint` from
//     scripts/builtin-overrides.json (`{"<id>": {"keyHint"?: "<host/path>", "env"?: "<one of the row's key envs>",
//     "oauth"?: ["<CONST>"]}}`; each `oauth` name is a `pub const <NAME>: OAuthMethod` of src/providers/oauth.rs and the row
//     lists `AuthMethod::OAuth(oauth::<NAME>)` in that order before its API key
//     or `{"<id>": {"skip": "<reason>"}}`; a hint, env or oauth override for an id that does not ship, or a skip for an id
//     pi-ai does not have, stops the generator).
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { getModelType } from "@earendil-works/pi-ai/models";
import { writeIfChanged } from "./write-if-changed.mjs";

const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const PI_AI = path.join(root, "node_modules/@earendil-works/pi-ai");
const PI_AI_VERSION = "1.12.0";

/**
 * The pi-ai APIs PiDroid supports: each has an `ApiPreset` (Rust) and runs on QuickJS (plan 2g Task 1). The five chat
 * APIs, then the classifier and image APIs (Phase 2i), which send their key as a Bearer token.
 */
export const SUPPORTED_APIS = Object.freeze([
  "anthropic-messages",
  "google-generative-ai",
  "mistral-conversations",
  "openai-completions",
  "openai-responses",
  "openai-decisions",
  "openrouter-chat-images",
  "openrouter-images",
  "typesafe-system-one",
]);

/**
 * The skip reasons, in the order the rules are checked; `signin` is given by overrides only. A phased reason names the
 * phase that will ship the row.
 */
export const REASONS = Object.freeze({
  none: "no models",
  api: api => `api ${api} not supported`,
  account: "account settings in a later phase",
  signin: "sign-in flow in Phase 2j",
  origins: "several origins",
  https: "not https",
  auth: "auth is not an env API key",
});

/** Whether `reason` is one of [`REASONS`]. */
export function isReason(reason) {
  return (
    /^api \S+ not supported$/.test(reason) ||
    [REASONS.none, REASONS.account, REASONS.signin, REASONS.origins, REASONS.https, REASONS.auth].includes(reason)
  );
}

/** Resolves `auth` (a pi-ai `ApiKeyAuth`) with an env that answers `answers`; the names it asked and its result. */
async function resolveWith(auth, answers) {
  const asked = [];
  const ctx = {
    env: async n => {
      asked.push(n);
      return answers[n];
    },
    fileExists: async () => false,
  };
  let result;
  try {
    result = await auth.resolve({ ctx, credential: undefined, signal: new AbortController().signal });
  } catch {
    result = undefined;
  }
  return { asked, result };
}

/**
 * The env names `apiKeyAuth` takes a key from, in the order it asks: each name it asks with no env set, answered alone,
 * comes back as exactly `{ auth: { apiKey } }` (pi-ai 1.8.0 `dist/auth/helpers.js` `envApiKeyAuth`; Anthropic's own
 * resolver, `dist/providers/anthropic.js`, also asks names that resolve a Bearer header or workload federation, which
 * are not keys).
 */
export async function keyEnvs(apiKeyAuth) {
  if (typeof apiKeyAuth?.resolve !== "function") return [];
  const { asked } = await resolveWith(apiKeyAuth, {});
  const keys = [];
  for (const name of new Set(asked)) {
    const probe = `gen-builtins-probe-${name}`;
    const { result } = await resolveWith(apiKeyAuth, { [name]: probe });
    const auth = result?.auth;
    if (auth?.apiKey === probe && (auth.headers === undefined || Object.keys(auth.headers).length === 0)) keys.push(name);
  }
  return keys;
}

/** `url`'s origin, `"account"` for a `{…}` placeholder, or `null` when it is not a URL. */
function originOf(url) {
  if (typeof url !== "string" || url === "") return null;
  if (/[{}]/.test(url)) return "account";
  try {
    return new URL(url).origin;
  } catch {
    return null;
  }
}

/**
 * Judges one pi-ai provider (a factory's result) by the rules above: `{ row, keyEnvs, models }` when it ships (`row`
 * without `keyHint`; `models` every model, of every type), else `{ reason }`. `envOverride`: the override's `env`, if
 * any.
 */
export async function judge(provider, envOverride) {
  if (String(provider.id).startsWith("custom-")) {
    throw new Error(`pi-ai provider ${provider.id} would collide with PiDroid's custom provider ids (custom-<name>)`);
  }
  const models = provider.getAllModels?.() ?? provider.getModels();
  if (models.length === 0) return { reason: REASONS.none };
  const apis = [];
  for (const m of models) {
    if (!SUPPORTED_APIS.includes(m.api)) return { reason: REASONS.api(m.api) };
    if (!apis.includes(m.api)) apis.push(m.api);
  }
  const origins = [...(provider.baseUrl ? [provider.baseUrl] : []), ...models.map(m => m.baseUrl)].map(originOf);
  if (origins.includes("account")) return { reason: REASONS.account };
  const distinct = [...new Set(origins)];
  if (distinct.length !== 1) return { reason: REASONS.origins };
  const [origin] = distinct;
  if (origin === null || !origin.startsWith("https://")) return { reason: REASONS.https };
  const envs = await keyEnvs(provider.auth?.apiKey);
  if (envs.length === 0) return { reason: REASONS.auth };
  if (envOverride !== undefined && !envs.includes(envOverride)) {
    throw new Error(`override env ${envOverride} for ${provider.id} is not one of its key env names ${envs.join(", ")}`);
  }
  return {
    row: { id: provider.id, name: provider.name, origin, env: envOverride ?? envs[0], apis: apis.sort() },
    keyEnvs: envs,
    models,
  };
}

/** Rows by name, ignoring case: the lowercase names' code units, as Rust's `table_alphabetical` sorts them. */
export function byName(a, b) {
  const x = a.name.toLowerCase();
  const y = b.name.toLowerCase();
  return x < y ? -1 : x > y ? 1 : 0;
}

/**
 * The factories `dist/providers/all.js` imports for `builtinProviders()`: `[{ module, exportName }]`, in its order.
 * `googleAiUltraProvider`, which `all.js` imports and leaves out of that list (it needs the app's own Google client),
 * is not one.
 */
export function factoryModules(piAi = PI_AI) {
  const all = fs.readFileSync(path.join(piAi, "dist/providers/all.js"), "utf8");
  return [...all.matchAll(/^import \{ (\w+Provider) \} from "\.\/([\w-]+)\.js";$/gm)]
    .map(([, exportName, module]) => ({ module, exportName }))
    .filter(f => f.module !== "google-ai-ultra");
}

/** Loads and calls every factory; checks the set against `builtinProviders()` (the same file). */
async function loadFactories(piAi = PI_AI) {
  const { version } = JSON.parse(fs.readFileSync(path.join(piAi, "package.json"), "utf8"));
  if (version !== PI_AI_VERSION) throw new Error(`pi-ai is ${version}; the generator reads ${PI_AI_VERSION}'s catalog`);
  const out = [];
  for (const { module, exportName } of factoryModules(piAi)) {
    const mod = await import(pathToFileURL(path.join(piAi, `dist/providers/${module}.js`)).href);
    const factory = mod[exportName];
    if (typeof factory !== "function") throw new Error(`dist/providers/${module}.js does not export ${exportName}`);
    out.push({ module, exportName, provider: factory() });
  }
  const { builtinProviders } = await import(pathToFileURL(path.join(piAi, "dist/providers/all.js")).href);
  const want = builtinProviders().map(p => p.id).sort();
  const got = out.map(f => f.provider.id).sort();
  if (JSON.stringify(want) !== JSON.stringify(got)) {
    throw new Error(`all.js imports ${got.join(",")} but builtinProviders() lists ${want.join(",")}`);
  }
  return out;
}

/** pi-ai's model types, in the order the models fixture lists them. */
const MODEL_TYPES = ["chat", "classifier", "image"];

/**
 * One model per API, of every type (the first of each API in catalog order): chat entries first, then classifier, then
 * image, each group in order of first appearance. `type` is pi-ai's `getModelType` (`chat` when absent).
 */
function modelsPerApi(models) {
  const seen = new Map();
  for (const m of models) {
    const type = getModelType(m);
    if (!MODEL_TYPES.includes(type)) throw new Error(`model ${m.provider}/${m.id} has unknown type ${type}`);
    if (!seen.has(m.api)) {
      seen.set(m.api, { api: m.api, type, id: m.id, baseUrl: m.baseUrl, images: (m.input ?? []).includes("image") });
    }
  }
  return MODEL_TYPES.flatMap(t => [...seen.values()].filter(m => m.type === t));
}

/** A Rust string literal for plain ASCII text (no quote, backslash or control character). */
function rustStr(s) {
  if (!/^[\x20-\x7e]*$/.test(s) || /["\\]/.test(s)) throw new Error(`not plain text for a Rust literal: ${JSON.stringify(s)}`);
  return `"${s}"`;
}

/** The `apis` field as rustfmt writes it: one line while the array is at most 60 wide (`array_width`), else one per line. */
function rustApis(apis) {
  const inline = `[${apis.map(rustStr).join(", ")}]`;
  if (inline.length <= 60) return [`            apis: &${inline},`];
  return ["            apis: &[", ...apis.map(a => `                ${rustStr(a)},`), "            ],"];
}

const HEADER = "@generated by runtime-js/scripts/gen-builtins.mjs; do not edit";

function rustTable(rows, cfgs = oauthCfgs()) {
  const lines = [
    `// ${HEADER}.`,
    `// From @earendil-works/pi-ai ${PI_AI_VERSION}'s provider factories; regenerate with \`npm run gen:builtins\`.`,
    "",
    "use super::builtin::{ApiKeyMethod, AuthMethod, BuiltinProvider};",
    "use super::oauth;",
    "",
    "/// The shipped built-ins, alphabetical by name (display order only, C21).",
    "pub const BUILTINS: &[BuiltinProvider] = &[",
  ];
  for (const r of rows) {
    lines.push(
      "    BuiltinProvider {",
      `        id: ${rustStr(r.id)},`,
      `        name: ${rustStr(r.name)},`,
      `        key_hint: ${r.keyHint === undefined ? "None" : `Some(${rustStr(r.keyHint)})`},`,
      "        auth_methods: &[",
      ...(r.oauth ?? []).flatMap(n => [
        // A const compiled in only under a `cfg` (CHATGPT: Decision 17, F17) is listed under the same one.
        ...(cfgs.has(n) ? [`            ${cfgs.get(n)}`] : []),
        `            AuthMethod::OAuth(oauth::${n}),`,
      ]),
      "            AuthMethod::ApiKey(ApiKeyMethod {",
      ...rustApis(r.apis).map(l => `    ${l}`),
      `                origin: ${rustStr(r.origin)},`,
      `                env: ${rustStr(r.env)},`,
      "            }),",
      "        ],",
      "    },",
    );
  }
  lines.push("];", "");
  return lines.join("\n");
}

function tsFactories(rows, factories) {
  const lines = [
    `// ${HEADER}.`,
    `// The shipped built-in providers' pi-ai ${PI_AI_VERSION} factories, one import each, so a provider not listed here is not`,
    "// bundled. Rows and order are the built-in table's (test/fixtures/providers/builtin-table.json; by display name).",
    'import type { Provider } from "@earendil-works/pi-ai/models";',
  ];
  for (const r of rows) {
    const f = factories.get(r.id);
    lines.push(`import { ${f.exportName} } from "@earendil-works/pi-ai/providers/${f.module}";`);
  }
  lines.push(
    "",
    "/** The shipped built-in providers' factories, by pi-ai provider id, in the built-in table's order. */",
    "export const BUILTIN_FACTORIES: Readonly<Record<string, () => Provider>> = Object.freeze({",
  );
  for (const r of rows) lines.push(`  ${JSON.stringify(r.id)}: ${factories.get(r.id).exportName},`);
  lines.push("});", "");
  return lines.join("\n");
}

const json = v => `${JSON.stringify(v, null, 2)}\n`;

/** The generated files: `{ [path relative to runtime-js/]: contents }`. */
export async function generate({ piAi = PI_AI, overrides = readOverrides() } = {}) {
  const factories = await loadFactories(piAi);
  const rows = [];
  const skipped = [];
  const models = new Map();
  for (const id of Object.keys(overrides)) {
    if (overrides[id].skip !== undefined && !factories.some(f => f.provider.id === id)) {
      throw new Error(`builtin-overrides.json skips ${id}, which pi-ai does not have`);
    }
  }
  for (const f of factories) {
    const skip = overrides[f.provider.id]?.skip;
    if (skip !== undefined) {
      skipped.push({ id: f.provider.id, reason: skip });
      continue;
    }
    const res = await judge(f.provider, overrides[f.provider.id]?.env);
    if (res.reason !== undefined) {
      skipped.push({ id: f.provider.id, reason: res.reason });
      continue;
    }
    rows.push(res.row);
    models.set(res.row.id, modelsPerApi(res.models));
  }
  for (const id of Object.keys(overrides)) {
    if (overrides[id].skip === undefined && !rows.some(r => r.id === id)) {
      throw new Error(`builtin-overrides.json names ${id}, which does not ship`);
    }
  }
  rows.sort(byName);
  skipped.sort((a, b) => (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
  const byId = new Map(factories.map(f => [f.provider.id, f]));
  const hinted = rows.map(r => ({ ...r, keyHint: overrides[r.id]?.keyHint, oauth: overrides[r.id]?.oauth }));
  return {
    "src/providers.generated.ts": tsFactories(rows, byId),
    "test/fixtures/providers/builtin-table.json": json(rows),
    "test/fixtures/providers/builtin-models.json": json(rows.map(r => ({ id: r.id, models: models.get(r.id) }))),
    "test/fixtures/providers/builtin-skipped.json": json(skipped),
    "../core/pidroid-core/src/providers/builtin_table.rs": rustTable(hinted),
  };
}

/** The `pub const <NAME>: OAuthMethod` names `src/providers/oauth.rs` exports. */
function oauthConsts() {
  const src = fs.readFileSync(path.join(root, "../core/pidroid-core/src/providers/oauth.rs"), "utf8");
  return [...src.matchAll(/^pub const ([A-Z0-9_]+): OAuthMethod\b/gm)].map(m => m[1]);
}

/**
 * The `#[cfg(...)]` attribute on each `pub const <NAME>: OAuthMethod` of `src/providers/oauth.rs` that has one (among
 * the doc comments and attributes right above it), by name: the table lists that method under the same `cfg`.
 */
export function oauthCfgs(src = fs.readFileSync(path.join(root, "../core/pidroid-core/src/providers/oauth.rs"), "utf8")) {
  const lines = src.split("\n");
  const cfgs = new Map();
  lines.forEach((line, i) => {
    const m = /^pub const ([A-Z0-9_]+): OAuthMethod\b/.exec(line);
    if (!m) return;
    for (let j = i - 1; j >= 0 && /^(\/\/\/|#\[)/.test(lines[j]); j--) {
      if (lines[j].startsWith("#[cfg(")) {
        if (cfgs.has(m[1])) throw new Error(`oauth.rs: ${m[1]} has more than one #[cfg]`);
        cfgs.set(m[1], lines[j].trim());
      }
    }
  });
  return cfgs;
}

/**
 * scripts/builtin-overrides.json, checked: each entry has only `keyHint`, `env` (plain strings) and `oauth` (names `oauth.rs` exports), or only `skip`,
 * one of [`REASONS`].
 */
export function readOverrides(file = path.join(root, "scripts/builtin-overrides.json")) {
  const o = JSON.parse(fs.readFileSync(file, "utf8"));
  for (const [id, v] of Object.entries(o)) {
    for (const [k, s] of Object.entries(v)) {
      if (k === "oauth") {
        const known = oauthConsts();
        if (!Array.isArray(s) || s.length === 0 || s.some(n => typeof n !== "string")) {
          throw new Error(`builtin-overrides.json ${id}: bad field ${k}`);
        }
        for (const n of s) if (!known.includes(n)) throw new Error(`builtin-overrides.json ${id}: unknown oauth method ${n}`);
        continue;
      }
      if (!["keyHint", "env", "skip"].includes(k) || typeof s !== "string" || s === "") {
        throw new Error(`builtin-overrides.json ${id}: bad field ${k}`);
      }
    }
    if (v.skip !== undefined) {
      if (Object.keys(v).length !== 1) throw new Error(`builtin-overrides.json ${id}: a skip stands alone`);
      if (!isReason(v.skip)) throw new Error(`builtin-overrides.json ${id}: bad skip reason ${v.skip}`);
    }
  }
  return o;
}

async function main() {
  const check = process.argv.includes("--check");
  const files = await generate();
  const stale = [];
  for (const [rel, text] of Object.entries(files)) {
    const file = path.join(root, rel);
    if (check) {
      let now = null;
      try {
        now = fs.readFileSync(file, "utf8");
      } catch (e) {
        if (e.code !== "ENOENT") throw e;
      }
      if (now !== text) stale.push(rel);
    } else if (writeIfChanged(file, text)) {
      console.log(`wrote ${rel}`);
    }
  }
  if (stale.length > 0) {
    console.error(`stale (run \`npm run gen:builtins\`):\n${stale.map(s => `  ${s}`).join("\n")}`);
    process.exit(1);
  }
}

if (process.argv[1] && pathToFileURL(path.resolve(process.argv[1])).href === import.meta.url) await main();
