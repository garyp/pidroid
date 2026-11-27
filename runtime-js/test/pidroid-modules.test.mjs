// The `pidroid:*` module plumbing (build-plugin.mjs) and the built-in version stamp (src/builtins/install.ts).
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";
import { pidroidModules } from "../build-plugin.mjs";

/** Bundles `contents` (a TS module resolved from the package root) for Node and imports it. */
async function bundleAndImport(contents, sourcefile) {
  const out = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-modules-")), "out.mjs");
  await build({
    stdin: { contents, resolveDir: ".", sourcefile, loader: "ts" },
    outfile: out,
    bundle: true,
    format: "esm",
    platform: "node",
    logLevel: "silent",
    plugins: [pidroidModules({ roots: ["test/fixtures/builtins"] })],
  });
  return import(pathToFileURL(out).href);
}

test("each_builtin_gets_its_own_instance", async () => {
  const m = await bundleAndImport(
    'export { ext as a, hasOpen as aOpen } from "./test/fixtures/builtins/a/index.ts";\n' +
      'export { ext as b, hasOpen as bOpen } from "./test/fixtures/builtins/b/index.ts";\n',
    "entry.ts",
  );
  assert.equal(m.a, "a");
  assert.equal(m.b, "b");
  assert.ok(m.aOpen && m.bOpen);
});

test("import_outside_builtins_fails", async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-outside-"));
  fs.mkdirSync(path.join(dir, "src"));
  const file = path.join(dir, "src", "x.ts");
  fs.writeFileSync(file, 'import { open } from "pidroid:db";\nexport const o = open;\n');
  await assert.rejects(
    build({
      entryPoints: [file],
      bundle: true,
      write: false,
      format: "esm",
      platform: "neutral",
      logLevel: "silent",
      plugins: [pidroidModules({ roots: ["test/fixtures/builtins"] })],
    }),
    e => {
      const text = e.errors.map(x => x.text).join("\n");
      assert.match(text, /src[\\/]x\.ts/);
      assert.match(text, /pidroid:db/);
      return true;
    },
  );
});

test("unknown_pidroid_module_fails", async () => {
  await assert.rejects(
    build({
      stdin: { contents: 'import "pidroid:nope";\n', resolveDir: "test/fixtures/builtins/a", sourcefile: "test/fixtures/builtins/a/y.ts", loader: "ts" },
      bundle: true,
      write: false,
      logLevel: "silent",
      plugins: [pidroidModules({ roots: ["test/fixtures/builtins"] })],
    }),
    e => /pidroid:nope/.test(e.errors.map(x => x.text).join("\n")),
  );
});

test("stamp_details_shapes", async () => {
  const { stampDetails } = await bundleAndImport('export { stampDetails } from "./src/builtins/install.ts";\n', "stamp.ts");
  const stamp = { ext: "e", ver: "1.0.0" };
  assert.deepEqual(stampDetails({ n: 1 }, "e", "1.0.0"), { n: 1, _pidroid: stamp });
  assert.deepEqual(stampDetails("s", "e", "1.0.0"), { value: "s", _pidroid: stamp });
  assert.deepEqual(stampDetails(undefined, "e", "1.0.0"), { _pidroid: stamp });
  assert.deepEqual(stampDetails(null, "e", "1.0.0"), { value: null, _pidroid: stamp });
  assert.deepEqual(stampDetails([1], "e", "1.0.0"), { value: [1], _pidroid: stamp });
  // A tool cannot forge another extension's stamp.
  assert.deepEqual(stampDetails({ _pidroid: { ext: "x", ver: "9" } }, "e", "1.0.0"), { _pidroid: stamp });
});
