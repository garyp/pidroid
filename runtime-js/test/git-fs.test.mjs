// `pidroid:files`' `envFs`, the isomorphic-git `fs` adapter (`src/iso-fs.ts`), over a Node-backed `ExecutionEnv` in a temp directory,
// then isomorphic-git itself over it.
import test, { after } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import v8 from "node:v8";
import vm from "node:vm";
import { spawnSync } from "node:child_process";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installNativeBytes } from "./native-bytes.mjs";
import { encode } from "../src/boundary.ts";
import { installFakeHost, useHost } from "./fake-host.mjs";
import { vfsHostOver } from "./fixtures/fake-vfs-host.mjs";

installFakeHost();
installNativeBytes();
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "git-fs-"));
after(() => fs.rmSync(tmp, { recursive: true, force: true }));
const bundled = path.join(tmp, "git-fs.mjs");
await bundleNode({
  contents: [
    'export { addKeepingSymlinks } from "./src/builtins/git/add.ts";',
    'export { bind as bindFiles } from "./src/pidroid/files.ts";',
    'export { envFs as coreEnvFs } from "./src/iso-fs.ts";',
    'export { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";',
    'export { VfsExecutionEnv } from "./src/vfs-env.ts";',
    'export { NodeExecutionEnv } from "@earendil-works/pi-durable/env/node";',
    'export { default as git } from "isomorphic-git";',
  ].join("\n"),
  out: bundled,
});
const m = await import(pathToFileURL(bundled).href);
const { envFs } = m.bindFiles("git");

function setup() {
  const root = fs.mkdtempSync(path.join(tmp, "env-"));
  const env = new m.NodeExecutionEnv({ cwd: root });
  const gitFs = envFs(env, m.BACKGROUND_CONTEXT);
  return { root, fs: gitFs.promises, gitFs };
}
const code = p => p.then(() => assert.fail("should reject"), e => e.code);

test("round_trips_text_and_binary", async () => {
  const { root, fs: f } = setup();
  await f.writeFile(`${root}/a.txt`, "héllo");
  assert.equal(await f.readFile(`${root}/a.txt`, { encoding: "utf8" }), "héllo");
  assert.equal(await f.readFile(`${root}/a.txt`, "utf8"), "héllo");
  const bytes = new Uint8Array([0, 1, 2, 255, 254]);
  await f.writeFile(`${root}/b.bin`, bytes);
  assert.deepEqual([...(await f.readFile(`${root}/b.bin`))], [...bytes]);
  assert.deepEqual((await f.readdir(root)).sort(), ["a.txt", "b.bin"]);
});

test("errors_carry_posix_codes", async () => {
  const { root, fs: f } = setup();
  assert.equal(await code(f.readFile(`${root}/missing`)), "ENOENT");
  assert.equal(await code(f.stat(`${root}/missing`)), "ENOENT");
  await f.mkdir(`${root}/d`);
  assert.equal(await code(f.mkdir(`${root}/d`)), "EEXIST");
  assert.equal(await code(f.mkdir(`${root}/x/y`)), "ENOENT");
  await f.writeFile(`${root}/d/f`, "1");
  assert.equal(await code(f.rmdir(`${root}/d`)), "ENOTEMPTY");
  assert.equal(await code(f.readdir(`${root}/d/f`)), "ENOTDIR");
  assert.equal(await code(f.unlink(`${root}/d`)), "EISDIR");
  await f.unlink(`${root}/d/f`);
  await f.rmdir(`${root}/d`);
  assert.equal(await code(f.stat(`${root}/d`)), "ENOENT");
  assert.equal(await code(f.readFile(`${root}`)), "EISDIR");
  await f.writeFile(`${root}/plain`, "x");
  assert.equal(await code(f.rmdir(`${root}/plain`)), "ENOTDIR");
  assert.equal(await code(f.rmdir(`${root}/nothing`)), "ENOENT");
  assert.equal(await code(f.readlink(`${root}/a`)), "ENOTSUP");
  // A symlink is written as a plain file holding its target, as git does with `core.symlinks` false.
  await f.symlink("t", `${root}/l`);
  assert.equal(await f.readFile(`${root}/l`, "utf8"), "t");
  await f.chmod(`${root}/a`, 0o755);
});

// A directory made by a concurrent call between `mkdir`'s existence check and its `createDir` is still `EEXIST`.
test("concurrent_mkdir_of_one_directory_is_eexist", async () => {
  const { root, fs: f } = setup();
  const results = await Promise.allSettled(Array.from({ length: 8 }, () => f.mkdir(`${root}/same`)));
  assert.ok(results.some(r => r.status === "fulfilled"));
  for (const r of results) if (r.status === "rejected") assert.equal(r.reason.code, "EEXIST");
});

test("stat_reports_modes", async () => {
  const { root, fs: f } = setup();
  await f.writeFile(`${root}/a`, "abc");
  await f.mkdir(`${root}/d`);
  const file = await f.stat(`${root}/a`);
  // 0: the mode is unknown, so isomorphic-git compares by content and keeps the staged mode.
  assert.equal(file.mode, 0);
  assert.equal(file.size, 3);
  assert.ok(file.isFile() && !file.isDirectory() && !file.isSymbolicLink());
  assert.ok(file.mtimeMs > 0);
  const dir = await f.lstat(`${root}/d`);
  assert.equal(dir.mode, 0o40000);
  assert.ok(dir.isDirectory() && !dir.isFile());
});

test("isomorphic_git_init_add_commit_log", async () => {
  const { root, gitFs } = setup();
  await m.git.init({ fs: gitFs, dir: root, defaultBranch: "main" });
  await gitFs.promises.writeFile(`${root}/sub-readme.md`, "# hi\n");
  await gitFs.promises.mkdir(`${root}/src`);
  await gitFs.promises.writeFile(`${root}/src/x.bin`, new Uint8Array([1, 2, 3]));
  await m.git.add({ fs: gitFs, dir: root, filepath: "sub-readme.md" });
  await m.git.add({ fs: gitFs, dir: root, filepath: "src/x.bin" });
  const author = { name: "T", email: "t@example.com" };
  await m.git.commit({ fs: gitFs, dir: root, message: "first", author });
  const log = await m.git.log({ fs: gitFs, dir: root });
  assert.equal(log.length, 1);
  assert.equal(log[0].commit.message.trim(), "first");
  assert.deepEqual(await m.git.statusMatrix({ fs: gitFs, dir: root }), [
    ["src/x.bin", 1, 1, 1],
    ["sub-readme.md", 1, 1, 1],
  ]);
  // The repository is real: Node's git reads the same files.
  assert.ok(fs.existsSync(`${root}/.git/HEAD`));
});

test("a_full_disk_is_ENOSPC_with_a_plain_message", async () => {
  const damaged = "/shared/t/a: it may be damaged, its new content is in /workspace/recovered/a. /shared/t/a: your phone's storage is full";
  let message;
  useHost({ vfs_write: async () => encode({ ok: false, error: { code: "unknown", message } }) });
  const f = envFs(new m.VfsExecutionEnv("/files"), m.BACKGROUND_CONTEXT).promises;
  for (const [from, to] of [
    ["/files/a: PiDroid keeps 128 MB free for its own data: your phone's storage is full", "Your phone's storage is full. Could not write /files/a: your phone's storage is full"],
    [damaged, `Your phone's storage is full. ${damaged}`],
  ]) {
    message = from;
    await assert.rejects(f.writeFile("/files/a", "b"), { code: "ENOSPC", message: to });
  }
  useHost({});
});

test("isomorphic_git_round_trip_over_vfs_execution_env", async () => {
  const root = fs.mkdtempSync(path.join(tmp, "vfs-"));
  fs.mkdirSync(path.join(root, "files/r"), { recursive: true });
  useHost(vfsHostOver(root));
  const gitFs = envFs(new m.VfsExecutionEnv("/files"), m.BACKGROUND_CONTEXT);
  const dir = "/files/r";
  await m.git.init({ fs: gitFs, dir, defaultBranch: "main" });
  await gitFs.promises.writeFile(`${dir}/a.txt`, "hi\n");
  await gitFs.promises.mkdir(`${dir}/sub`);
  await gitFs.promises.writeFile(`${dir}/sub/b.bin`, new Uint8Array([0, 255, 1]));
  await m.git.add({ fs: gitFs, dir, filepath: "a.txt" });
  await m.git.add({ fs: gitFs, dir, filepath: "sub/b.bin" });
  await m.git.commit({ fs: gitFs, dir, message: "first", author: { name: "T", email: "t@example.com" } });
  const log = await m.git.log({ fs: gitFs, dir });
  assert.equal(log.length, 1);
  assert.equal(log[0].commit.message.trim(), "first");
  assert.ok(fs.existsSync(path.join(root, "files/r/.git/HEAD")));
  useHost({});
});

/** Runs the real `git` in `cwd` with no user or system configuration. */
function realGit(cwd, args, input) {
  const out = spawnSync("git", args, {
    cwd,
    input,
    encoding: "utf8",
    env: {
      ...process.env,
      GIT_CONFIG_GLOBAL: "/dev/null",
      GIT_CONFIG_SYSTEM: "/dev/null",
      GIT_AUTHOR_NAME: "Ann",
      GIT_AUTHOR_EMAIL: "ann@example.com",
      GIT_COMMITTER_NAME: "Ann",
      GIT_COMMITTER_EMAIL: "ann@example.com",
      LC_ALL: "C",
    },
  });
  assert.equal(out.status, 0, `git ${args.join(" ")}: ${out.stderr}`);
  return out.stdout.trim();
}

// The working copy Rust seeds (`core/pidroid-core/src/jsbuild/repo.rs`) holds a symlink (mode 120000) as a plain file
// whose text is the link's target and an executable (100755) as a plain file, with `core.symlinks` and `core.filemode`
// false, because the VFS has neither. The agent's whole-tree operations over the VFS keep both modes.
test("symlink_and_executable_entries_survive_whole_tree_operations_over_the_vfs", async () => {
  const root = fs.mkdtempSync(path.join(tmp, "modes-"));
  const work = path.join(root, "files/r");
  fs.mkdirSync(work, { recursive: true });
  realGit(work, ["init", "-q", "-b", "main", "."]);
  realGit(work, ["config", "core.symlinks", "false"]);
  realGit(work, ["config", "core.filemode", "false"]);
  fs.writeFileSync(path.join(work, "a.txt"), "a\n");
  fs.writeFileSync(path.join(work, "b.txt"), "b\n");
  fs.writeFileSync(path.join(work, "run.sh"), "#!/bin/sh\n");
  fs.writeFileSync(path.join(work, "link"), "a.txt");
  realGit(work, ["add", "a.txt", "b.txt"]);
  realGit(work, ["update-index", "--add", "--chmod=+x", "run.sh"]);
  const linkBlob = realGit(work, ["hash-object", "-w", "link"]);
  realGit(work, ["update-index", "--add", "--cacheinfo", `120000,${linkBlob},link`]);
  realGit(work, ["commit", "-q", "-m", "base"]);
  realGit(work, ["tag", "base1"]);
  // A new base on main, and the user's branch from the old one.
  fs.writeFileSync(path.join(work, "b.txt"), "b2\n");
  fs.writeFileSync(path.join(work, "link"), "b.txt");
  realGit(work, ["add", "b.txt"]);
  const newLink = realGit(work, ["hash-object", "-w", "link"]);
  realGit(work, ["update-index", "--cacheinfo", `120000,${newLink},link`]);
  realGit(work, ["commit", "-q", "-m", "new base"]);
  realGit(work, ["tag", "base2"]);
  realGit(work, ["checkout", "-q", "-b", "user", "base1"]);
  const modes = rev => realGit(work, ["ls-tree", rev]).split("\n").map(l => l.split(/\s+/).slice(0, 1).concat(l.split("\t")[1]).join(" "));
  const want = ["100644 a.txt", "100644 b.txt", "120000 link", "100755 run.sh"];
  assert.deepEqual(modes("HEAD"), want);

  useHost(vfsHostOver(root));
  try {
    const gitFs = envFs(new m.VfsExecutionEnv("/files"), m.BACKGROUND_CONTEXT);
    const dir = "/files/r";
    const author = { name: "T", email: "t@example.com" };
    const clean = [
      ["a.txt", 1, 1, 1],
      ["b.txt", 1, 1, 1],
      ["link", 1, 1, 1],
      ["run.sh", 1, 1, 1],
    ];
    assert.deepEqual(await m.git.statusMatrix({ fs: gitFs, dir }), clean);
    await gitFs.promises.writeFile(`${dir}/a.txt`, "a by the user\n");
    await m.addKeepingSymlinks(m.git, { fs: gitFs, dir, filepath: "." });
    const mine = await m.git.commit({ fs: gitFs, dir, message: "user change", author });
    assert.deepEqual(modes(mine), want);
    assert.deepEqual(await m.git.statusMatrix({ fs: gitFs, dir }), clean);
    // The offline rebase: the new base checked out, the user's commit picked onto it.
    await m.git.checkout({ fs: gitFs, dir, ref: "base2" });
    assert.equal(fs.readFileSync(path.join(work, "b.txt"), "utf8"), "b2\n");
    // A symlink that changed is written as a plain file holding its new target.
    assert.equal(fs.readFileSync(path.join(work, "link"), "utf8"), "b.txt");
    assert.deepEqual(await m.git.statusMatrix({ fs: gitFs, dir }), clean);
    // As `docs/own-code.md` says: a branch at the tag, checked out.
    await m.git.checkout({ fs: gitFs, dir, ref: "user" });
    await m.git.branch({ fs: gitFs, dir, ref: "rebased", object: "base2" });
    await m.git.checkout({ fs: gitFs, dir, ref: "rebased" });
    assert.equal(fs.readFileSync(path.join(work, "a.txt"), "utf8"), "a\n");
    const picked = await m.git.cherryPick({ fs: gitFs, dir, oid: mine, committer: author });
    assert.deepEqual(modes(picked), want);
    assert.equal(realGit(work, ["show", `${picked}:a.txt`]), "a by the user");
    assert.equal(realGit(work, ["show", `${picked}:b.txt`]), "b2");
    assert.equal(realGit(work, ["show", `${picked}:link`]), "b.txt");
    assert.deepEqual(await m.git.statusMatrix({ fs: gitFs, dir }), clean);
    // Real git agrees the work tree is clean.
    assert.equal(realGit(work, ["status", "--porcelain"]), "");
  } finally {
    useHost({});
  }
});

// The VFS allows 256 open readers, and isomorphic-git reads every file it compares at once (a checkout between two
// versions of PiDroid reads hundreds).
test("reads_are_bounded_however_many_are_asked_for", async () => {
  let open = 0;
  let most = 0;
  const read = async path => {
    most = Math.max(most, ++open);
    await new Promise(r => setImmediate(r));
    open--;
    return path.endsWith("/missing") ? { ok: false, error: { code: "not_found", message: "no" } } : { ok: true, value: path };
  };
  const env = { readBinaryFile: read, readTextFile: read };
  const { promises: f } = envFs(env, m.BACKGROUND_CONTEXT);
  const { promises: other } = envFs(env, m.BACKGROUND_CONTEXT);
  const paths = Array.from({ length: 400 }, (_, i) => `/r/${i % 7 === 0 ? "missing" : i}`);
  const done = await Promise.allSettled(paths.flatMap(p => [f.readFile(p), other.readFile(p, "utf8")]));
  assert.equal(done.length, 800);
  assert.equal(done.filter(r => r.status === "rejected").length, 2 * paths.filter(p => p.endsWith("/missing")).length);
  assert.ok(most <= 16, `${most} reads at once`);
});

/** An environment whose reads settle only when `release` is called, as an extension's own or one awaiting approval. */
function hungEnv() {
  const pending = [];
  let released = false;
  const read = () => new Promise(resolve => {
    const answer = () => resolve({ ok: true, value: "late" });
    if (released) answer();
    else pending.push(answer);
  });
  return {
    env: { readBinaryFile: read, readTextFile: read },
    pending,
    release() {
      released = true;
      for (const answer of pending.splice(0)) answer();
    },
  };
}
const quickEnv = { readBinaryFile: async () => ({ ok: true, value: "ok" }) };
/** What `promise` settled to, or "hung" if it is still waiting after the queued work ran. */
const settled = promise => Promise.race([promise.catch(e => e.code), new Promise(r => setTimeout(() => r("hung"), 20))]);

test("one_extensions_hung_reads_do_not_starve_other_readers", async () => {
  const hung = hungEnv();
  const { promises: f } = m.bindFiles("hog").envFs(hung.env, m.BACKGROUND_CONTEXT);
  const reads = Array.from({ length: 200 }, (_, i) => f.readFile(`/r/${i}`));
  try {
    assert.equal(await settled(m.bindFiles("git").envFs(quickEnv, m.BACKGROUND_CONTEXT).promises.readFile("/f")), "ok");
    assert.equal(await settled(m.coreEnvFs(quickEnv, m.BACKGROUND_CONTEXT).promises.readFile("/f")), "ok");
    assert.ok(hung.pending.length <= 16, `${hung.pending.length} reads at once`);
  } finally {
    hung.release();
    await Promise.all(reads);
  }
});

// However many extensions hang, the public module holds a bounded number of reads and the core's own go on.
test("all_extensions_together_are_bounded_and_leave_the_cores_reads", async () => {
  const hung = hungEnv();
  const reads = Array.from({ length: 10 }, (_, i) => m.bindFiles(`hog${i}`).envFs(hung.env, m.BACKGROUND_CONTEXT).promises)
    .flatMap(f => Array.from({ length: 20 }, () => f.readFile("/r")));
  try {
    assert.equal(await settled(m.coreEnvFs(quickEnv, m.BACKGROUND_CONTEXT).promises.readFile("/f")), "ok");
    assert.equal(hung.pending.length, 64);
  } finally {
    hung.release();
    await Promise.all(reads);
  }
});

// A read waiting for its turn ends when its call is cancelled, and takes no turn.
test("a_queued_read_rejects_when_its_call_is_aborted", async () => {
  const hung = hungEnv();
  const context = () => {
    const controller = new AbortController();
    return { controller, ctx: { abortSignal: controller.signal, value: () => undefined } };
  };
  const holding = Array.from({ length: 5 }, (_, i) => m.bindFiles(`hold${i}`).envFs(hung.env, m.BACKGROUND_CONTEXT).promises);
  // Four extensions fill the public module's turns; the fifth waits behind them, the first behind its own.
  const reads = holding.slice(0, 4).flatMap(f => Array.from({ length: 16 }, () => f.readFile("/r")));
  try {
    for (const name of ["hold0", "hold4"]) {
      const { controller, ctx } = context();
      const queued = m.bindFiles(name).envFs(hung.env, ctx).promises.readFile("/q");
      assert.equal(await settled(queued), "hung");
      controller.abort();
      assert.equal(await settled(queued), "ABORT_ERR");
      assert.equal(await settled(m.bindFiles(name).envFs(hung.env, ctx).promises.readFile("/q")), "ABORT_ERR");
    }
    assert.equal(hung.pending.length, 64);
  } finally {
    hung.release();
    await Promise.all(reads);
  }
  assert.equal(await settled(holding[4].readFile("/r")), "late");
});

// ---- `open` and its `FileHandle` ----

/** `envFs` over the VFS's host functions, answered from a new directory with an empty `files/`. */
function vfsSetup(ext = "git") {
  const root = fs.mkdtempSync(path.join(tmp, "handles-"));
  fs.mkdirSync(path.join(root, "files"));
  const host = vfsHostOver(root);
  useHost(host);
  return { root, host, fs: m.bindFiles(ext).envFs(new m.VfsExecutionEnv("/files"), m.BACKGROUND_CONTEXT).promises };
}

/** Runs `calls` with a handle and gives each call's result, or the code it failed with. */
async function trace(open, calls) {
  const out = [];
  const note = async p => {
    try {
      const r = await p;
      out.push(r?.buffer ? { ...r, buffer: Buffer.from(r.buffer).toString("latin1") } : r?.isFile ? { size: r.size, file: r.isFile(), dir: r.isDirectory() } : r);
    } catch (e) {
      out.push(e.code);
    }
  };
  let h;
  try {
    h = await open();
  } catch (e) {
    return [e.code];
  }
  for (const call of calls) await note(call(h));
  await h.close();
  return out;
}

const text = s => new TextEncoder().encode(s);

test("a_handle_matches_node", async () => {
  const { root, fs: f } = vfsSetup();
  const generic = setup();
  const calls = {
    reads: [
      h => h.stat(),
      h => h.read(new Uint8Array(4), 0, 4, null),
      h => h.read(new Uint8Array(4)),
      h => h.read(new Uint8Array(6), 1, 3, 2),
      h => h.read(new Uint8Array(4), 2),
      h => h.read(new Uint8Array(8), 0, 8, 6),
      h => h.read(new Uint8Array(4), 0, 4, 100),
      h => h.read(new Uint8Array(4), 0, 0),
      h => h.read(new Uint8Array(4), 5),
      h => h.read(new Uint8Array(4), 0, 5),
      h => h.read(new Uint8Array(4), 0, -1),
    ],
    writes: [
      h => h.write(text("abcd")),
      h => h.write(text("wxyz"), 1, 2),
      h => h.write(text("Q"), 0, 1, 1),
      h => h.write(text("!")),
      h => h.write(text("end"), 0, 3, 12),
      h => h.write(text("no"), 3),
      h => h.write(text("no"), 0, 3),
      h => h.stat(),
      h => h.read(new Uint8Array(4), 0, 4, 0),
    ],
  };
  const cases = [["r", "reads"], ["r", "writes"], ["r+", "reads"], ["r+", "writes"], ["w", "writes"], ["wx", "writes"], ["a", "writes"], [undefined, "reads"]];
  for (const before of ["0123456789", undefined]) {
    for (const [flag, kind] of cases) {
      const node = path.join(tmp, "node-file");
      const ours = path.join(root, "files/a");
      for (const at of [node, ours]) {
        fs.rmSync(at, { force: true });
        if (before !== undefined) fs.writeFileSync(at, before);
      }
      const want = await trace(() => fs.promises.open(node, flag), calls[kind]);
      const got = await trace(() => f.open("/files/a", flag), calls[kind]);
      const name = `${flag} ${kind} ${before === undefined ? "on nothing" : "on a file"}`;
      assert.deepEqual(got, want, name);
      assert.equal(fs.existsSync(ours), fs.existsSync(node), name);
      if (fs.existsSync(node)) assert.equal(fs.readFileSync(ours, "latin1"), fs.readFileSync(node, "latin1"), name);
    }
  }
  assert.equal(await code(f.open("/files", "r")), "EISDIR");
  assert.equal(await code(f.open("/files", "w")), "EISDIR");
  assert.equal(await code(f.open("/files/no/a", "w")), "ENOENT");
  await assert.rejects(f.open("/files/a", "rw"), { code: "ERR_INVALID_ARG_VALUE" });

  // Over an environment that is not PiDroid's, a handle writes only at its end.
  const at = `${generic.root}/g`;
  const h = await generic.fs.open(at, "w");
  assert.deepEqual((await h.write(text("ab"))).bytesWritten, 2);
  assert.deepEqual((await h.write(text("cd"), 0, 2, 2)).bytesWritten, 2);
  assert.equal(await code(h.write(text("x"), 0, 1, 0)), "ENOTSUP");
  assert.equal((await h.stat()).size, 4);
  await h.close();
  assert.equal(fs.readFileSync(at, "utf8"), "abcd");
  const r = await generic.fs.open(at, "r+");
  const got = await r.read(new Uint8Array(2), 0, 2, 2);
  assert.equal(new TextDecoder().decode(got.buffer), "cd");
  await r.write(text("e"), 0, 1, 4);
  await r.close();
  assert.equal(fs.readFileSync(at, "utf8"), "abcde");
  assert.equal(await code(generic.fs.open(at, "wx")), "EEXIST");
  assert.equal(await code(generic.fs.open(`${at}-no`, "r+")), "ENOENT");
});

test("a_closed_handle_is_ebadf_and_closes_twice", async () => {
  const { host, fs: f } = vfsSetup();
  const h = await f.open("/files/a", "w");
  // A close waits for what was asked before it.
  const written = h.write(text("abc"));
  await h.close();
  assert.equal((await written).bytesWritten, 3);
  assert.equal((await f.stat("/files/a")).size, 3);
  assert.equal(await code(h.write(text("x"))), "EBADF");
  assert.equal(await code(h.read(new Uint8Array(1))), "EBADF");
  assert.equal(await code(h.stat()), "EBADF");
  await h.close();
  assert.equal(host.openFiles, 0);
});

test("the_seventeenth_open_handle_is_emfile", async () => {
  const { host, fs: f } = vfsSetup("handles16");
  await f.writeFile("/files/a", "x");
  const open = await Promise.all(Array.from({ length: 16 }, () => f.open("/files/a")));
  assert.equal(await code(f.open("/files/a")), "EMFILE");
  // Reads of whole files have turns of their own.
  assert.equal(await f.readFile("/files/a", "utf8"), "x");
  // A handle that could not be opened, or was closed, takes no place.
  await open.pop().close();
  assert.equal(await code(f.open("/files/none")), "ENOENT");
  open.push(await f.open("/files/a"));
  // All extensions together have 64.
  const others = [];
  for (let n = 0; n < 3; n++) {
    const other = m.bindFiles(`other${n}`).envFs(new m.VfsExecutionEnv("/files"), m.BACKGROUND_CONTEXT).promises;
    others.push(...(await Promise.all(Array.from({ length: 16 }, () => other.open("/files/a")))));
  }
  const last = m.bindFiles("last").envFs(new m.VfsExecutionEnv("/files"), m.BACKGROUND_CONTEXT).promises;
  assert.equal(await code(last.open("/files/a")), "EMFILE");
  await Promise.all([...open, ...others].map(h => h.close()));
  await (await last.open("/files/a")).close();
  assert.equal(host.openFiles, 0);
});

test("a_collected_handle_is_closed", async () => {
  v8.setFlagsFromString("--expose_gc");
  const gc = vm.runInNewContext("gc");
  const { host, fs: f } = vfsSetup("collected");
  await f.writeFile("/files/a", "x");
  await (async () => {
    for (let i = 0; i < 16; i++) await f.open("/files/a", i % 2 ? "r" : "r+");
  })();
  assert.equal(await code(f.open("/files/a")), "EMFILE");
  for (let i = 0; i < 50 && host.openFiles > 0; i++) {
    gc();
    await new Promise(r => setTimeout(r, 10));
  }
  assert.equal(host.openFiles, 0);
  await (await f.open("/files/a")).close();
});

test("a_file_over_one_message_is_written_in_pieces_and_put_in_place_at_the_end", async () => {
  const { root, host, fs: f } = vfsSetup();
  const at = path.join(root, "files/big");
  fs.writeFileSync(at, "old");
  const size = (32 << 20) + 5;
  const bytes = new Uint8Array(size).map((_, i) => i * 7);
  const seen = [];
  const write = host.vfs_writer_write;
  host.vfs_writer_write = (json, bufs) => {
    seen.push([bufs[0].length, fs.readFileSync(at, "utf8")]);
    return write(json, bufs);
  };
  await f.writeFile("/files/big", bytes);
  assert.ok(seen.length > 1 && seen.every(([n, old]) => n <= 32 << 20 && old === "old"));
  assert.ok(Buffer.from(bytes).equals(fs.readFileSync(at)));
  assert.ok(Buffer.from(bytes).equals(Buffer.from(await f.readFile("/files/big"))));
  // Text too, with a pair of surrogates over a cut.
  const long = `${"a".repeat((8 << 20) - 1)}\u{1F600}${"é".repeat(13 << 20)}`;
  await f.writeFile("/files/big", long);
  assert.ok(fs.readFileSync(at, "utf8") === long);
  assert.ok((await f.readFile("/files/big", "utf8")) === long);
  // A piece that fails leaves the file as it was, and nothing open.
  host.vfs_writer_write = async () => [JSON.stringify({ ok: false, error: { code: "unknown", message: "/files/big: your phone's storage is full" } }), []];
  await assert.rejects(f.writeFile("/files/big", bytes), /your phone's storage is full$/);
  assert.ok(fs.readFileSync(at, "utf8") === long);
  assert.equal(host.openFiles, 0);
  assert.deepEqual(fs.readdirSync(root), ["files"]);
  // An addition goes in pieces as well.
  const { root: r2, fs: f2 } = vfsSetup();
  const env = new m.VfsExecutionEnv("/files");
  await f2.writeFile("/files/b", "x");
  assert.ok((await env.appendFile("/files/b", bytes, m.BACKGROUND_CONTEXT)).ok);
  assert.equal(fs.statSync(path.join(r2, "files/b")).size, size + 1);
});

// A document in `/shared` is saved when its handle closes. After a write that failed, or once the call was stopped, it
// is left as it was, and the close says why.
test("a_staged_handle_that_failed_is_not_put_in_place", async () => {
  const { root, host } = vfsSetup();
  const controller = new AbortController();
  const ctx = { abortSignal: controller.signal, value: () => undefined };
  const f = envFs(new m.VfsExecutionEnv("/files"), ctx).promises;
  const at = path.join(root, "files/a");
  fs.writeFileSync(at, "old");
  const [openWriter, write] = [host.vfs_open_writer, host.vfs_writer_write];
  // Every file is staged here, as in `/shared`.
  host.vfs_open_writer = (json, bufs) => openWriter(json.replace('"flag":"w"', '"flag":"replace"'), bufs);
  const h = await f.open("/files/a", "w");
  await h.write(text("new"));
  host.vfs_writer_write = async () => [JSON.stringify({ ok: false, error: { code: "unknown", message: "/files/a: your phone's storage is full" } }), []];
  await assert.rejects(h.write(text("more")), /your phone's storage is full$/);
  host.vfs_writer_write = write;
  await assert.rejects(h.close(), /your phone's storage is full$/);
  await h.close();
  assert.equal(fs.readFileSync(at, "utf8"), "old");
  const stopped = await f.open("/files/a", "w");
  await stopped.write(text("new"));
  controller.abort();
  assert.equal(await code(stopped.close()), "ABORT_ERR");
  assert.equal(fs.readFileSync(at, "utf8"), "old");
  assert.equal(host.openFiles, 0);
});
