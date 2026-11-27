// Parity of src/tool-paths.ts with the upstream tools' path resolution (pi-durable 1.6.1 `dist/tools/path-utils.js`,
// not exported by the package) over the VFS environment: the approval card must name the path the tool uses.
import test from "node:test";
import assert from "node:assert/strict";
import { build } from "esbuild";
import { pathToFileURL } from "node:url";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const dir = fs.mkdtempSync(path.join(os.tmpdir(), "tool-paths-"));
const out = path.join(dir, "tool-paths.mjs");
await build({
  stdin: {
    contents: 'export { resolveToolPath } from "./src/tool-paths.ts";\nexport { VfsExecutionEnv } from "./src/vfs-env.ts";\n',
    resolveDir: ".",
    loader: "ts",
  },
  outfile: out,
  format: "esm",
  bundle: true,
  platform: "neutral",
  mainFields: ["module", "main"],
});
const { resolveToolPath, VfsExecutionEnv } = await import(pathToFileURL(out).href);
const upstream = await import(
  pathToFileURL(path.resolve("node_modules/@earendil-works/pi-durable/dist/tools/path-utils.js")).href
);

const paths = [
  "notes.md",
  "@notes.md",
  "@/files/notes.md",
  "/files/notes.md",
  "@@notes.md",
  " @notes.md",
  "a b.md",
  "@a b c d　e.md",
  "../files/x",
  "./a/../b//c",
  "../../..",
  "@",
  "",
  "/",
  "sub/ dir/f",
];

test("resolveToolPath matches upstream resolveToolPath over VfsExecutionEnv", async () => {
  for (const cwd of ["/workspace", "/files", "/files/sub", "/"]) {
    const env = new VfsExecutionEnv(cwd);
    for (const p of paths) {
      const want = await upstream.resolveToolPath(env, p, {});
      assert.equal(resolveToolPath(p, cwd), want, `${JSON.stringify(p)} in ${cwd}`);
    }
  }
});
