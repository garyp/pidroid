// Bundles the Pi harness into one Node-free ESM file for QuickJS.
// Aliased Node built-ins (see src/node-shims): fs, fs/promises, child_process, crypto, os, path, readline, stream, util
// (each also reachable as node:<name>). Shims: load-time calls are no-ops, all else throws.
// `pidroid:*` modules resolve per built-in extension (build-plugin.mjs).
import { build } from "esbuild";
import fs from "node:fs";
import path from "node:path";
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
