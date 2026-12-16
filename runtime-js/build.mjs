// Bundles the Pi harness into Node-free ESM for QuickJS: dist/agent/ (an entry and lazy chunks) and dist/conformance.mjs.
// Aliased Node built-ins (see src/node-shims): fs, fs/promises, child_process, crypto, os, path, process, readline, stream, util,
// and the `cross-spawn` package (pi-mcp's stdio transport imports it)
// (each also reachable as node:<name>). Shims: load-time calls are no-ops, all else throws.
// `pidroid:*` modules resolve per built-in extension. The bundling is the `pidroid-bundle` CLI (core/bundle, Rolldown;
// build-plugin.mjs calls it); this script writes the two A2UI catalog documents and runs the checks that need Node.
import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { PUBLIC_BUILTINS, bundleNode, checkPublicImports, runBundler } from "./build-plugin.mjs";
import { packRepo } from "./scripts/pack-repo.mjs";
import { packSource } from "./scripts/pack-source.mjs";
import { buildResources } from "./scripts/resources.mjs";
import { writeIfChanged } from "./scripts/write-if-changed.mjs";

const conformance = process.argv.includes("--conformance");
fs.mkdirSync("dist", { recursive: true });

// The codemode VM's prelude (plan 2c Task 1), which core/pidroid-core/build.rs embeds: pi-codemode's own
// `PRELUDE_SOURCE` (dist/runtime/prelude-source.js), byte for byte. The package's `exports` do not list that file,
// so it is imported by path. A different pi-codemode version fails the build: the VM driver ports its vm.js.
{
  const dir = "node_modules/@earendil-works/pi-codemode";
  const { version } = JSON.parse(fs.readFileSync(`${dir}/package.json`, "utf8"));
  if (version !== "1.8.0") throw new Error(`${dir} is ${version}; the codemode VM is a port of 1.8.0`);
  const { PRELUDE_SOURCE } = await import(pathToFileURL(path.resolve(dir, "dist/runtime/prelude-source.js")).href);
  writeIfChanged("dist/codemode-prelude.js", PRELUDE_SOURCE);
}

// The A2UI catalogs for the Flutter catalog test and the digest check (`describeDerived().catalogs`, which Rust compares
// with these files' digests at every boot, so an edit that changes a catalog is refused until a new APK carries it). The
// catalog modules have no DOM and import nothing generated, so Node reads them directly (type stripping, JSON import
// attributes): the document, the skill and the runtime's catalog cannot drift. Everything else the app learns from the
// build (the registry, the import map, the tool views, the skills) comes from the build itself at every boot:
// `describeDerived()` and the tree's `package.json` files, read by core/pidroid-core/src/jsbuild/derived.rs.
{
  const { pidroidCatalogDocument } = await import("./src/builtins/a2ui/catalog.ts");
  const { chartsDocument } = await import("./src/builtins/a2ui/charts.ts");
  writeIfChanged("dist/a2ui-catalog.json", JSON.stringify(pidroidCatalogDocument(), null, 2) + "\n");
  writeIfChanged("dist/a2ui-charts-catalog.json", JSON.stringify(chartsDocument(), null, 2) + "\n");
}

// The read-only `/resources` mount; core/pidroid-core/build.rs packs it. (The built-in skills are not in it: Rust
// installs them from the build's `describeDerived().skills`.)
const resources = await buildResources({ out: "dist/resources" });
console.log(`dist/resources: ${resources.files} files, ${resources.bytes} bytes`);

// The built-ins that import only what an installed extension may (the import map: build-config.json `virtualSpecs`
// and `pidroidModules`), or the build fails. The CLI's agent build checks the rest.
for (const dir of PUBLIC_BUILTINS) await checkPublicImports(`src/builtins/${dir}`);

// The bundles are the CLI's (core/bundle). The agent bundle is an entry and chunks (spec C24): pi-ai
// imports each API's implementation with `import()` (`dist/api/<api>.lazy.js`), and the build puts each such import, with
// what only it uses (its SDK), in a chunk of its own, which the runtime loads on the API's first request. Code shared by
// several imports lands in shared chunks. Names are hashed; dist/agent/manifest.json lists the entry and every chunk,
// dist/agent/inputs.json every tree file the build read, and core/runtime/build.rs compiles exactly the manifest's files
// to bytecode. The banned, required and prelude checks (pi-mcp's stdio and OAuth code out, its client in, the codemode
// prelude in no output) are the CLI's, as is dropping a stale chunk. The conformance bundle stays one module.
// Files that earlier builds wrote (metafiles, and the registry, import map, tool views and skills that Rust derives at
// every boot) are removed so nothing reads a stale one.
for (const stale of ["dist/agent.meta.json", "dist/conformance.meta.json", "dist/builtins.json", "dist/import-map.json", "dist/tool-views.json", "dist/skills.json"]) {
  fs.rmSync(stale, { force: true });
}
if (conformance) {
  await bundleNode({
    contents: 'export * from "./src/entry.ts";\nexport * from "./src/conformance.ts";\n',
    out: "dist/conformance.mjs",
    agent: true,
  });
} else {
  await runBundler(["agent", ".", "dist/agent"]);
  // The base the APK carries: the sources the agent build read, which the phone unpacks and builds.
  const base = packSource(".");
  console.log(`dist/base: ${base.files} files, ${base.bytes} bytes`);
  // The repository the phone starts with: the build commit as a one-commit git pack (spec: shipped repository).
  const repo = packRepo("..", "dist/repo");
  console.log(`dist/repo: ${repo.commit}${repo.dirty ? " (uncommitted changes)" : ""}`);
}
