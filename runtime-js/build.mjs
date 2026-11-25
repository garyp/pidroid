// Bundles the Pi harness into one Node-free ESM file for QuickJS.
// Aliased Node built-ins (see src/node-shims): fs, fs/promises, child_process, crypto, os, path, readline, stream, util
// (each also reachable as node:<name>). Shims: load-time calls are no-ops, all else throws.
import { build } from "esbuild";
import fs from "node:fs";
import path from "node:path";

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
const result = await build({
  entryPoints: conformance ? ["src/entry.ts", "src/conformance.ts"] : ["src/entry.ts"],
  bundle: true,
  format: "esm",
  platform: "neutral",
  mainFields: ["module", "main"],
  conditions: ["import", "default"],
  metafile: true,
  alias: shims,
  ...(conformance
    ? { outdir: "dist", entryNames: "[name]" }
    : { outfile: `dist/${name}.mjs` }),
});
fs.writeFileSync(`dist/${name}.meta.json`, JSON.stringify(result.metafile));
