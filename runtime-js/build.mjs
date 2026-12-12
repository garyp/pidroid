// Bundles the Pi harness into Node-free ESM for QuickJS: dist/agent/ (an entry and lazy chunks) and dist/conformance.mjs.
// Aliased Node built-ins (see src/node-shims): fs, fs/promises, child_process, crypto, os, path, process, readline, stream, util,
// and the `cross-spawn` package (pi-mcp's stdio transport imports it)
// (each also reachable as node:<name>). Shims: load-time calls are no-ops, all else throws.
// `pidroid:*` modules resolve per built-in extension. The bundling is the `pidroid-bundle` CLI (core/bundle, Rolldown;
// build-plugin.mjs calls it); this script writes the derived files Rust embeds and runs the checks that need Node.
import { createHash } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { BUILD_CONFIG, PIDROID_MODULES, PUBLIC_BUILTINS, bundleAndImport, bundleNode, checkBuiltins, checkPublicImports, collectToolViews, runBundler } from "./build-plugin.mjs";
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

// The step order is fixed (plan 1d, P8): first the A2UI artifacts and the skills (dist/skills.json), then
// dist/resources/ (which holds the skills' files), then the bundle, whose `skills` built-in imports dist/skills.json.

// The A2UI catalog for the Flutter catalog test and the `a2ui` skill: `pidroidCatalog()` and `skillFiles()` themselves,
// bundled for Node, so the document, the skill and the runtime's catalog cannot drift.
const skills = [];
{
  // The sources import dist/a2ui-catalog.json and dist/skills.json (build-config.json `extraFiles`), which the CLI reads
  // with the tree even though this step imports neither: a clean checkout has none yet, so empty ones stand in until
  // they are written below.
  if (!fs.existsSync("dist/a2ui-catalog.json")) writeIfChanged("dist/a2ui-catalog.json", "{}\n");
  if (!fs.existsSync("dist/skills.json")) writeIfChanged("dist/skills.json", "[]\n");
  const a2ui = await bundleAndImport({
    contents:
      'export { pidroidCatalog } from "./src/builtins/a2ui/catalog.ts";\n' +
      'export { chartsDocument } from "./src/builtins/a2ui/charts.ts";\n' +
      'export { skillFiles, SKILL_NAME, SKILL_DESCRIPTION } from "./src/builtins/a2ui/skill.ts";\n' +
      'export { validatePayload } from "@a2ui/agent";\n',
  });
  const doc = a2ui.pidroidCatalog().transformedCatalog.toJson();
  writeIfChanged("dist/a2ui-catalog.json", JSON.stringify(doc, null, 2) + "\n");
  writeIfChanged("dist/a2ui-charts-catalog.json", JSON.stringify(a2ui.chartsDocument(), null, 2) + "\n");
  skills.push({ name: a2ui.SKILL_NAME, description: a2ui.SKILL_DESCRIPTION, files: a2ui.skillFiles() });
  // The built-ins' tool views (spec §7.6), each view's components checked against the catalog; Rust embeds the file.
  const views = collectToolViews("src/builtins", a2ui.pidroidCatalog().transformedCatalog, a2ui.validatePayload);
  writeIfChanged("dist/tool-views.json", JSON.stringify(views, null, 2) + "\n");
}
// The generated skills, `{ name, description, files }`, written to /resources/skills/<name>/; dist/skills.json lists them.
writeIfChanged(
  "dist/skills.json",
  JSON.stringify(
    skills.map(s => ({ name: s.name, description: s.description, location: `/resources/skills/${s.name}/SKILL.md` })),
    null,
    2,
  ) + "\n",
);

// The read-only `/resources` mount; core/pidroid-core/build.rs packs it.
const resources = await buildResources({ out: "dist/resources", skills });
console.log(`dist/resources: ${resources.files} files, ${resources.bytes} bytes`);

// Each built-in's directory, package.json `name` and extension `name` agree, or the build fails.
const builtinTools = await checkBuiltins("src/builtins");
// The names an installed extension may not take, with their tools (plan 2a, P13), which Rust embeds
// (`ext::BUILTIN_EXTENSIONS`): the built-ins under src/builtins, then the other extensions harness-adapter.ts installs.
// A Rust test (tool_views.rs `registry_names_are_reserved`) checks this list against the booted registry.
const OTHER_EXTENSIONS = {
  "fit-images": [],
  "image-budget": [],
  // Durable's `tool_search` (`@earendil-works/pi-durable/tool-search`), installed by the `mcp-http` built-in while any MCP
  // server is listed (plan 2e Task 6).
  "tool-search": ["tool_search"],
  // Installed only in test builds (`BootConfig.debugTools`).
  "debug-tools": ["debug_image", "debug_count"],
};
writeIfChanged("dist/builtins.json", JSON.stringify({ ...builtinTools, ...OTHER_EXTENSIONS }, null, 2) + "\n");

// The import map of installed extensions (plan 2a Task 7), which Rust embeds (`ext::loader`): each package spec the
// bundle serves them (`virtualModules` in src/entry.ts) with its export names, and each `pidroid:*` module's keys.
// Export names are read from the packages as Node loads them; the bundle's namespaces are the same modules
// (test/extensions.test.mjs compares them).
const VIRTUAL_SPECS = BUILD_CONFIG.virtualSpecs;
// The specs only an extension's tests import, in the sandbox (plan 2b Task 4; `testModules` in src/ext-test.ts):
// `vitest` with the names below, then pi-ai's test helpers with their export names, read like the virtual specs'.
const VITEST_EXPORTS = ["describe", "it", "test", "beforeEach", "afterEach", "expect", "vi"];
const TEST_SPECS = ["@earendil-works/pi-ai/models", "@earendil-works/pi-ai/providers/faux"];
const IDENTIFIER = /^[A-Za-z_$][A-Za-z0-9_$]*$/;
const exportNames = async spec => Object.keys(await import(spec)).filter(n => n !== "default" && IDENTIFIER.test(n)).sort();
const importMap = { virtual: {}, pidroid: PIDROID_MODULES, test: { vitest: VITEST_EXPORTS } };
for (const spec of VIRTUAL_SPECS) importMap.virtual[spec] = await exportNames(spec);
// The built-in tools built like any extension import only the map (plan 2c Global Constraints), or the build fails.
for (const dir of PUBLIC_BUILTINS) await checkPublicImports(`src/builtins/${dir}`);
for (const spec of TEST_SPECS) importMap.test[spec] = await exportNames(spec);
// The API stamp (plan 2b "Caps and values"): the bundled packages' installed versions and a hash of the map, which
// Rust compares with each installed version's to know whether its tests passed against this bundle.
const STAMPED_PACKAGES = BUILD_CONFIG.stampedPackages;
const versions = STAMPED_PACKAGES.map(p => `${p}@${JSON.parse(fs.readFileSync(`node_modules/${p}/package.json`, "utf8")).version}`);
const mapHash = createHash("sha256").update(JSON.stringify(importMap)).digest("hex").slice(0, 12);
importMap.stamp = `${versions.join(" ")} map:${mapHash}`;
writeIfChanged("dist/import-map.json", JSON.stringify(importMap, null, 2) + "\n");

// The bundles are the CLI's (core/bundle). The agent bundle is an entry and chunks (spec C24, plan 2g Decision 24): pi-ai
// imports each API's implementation with `import()` (`dist/api/<api>.lazy.js`), and the build puts each such import, with
// what only it uses (its SDK), in a chunk of its own, which the runtime loads on the API's first request. Code shared by
// several imports lands in shared chunks. Names are hashed; dist/agent/manifest.json lists the entry and every chunk,
// dist/agent/inputs.json every tree file the build read, and core/runtime/build.rs compiles exactly the manifest's files
// to bytecode. The banned, required and prelude checks (pi-mcp's stdio and OAuth code out, its client in, the codemode
// prelude in no output) are the CLI's, as is dropping a stale chunk. The conformance bundle stays one module.
// The metafiles of the esbuild build are gone; a stale one is removed.
for (const stale of ["dist/agent.meta.json", "dist/conformance.meta.json"]) fs.rmSync(stale, { force: true });
if (conformance) {
  await bundleNode({
    contents: 'export * from "./src/entry.ts";\nexport * from "./src/conformance.ts";\n',
    out: "dist/conformance.mjs",
    agent: true,
  });
} else {
  await runBundler(["agent", ".", "dist/agent"]);
  // The base the APK carries (Phase 7 Task 4): the sources the agent build read, which the phone unpacks and builds.
  const base = packSource(".");
  console.log(`dist/base: ${base.files} files, ${base.bytes} bytes`);
}
