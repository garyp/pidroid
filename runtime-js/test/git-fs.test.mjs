// The isomorphic-git `fs` adapter (`src/builtins/git/fs.ts`) over a Node-backed `ExecutionEnv` in a temp directory,
// then isomorphic-git itself over it.
import test, { after } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";
import { vfsHostOver } from "./fixtures/fake-vfs-host.mjs";

installFakeHost();
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "git-fs-"));
after(() => fs.rmSync(tmp, { recursive: true, force: true }));
const bundled = path.join(tmp, "git-fs.mjs");
await bundleNode({
  contents: [
    'export { envFs } from "./src/builtins/git/fs.ts";',
    'export { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";',
    'export { VfsExecutionEnv } from "./src/vfs-env.ts";',
    'export { NodeExecutionEnv } from "@earendil-works/pi-durable/env/node";',
    'export { default as git } from "isomorphic-git";',
  ].join("\n"),
  out: bundled,
});
const m = await import(pathToFileURL(bundled).href);

function setup() {
  const root = fs.mkdtempSync(path.join(tmp, "env-"));
  const env = new m.NodeExecutionEnv({ cwd: root });
  const gitFs = m.envFs(env, m.BACKGROUND_CONTEXT);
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
  assert.equal(await code(f.symlink("t", `${root}/l`)), "ENOTSUP");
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
  assert.equal(file.mode, 0o100644);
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
  const gitFs = m.envFs(new m.VfsExecutionEnv("/files"), m.BACKGROUND_CONTEXT);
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
