// pi-mcp 1.8.0 on QuickJS (plan 2e Task 1): the Node shims it needs, and the bundle's exclusions.
import test from "node:test";
import assert from "node:assert/strict";
import { createHash as nodeHash } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";

/** The same alias map `build.mjs` builds from `src/node-shims`. */
function shimAliases() {
  return Object.fromEntries(
    fs.readdirSync("src/node-shims").filter(f => f.endsWith(".ts") && !f.startsWith("_")).flatMap(f => {
      const n = f.slice(0, -3).replace(/__/g, "/");
      const p = path.resolve("src/node-shims", f);
      return [[`node:${n}`, p], [n, p]];
    }),
  );
}

/** Bundles `contents` (TypeScript) as `build.mjs` bundles the runtime (shims, Buffer inject) and imports the result. */
async function bundled(contents) {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-mcp-shims-"));
  try {
    const out = path.join(tmp, "probe.mjs");
    await build({
      stdin: { contents, resolveDir: ".", sourcefile: "probe.ts", loader: "ts" },
      outfile: out,
      bundle: true,
      format: "esm",
      platform: "neutral",
      mainFields: ["module", "main"],
      conditions: ["import", "default"],
      alias: shimAliases(),
      inject: ["src/node-shims/buffer-inject.ts"],
      logLevel: "silent",
    });
    return await import(pathToFileURL(out).href);
  } finally {
    // The module is already evaluated; nothing reads the file again.
    fs.rmSync(tmp, { recursive: true, force: true });
  }
}

test("createHash_matches_node", async () => {
  const { sha256Hex } = await bundled(
    'import { createHash } from "node:crypto";\nexport const sha256Hex = (s: string) => createHash("sha256").update(s).digest("hex");\n',
  );
  for (const input of ["", "abc", "s\0t", "é€😀", "x".repeat(1 << 20)]) {
    assert.equal(sha256Hex(input), nodeHash("sha256").update(input).digest("hex"), JSON.stringify(input.slice(0, 8)));
  }
  const { bytesHex, other } = await bundled(
    'import { createHash } from "node:crypto";\n' +
      'export const bytesHex = () => createHash("sha256").update("a").update(new Uint8Array([98, 99])).digest("hex");\n' +
      'export const other = () => { const e: string[] = []; for (const f of [() => createHash("md5" as never), () => createHash("sha256").digest("base64" as never)]) { try { f(); } catch (x) { e.push((x as Error).message); } } return e; };\n',
  );
  assert.equal(bytesHex(), nodeHash("sha256").update("abc").digest("hex"), "update chains strings and bytes");
  assert.deepEqual(other(), [
    "node:crypto createHash(md5) unavailable in PiDroid",
    "node:crypto createHash(base64) unavailable in PiDroid",
  ]);
});

test("pi_mcp_long_name_matches_node", async () => {
  const upstream = await import("@earendil-works/pi-mcp");
  const shimmed = await bundled('export { createMcpToolName } from "@earendil-works/pi-mcp";\n');
  const long = shimmed.createMcpToolName("s", "t".repeat(80));
  assert.equal(long, upstream.createMcpToolName("s", "t".repeat(80)));
  assert.equal(long.length, 64);
  assert.equal(shimmed.createMcpToolName("s", "echo"), "mcp__s__echo");
});

test("bundle_excludes_stdio_and_oauth", () => {
  // `dist/agent.mjs` has no MCP built-in until Task 5; the conformance bundle holds the probe, so it carries the
  // positive check, and both bundles carry the exclusions. The metafile's `inputs` lists every file esbuild parsed,
  // tree-shaken ones too (stdio.js is parsed: the package index re-exports it), so "bundled" is `bytesInOutput > 0`
  // in the outputs, as build.mjs checks.
  const meta = name => JSON.parse(fs.readFileSync(`dist/${name}.meta.json`, "utf8"));
  const bundled = name =>
    Object.values(meta(name).outputs)
      .flatMap(o => Object.entries(o.inputs))
      .filter(([, i]) => i.bytesInOutput > 0)
      .map(([p]) => p);
  assert.ok(Object.keys(meta("conformance").inputs).some(p => p.endsWith("pi-mcp/dist/client.js")), "pi-mcp client.js is an input of the conformance bundle");
  assert.ok(bundled("conformance").some(p => p.endsWith("pi-mcp/dist/client.js")), "pi-mcp client.js is in the conformance bundle");
  for (const name of ["agent", "conformance"]) {
    const bad = bundled(name).filter(p => p.includes("pi-mcp/dist/transports/stdio.js") || p.includes("cross-spawn") || p.includes("pi-mcp/dist/oauth/"));
    assert.deepEqual(bad, [], `${name} bundle excludes stdio, cross-spawn and oauth`);
  }
});
