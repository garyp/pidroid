// Bundles the Pi harness into one Node-free ESM file for QuickJS.
// Aliased Node built-ins (see src/node-shims): fs, fs/promises, child_process, crypto, os, path, readline, stream, util
// (each also reachable as node:<name>). Shims: load-time calls are no-ops, all else throws.
// `pidroid:*` modules resolve per built-in extension (build-plugin.mjs).
import { build } from "esbuild";
import { createHash } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { PIDROID_MODULES, checkBuiltins, collectToolViews, pidroidModules } from "./build-plugin.mjs";
import { buildResources } from "./scripts/resources.mjs";

const conformance = process.argv.includes("--conformance");
const name = conformance ? "conformance" : "agent";
const shims = Object.fromEntries(
  fs.readdirSync("src/node-shims").filter(f => f.endsWith(".ts") && !f.startsWith("_")).flatMap(f => {
    const n = f.slice(0, -3).replace(/__/g, "/");
    const p = path.resolve("src/node-shims", f);
    return [[`node:${n}`, p], [n, p]];
  }),
);

fs.mkdirSync("dist", { recursive: true });

// The codemode VM's prelude (plan 2c Task 1), which core/pidroid-core/build.rs embeds: pi-codemode's own
// `PRELUDE_SOURCE` (dist/runtime/prelude-source.js), byte for byte. The package's `exports` do not list that file,
// so it is imported by path. A different pi-codemode version fails the build: the VM driver ports its vm.js.
{
  const dir = "node_modules/@earendil-works/pi-codemode";
  const { version } = JSON.parse(fs.readFileSync(`${dir}/package.json`, "utf8"));
  if (version !== "1.7.0") throw new Error(`${dir} is ${version}; the codemode VM is a port of 1.7.0`);
  const { PRELUDE_SOURCE } = await import(pathToFileURL(path.resolve(dir, "dist/runtime/prelude-source.js")).href);
  fs.writeFileSync("dist/codemode-prelude.js", PRELUDE_SOURCE);
}

// The step order is fixed (plan 1d, P8): first the A2UI artifacts and the skills (dist/skills.json), then
// dist/resources/ (which holds the skills' files), then the bundle, whose `docs` built-in imports dist/skills.json.

// The A2UI catalog for the Flutter catalog test and the `a2ui` skill: `pidroidCatalog()` and `skillFiles()` themselves,
// bundled for Node, so the document, the skill and the runtime's catalog cannot drift.
const skills = [];
{
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-catalog-"));
  try {
    const out = path.join(tmp, "a2ui.mjs");
    await build({
      stdin: {
        contents:
          'export { pidroidCatalog } from "./src/builtins/a2ui/catalog.ts";\n' +
          'export { skillFiles, SKILL_NAME, SKILL_DESCRIPTION } from "./src/builtins/a2ui/skill.ts";\n' +
          'export { validatePayload } from "@a2ui/agent";\n',
        resolveDir: ".",
        sourcefile: "a2ui-build.ts",
        loader: "ts",
      },
      outfile: out,
      bundle: true,
      format: "esm",
      platform: "node",
      logLevel: "silent",
    });
    const a2ui = await import(pathToFileURL(out).href);
    const doc = a2ui.pidroidCatalog().transformedCatalog.toJson();
    fs.writeFileSync("dist/a2ui-catalog.json", JSON.stringify(doc, null, 2) + "\n");
    skills.push({ name: a2ui.SKILL_NAME, description: a2ui.SKILL_DESCRIPTION, files: a2ui.skillFiles() });
    // The built-ins' tool views (spec §7.6), each view's components checked against the catalog; Rust embeds the file.
    const views = collectToolViews("src/builtins", a2ui.pidroidCatalog().transformedCatalog, a2ui.validatePayload);
    fs.writeFileSync("dist/tool-views.json", JSON.stringify(views, null, 2) + "\n");
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
}
// The generated skills, `{ name, description, files }`, written to /resources/skills/<name>/; dist/skills.json lists them.
fs.writeFileSync(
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
  // Installed only in test builds (`BootConfig.debugTools`).
  "debug-tools": ["debug_image", "debug_count"],
};
fs.writeFileSync("dist/builtins.json", JSON.stringify({ ...builtinTools, ...OTHER_EXTENSIONS }, null, 2) + "\n");

// The import map of installed extensions (plan 2a Task 7), which Rust embeds (`ext::loader`): each package spec the
// bundle serves them (`virtualModules` in src/entry.ts) with its export names, and each `pidroid:*` module's keys.
// Export names are read from the packages as Node loads them; the bundle's namespaces are the same modules
// (test/extensions.test.mjs compares them).
const VIRTUAL_SPECS = [
  "@earendil-works/pi-durable",
  "@earendil-works/pi-durable/tools",
  "@earendil-works/pi-schema",
  "@earendil-works/chord/context",
  "@a2ui/agent",
];
// The specs only an extension's tests import, in the sandbox (plan 2b Task 4; `testModules` in src/ext-test.ts):
// `vitest` with the names below, then pi-ai's test helpers with their export names, read like the virtual specs'.
const VITEST_EXPORTS = ["describe", "it", "test", "beforeEach", "afterEach", "expect", "vi"];
const TEST_SPECS = ["@earendil-works/pi-ai/models", "@earendil-works/pi-ai/providers/faux"];
const IDENTIFIER = /^[A-Za-z_$][A-Za-z0-9_$]*$/;
const exportNames = async spec => Object.keys(await import(spec)).filter(n => n !== "default" && IDENTIFIER.test(n)).sort();
const importMap = { virtual: {}, pidroid: PIDROID_MODULES, test: { vitest: VITEST_EXPORTS } };
for (const spec of VIRTUAL_SPECS) importMap.virtual[spec] = await exportNames(spec);
for (const spec of TEST_SPECS) importMap.test[spec] = await exportNames(spec);
// The API stamp (plan 2b "Caps and values"): the bundled packages' installed versions and a hash of the map, which
// Rust compares with each installed version's to know whether its tests passed against this bundle.
const STAMPED_PACKAGES = [
  "@earendil-works/pi-durable",
  "@earendil-works/pi-schema",
  "@earendil-works/chord",
  "@earendil-works/pi-ai",
  "@a2ui/agent",
];
const versions = STAMPED_PACKAGES.map(p => `${p}@${JSON.parse(fs.readFileSync(`node_modules/${p}/package.json`, "utf8")).version}`);
const mapHash = createHash("sha256").update(JSON.stringify(importMap)).digest("hex").slice(0, 12);
importMap.stamp = `${versions.join(" ")} map:${mapHash}`;
fs.writeFileSync("dist/import-map.json", JSON.stringify(importMap, null, 2) + "\n");

// The codemode prelude stays out of the agent bundle: it runs only in the codemode child, and scripts/test.sh checks
// that libpidroid_core.so has none of it. The codemode built-in imports only `RemoteCodemodeSandbox` (pi-codemode
// 1.7.0 `/portable`), but its `remote.js` imports `vm.js` for `serveCodemodeRemote` (unused: Rust serves), and two
// module-level expressions keep the 17 KB prelude although nothing reads it:
// - `vm.js` L54 `const PRELUDE_HASH = fnv1a(PRELUDE_SOURCE);`, a call; `fnv1a` is a pure string hash, so it is
//   annotated `/* @__PURE__ */`;
// - `prelude-source.js` builds `PRELUDE_SOURCE` with a template literal whose substitutions esbuild cannot prove
//   side-effect free, so the module is replaced by its own exports, evaluated here (all numbers and strings, as
//   `dist/codemode-prelude.js` above is), as literals.
// esbuild then drops both. The build fails if either file changes shape upstream.
const PRELUDE_HASH_LINE = "const PRELUDE_HASH = fnv1a(PRELUDE_SOURCE);";
const unusedPrelude = {
  name: "unused-codemode-prelude",
  setup(b) {
    b.onLoad({ filter: /pi-codemode[\\/]dist[\\/]runtime[\\/]vm\.js$/ }, args => {
      const source = fs.readFileSync(args.path, "utf8");
      if (!source.includes(PRELUDE_HASH_LINE)) throw new Error(`${args.path} no longer has: ${PRELUDE_HASH_LINE}`);
      return { contents: source.replace(PRELUDE_HASH_LINE, "const PRELUDE_HASH = /* @__PURE__ */ fnv1a(PRELUDE_SOURCE);"), loader: "js" };
    });
    b.onLoad({ filter: /pi-codemode[\\/]dist[\\/]runtime[\\/]prelude-source\.js$/ }, async args => {
      const exports = await import(pathToFileURL(args.path).href);
      const lines = Object.entries(exports).map(([key, value]) => {
        if (typeof value !== "string" && typeof value !== "number") throw new Error(`${args.path}: ${key} is a ${typeof value}`);
        return `export const ${key} = ${JSON.stringify(value)};`;
      });
      return { contents: lines.join("\n"), loader: "js" };
    });
  },
};

const result = await build({
  // The conformance bundle is the agent entry plus src/conformance.ts, as one module.
  ...(conformance
    ? { stdin: { contents: 'export * from "./src/entry.ts";\nexport * from "./src/conformance.ts";\n', resolveDir: ".", sourcefile: "conformance-entry.ts", loader: "ts" } }
    : { entryPoints: ["src/entry.ts"] }),
  outfile: `dist/${name}.mjs`,
  bundle: true,
  format: "esm",
  platform: "neutral",
  mainFields: ["module", "main"],
  conditions: ["import", "default"],
  metafile: true,
  alias: shims,
  plugins: [pidroidModules({ roots: ["src/builtins"] }), unusedPrelude],
});
fs.writeFileSync(`dist/${name}.meta.json`, JSON.stringify(result.metafile));
