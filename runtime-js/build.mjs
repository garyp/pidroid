// Bundles the Pi harness into Node-free ESM for QuickJS: dist/agent/ (an entry and lazy chunks) and dist/conformance.mjs.
// Aliased Node built-ins (see src/node-shims): fs, fs/promises, child_process, crypto, os, path, process, readline, stream, util,
// and the `cross-spawn` package (pi-mcp's stdio transport imports it)
// (each also reachable as node:<name>). Shims: load-time calls are no-ops, all else throws.
// `pidroid:*` modules resolve per built-in extension (build-plugin.mjs).
import { build } from "esbuild";
import { createHash } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { PIDROID_MODULES, PUBLIC_BUILTINS, checkBuiltins, checkPublicImports, collectToolViews, pidroidModules } from "./build-plugin.mjs";
import { buildResources } from "./scripts/resources.mjs";
import { writeIfChanged } from "./scripts/write-if-changed.mjs";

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
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-catalog-"));
  try {
    const out = path.join(tmp, "a2ui.mjs");
    await build({
      stdin: {
        contents:
          'export { pidroidCatalog } from "./src/builtins/a2ui/catalog.ts";\n' +
          'export { chartsDocument } from "./src/builtins/a2ui/charts.ts";\n' +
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
    writeIfChanged("dist/a2ui-catalog.json", JSON.stringify(doc, null, 2) + "\n");
    writeIfChanged("dist/a2ui-charts-catalog.json", JSON.stringify(a2ui.chartsDocument(), null, 2) + "\n");
    skills.push({ name: a2ui.SKILL_NAME, description: a2ui.SKILL_DESCRIPTION, files: a2ui.skillFiles() });
    // The built-ins' tool views (spec §7.6), each view's components checked against the catalog; Rust embeds the file.
    const views = collectToolViews("src/builtins", a2ui.pidroidCatalog().transformedCatalog, a2ui.validatePayload);
    writeIfChanged("dist/tool-views.json", JSON.stringify(views, null, 2) + "\n");
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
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
// The built-in tools built like any extension import only the map (plan 2c Global Constraints), or the build fails.
for (const dir of PUBLIC_BUILTINS) await checkPublicImports(`src/builtins/${dir}`, VIRTUAL_SPECS);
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
writeIfChanged("dist/import-map.json", JSON.stringify(importMap, null, 2) + "\n");

// The codemode prelude stays out of the agent bundle: it runs only in the codemode child, and scripts/test.sh checks
// that libpidroid_core.so has none of it. The codemode built-in imports only `RemoteCodemodeSandbox` (pi-codemode
// 1.8.0 `/portable`), but `remote.js` imports `vm.js` (through `inline.js`: remote.js L2, inline.js L2) for
// `serveCodemodeRemote` (unused: Rust serves), and `vm.js` hashes `PRELUDE_SOURCE` at module load (L54), which keeps the prelude (and `quickjs-wasi`'s constants) alive.
// pi-codemode's package.json sets no `sideEffects`; this plugin says, for those two files only, what that field would
// (esbuild's plugin `sideEffects: false`), so esbuild drops them when none of their exports is used. Upstream text is
// not touched. If upstream ever makes one of their exports live, the check after the build fails.
const NO_SIDE_EFFECTS = /pi-codemode[\\/]dist[\\/]runtime[\\/](vm|prelude-source)\.js$/;
const unusedPrelude = {
  name: "unused-codemode-prelude",
  setup(b) {
    b.onResolve({ filter: /(^|\/)(vm|prelude-source)\.js$/ }, async args => {
      // The inner `b.resolve` comes back through this hook; let it fall through to esbuild's own resolver.
      if (args.pluginData?.unusedPrelude) return undefined;
      const resolved = await b.resolve(args.path, {
        kind: args.kind,
        importer: args.importer,
        resolveDir: args.resolveDir,
        pluginData: { unusedPrelude: true },
      });
      if (resolved.errors.length > 0 || !NO_SIDE_EFFECTS.test(resolved.path)) return undefined;
      return { path: resolved.path, sideEffects: false };
    });
  },
};

// The agent bundle is an entry and chunks (spec C24, plan 2g Decision 24): pi-ai imports each API's implementation with
// `import()` (`dist/api/<api>.lazy.js`), and esbuild's `splitting` puts each such import, with what only it uses (its
// SDK), in a chunk of its own, which the runtime loads on the API's first request. Code shared by several imports
// lands in shared chunks. Names are hashed; dist/agent/manifest.json lists the entry and every chunk, and
// core/runtime/build.rs compiles exactly those files to bytecode. The conformance bundle stays one module.
const AGENT_DIR = "dist/agent";
const result = await build({
  // The conformance bundle is the agent entry plus src/conformance.ts, as one module.
  ...(conformance
    ? {
        stdin: { contents: 'export * from "./src/entry.ts";\nexport * from "./src/conformance.ts";\n', resolveDir: ".", sourcefile: "conformance-entry.ts", loader: "ts" },
        outfile: `dist/${name}.mjs`,
      }
    : {
        entryPoints: ["src/entry.ts"],
        splitting: true,
        outdir: AGENT_DIR,
        entryNames: "agent",
        chunkNames: "chunks/[name]-[hash]",
        outExtension: { ".js": ".mjs" },
      }),
  write: false, // written below only when changed
  bundle: true,
  format: "esm",
  platform: "neutral",
  mainFields: ["module", "main"],
  conditions: ["import", "default"],
  metafile: true,
  alias: shims,
  // Free `Buffer` references (pi-mcp) resolve to the `buffer` package; no global is defined.
  inject: ["src/node-shims/buffer-inject.ts"],
  plugins: [pidroidModules({ roots: ["src/builtins"] }), unusedPrelude],
});
for (const f of result.outputFiles) {
  fs.mkdirSync(path.dirname(f.path), { recursive: true });
  writeIfChanged(f.path, f.contents);
}
writeIfChanged(`dist/${name}.meta.json`, JSON.stringify(result.metafile));
// Fails fast instead of at the Android library check (scripts/test.sh): the prelude must be in no output.
for (const f of result.outputFiles) {
  if (f.text.includes("(function (bridge,")) {
    throw new Error(`${path.relative(".", f.path)} contains the codemode prelude, which only the codemode child may hold`);
  }
}
if (!conformance) {
  // The manifest, from the metafile's outputs: the entry and the chunks, by path under dist/agent. A chunk left by an
  // earlier build (another hash) is deleted, so the directory holds only what the manifest lists.
  const names = Object.keys(result.metafile.outputs).map(p => path.relative(AGENT_DIR, p).replaceAll("\\", "/"));
  const chunks = names.filter(n => n !== "agent.mjs").sort();
  if (!names.includes("agent.mjs") || !chunks.every(n => /^chunks\/[\w-]+-[A-Z0-9]{8}\.mjs$/.test(n))) {
    throw new Error(`unexpected agent bundle outputs: ${names.join(", ")}`);
  }
  for (const f of fs.readdirSync(`${AGENT_DIR}/chunks`)) {
    if (!chunks.includes(`chunks/${f}`)) fs.rmSync(`${AGENT_DIR}/chunks/${f}`);
  }
  writeIfChanged(`${AGENT_DIR}/manifest.json`, JSON.stringify({ entry: "agent.mjs", chunks }, null, 2) + "\n");
}
// pi-mcp's stdio transport, `cross-spawn` and the OAuth callback server (node:http) must stay out: their imports are
// shimmed only so esbuild resolves them, and `sideEffects: false` drops the classes. The metafile's `inputs` still
// lists a file esbuild parsed and then tree-shook, so the check is on what reaches the output (`bytesInOutput`).
// Fails if one is ever bundled.
{
  const banned = Object.values(result.metafile.outputs)
    .flatMap(o => Object.entries(o.inputs))
    .filter(([p, i]) => i.bytesInOutput > 0 && (p.includes("pi-mcp/dist/transports/stdio.js") || p.includes("cross-spawn") || p.includes("pi-mcp/dist/oauth/")))
    .map(([p]) => p);
  if (banned.length > 0) throw new Error(`the ${name} bundle holds pi-mcp's stdio or OAuth code: ${banned.join(", ")}`);
  // And the client the `mcp-http` built-in uses must be in (plan 2e Task 6): `sideEffects: false` would silently drop
  // it if nothing reached it.
  const reached = p =>
    Object.values(result.metafile.outputs).some(o =>
      Object.entries(o.inputs).some(([q, i]) => i.bytesInOutput > 0 && q.replaceAll("\\", "/").endsWith(p)),
    );
  const missing = ["pi-mcp/dist/client.js", "pi-mcp/dist/transports/streamable-http.js"].filter(p => !reached(p));
  if (missing.length > 0) throw new Error(`the ${name} bundle lacks pi-mcp's client: ${missing.join(", ")} missing`);
}
