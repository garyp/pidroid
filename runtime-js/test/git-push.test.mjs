// What the git tool's push sends (src/builtins/git/pack-write.ts, trees.ts), against a loopback `git http-backend`.
import test, { after } from "node:test";
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { randomBytes } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { promisify } from "node:util";
import { env, fresh, good, m, run, tmp } from "./git-harness.mjs";
import { startGitServer } from "./fixtures/git-server.mjs";
import { git, withShared } from "./packs.mjs";

/** The packs the server was sent, as `git index-pack` lists their objects: [type, id]. */
const sent = [];
const bare = {};
/** While it is set, a fetch waits for what it gives before it is answered. */
let hold;
const server = await startGitServer({
  repos: ["demo"],
  seed(work) {
    for (let i = 0; i < 5000; i++) {
      const dir = path.join(work, `d${i % 5}/e${i % 50}`);
      fs.mkdirSync(dir, { recursive: true });
      fs.writeFileSync(path.join(dir, `f${i}`), `${i}`);
    }
  },
  finish(dir) {
    bare[path.basename(dir, ".git")] = dir;
  },
  answer(req) {
    if (hold !== undefined && req.method === "POST" && req.url.endsWith("/git-upload-pack")) {
      const wait = hold();
      const { pipe } = req;
      // The rest of the server starts reading once it is let go.
      req.pipe = (to, ...rest) => {
        void wait.then(() => pipe.call(req, to, ...rest));
        return to;
      };
      return false;
    }
    if (req.method !== "POST" || !req.url.endsWith("/git-receive-pack")) return false;
    const parts = [];
    req.on("data", b => parts.push(b));
    req.on("end", () => {
      const all = Buffer.concat(parts);
      const at = all.indexOf("0000PACK");
      sent.push(at < 0 ? undefined : all.subarray(at + 4));
    });
    return false;
  },
});
git(path.dirname(bare.demo), ["init", "-q", "--bare", "--initial-branch=main", "empty.git"]);
bare.empty = path.join(path.dirname(bare.demo), "empty.git");
git(bare.empty, ["config", "http.receivepack", "true"]);
after(() => server.close());
const url = `${server.url}/demo.git`;

const exec = promisify(execFile);
const real = async (cwd, ...args) => (await exec("git", ["-c", "user.name=T", "-c", "user.email=t@e", ...args], { cwd })).stdout.trim();
const write = (dir, files) => {
  for (const [name, content] of Object.entries(files)) {
    fs.mkdirSync(path.dirname(path.join(dir, name)), { recursive: true });
    fs.writeFileSync(path.join(dir, name), content);
  }
};
/** The types and number of the objects last sent, such as `{ commit: 1, tree: 3 }`. */
function lastSent() {
  const dir = fresh();
  fs.mkdirSync(dir);
  fs.writeFileSync(path.join(dir, "x.pack"), sent.at(-1));
  git(dir, ["index-pack", "x.pack"]);
  const counts = {};
  for (const line of git(dir, ["verify-pack", "-v", "x.idx"]).toString().split("\n")) {
    const type = /^[0-9a-f]{40} (\w+)/.exec(line)?.[1];
    if (type) counts[type] = (counts[type] ?? 0) + 1;
  }
  return counts;
}
async function commit(dir, files, message = "m") {
  write(dir, files);
  await good("add", dir, { filepath: Object.keys(files) });
  return good("commit", dir, { message });
}
const remote = (name, ref) => git(bare[name], ["rev-parse", ref]).toString().trim();

test("only_new_objects_are_sent", async () => {
  const dir = fresh();
  await good("clone", dir, { url });
  const oid = await commit(dir, { "d1/e1/f1": "changed" });
  assert.equal((await good("push", dir, { url, ref: "main" })).ok, true);
  assert.deepEqual(lastSent(), { commit: 1, tree: 3, blob: 1 });
  assert.equal(remote("demo", "main"), oid);
  git(bare.demo, ["fsck", "--strict"]);
  // Two commits, of which the second takes the first back.
  await commit(dir, { "d1/e1/f1": "again", "new/file": "n" });
  await commit(dir, { "d1/e1/f1": "changed" });
  await good("push", dir, { url, ref: "main" });
  assert.deepEqual(lastSent(), { commit: 2, tree: 5, blob: 2 });
  git(bare.demo, ["fsck", "--strict"]);
  // Nothing new.
  await good("push", dir, { url, ref: "main", remoteRef: "refs/heads/copy" });
  assert.deepEqual(sent.at(-1).readUInt32BE(8), 0);
  assert.equal(remote("demo", "copy"), remote("demo", "main"));
});

test("a_file_moved_between_folders", async () => {
  const dir = fresh();
  await good("clone", dir, { url });
  fs.renameSync(path.join(dir, "d2/e2/f2"), path.join(dir, "d3/e3/moved"));
  await good("add", dir, { filepath: "d3/e3/moved" });
  await good("remove", dir, { filepath: "d2/e2/f2" });
  await good("commit", dir, { message: "move" });
  await good("push", dir, { url, ref: "main" });
  assert.deepEqual(lastSent(), { commit: 1, tree: 5 });
  // A whole folder: what is in it is not sent either.
  fs.renameSync(path.join(dir, "d4/e14"), path.join(dir, "d4/moved"));
  await good("add", dir, { filepath: "d4/moved" });
  await good("remove", dir, { filepath: "d4/e14" });
  await good("commit", dir, { message: "move" });
  await good("push", dir, { url, ref: "main" });
  assert.deepEqual(lastSent(), { commit: 1, tree: 2 });
  git(bare.demo, ["fsck", "--strict"]);
});

test("a_new_branch_from_an_old_commit", async () => {
  const dir = fresh();
  await good("clone", dir, { url, depth: 100 });
  const old = (await good("log", dir)).at(-1).oid;
  await good("branch", dir, { ref: "old", object: old });
  await good("checkout", dir, { ref: "old" });
  await commit(dir, { "d4/e4/f4": "old" });
  await good("push", dir, { url, ref: "old" });
  assert.deepEqual(lastSent(), { commit: 1, tree: 3, blob: 1 });
  git(bare.demo, ["fsck", "--strict"]);
});

test("a_merge_sends_what_neither_side_has", async () => {
  const dir = fresh();
  await good("clone", dir, { url, depth: 100 });
  await good("branch", dir, { ref: "side", checkout: true });
  await commit(dir, { "d0/e0/f0": "side" });
  await good("checkout", dir, { ref: "main" });
  await commit(dir, { "d1/e11/f11": "main" });
  await good("merge", dir, { ours: "main", theirs: "side" });
  await good("push", dir, { url, ref: "main" });
  // Three commits, three folders of each side and the top of the merge.
  assert.deepEqual(lastSent(), { commit: 3, tree: 7, blob: 2 });
  git(bare.demo, ["fsck", "--strict"]);
});

test("a_first_push_to_an_empty_remote", async () => {
  const dir = fresh();
  await good("init", dir, { defaultBranch: "main" });
  await commit(dir, { a: "a", "b/c": "c", "b/d": "a" });
  const oid = await commit(dir, { "b/c": "c2" });
  await good("push", dir, { url: `${server.url}/empty.git`, ref: "main" });
  assert.deepEqual(lastSent(), { commit: 2, tree: 4, blob: 3 });
  assert.equal(remote("empty", "main"), oid);
  git(bare.empty, ["fsck", "--strict"]);
});

test("an_annotated_tag", async () => {
  const dir = fresh();
  await good("clone", dir, { url });
  await good("annotatedTag", dir, { ref: "v1", message: "one" });
  await good("push", dir, { url, ref: "v1" });
  assert.deepEqual(lastSent(), { tag: 1 });
  assert.equal(remote("demo", "v1^{commit}"), remote("demo", "main"));
});

test("a_push_from_a_shallow_clone", async () => {
  const dir = fresh();
  await good("clone", dir, { url, depth: 1 });
  // The remote moves on, so that it names no commit the clone has. A fetch gives one to compare with.
  const work = fresh();
  await real(tmp, "clone", "-q", url, work);
  write(work, { "d4/e4/f4": "upstream" });
  await real(work, "commit", "-qam", "upstream");
  await real(work, "push", "-q", "origin", "main");
  const oid = await commit(dir, { "d2/e7/f7": "mine" });
  await good("fetch", dir, { url, ref: "main", depth: 1 });
  await good("push", dir, { url, ref: "main", remoteRef: "refs/heads/shallow" });
  const counts = lastSent();
  assert.ok(counts.tree <= 6 && counts.blob <= 2, JSON.stringify(counts));
  assert.equal(remote("demo", "shallow"), oid);
  git(bare.demo, ["fsck", "--strict"]);
});

test("a_push_from_shared", async () => {
  const root = fresh();
  fs.mkdirSync(root);
  const on = withShared(env, root);
  await good("clone", "/shared/r", { url }, { on });
  write(path.join(root, "r"), { "d1/e21/f21": "shared" });
  await good("add", "/shared/r", { filepath: "." }, { on });
  const oid = await good("commit", "/shared/r", { message: "m" }, { on });
  await good("push", "/shared/r", { url, ref: "main" }, { on });
  assert.deepEqual(lastSent(), { commit: 1, tree: 3, blob: 1 });
  assert.equal(remote("demo", "main"), oid);
});

test("known_commits_missing_here_are_ignored", async () => {
  const dir = fresh();
  await good("clone", dir, { url });
  const work = fresh();
  await real(tmp, "clone", "-q", url, work);
  write(work, { "d4/e4/f4": "elsewhere" });
  await real(work, "commit", "-qam", "elsewhere");
  await real(work, "push", "-q", "origin", "HEAD:refs/heads/elsewhere");
  await commit(dir, { "d3/e8/f8": "mine" });
  await good("push", dir, { url, ref: "main" });
  assert.deepEqual(lastSent(), { commit: 1, tree: 3, blob: 1 });
  git(bare.demo, ["fsck", "--strict"]);
});

test("a_push_over_32_mb", async () => {
  const dir = fresh();
  await good("clone", dir, { url });
  const progress = [];
  const oid = await commit(dir, { "larger.bin": randomBytes(33 << 20), "d1/one.bin": randomBytes(20e6), "zeros.bin": Buffer.alloc(50e6) });
  await good("push", dir, { url, ref: "main" }, { details: async v => void progress.push(v.progress) });
  assert.equal(remote("demo", "main"), oid);
  assert.deepEqual(lastSent(), { commit: 1, tree: 2, blob: 3 });
  git(bare.demo, ["fsck", "--strict"]);
  const { headers } = server.requests.findLast(r => r.method === "POST");
  assert.equal(headers["content-length"], undefined);
  // It moves within a file too: one of six objects is at most 17%.
  const said = new Set(progress.filter(p => p.startsWith("· Sending")));
  assert.ok(said.size > 5, [...said].join());
});

test("a_small_push_is_one_whole_request", async () => {
  const dir = fresh();
  await good("clone", dir, { url });
  await commit(dir, { "small.bin": randomBytes(900_000) });
  await good("push", dir, { url, ref: "main" });
  const { headers } = server.requests.findLast(r => r.method === "POST");
  assert.ok(Number(headers["content-length"]) > 900_000, JSON.stringify(headers));
});

test("a_push_does_not_wait_for_a_clone", async () => {
  const dir = fresh();
  await good("clone", dir, { url });
  const oid = await commit(dir, { "large.bin": randomBytes(20e6) });
  let release;
  const reached = new Promise(resolve => {
    hold = () => new Promise(go => {
      release = go;
      resolve();
    });
  });
  const cloned = good("clone", fresh(), { url });
  await reached;
  hold = undefined;
  await good("push", dir, { url, ref: "main" });
  assert.equal(remote("demo", "main"), oid);
  release();
  await cloned;
});

test("stop_ends_a_push", async () => {
  const dir = fresh();
  await good("clone", dir, { url });
  const before = remote("demo", "main");
  await commit(dir, { "large.bin": randomBytes(60e6) });
  const stop = new AbortController();
  let at;
  const pushing = run("push", dir, { url, ref: "main" }, {
    signal: stop.signal,
    details: async v => {
      if (!v.progress.startsWith("· Sending") || at !== undefined) return;
      at = Date.now();
      setTimeout(() => stop.abort(new Error("stopped")), 100);
    },
  });
  await assert.rejects(pushing, /stopped/);
  assert.ok(Date.now() - at < 2000);
  assert.equal(remote("demo", "main"), before);
  // The next one works.
  await good("push", dir, { url, ref: "main" });
  git(bare.demo, ["fsck", "--strict"]);
});

test("packObjects_over_32_mb", async () => {
  const dir = fresh();
  await good("init", dir, { defaultBranch: "main" });
  await commit(dir, { "a.bin": randomBytes(20e6), "b.bin": randomBytes(20e6), c: "c" });
  const oids = git(dir, ["rev-list", "--objects", "HEAD"]).toString().trim().split("\n").map(l => l.split(" ")[0]);
  const refused = await run("packObjects", dir, { oids });
  assert.equal(refused.isError, true);
  assert.match(refused.text, /write: true/);
  const { filename } = await good("packObjects", dir, { oids, write: true });
  const packs = path.join(dir, ".git/objects/pack");
  assert.deepEqual(fs.readdirSync(packs), [filename]);
  await good("indexPack", dir, { filepath: `.git/objects/pack/${filename}` });
  git(packs, ["verify-pack", filename.replace(/pack$/, "idx")]);
  // One that fits in the answer comes there.
  const small = await good("packObjects", dir, { oids: [git(dir, ["rev-parse", "HEAD:c"]).toString().trim()] });
  assert.match(small.filename, /^pack-[0-9a-f]{40}\.pack$/);
  assert.equal(Buffer.from(small.packfile.base64, "base64").subarray(0, 4).toString(), "PACK");
  // Nothing half-made stays.
  assert.equal((await run("packObjects", dir, { oids: ["0".repeat(40)], write: true })).isError, true);
  assert.equal(fs.readdirSync(packs).filter(n => n.startsWith("tmp_")).length, 0);
});

/** A repository of one commit whose tree has `folders` folders of `files` files each, as `newObjects` reads it. */
function made(folders, files) {
  const id = n => Buffer.from(n.toString(16).padStart(40, "0"), "hex");
  const tree = (count, mode, first) => Buffer.concat(Array.from({ length: count }, (_, i) => Buffer.concat([Buffer.from(`${mode} ${String(i).padStart(6, "0")}\0`), id(first + i)])));
  const objects = new Map([
    [id(1).toString("hex"), { type: "commit", object: Buffer.from(`tree ${id(2).toString("hex")}\n\nm`) }],
    [id(2).toString("hex"), { type: "tree", object: tree(folders, "40000", 1000) }],
  ]);
  for (let i = 0; i < folders; i++) objects.set(id(1000 + i).toString("hex"), { type: "tree", object: tree(files, "100644", 1e6 + i * files) });
  return { store: { read: async oid => objects.get(oid), has: async oid => objects.has(oid) }, commit: id(1).toString("hex") };
}

test("over_500_000_objects_names_objects", async () => {
  const pace = { due: () => false, pause: async () => {} };
  let turns = 0;
  const find = ({ store, commit }) => m.newObjects(store, [commit], [], new Set(), pace, async () => void turns++);
  assert.equal((await find(made(10, 1000))).size, 10_012);
  assert.equal(turns, 0);
  // Its ids need room beside those of a clone.
  assert.equal((await find(made(100, 1000))).size, 100_102);
  assert.equal(turns, 1);
  await assert.rejects(find(made(101, 5000)), /^Error: This push sends more than 500,000 objects.*PiDroid/);
});
