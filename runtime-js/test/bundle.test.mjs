import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";

// The agent bundle (C24): an entry and the chunks the build splits off, listed by dist/agent/manifest.json. The CLI
// (core/bundle) also writes dist/agent/modules.json, a metafile's role: per output, its static and `import()` imports, the
// module it is the entry of, and the bytes each module has in it (a tree-shaken module has none).
const DIR = "dist/agent";
const manifest = () => JSON.parse(fs.readFileSync(`${DIR}/manifest.json`, "utf8"));
const modulesReport = () => JSON.parse(fs.readFileSync(`${DIR}/modules.json`, "utf8"));
/** Tree paths of the modules with bytes in some output. */
const inOutputs = () => Object.values(modulesReport()).flatMap(o => Object.keys(o.modules));
/** Every output file of the agent bundle, entry first, by manifest name. */
const outputs = () => {
  const m = manifest();
  return [m.entry, ...m.chunks].map(name => ({ name, src: fs.readFileSync(`${DIR}/${name}`, "utf8") }));
};

test("bundle is self-contained and Node-free", () => {
  const names = new Set([manifest().entry, ...manifest().chunks]);
  const report = modulesReport();
  assert.deepEqual(Object.keys(report).sort(), [...names].sort(), "the report lists every output");
  // Every import of an output is another output (a relative path), never a bare or `node:` specifier.
  const specifiers = [];
  for (const { name, src } of outputs()) {
    // The top-level static imports (the build puts each at a line start; a `from "x"` in a string or a comment is not one).
    for (const m of src.matchAll(/^import\b[^\n]*?\bfrom\s*"([^"]+)";$|^import\s*"([^"]+)";$/gm)) specifiers.push([name, m[1] ?? m[2]]);
  }
  assert.ok(specifiers.length > 0, "the scan sees imports");
  assert.deepEqual(specifiers.filter(([, s]) => !s.startsWith("./")), [], "no external (unbundled) imports");
  for (const [from, s] of specifiers) assert.ok(names.has(s.slice(2)) || names.has(`chunks/${s.slice(2)}`) || names.has(path.posix.normalize(path.posix.join(path.posix.dirname(from), s))), `${from} imports ${s}, which is not an output`);
  const inputs = inOutputs();
  assert.ok(!inputs.some(p => /^node:|^(fs|path|os|crypto|child_process|http|https|net|stream|url|util|zlib|buffer|events)$/.test(p)), "no Node built-ins reached as inputs");
  for (const { name, src } of outputs()) {
    // Comments (JSDoc usage examples in dependencies) are not calls.
    const code = src.replace(/\/\*[\s\S]*?\*\//g, "").replace(/^\s*\/\/.*$/gm, "");
    assert.ok(!/\brequire\(/.test(code), name);
    // No DOM in QuickJS: web_core's Lit renderers (its `basicCatalog`) must stay out of the bundle (a2ui/compile.ts).
    assert.ok(!/extends HTMLElement/.test(src), `no Lit element classes in ${name}`);
  }
  assert.match(fs.readFileSync(`${DIR}/agent.mjs`, "utf8"), /export\s*\{[^}]*\bboot\b/);
  for (const pkg of ["@earendil-works/pi-durable", "@earendil-works/pi-ai", "@earendil-works/chord", "@a2ui/agent"]) {
    const bytes = Object.values(modulesReport()).flatMap(o => Object.entries(o.modules)).filter(([p]) => p.includes(`node_modules/${pkg}/`)).reduce((n, [, b]) => n + b, 0);
    assert.ok(bytes > 0, `${pkg} is in the bundle`);
  }
});

const PI_PACKAGES = ["pi-durable", "pi-ai", "pi-schema", "chord"];

test("pi_packages_are_1_12_0", () => {
  for (const p of PI_PACKAGES) {
    const v = JSON.parse(fs.readFileSync(`node_modules/@earendil-works/${p}/package.json`, "utf8")).version;
    assert.equal(v, "1.12.0", `${p} installed version`);
  }
  // The API stamp starts with the stamped packages' versions (Rust adds them to the import map's hash).
  const config = JSON.parse(fs.readFileSync("build-config.json", "utf8"));
  assert.ok(config.stampedPackages.includes("@earendil-works/pi-durable"));
});

/**
 * C23 (plan Decision 23): no size limit. Each shipped row's factory module (src/providers.generated.ts), the `openai` SDK
 * and `openai-completions` (which custom providers need) are in the bundle's outputs, the entry or a chunk; the size is
 * printed as a record.
 */
test("bundle_holds_every_shipped_factory", () => {
  const files = outputs();
  const size = name => fs.statSync(`${DIR}/${name}`).size;
  const total = files.reduce((n, f) => n + size(f.name), 0);
  console.log(`${DIR}: ${total} bytes in ${files.length} files (entry ${size("agent.mjs")})`);
  const inOutput = inOutputs();
  const table = JSON.parse(fs.readFileSync("test/fixtures/providers/builtin-table.json", "utf8"));
  const generated = fs.readFileSync("src/providers.generated.ts", "utf8");
  const modules = [...generated.matchAll(/^import \{ \w+ \} from "@earendil-works\/pi-ai\/providers\/([\w-]+)";$/gm)].map(m => m[1]);
  assert.equal(modules.length, table.length, "one factory import per row");
  for (const m of modules) {
    assert.ok(inOutput.some(p => p.endsWith(`@earendil-works/pi-ai/dist/providers/${m}.js`)), `${m}'s factory is bundled`);
  }
  assert.ok(inOutput.some(p => p.endsWith("@earendil-works/pi-ai/dist/api/openai-completions.js")), "openai-completions is bundled");
  assert.ok(inOutput.some(p => p.includes("node_modules/openai/")), "the openai SDK is bundled");
});

/**
 * The SDK package each shipped API's implementation imports (`pi-ai/dist/api/<api>.js`). Mistral's needs none, nor do
 * the classifier and image APIs (Phase 2i), which post with pi-ai's own fetch helpers (`dist/api/json-request.js`,
 * `classifier-shared.js`, `system-one-shared.js`).
 */
const API_SDKS = {
  "openai-completions": "openai",
  "openai-responses": "openai",
  "anthropic-messages": "@anthropic-ai/sdk",
  "google-generative-ai": "@google/genai",
  "mistral-conversations": null,
  "openai-decisions": null,
  "openrouter-chat-images": null,
  "openrouter-images": null,
  "typesafe-system-one": null,
};

/**
 * C24 (plan Decision 24): pi-ai imports each API's implementation with `import()` (`dist/api/<api>.lazy.js`), so each
 * shipped API's `dist/api/<api>.js` is the entry point of a chunk of its own, and it and its SDK are in no output the
 * entry loads at boot (the entry and the chunks it imports statically). An SDK two APIs share (`openai`) is in a chunk
 * both API chunks import.
 */
test("chunks_split_per_api", () => {
  const report = modulesReport();
  const m = manifest();
  assert.deepEqual(Object.keys(report).sort(), [m.entry, ...m.chunks].sort(), "the manifest lists every output");
  assert.equal(m.entry, "agent.mjs");
  // Rolldown's chunk names: `chunks/<name>-<hash>.mjs`, the hash 8 base-36 characters.
  for (const c of m.chunks) assert.match(c, /^chunks\/[\w-]+-[0-9a-z]{8}\.mjs$/, "a hashed chunk name");
  // The outputs loaded at boot: the entry and, transitively, its static imports.
  const boot = new Set([m.entry]);
  for (const todo = [m.entry]; todo.length > 0; ) {
    for (const n of report[todo.pop()].imports) {
      if (!boot.has(n)) boot.add(n), todo.push(n);
    }
  }
  const holding = pred => Object.entries(report).filter(([, o]) => Object.keys(o.modules).some(pred)).map(([n]) => n);
  const table = JSON.parse(fs.readFileSync("test/fixtures/providers/builtin-table.json", "utf8"));
  const apis = [...new Set(table.flatMap(r => r.apis))];
  assert.ok(apis.length > 0, "at least one shipped API");
  for (const api of apis) {
    assert.ok(Object.hasOwn(API_SDKS, api), `${api}: add its SDK to API_SDKS`);
    const file = `@earendil-works/pi-ai/dist/api/${api}.js`;
    const own = holding(p => p.endsWith(file));
    assert.equal(own.length, 1, `${api}: in one output (${own})`);
    assert.ok(m.chunks.includes(own[0]), `${api}: in a chunk, not the entry`);
    assert.ok(report[own[0]].entryPoint?.endsWith(file), `${api}: its own chunk (${own[0]})`);
    assert.ok(!boot.has(own[0]), `${api}: not loaded at boot`);
    const sdk = API_SDKS[api];
    if (sdk === null) continue;
    const sdkOutputs = holding(p => p.includes(`node_modules/${sdk}/`));
    assert.ok(sdkOutputs.length > 0, `${api}: ${sdk} is bundled`);
    for (const o of sdkOutputs) {
      assert.ok(m.chunks.includes(o), `${api}: ${sdk} in a chunk (${o})`);
      assert.ok(!boot.has(o), `${api}: ${sdk} not loaded at boot (${o})`);
    }
  }
});

/** The codemode prelude runs only in the codemode child: no output of the agent bundle holds it (build.mjs checks too). */
test("prelude_in_no_chunk", () => {
  const files = outputs();
  assert.ok(files.length > 1, "the bundle is split");
  for (const { name, src } of files) assert.ok(!src.includes("(function (bridge,"), `${name} holds the codemode prelude`);
});
