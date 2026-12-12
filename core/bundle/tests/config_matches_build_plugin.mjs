// Run with cwd runtime-js: build-config.json is the one place the build's data lives (build-plugin.mjs exports its
// `pidroidModules` and `publicBuiltins`), the shims are what src/node-shims derives, and each extra file is one the
// sources import.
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
assert.deepEqual(config.shims, shims, "shims derive from src/node-shims");

const sources = fs.readFileSync("src/builtins/a2ui/compile.ts", "utf8").concat(fs.readFileSync("src/builtins/skills/index.ts", "utf8"));
for (const f of config.extraFiles) {
  assert.ok(fs.existsSync(f) && sources.includes(f.slice("dist/".length)), `${f} is imported by the sources`);
}
for (const pkg of config.stampedPackages) {
  assert.ok(fs.existsSync(`node_modules/${pkg}/package.json`), `${pkg} is installed`);
}
console.log("build-config.json matches");
