// `pidroid:files`' `envFs`, the isomorphic-git `fs` adapter (`src/iso-fs.ts`), over a Node-backed `ExecutionEnv` in a temp directory,
// then isomorphic-git itself over it.
import test, { after } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installNativeBytes } from "./native-bytes.mjs";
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
