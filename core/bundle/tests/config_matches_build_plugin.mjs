// Run with cwd runtime-js: build-config.json is the one place the build's data lives (build-plugin.mjs exports its
// `pidroidModules` and `publicBuiltins`), the shims are what src/node-shims derives. Nothing in `src/` imports from `dist/`.
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

// The script lives in core/bundle/tests; it runs with cwd runtime-js.
const { BUILD_CONFIG, PIDROID_MODULES, PUBLIC_BUILTINS } = await import(pathToFileURL(path.resolve("build-plugin.mjs")).href);

const config = JSON.parse(fs.readFileSync("build-config.json", "utf8"));
assert.deepEqual(config, BUILD_CONFIG, "build-plugin.mjs reads build-config.json");
assert.deepEqual(config.pidroidModules, PIDROID_MODULES, "pidroidModules");
assert.deepEqual(config.publicBuiltins, PUBLIC_BUILTINS, "publicBuiltins");

const shims = {};
for (const f of fs.readdirSync("src/node-shims").filter(f => f.endsWith(".ts") && !f.startsWith("_"))) {
  const n = f.slice(0, -3).replace(/__/g, "/");
  shims[`node:${n}`] = `src/node-shims/${f}`;
  shims[n] = `src/node-shims/${f}`;
}
// Besides the Node built-ins, `pako` is aliased to the capped one isomorphic-git reads through.
shims.pako = "src/pako-capped.ts";
assert.deepEqual(config.shims, shims, "shims derive from src/node-shims");

// The sources import nothing generated: the build derives everything else.
assert.equal(config.extraFiles, undefined, "no extraFiles");
const walk = dir => fs.readdirSync(dir, { withFileTypes: true }).flatMap(e => (e.isDirectory() ? walk(path.join(dir, e.name)) : [path.join(dir, e.name)]));
for (const f of walk("src").filter(f => /\.(ts|js|mjs)$/.test(f))) {
  const bad = fs.readFileSync(f, "utf8").match(/from\s+["'](?:\.\.?\/)+dist\//);
  assert.equal(bad, null, `${f} imports from dist/`);
}
for (const pkg of config.stampedPackages) {
  assert.ok(fs.existsSync(`node_modules/${pkg}/package.json`), `${pkg} is installed`);
}
console.log("build-config.json matches");
