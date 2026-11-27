// Bundles the Pi harness into one Node-free ESM file for QuickJS.
// Aliased Node built-ins (see src/node-shims): fs, fs/promises, child_process, crypto, os, path, readline, stream, util
// (each also reachable as node:<name>). Shims: load-time calls are no-ops, all else throws.
// `pidroid:*` modules resolve per built-in extension (build-plugin.mjs).
import { build } from "esbuild";
import fs from "node:fs";
import { createRequire } from "node:module";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { checkBuiltins, pidroidModules } from "./build-plugin.mjs";

const conformance = process.argv.includes("--conformance");
const name = conformance ? "conformance" : "agent";
const shims = Object.fromEntries(
  fs.readdirSync("src/node-shims").filter(f => f.endsWith(".ts") && !f.startsWith("_")).flatMap(f => {
    const n = f.slice(0, -3).replace(/__/g, "/");
    const p = path.resolve("src/node-shims", f);
    return [[`node:${n}`, p], [n, p]];
  }),
);

// Each built-in's directory, package.json `name` and extension `name` agree, or the build fails.
await checkBuiltins("src/builtins");

fs.mkdirSync("dist", { recursive: true });

// The A2UI catalog for Rust (surface checks) and the Flutter catalog test: `pidroidCatalog()` itself, bundled for
// Node, so the document and the runtime's catalog cannot drift. With it, the web_core common-types document its
// `$ref`s name (`common_types.json`, relative to the catalog's `$id`), under that resolved `$id`, so its own
// `catalog.json#/...` refs land on this catalog.
{
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-catalog-"));
  try {
    const out = path.join(tmp, "catalog.mjs");
    await build({
      entryPoints: ["src/builtins/a2ui/catalog.ts"],
      outfile: out,
      bundle: true,
      format: "esm",
      platform: "node",
      logLevel: "silent",
    });
    const { pidroidCatalog } = await import(pathToFileURL(out).href);
    const doc = pidroidCatalog().transformedCatalog.toJson();
    fs.writeFileSync("dist/a2ui-catalog.json", JSON.stringify(doc, null, 2) + "\n");
    const webCore = path.dirname(createRequire(import.meta.url).resolve("@a2ui/web_core"));
    const common = JSON.parse(fs.readFileSync(path.join(webCore, "v1_0", "schemas", "common_types.json"), "utf8"));
    common.$id = new URL("common_types.json", doc.$id).href;
    fs.writeFileSync("dist/a2ui-common-types.json", JSON.stringify(common, null, 2) + "\n");
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
}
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
  plugins: [pidroidModules({ roots: ["src/builtins"] })],
});
fs.writeFileSync(`dist/${name}.meta.json`, JSON.stringify(result.metafile));
