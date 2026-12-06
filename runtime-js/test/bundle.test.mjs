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

/**
 * C23 (plan Decision 23): no size limit. Each shipped row's factory module (src/providers.generated.ts), the `openai` SDK
 * and `openai-completions` (which custom providers need) are in the bundle; the size is printed as a record.
 */
test("bundle_holds_every_shipped_factory", () => {
  const size = fs.statSync("dist/agent.mjs").size;
  console.log(`dist/agent.mjs: ${size} bytes`);
  const meta = JSON.parse(fs.readFileSync("dist/agent.meta.json", "utf8"));
  const inOutput = Object.values(meta.outputs)
    .flatMap(o => Object.entries(o.inputs))
    .filter(([, i]) => i.bytesInOutput > 0)
    .map(([p]) => p.replaceAll("\\", "/"));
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
