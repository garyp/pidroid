// The runtime's resource-path helpers (src/paths.ts) against the shared vectors Rust's builders pass
// (core/schema/tests/path-vectors.json, core/pidroid-core/tests/paths.rs; design B14). Rust is the boundary: a helper that
// disagrees gives a refused request, never a wider one.
import test from "node:test";
import assert from "node:assert/strict";
import { bundleNode } from "../build-plugin.mjs";
import { pathToFileURL } from "node:url";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const dir = fs.mkdtempSync(path.join(os.tmpdir(), "paths-"));
test.after(() => fs.rmSync(dir, { recursive: true, force: true }));
const out = path.join(dir, "paths.mjs");
await bundleNode({ contents: 'export * from "./src/paths.ts";\n', out });
const { extPath, extSegments, fsContentsPath, fsPath, netPath, netOriginPath, mcpPath, modelPath, schedulePath, SURFACES_PATH } = await import(pathToFileURL(out).href);

const vectors = JSON.parse(fs.readFileSync("../core/schema/tests/path-vectors.json", "utf8"));

const builders = {
  fs: input => fsPath(input),
  fsContents: input => fsContentsPath(input),
  net: input => netPath(input),
  netOrigin: input => netOriginPath(input),
  mcp: ([server, tool]) => mcpPath(server, tool),
  model: input => modelPath(input),
  schedules: input => schedulePath(input),
};

test("build vectors match Rust", () => {
  let checked = 0;
  for (const row of vectors.build) {
    const builder = builders[row.kind];
    if (!builder) continue;
    checked++;
    const what = JSON.stringify(row);
    if (row.error && row.kind.startsWith("fs")) {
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

test("extension paths are built as Rust builds them", () => {
  assert.ok(vectors.ext.length > 30);
  for (const row of vectors.ext) {
    const what = JSON.stringify(row);
    if (row.error) assert.throws(() => extPath(...row.input), Error, what);
    else {
      assert.equal(extPath(...row.input), row.path, what);
      const [ext, segments] = row.input;
      assert.deepEqual(extSegments(row.path), { ext, segments, addressed: row.input.length > 2 }, what);
    }
  }
  for (const path of vectors.extRefused) {
    const parsed = extSegments(path);
    // An address is checked by building the path again from it.
    if (!path.includes("/@net/")) assert.equal(parsed, undefined, path);
  }
  assert.throws(() => extPath("demo", ["\ud800"]));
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

test("scheduleRequest sorts the arguments and omits the ones not given", async () => {
  const approvalsOut = path.join(dir, "approvals.mjs");
  await bundleNode({ contents: 'export { scheduleRequest } from "./src/approvals.ts";\n', out: approvalsOut });
  const { scheduleRequest } = await import(pathToFileURL(approvalsOut).href);
  const full = scheduleRequest({ when: "in 2h", report: true, start: "on_open", prompt: "p", message: "m", label: "l" }, "42");
  assert.equal(full.verb, "write");
  assert.equal(full.path, "/schedules/42");
  assert.deepEqual(Object.keys(full.args), ["label", "message", "prompt", "report", "start", "when"]);
  const bare = scheduleRequest({ when: "in 2h", label: "l", message: undefined }, "42");
  assert.deepEqual(Object.keys(bare.args), ["label", "when"]);
  assert.throws(() => scheduleRequest({ label: "l", when: "now" }, "abc"));
});
