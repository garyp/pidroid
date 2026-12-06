// Prints the bytes of each output of the bundle (the entry and each chunk, C24) and the bytes each provider-related
// group adds to it, from esbuild's metafile (plan 2g Task 1):
//   node scripts/bundle-size.mjs dist/agent.meta.json
// Groups, by input path: `openai` (node_modules/openai/), each other third-party package (`sdk:<name>`), each pi-ai
// provider (`provider:<id>`, dist/providers/<id>*.js and its catalog data), each pi-ai API (`api:<api>`,
// dist/api/<api>.js and its .lazy.js), and `other` for the rest. Bytes are `bytesInOutput`: what reaches the output,
// not what esbuild parsed and tree-shook. An input shared by several providers (pi-ai's own utils, an SDK) counts once,
// in its own group, so a build with the required part (the `openai` SDK and `api:openai-completions`) measured against
// one with the candidates on top gives each candidate's marginal bytes.
import fs from "node:fs";

const file = process.argv[2];
if (!file) {
  console.error("usage: node scripts/bundle-size.mjs <metafile>");
  process.exit(2);
}
const meta = JSON.parse(fs.readFileSync(file, "utf8"));

/** The group of input path `p`. */
export function groupOf(p) {
  const q = p.replaceAll("\\", "/");
  const pi = q.match(/node_modules\/@earendil-works\/pi-ai\/dist\/(providers|api)\/(?:data\/)?([a-z0-9-]+?)(?:\.models|\.lazy)?\.(?:js|json)$/);
  if (pi) return `${pi[1] === "api" ? "api" : "provider"}:${pi[2]}`;
  const pkg = q.match(/node_modules\/((?:@[^/]+\/)?[^/]+)\//g);
  if (pkg) {
    const name = pkg[pkg.length - 1].replace(/^node_modules\//, "").replace(/\/$/, "");
    if (name === "openai") return "openai";
    if (!name.startsWith("@earendil-works/")) return `sdk:${name}`;
  }
  return "other";
}

// Per output: its bytes, the entry point it was split for (an `import()` target), and its largest group.
for (const [out, o] of Object.entries(meta.outputs).sort((a, b) => b[1].bytes - a[1].bytes)) {
  const by = new Map();
  for (const [p, i] of Object.entries(o.inputs)) by.set(groupOf(p), (by.get(groupOf(p)) ?? 0) + i.bytesInOutput);
  const top = [...by].sort((a, b) => b[1] - a[1])[0]?.[0] ?? "-";
  console.log(`${String(o.bytes).padStart(10)}  ${out}${o.entryPoint ? ` (${o.entryPoint})` : ""}  [${top}]`);
}
console.log();

const groups = new Map();
let total = 0;
for (const out of Object.values(meta.outputs)) {
  for (const [p, i] of Object.entries(out.inputs)) {
    if (i.bytesInOutput === 0) continue;
    const g = groupOf(p);
    groups.set(g, (groups.get(g) ?? 0) + i.bytesInOutput);
    total += i.bytesInOutput;
  }
}
const rows = [...groups].sort((a, b) => b[1] - a[1]);
for (const [g, n] of rows) console.log(`${String(n).padStart(10)}  ${g}`);
console.log(`${String(total).padStart(10)}  (all inputs)`);
