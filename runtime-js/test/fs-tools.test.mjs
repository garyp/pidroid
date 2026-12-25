// PiDroid's own file tools, `delete_file` and `move_file` (builtins/fs-tools): what they ask of the VFS host and tell the model.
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
    'export { declarationOf } from "./src/approvals.ts";',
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

test("delete_file removes the path, recursively only when asked", async () => {
  let calls = host();
  assert.equal(text(await run("delete_file", { path: "a.md" })), "Deleted a.md");
  assert.deepEqual(calls, [["vfs_remove", { path: "/workspace/p/a.md", recursive: false, force: false, call: "lease" }]]);
  calls = host();
  await run("delete_file", { path: "/files/d", recursive: true });
  assert.equal(calls[0][1].recursive, true);
});

test("move_file renames without replacing", async () => {
  const calls = host();
  assert.equal(text(await run("move_file", { from: "a.md", to: "old/a.md" })), "Moved a.md to old/a.md");
  assert.deepEqual(calls, [["vfs_move", { from: "/workspace/p/a.md", to: "/workspace/p/old/a.md", call: "lease" }]]);
});

test("a refusal is the call's error", async () => {
  host({ code: "invalid", message: "/workspace/p/b: already exists" });
  await assert.rejects(run("move_file", { from: "a", to: "b" }), /already exists/);
  await assert.rejects(run("delete_file", { path: "a" }), /already exists/);
});

test("delete_file and move_file ask to write each path they change", async () => {
  assert.deepEqual(await declared("delete_file", { path: "notes/a.md" }), [write("/workspace/notes/a.md")]);
  assert.deepEqual(await declared("move_file", { from: "a", to: "b" }, "/files"), [write("/files/a"), write("/files/b")]);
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
  assert.deepEqual(await declared("delete_file", { path: "/files/d", recursive: true }), [contents("/files/d")]);
  assert.deepEqual(await declared("move_file", { from: "/files/d", to: "/files/e" }), [contents("/files/d"), write("/files/e")]);
  assert.deepEqual(await declared("delete_file", { path: "/files/a", recursive: true }), [write("/files/a")]);
  assert.ok(lookups.length > 0 && lookups.every(a => a.quiet === true && a.directory === true), "the declaration's lookups are quiet");
});

// Rust refuses these before it authorizes anything, so a card could only ask about something that cannot happen.
test("a call that cannot happen asks for nothing", async () => {
  for (const p of ["/files", "/workspace/", "/shared", "/shared/tree", "/", "/nowhere/x"]) {
    assert.deepEqual(await declared("delete_file", { path: p, recursive: true }), [], p);
    assert.deepEqual(await declared("move_file", { from: p, to: "/files/x" }), [], p);
    assert.deepEqual(await declared("move_file", { from: "/files/x", to: p }), [], p);
  }
  assert.deepEqual(await declared("move_file", { from: "/workspace/a", to: "/files/a" }), []);
  assert.deepEqual(await declared("move_file", { from: "/shared/t/a", to: "/shared/t/b" }), []);
  // Onto itself, and a destination that names a folder to put it in.
  assert.deepEqual(await declared("move_file", { from: "/files/a", to: "/files/./a" }), []);
  assert.deepEqual(await declared("move_file", { from: "/files/a", to: "/files/d/" }), []);
  await assert.rejects(run("move_file", { from: "a", to: "d/" }), /name/);
  // Deleting inside a shared tree can happen.
  assert.deepEqual(await declared("delete_file", { path: "/shared/t/a" }), [write("/shared/t/a")]);
});
