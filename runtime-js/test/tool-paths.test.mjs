// The path a capability declaration names is the path the upstream tool then uses (pi-durable `dist/tools/`): `write`
// takes `path` as written; `read` and `edit` take the first spelling of it that names a file (`path-utils.js`).
// Also `pidroid:files`' deprecated `resolvePath`, which answers as the as-written resolution of the declarations that
// cannot wait (src/tool-paths.ts `toolPath`).
import test from "node:test";
import assert from "node:assert/strict";
import { bundleNode } from "../build-plugin.mjs";
import { pathToFileURL } from "node:url";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { installFakeHost, useHost } from "./fake-host.mjs";
import { vfsHostOver } from "./fixtures/fake-vfs-host.mjs";

// `src/host.ts` takes the host table as the bundle loads.
installFakeHost();
const dir = fs.mkdtempSync(path.join(os.tmpdir(), "tool-paths-"));
const out = path.join(dir, "tool-paths.mjs");
await bundleNode({
  contents: [
    'export { resolveWriteToolPath } from "./src/tool-paths.ts";',
    'export { bind as bindFiles } from "./src/pidroid/files.ts";',
    'export { VfsExecutionEnv } from "./src/vfs-env.ts";',
    'export { declarationOf, resolveTemplate } from "./src/approvals.ts";',
    'export { createEditTool, createReadTool, createWriteTool } from "@earendil-works/pi-durable/tools";',
  ].join("\n"),
  out,
});
const m = await import(pathToFileURL(out).href);

/** Files that exist under `/workspace`: each name a model may spell otherwise. */
const FILES = [
  "notes.md",
  "@at.md",
  "at.md",
  "Screenshot 10.00\u202FPM.txt",
  "Capture d\u2019e\u0301cran.txt",
  "wide\u3000space.txt",
  "plain space.txt",
];
/** What a model may write for them, and names of no file. */
const PATHS = [
  "notes.md",
  "@notes.md",
  "@at.md",
  "at.md",
  "Screenshot 10.00 PM.txt",
  "Capture d'\u00e9cran.txt",
  "wide\u3000space.txt",
  "plain\u00a0space.txt",
  "plain space.txt",
  "missing's.md",
  "a b c.md",
  "./x/../notes.md",
  "/workspace/notes.md",
];

/** A `vfs_*` host over a fresh `/workspace` holding `FILES`; `paths` collects what was opened and written. */
function host({ quietDenied = false } = {}) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "tool-paths-vfs-"));
  fs.mkdirSync(path.join(root, "workspace", "x"), { recursive: true });
  for (const name of FILES) fs.writeFileSync(path.join(root, "workspace", name), "old");
  const table = vfsHostOver(root);
  table.vfs_canonical = async json => [JSON.stringify({ ok: true, value: JSON.parse(json).path }), []];
  const paths = [];
  const probes = [];
  for (const name of ["vfs_open_reader", "vfs_write", "vfs_exists"]) {
    const inner = table[name];
    table[name] = async (json, bufs) => {
      const args = JSON.parse(json);
      if (name === "vfs_exists") {
        probes.push(args);
        if (quietDenied && args.quiet) return [JSON.stringify({ ok: false, error: { code: "permission_denied", message: "CapabilityRequired" } }), []];
      } else paths.push(args.path);
      return inner(json, bufs);
    };
  }
  useHost(table);
  return { paths, probes };
}

const api = env => ({ env, agent: async () => ({}), models: { getModel: () => undefined } });
const context = { abortSignal: new AbortController().signal, value: () => undefined };
const declared = async (tool, p) => (await m.declarationOf(tool).declare({ path: p }, "/workspace", "1"))[0].path;

test("resolvePath is where resolveWriteToolPath places a path", async () => {
  for (const cwd of ["/workspace", "/files", "/files/sub", "/"]) {
    const env = new m.VfsExecutionEnv(cwd);
    for (const p of [...PATHS, "@/files/notes.md", "../files/x", "./a/../b//c", "../../..", "@", "", "/", "file:///files/a"]) {
      assert.equal(m.bindFiles("x").resolvePath(p, cwd), await m.resolveWriteToolPath(env, p, {}), `${JSON.stringify(p)} in ${cwd}`);
    }
  }
});

test("write declares the path the tool writes", async () => {
  for (const p of PATHS) {
    const { paths } = host();
    const want = await declared("write", p);
    await m.createWriteTool().execute({ path: p, content: "new" }, api(new m.VfsExecutionEnv("/workspace")), context);
    assert.deepEqual([...new Set(paths)].map(x => `/fs${x}`), [want], JSON.stringify(p));
  }
});

for (const [tool, create, args] of [
  ["read", () => m.createReadTool(), {}],
  ["edit", () => m.createEditTool(), { edits: [{ oldText: "old", newText: "new" }] }],
]) {
  test(`${tool} declares the file the tool opens`, async () => {
    let opened = 0;
    for (const p of PATHS) {
      const { paths, probes } = host();
      const want = await declared(tool, p);
      assert.ok(probes.every(a => a.quiet === true), "the declaration's lookups are quiet");
      let failure;
      await create()
        .execute({ path: p, ...args }, api(new m.VfsExecutionEnv("/workspace")), context)
        .catch(e => (failure = e));
      if (p.startsWith("missing") || p === "a b c.md" || p === "@notes.md") {
        assert.ok(failure, `${JSON.stringify(p)} names no file`);
      } else {
        assert.equal(failure, undefined, JSON.stringify(p));
        opened++;
      }
      // A path that names no file is at most opened as written, to report what is wrong.
      for (const x of paths) assert.equal(`/fs${x}`, want, JSON.stringify(p));
    }
    assert.equal(opened, PATHS.length - 3);
  });
}

test("read declares the path as written where the lookup is refused", async () => {
  host({ quietDenied: true });
  assert.equal(await declared("read", "Screenshot 10.00 PM.txt"), "/fs/workspace/Screenshot 10.00 PM.txt");
});

test("manifest file templates take the path as written", () => {
  assert.deepEqual(m.resolveTemplate({ verb: "read", file: "{args.p}" }, { p: "@a\u00a0b" }, "/files"), {
    verb: "read",
    path: "/fs/files/@a\u00a0b",
  });
});
