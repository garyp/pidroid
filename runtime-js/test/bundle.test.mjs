import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";

test("bundle is self-contained and Node-free", () => {
  const meta = JSON.parse(fs.readFileSync("dist/agent.meta.json", "utf8"));
  const inputs = Object.keys(meta.inputs);
  const externals = Object.values(meta.outputs).flatMap(o => o.imports).filter(i => i.external);
  assert.deepEqual(externals, [], "no external (unbundled) imports");
  assert.ok(!inputs.some(p => /^node:|^(fs|path|os|crypto|child_process|http|https|net|stream|url|util|zlib|buffer|events)$/.test(p)), "no Node built-ins reached as inputs");
  const src = fs.readFileSync("dist/agent.mjs", "utf8");
  assert.ok(!/\brequire\(/.test(src));
  // No DOM in QuickJS: web_core's Lit renderers (its `basicCatalog`) must stay out of the bundle (a2ui/compile.ts).
  assert.ok(!/extends HTMLElement/.test(src), "no Lit element classes");
  assert.match(src, /export\s*\{[^}]*\bboot\b/);
  for (const pkg of ["@earendil-works/pi-durable", "@earendil-works/pi-ai", "@earendil-works/chord", "@a2ui/agent"]) {
    const bytes = Object.values(meta.outputs).flatMap(o => Object.entries(o.inputs)).filter(([p]) => p.includes(`node_modules/${pkg}/`)).reduce((n, [, i]) => n + i.bytesInOutput, 0);
    assert.ok(bytes > 0, `${pkg} is in the bundle`);
  }
});

const PI_PACKAGES = ["pi-durable", "pi-ai", "pi-schema", "chord"];

test("pi_packages_are_1_8_0", () => {
  for (const p of PI_PACKAGES) {
    const v = JSON.parse(fs.readFileSync(`node_modules/@earendil-works/${p}/package.json`, "utf8")).version;
    assert.equal(v, "1.8.0", `${p} installed version`);
  }
  const map = JSON.parse(fs.readFileSync("dist/import-map.json", "utf8"));
  assert.match(map.stamp, /@earendil-works\/pi-durable@1\.8\.0/);
});

/** `dist/agent.mjs` at plan 2g Task 1's start commit (376f535), before any provider beyond Anthropic was bundled. */
const PROVIDER_BASELINE_BYTES = 4_360_224;
/** C17: the required `openai` SDK and `openai-completions` path. */
const REQUIRED_BYTES = 3_000_000;
/** C15: every optional built-in together, on top of the required part. */
const OPTIONAL_BYTES = 1_500_000;

test("bundle_within_provider_budget", () => {
  const size = fs.statSync("dist/agent.mjs").size;
  const ceiling = PROVIDER_BASELINE_BYTES + REQUIRED_BYTES + OPTIONAL_BYTES;
  assert.ok(size <= ceiling, `dist/agent.mjs is ${size} bytes, over ${ceiling}`);
  const meta = JSON.parse(fs.readFileSync("dist/agent.meta.json", "utf8"));
  const inOutput = Object.values(meta.outputs)
    .flatMap(o => Object.entries(o.inputs))
    .filter(([, i]) => i.bytesInOutput > 0)
    .map(([p]) => p.replaceAll("\\", "/"));
  const table = JSON.parse(fs.readFileSync("test/fixtures/providers/builtin-table.json", "utf8"));
  for (const { id } of table) {
    assert.ok(inOutput.some(p => p.endsWith(`@earendil-works/pi-ai/dist/providers/${id}.js`)), `${id}'s factory is bundled`);
  }
  // The required part custom providers need (C17).
  assert.ok(inOutput.some(p => p.endsWith("@earendil-works/pi-ai/dist/api/openai-completions.js")), "openai-completions is bundled");
  assert.ok(inOutput.some(p => p.includes("node_modules/openai/")), "the openai SDK is bundled");
});
