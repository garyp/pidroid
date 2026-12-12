// Phase 7 Task 3: the build is the `pidroid-bundle` CLI (core/bundle, Rolldown), esbuild is gone, and the checks that
// need Node (the a2ui catalog and the built-ins' names, the public imports) still run.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { checkBuiltins, checkPublicImports } from "../build-plugin.mjs";

test("agent_bundle_is_from_rolldown", () => {
  const manifest = JSON.parse(fs.readFileSync("dist/agent/manifest.json", "utf8"));
  assert.equal(manifest.entry, "agent.mjs");
  assert.ok(manifest.chunks.length > 1, "the bundle is split");
  // The CLI writes the inputs and the per-output module report beside the manifest; esbuild's metafiles are gone.
  assert.ok(fs.existsSync("dist/agent/inputs.json"));
  assert.ok(fs.existsSync("dist/agent/modules.json"));
  assert.ok(!fs.existsSync("dist/agent.meta.json"), "no esbuild metafile for the agent bundle");
  assert.ok(!fs.existsSync("dist/conformance.meta.json"), "no esbuild metafile for the conformance bundle");
  // Rolldown's own runtime chunk is the one esbuild's output never had.
  assert.ok(manifest.chunks.some(c => /^chunks\/rolldown-runtime-[0-9a-z]{8}\.mjs$/.test(c)), manifest.chunks.join(", "));
});

test("esbuild_is_not_a_dependency", () => {
  const pkg = JSON.parse(fs.readFileSync("package.json", "utf8"));
  for (const field of ["dependencies", "devDependencies", "optionalDependencies", "peerDependencies"]) {
    assert.ok(!Object.hasOwn(pkg[field] ?? {}, "esbuild"), `${field} lists esbuild`);
  }
  const lock = JSON.parse(fs.readFileSync("package-lock.json", "utf8"));
  const locked = Object.keys(lock.packages).filter(p => /(^|\/)node_modules\/(@esbuild\/[^/]+|esbuild)$/.test(p));
  assert.deepEqual(locked, [], "the lock file installs no esbuild");
  assert.ok(!fs.existsSync("node_modules/esbuild"), "node_modules/esbuild is absent (after `npm ci`)");
  assert.ok(!fs.existsSync("node_modules/@esbuild"), "no esbuild platform binary");
});

/** A built-ins root in a temp dir: `{dir: [packageName, extensionName]}`. */
function builtinsRoot(spec) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-parity-"));
  for (const [dir, [pkgName, extName]] of Object.entries(spec)) {
    fs.mkdirSync(path.join(root, dir));
    fs.writeFileSync(path.join(root, dir, "package.json"), JSON.stringify({ name: pkgName, version: "1.0.0" }));
    fs.writeFileSync(path.join(root, dir, "index.ts"), `export const X = { name: ${JSON.stringify(extName)}, tools: [] };\n`);
  }
  return root;
}

test("a2ui_catalog_checks_still_run", async () => {
  // build.mjs runs the public-import check between the a2ui catalog step and the agent bundle; a failure fails
  // `npm run build`. The built-ins' names are checked at boot now (`describeDerived`, `derive_static`), so
  // `checkBuiltins` is a reference for the tests only.
  const build = fs.readFileSync("build.mjs", "utf8");
  assert.doesNotMatch(build, /checkBuiltins/);
  assert.match(build, /await checkPublicImports\(/);
  assert.ok(build.indexOf("a2ui-catalog.json") < build.indexOf('runBundler(["agent"'), "the a2ui catalog is written before the agent bundle");
  // A built-in whose directory, package name and extension name disagree fails, naming it.
  await assert.rejects(checkBuiltins(builtinsRoot({ x: ["x", "x"], y: ["z", "y"] })), /built-in y: package\.json name/);
  await assert.rejects(checkBuiltins(builtinsRoot({ y: ["y", "other"] })), /built-in y: index\.ts must export one extension named "y"/);
  assert.deepEqual(await checkBuiltins(builtinsRoot({ x: ["x", "x"] })), { x: [] });
  // The real built-ins pass, including the a2ui one.
  const tools = await checkBuiltins("src/builtins");
  assert.ok("a2ui" in tools, JSON.stringify(Object.keys(tools)));
  // A built-in built as an installed extension that imports outside the import map fails.
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-parity-public-"));
  fs.writeFileSync(path.join(dir, "index.ts"), 'import { x } from "some-package";\nexport const y = x;\n');
  await assert.rejects(checkPublicImports(dir), /imports some-package/);
});
