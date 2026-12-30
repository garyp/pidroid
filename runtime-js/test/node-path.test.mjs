// `node:path` as PiDroid's JS and installed extensions have it (src/node-shims/path.ts): Node's posix functions over
// VFS paths. It resolves as PiDroid's tools resolve a `path` argument (src/tool-paths.ts `toolPath`), so a computed
// permission built with it names the path the tool uses.
import test from "node:test";
import assert from "node:assert/strict";
import { bundleAndImport } from "../build-plugin.mjs";
import { installFakeHost } from "./fake-host.mjs";

installFakeHost();
const m = await bundleAndImport({
  contents: [
    'import path from "node:path";',
    'export * as named from "node:path";',
    "export { path };",
    'export { toolPath } from "./src/tool-paths.ts";',
    'export { virtualModules } from "./src/virtual-modules.ts";',
  ].join("\n"),
  agent: true,
});
const { path, named, toolPath } = m;

const NAMES = [
  "resolve", "join", "normalize", "isAbsolute", "relative", "dirname", "basename", "extname", "parse", "format", "sep",
  "delimiter", "posix",
];

test("resolve_names_the_path_a_tool_uses", () => {
  const paths = [
    "", ".", "..", "a", "a//b", "a/", "a/.", "./a/../b", "/abs/../x", "../../../x", "/", "//x",
    "with space/and #?%.txt",
  ];
  for (const cwd of ["/workspace", "/files/a b", "/"]) {
    for (const p of paths) assert.equal(path.posix.resolve(cwd, p), toolPath(p, cwd), JSON.stringify([cwd, p]));
  }
});

test("relative_arguments_start_at_the_root", () => {
  // There is no working directory of the process.
  assert.equal(path.resolve(), "/");
  assert.equal(path.resolve("a", "b"), "/a/b");
  assert.equal(path.relative("a/b", "a/c"), "../c");
  assert.equal(path.relative("", "x"), "x");
});

test("has_nodes_names_as_default_and_named", () => {
  for (const n of NAMES) assert.ok(n in path && n in named, n);
  assert.equal(path.posix, path);
  assert.equal(path.join("/a", "../b", "c/"), "/b/c/");
  assert.equal(path.normalize("a/./b//c"), "a/b/c");
  assert.equal(path.dirname("/a/b.txt"), "/a");
  assert.equal(path.basename("/a/b.txt", ".txt"), "b");
  assert.equal(path.extname("/a/b.txt"), ".txt");
  assert.equal(path.format(path.parse("/a/b.txt")), "/a/b.txt");
  assert.equal(path.sep, "/");
  assert.equal(path.delimiter, ":");
  // Extensions get the same module.
  assert.equal(m.virtualModules["node:path"].default, path);
});

test("win32_only_answers_whether_a_path_is_absolute", () => {
  // `@a2ui/agent`'s `Skill` checks each skill file name with both.
  assert.deepEqual(Object.keys(path.win32), ["isAbsolute"]);
  assert.equal(path.posix.isAbsolute("C:\\x"), false);
  assert.equal(path.win32.isAbsolute("C:\\x"), true);
  assert.equal(path.win32.isAbsolute("x"), false);
});
