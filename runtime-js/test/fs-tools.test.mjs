// PiDroid's own file tools, `delete` and `move` (builtins/fs-tools): what they ask of the VFS host and tell the model.
// What the host then does is Rust's (core/pidroid-core/tests/vfs.rs).
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { decode, encode } from "../src/boundary.ts";
import { installFakeHost, useHost } from "./fake-host.mjs";

installFakeHost();
const out = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "fs-tools-")), "fs-tools.mjs");
await bundleNode({
  contents: [
    'export { FsTools } from "./src/builtins/fs-tools/index.ts";',
    'export { VfsExecutionEnv } from "./src/vfs-env.ts";',
    'export { NodeExecutionEnv } from "@earendil-works/pi-durable/env/node";',
    'export { createReadTool } from "@earendil-works/pi-durable/tools";',
    'export { declarationOf } from "./src/approvals.ts";',
    'export { InlineCodemodeSandbox } from "@earendil-works/pi-codemode";',
  ].join("\n"),
  out,
});
const m = await import(pathToFileURL(out).href);
const tool = name => m.FsTools.tools.find(t => t.name === name);

/** A host that records `vfs_remove` and `vfs_move`, and answers `error` when given. */
function host(error) {
  const calls = [];
  const table = {};
  for (const name of ["vfs_remove", "vfs_move"]) {
    table[name] = async (json, bufs) => {
      const { abortId: _, ...args } = decode(json, bufs);
      calls.push([name, args]);
      return encode(error === undefined ? { ok: true, value: {} } : { ok: false, error });
    };
  }
  useHost(table);
  return calls;
}

const context = { abortSignal: new AbortController().signal, value: () => undefined };
const run = (name, args, cwd = "/workspace/p") => tool(name).execute(args, { env: new m.VfsExecutionEnv(cwd, "lease") }, context);
const text = result => result.output[0].text;
const declared = (name, args, cwd = "/workspace") => m.declarationOf(name).declare(args, cwd, "1");
const write = p => ({ verb: "write", path: `/fs${p}` });
const contents = p => write(`${p}/`);

// Upstream suggests a shell command, and PiDroid has no `bash` tool.
test("a line past read's limit is not answered with bash", async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "long-line-"));
  fs.writeFileSync(path.join(dir, "long.txt"), `short\n${"x".repeat(60_000)}\n`);
  const env = new m.NodeExecutionEnv({ cwd: dir });
  const args = { path: "long.txt", offset: 2 };
  const upstream = await m.createReadTool().execute(args, { env }, context);
  // The wording the wrapper replaces: a change upstream fails here.
  assert.match(upstream.diagnostics[0].message, /\. Use bash: sed -n '2p' long\.txt \| tail -c \+51201$/);
  const ours = await tool("read").execute(args, { env }, context);
  assert.deepEqual(ours.diagnostics, [
    {
      ...upstream.diagnostics[0],
      message:
        "Line 2 is 58.6KB, exceeds the 50.0KB limit; showing its first 50.0KB. The rest of the line cannot be read; grep shows the part around a match.",
    },
  ]);
  assert.equal(ours.output[0].text, "x".repeat(50 * 1024));
});

test("delete removes the path, recursively only when asked", async () => {
  let calls = host();
  assert.equal(text(await run("delete", { path: "a.md" })), "Deleted a.md");
  assert.deepEqual(calls, [["vfs_remove", { path: "/workspace/p/a.md", recursive: false, force: false, call: "lease" }]]);
  calls = host();
  await run("delete", { path: "/files/d", recursive: true });
  assert.equal(calls[0][1].recursive, true);
});

test("move renames without replacing", async () => {
  const calls = host();
  assert.equal(text(await run("move", { from: "a.md", to: "old/a.md" })), "Moved a.md to old/a.md");
  assert.deepEqual(calls, [["vfs_move", { from: "/workspace/p/a.md", to: "/workspace/p/old/a.md", call: "lease" }]]);
});

test("edit refuses a file it could not hold", async () => {
  const table = {};
  let size = (32 << 20) + 1;
  for (const [name, value] of Object.entries({
    vfs_info: () => ({ name: "a.md", path: "/files/a.md", kind: "file", size, mtimeMs: 1 }),
    vfs_canonical: () => "/files/a.md",
    vfs_exists: () => true,
    vfs_open_reader: () => assert.fail("it is not read"),
  })) table[name] = async () => encode({ ok: true, value: value() });
  useHost(table);
  const edit = { path: "/files/a.md", edits: [{ oldText: "a", newText: "b" }] };
  await assert.rejects(run("edit", edit), { message: "/files/a.md is 34 MB. PiDroid can edit files up to 32 MB." });
});

/** A host whose every write finds storage full, with `message`. A file there holds "a". */
function fullHost(message) {
  const table = {};
  const ok = value => async () => encode({ ok: true, value });
  for (const [name, value] of Object.entries({
    vfs_info: { name: "a.md", path: "/files/a.md", kind: "file", size: 1, mtimeMs: 1 },
    vfs_canonical: "/files/a.md",
    vfs_exists: true,
    vfs_open_reader: { id: 1 },
    vfs_reader_info: { name: "a.md", path: "/files/a.md", kind: "file", size: 1, mtimeMs: 1 },
    vfs_reader_read: new TextEncoder().encode("a"),
    vfs_reader_close: {},
  })) table[name] = ok(value);
  table.vfs_write = async () => encode({ ok: false, error: { code: "unknown", message } });
  useHost(table);
}
const writes = [
  ["write", { path: "/files/a.md", content: "b" }],
  ["edit", { path: "/files/a.md", edits: [{ oldText: "a", newText: "b" }] }],
];

// The second message is that of PiDroid's reserve, which is how a full phone shows.
test("a write that finds storage full says so, without an error code", async () => {
  for (const message of ["/files/a.md: your phone's storage is full", "/files/a.md: PiDroid keeps 128 MB free for its own data: your phone's storage is full"]) {
    fullHost(message);
    for (const [name, args] of writes) await assert.rejects(run(name, args), { message: "Your phone's storage is full. /files/a.md could not be written." }, name);
  }
});

test("a full disk that may damage a shared file still says where its content is", async () => {
  const message = "/shared/t/a: it may be damaged, its new content is in /workspace/recovered/a. /shared/t/a: your phone's storage is full";
  fullHost(message);
  for (const [name, args] of writes) await assert.rejects(run(name, args), { message: `Your phone's storage is full. /files/a.md could not be written. ${message}` }, name);
});

test("a refusal is the call's error", async () => {
  host({ code: "invalid", message: "/workspace/p/b: already exists" });
  await assert.rejects(run("move", { from: "a", to: "b" }), /already exists/);
  await assert.rejects(run("delete", { path: "a" }), /already exists/);
});

test("delete and move ask to write each path they change", async () => {
  assert.deepEqual(await declared("delete", { path: "notes/a.md" }), [write("/workspace/notes/a.md")]);
  assert.deepEqual(await declared("move", { from: "a", to: "b" }, "/files"), [write("/files/a"), write("/files/b")]);
});

// What a folder holds is asked for by name, `<folder>/`: permission for the folder's own path does not cover it.
test("deleting or moving a folder asks for its contents", async () => {
  const lookups = [];
  useHost({
    vfs_exists: async (json, bufs) => {
      const args = decode(json, bufs);
      lookups.push(args);
      return encode({ ok: true, value: args.path === "/files/d" });
    },
  });
  assert.deepEqual(await declared("delete", { path: "/files/d", recursive: true }), [contents("/files/d")]);
  assert.deepEqual(await declared("move", { from: "/files/d", to: "/files/e" }), [contents("/files/d"), write("/files/e")]);
  assert.deepEqual(await declared("delete", { path: "/files/a", recursive: true }), [write("/files/a")]);
  assert.ok(lookups.length > 0 && lookups.every(a => a.quiet === true && a.directory === true), "the declaration's lookups are quiet");
});

// Rust refuses these before it authorizes anything, so a card could only ask about something that cannot happen.
test("a call that cannot happen asks for nothing", async () => {
  for (const p of ["/files", "/workspace/", "/shared", "/shared/tree", "/", "/nowhere/x"]) {
    assert.deepEqual(await declared("delete", { path: p, recursive: true }), [], p);
    assert.deepEqual(await declared("move", { from: p, to: "/files/x" }), [], p);
    assert.deepEqual(await declared("move", { from: "/files/x", to: p }), [], p);
  }
  assert.deepEqual(await declared("move", { from: "/workspace/a", to: "/files/a" }), []);
  assert.deepEqual(await declared("move", { from: "/shared/t/a", to: "/shared/t/b" }), []);
  // Onto itself, and a destination that names a folder to put it in.
  assert.deepEqual(await declared("move", { from: "/files/a", to: "/files/./a" }), []);
  assert.deepEqual(await declared("move", { from: "/files/a", to: "/files/d/" }), []);
  await assert.rejects(run("move", { from: "a", to: "d/" }), /name/);
  // Deleting inside a shared tree can happen.
  assert.deepEqual(await declared("delete", { path: "/shared/t/a" }), [write("/shared/t/a")]);
});

/** A script or schedule written for PiDroid 2.2.0 calls the old names; the error must name the new tool. */
test("a script calling an old tool name is told the new one", async () => {
  const wasm = await WebAssembly.compile(fs.readFileSync("node_modules/quickjs-wasi/quickjs.wasm"));
  const tools = m.FsTools.tools.map(t => ({ name: t.name, execute: () => "ran" }));
  const sandbox = new m.InlineCodemodeSandbox({ wasm, tools });
  try {
    for (const [old, now] of [["delete_file", "delete"], ["move_file", "move"]]) {
      const result = await sandbox.execute(`return await tools.${old}({})`);
      assert.equal(result.ok, false, old);
      assert.match(result.error.message, new RegExp(`tools\\.${old} does not exist\\. Did you mean tools\\.${now}\\?`));
    }
  } finally {
    await sandbox.close();
  }
});
