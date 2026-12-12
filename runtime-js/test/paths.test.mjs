// The runtime's resource-path helpers (src/paths.ts) against the shared vectors Rust's builders pass
// (core/schema/path-vectors.json, core/pidroid-core/tests/paths.rs; design B14). Rust is the boundary: a helper that
// disagrees gives a refused request, never a wider one.
import test from "node:test";
import assert from "node:assert/strict";
import { build } from "esbuild";
import { pathToFileURL } from "node:url";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const dir = fs.mkdtempSync(path.join(os.tmpdir(), "paths-"));
test.after(() => fs.rmSync(dir, { recursive: true, force: true }));
const out = path.join(dir, "paths.mjs");
await build({
  stdin: { contents: 'export * from "./src/paths.ts";\n', resolveDir: ".", loader: "ts" },
  outfile: out,
  format: "esm",
  bundle: true,
  platform: "neutral",
});
const { fsPath, netPath, netOriginPath, mcpPath, modelPath, SURFACES_PATH } = await import(pathToFileURL(out).href);

const vectors = JSON.parse(fs.readFileSync("../core/schema/path-vectors.json", "utf8"));

const builders = {
  fs: input => fsPath(input),
  net: input => netPath(input),
  netOrigin: input => netOriginPath(input),
  mcp: ([server, tool]) => mcpPath(server, tool),
  model: input => modelPath(input),
};

test("build vectors match Rust", () => {
  let checked = 0;
  for (const row of vectors.build) {
    const builder = builders[row.kind];
    if (!builder) continue;
    checked++;
    const what = JSON.stringify(row);
    if (row.error && row.kind === "fs") {
      // Outside every mount: no fs path, so no request (preflight H3).
      assert.equal(builder(row.input), undefined, what);
    } else if (row.error) {
      assert.throws(() => builder(row.input), Error, what);
    } else {
      assert.equal(builder(row.input), row.path, what);
    }
  }
  assert.ok(checked > 40, `only ${checked} rows checked`);
});

test("helpers throw on input Rust refuses", () => {
  assert.throws(() => fsPath("files/a"));
  assert.throws(() => fsPath("/../files/a"));
  assert.throws(() => fsPath("/files/a\u0000"));
  assert.throws(() => fsPath("/files/a‮b"));
  assert.throws(() => netPath("https://example.com/​"));
  assert.throws(() => netPath("not a url"));
  assert.equal(SURFACES_PATH, "/ui/surfaces");
});
