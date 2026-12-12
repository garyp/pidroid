// Run with cwd runtime-js: build-config.json equals the constants build-plugin.mjs exports, and (until Task 3
// removes them) the ones build.mjs holds as source text, and the shims are what src/node-shims derives.
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

// The script lives in core/bundle/tests; it runs with cwd runtime-js.
const { PIDROID_MODULES, PUBLIC_BUILTINS } = await import(pathToFileURL(path.resolve("build-plugin.mjs")).href);

const config = JSON.parse(fs.readFileSync("build-config.json", "utf8"));
assert.deepEqual(config.pidroidModules, PIDROID_MODULES, "pidroidModules");
assert.deepEqual(config.publicBuiltins, PUBLIC_BUILTINS, "publicBuiltins");

const shims = {};
for (const f of fs.readdirSync("src/node-shims").filter(f => f.endsWith(".ts") && !f.startsWith("_"))) {
  const n = f.slice(0, -3).replace(/__/g, "/");
  shims[`node:${n}`] = `src/node-shims/${f}`;
  shims[n] = `src/node-shims/${f}`;
}
assert.deepEqual(config.shims, shims, "shims derive from src/node-shims");

// build.mjs keeps the rest inline: each value must still appear there, as written.
const build = fs.readFileSync("build.mjs", "utf8");
for (const v of [...config.inject, ...config.banned, ...config.required, config.preludeMarker]) {
  assert.ok(build.includes(v), `build.mjs mentions ${JSON.stringify(v)}`);
}
for (const f of config.extraFiles) assert.ok(fs.existsSync(f) && fs.readFileSync("src/builtins/a2ui/compile.ts", "utf8").concat(fs.readFileSync("src/builtins/skills/index.ts", "utf8")).includes(f.slice("dist/".length)), `${f} is imported by the sources`);
for (const spec of config.virtualSpecs) assert.ok(build.includes(`"${spec}"`), `build.mjs lists the virtual spec ${spec}`);
for (const pkg of config.stampedPackages) assert.ok(build.includes(`"${pkg}"`), `build.mjs stamps ${pkg}`);
assert.ok(build.includes("(vm|prelude-source)"), "build.mjs's prelude pattern");
assert.ok(config.noSideEffects.every(p => p.includes("(vm|prelude-source)")), "noSideEffects");
console.log("build-config.json matches");
