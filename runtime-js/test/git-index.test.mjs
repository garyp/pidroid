// The git tool's own add, remove, status and commit (src/builtins/git/git-index.ts, add.ts, trees.ts), checked with
// real git.
import test from "node:test";
import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { env, fresh, good, m, run, tick, watched } from "./git-harness.mjs";
import { commitAll, git, oidOf, repository, sha1, withShared } from "./packs.mjs";

const text = (dir, ...args) => git(dir, args).toString();
const write = (dir, files) => {
  for (const [name, content] of Object.entries(files)) {
    fs.mkdirSync(path.dirname(path.join(dir, name)), { recursive: true });
    fs.writeFileSync(path.join(dir, name), content);
  }
};
const staged = dir => text(dir, "ls-files", "-s", "-z").split("\0").filter(Boolean);
/** A repository as PiDroid has one, where git takes no modes and links from the file system. */
function repo(files = {}) {
  const dir = repository(fresh());
  git(dir, ["config", "core.fileMode", "false"]);
  git(dir, ["config", "core.symlinks", "false"]);
  write(dir, files);
  if (Object.keys(files).length > 0) commitAll(dir);
  return dir;
}
/** Real git finds the repository sound and its index in order; gives the tree of the index. */
function sound(dir) {
  git(dir, ["fsck", "--strict"]);
  return text(dir, "write-tree").trim();
}
/** `dir` as it is now, for real git to do the same to. */
function twin(dir) {
  const to = fresh();
  fs.cpSync(dir, to, { recursive: true, preserveTimestamps: true });
  return to;
}
const who = ["-c", "user.name=T", "-c", "user.email=t@e"];

test("add_matches_git", async () => {
  const dir = repo({
    "same": "same", "changed": "a", "size": "aaaa", "dir/one": "1", "dir/two": "2", "dir-x": "x", "dir.c": "c", "dir0": "0",
    "run.sh": "#!", "link": "same", "file-then-folder": "f", "folder-then-file/in/deep": "d", "folder-then-file/x": "d", "folder-then-file.c": "c",
    "keep.log": "tracked", "é/ü.txt": "u", "gone": "gone", "dir/gone": "gone", ".gitignore": "*.log\n/out/\ndeep/*\n!deep/yes\n",
  });
  git(dir, ["update-index", "--chmod=+x", "run.sh"]);
  git(dir, ["update-index", "--cacheinfo", `120000,${text(dir, "rev-parse", ":link").trim()},link`]);
  git(dir, ["add", "-f", "keep.log"]);
  git(dir, [...who, "commit", "-qm", "modes"]);
  await tick();
  fs.rmSync(path.join(dir, "file-then-folder"));
  fs.rmSync(path.join(dir, "folder-then-file"), { recursive: true });
  fs.rmSync(path.join(dir, "gone"));
  fs.rmSync(path.join(dir, "dir/gone"));
  write(dir, {
    "changed": "longer", "size": "bbbb", "new": "n", "dir/three": "3", "run.sh": "#!/bin/sh", "link": "changed", "file-then-folder/in": "i",
    "folder-then-file": "f", "keep.log": "changed", "other.log": "ignored", "out/built": "ignored", "deep/no": "ignored", "deep/yes": "yes", "deep/yes2/a": "ignored",
    "é/ü.txt": "changed", "é/\u{1f600}": "astral", "é/\uffee": "wide", "日本/語": "j",
  });
  for (const [filepath, args] of [
    ["new", ["new"]], ["dir", ["dir"]], ["./dir/", ["dir"]], [".", ["."]], [["changed", "size", "new", "dir/three"], ["changed", "size", "new", "dir/three"]],
    ["file-then-folder/in", ["file-then-folder/in"]], ["file-then-folder", ["file-then-folder"]], ["folder-then-file", ["folder-then-file"]],
    [["link", "run.sh"], ["link", "run.sh"]], ["keep.log", ["keep.log"]], ["é", ["é"]], ["deep", ["deep"]], [["dir", "dir/three", "dir0", "."], ["."]],
  ]) {
    const mine = twin(dir);
    const theirs = twin(dir);
    assert.equal(await good("add", mine, { filepath }), null);
    git(theirs, ["add", "--ignore-removal", ...args]);
    assert.deepEqual(staged(mine), staged(theirs), String(filepath));
    assert.equal(sound(mine), sound(theirs));
    assert.equal(text(mine, "status", "--porcelain"), text(theirs, "status", "--porcelain"), String(filepath));
  }
  // Ignored files are passed over, but for `force`.
  const mine = twin(dir);
  await good("add", mine, { filepath: ["other.log", "out"] });
  assert.deepEqual(staged(mine), staged(dir));
  await good("add", mine, { filepath: ["other.log", "out", "."], force: true });
  git(dir, ["add", "--ignore-removal", "-f", "."]);
  assert.deepEqual(staged(mine), staged(dir));
  // Nothing is left behind.
  assert.deepEqual(fs.readdirSync(path.join(mine, ".git")).filter(f => f.endsWith(".lock")), []);
  assert.deepEqual(fs.readdirSync(path.join(mine, ".git/objects")).filter(f => f.startsWith("tmp")), []);
});

test("paths_stay_in_the_repository", async () => {
  const dir = repo({ a: "a" });
  write(path.dirname(dir), { outside: "o" });
  assert.match((await run("add", dir, { filepath: "../outside" })).text, /is outside the repository/);
  const before = staged(dir);
  await good("add", dir, { filepath: ".git/HEAD", force: true });
  await good("add", dir, { filepath: "x/../a" });
  await good("add", dir, { filepath: path.join(dir, "a") });
  assert.deepEqual(staged(dir), before);
  assert.ok((await run("add", dir, {})).isError);
});

test("a_submodule_stays", async () => {
  const dir = repo({ a: "a", "module-x": "x" });
  git(dir, ["update-index", "--add", "--cacheinfo", `160000,${"1".repeat(40)},module`]);
  fs.mkdirSync(path.join(dir, "module"));
  write(dir, { "module/inside": "i", b: "b" });
  await good("add", dir, { filepath: "." });
  assert.deepEqual(staged(dir).map(l => l.split("\t")[1]), ["a", "b", "module", "module-x"]);
  assert.ok(staged(dir).some(l => l.startsWith("160000 ")));
  await good("add", dir, { filepath: "module" });
  assert.match((await run("add", dir, { filepath: "module/inside" })).text, /in the submodule module/);
  const commit = await good("commit", dir, { message: "m" });
  assert.match(text(dir, "ls-tree", commit), /160000 commit 1{40}\tmodule\n/);
});

test("a_file_changed_in_the_same_moment_is_added", async () => {
  const dir = repo();
  write(dir, { a: "one", b: "b" });
  await good("add", dir, { filepath: "." });
  // The same size, and the time that the index has: that of the index itself.
  const at = fs.statSync(path.join(dir, ".git/index")).mtimeMs / 1000;
  fs.utimesSync(path.join(dir, "a"), at, at);
  await good("add", dir, { filepath: "." });
  const again = fs.statSync(path.join(dir, "a")).mtimeMs / 1000;
  fs.utimesSync(path.join(dir, ".git/index"), again, again);
  fs.writeFileSync(path.join(dir, "a"), "two");
  fs.utimesSync(path.join(dir, "a"), again, again);
  // Another file is added first, which gives the index a later time.
  await tick();
  write(dir, { b: "changed" });
  await good("add", dir, { filepath: "b" });
  assert.equal(await good("status", dir, { filepath: "a" }), "*added");
  await good("add", dir, { filepath: "a" });
  assert.equal(text(dir, "show", ":a"), "two");
  assert.equal(await good("status", dir, { filepath: "a" }), "added");
});

test("an_unchanged_file_is_not_read", async () => {
  const dir = repo();
  write(dir, Object.fromEntries(Array.from({ length: 1000 }, (_, i) => [`d${i % 30}/f${i}`, `${i}`])));
  await tick();
  await good("add", dir, { filepath: "." });
  write(dir, { "d3/f3": "changed" });
  const read = [];
  const on = watched((name, p) => void (p?.startsWith(dir) && !p.includes("/.git") && read.push(path.relative(dir, p))), ["readBinaryFile", "readTextFile", "openBinaryReader"]);
  await good("add", dir, { filepath: "." }, { on });
  assert.deepEqual(read, ["d3/f3"]);
  assert.equal(text(dir, "show", ":d3/f3"), "changed");
  // Nothing changed: the index is not written.
  const before = fs.statSync(path.join(dir, ".git/index")).ino;
  await tick();
  await good("add", dir, { filepath: "." });
  assert.equal(fs.statSync(path.join(dir, ".git/index")).ino, before);
});

test("an_ignored_folder_is_not_looked_at", async () => {
  const dir = repo({ ".gitignore": "node_modules/\n" });
  write(dir, { "node_modules/a/b": "x", "src/a": "a" });
  const listed = [];
  const on = watched((_, p) => void listed.push(path.relative(dir, p)), ["listDir"]);
  await good("add", dir, { filepath: "." }, { on });
  assert.ok(!listed.some(p => p.startsWith("node_modules")), listed.join());
  assert.deepEqual(staged(dir).map(l => l.split("\t")[1]), [".gitignore", "src/a"]);
});

test("adding_a_missing_path_fails_and_stages_nothing", async () => {
  const dir = repo({ a: "a" });
  write(dir, { b: "b" });
  const before = fs.readFileSync(path.join(dir, ".git/index"));
  const r = await run("add", dir, { filepath: ["b", "none", "a/below"] });
  assert.deepEqual([r.isError, r.text], [true, "Could not find none, a/below."]);
  assert.ok(fs.readFileSync(path.join(dir, ".git/index")).equals(before));
});

test("two_adds_at_once_both_count", async () => {
  const dir = repo({ z: "z" });
  write(dir, { a: "a", b: "b", c: "c" });
  await Promise.all([good("add", dir, { filepath: "a" }), good("add", dir, { filepath: "b" }), good("remove", dir, { filepath: "z" }), good("updateIndex", dir, { filepath: "c", add: true })]);
  assert.deepEqual(staged(dir).map(l => l.split("\t")[1]), ["a", "b", "c"]);
});

test("add_ends_a_conflict", async () => {
  const dir = repo({ a: "base\n", b: "b" });
  git(dir, ["update-index", "--chmod=+x", "a"]);
  git(dir, [...who, "commit", "-qm", "x"]);
  git(dir, ["checkout", "-qb", "other"]);
  write(dir, { a: "theirs\n" });
  git(dir, [...who, "commit", "-qam", "theirs"]);
  git(dir, ["checkout", "-q", "main"]);
  write(dir, { a: "ours\n" });
  git(dir, [...who, "commit", "-qam", "ours"]);
  assert.throws(() => git(dir, [...who, "merge", "other"]));
  assert.equal(staged(dir).length, 4);
  const objects = fs.readdirSync(path.join(dir, ".git/objects")).length;
  const refused = await run("commit", dir, { message: "m" });
  assert.deepEqual([refused.isError, refused.text], [true, "These files are in conflict: a. Fix them in the work tree and add them, then commit."]);
  assert.equal(fs.readdirSync(path.join(dir, ".git/objects")).length, objects);
  write(dir, { a: "both\n" });
  await good("add", dir, { filepath: "a" });
  assert.deepEqual(staged(dir).map(l => l.replace(/ \w{40} /, " ")), ["100755 0\ta", "100644 0\tb"]);
  await good("commit", dir, { message: "m" });
  assert.equal(text(dir, "show", "HEAD:a"), "both\n");
});

test("autocrlf_goes_to_isomorphic_git", async () => {
  const dir = repo({ a: "a\n", link: "a" });
  git(dir, ["update-index", "--cacheinfo", `120000,${text(dir, "rev-parse", ":link").trim()},link`]);
  git(dir, ["config", "core.autocrlf", "true"]);
  write(dir, { a: "a\r\nb\r\n", link: "b" });
  await good("add", dir, { filepath: "." });
  assert.equal(text(dir, "show", ":a"), "a\nb\n");
  assert.deepEqual(staged(dir).map(l => l.slice(0, 6)), ["100644", "120000"]);
  git(dir, ["update-index", "--index-info"], Array.from({ length: 10_001 }, (_, i) => `100644 ${"1".repeat(40)}\tmany/${i}\n`).join(""));
  assert.match((await run("add", dir, { filepath: "a" })).text, /more than 10,000 files/);
});

test("a_40_mb_file_is_added", async () => {
  const dir = repo({ small: "s" });
  await tick();
  for (const [name, size] of [["forty", 40e6], ["hundred", 100e6]]) {
    const bytes = Buffer.concat([randomBytes(5e6), Buffer.alloc(size - 5e6, name)]);
    write(dir, { [name]: bytes });
    await good("add", dir, { filepath: name });
    assert.equal(text(dir, "rev-parse", `:${name}`).trim(), oidOf("blob", bytes).toString("hex"));
    assert.equal(await good("status", dir, { filepath: name }), "added");
  }
  const commit = await good("commit", dir, { message: "large" });
  assert.equal(text(dir, "status", "--porcelain"), "");
  assert.equal(text(dir, "rev-parse", "HEAD").trim(), commit);
  sound(dir);
  // The same content with another time.
  const now = Date.now() / 1000 - 100;
  fs.utimesSync(path.join(dir, "forty"), now, now);
  assert.equal(await good("status", dir, { filepath: "forty" }), "unmodified");
  fs.appendFileSync(path.join(dir, "forty"), "more");
  assert.equal(await good("status", dir, { filepath: "forty" }), "*modified");
  await good("add", dir, { filepath: "forty" });
  assert.equal(await good("status", dir, { filepath: "forty" }), "modified");
  // Changed back: as in the last commit, and not as staged.
  fs.truncateSync(path.join(dir, "forty"), 40e6);
  assert.equal(await good("status", dir, { filepath: "forty" }), "*unmodified");
  fs.appendFileSync(path.join(dir, "hundred"), "more");
  assert.equal(await good("status", dir, { filepath: "hundred" }), "*modified");
  // isomorphic-git would hold it in memory several times over.
  assert.match((await run("statusMatrix", dir)).text, /over 32 MB, too large for this git command in PiDroid/);
});

test("index_version_3_and_4", async () => {
  const dir = repo({ a: "a" });
  write(dir, { "later/new": "n", b: "b" });
  git(dir, ["add", "-N", "later/new"]);
  assert.equal(fs.readFileSync(path.join(dir, ".git/index"))[7], 3);
  await good("add", dir, { filepath: "b" });
  assert.equal(fs.readFileSync(path.join(dir, ".git/index"))[7], 3);
  assert.equal(text(dir, "diff", "--name-only").trim(), "later/new");
  const commit = await good("commit", dir, { message: "m" });
  assert.equal(text(dir, "ls-tree", "-r", "--name-only", commit), "a\nb\n");
  assert.equal(await good("status", dir, { filepath: "later/new" }), "*added");
  await good("add", dir, { filepath: "later" });
  assert.equal(fs.readFileSync(path.join(dir, ".git/index"))[7], 2);
  assert.equal(text(dir, "show", ":later/new"), "n");
  git(dir, ["update-index", "--index-version", "4"]);
  const before = fs.readFileSync(path.join(dir, ".git/index"));
  write(dir, { b: "changed" });
  for (const [op, args] of [["add", { filepath: "b" }], ["add", { filepath: "." }], ["remove", { filepath: "b" }], ["commit", { message: "m" }], ["status", { filepath: "b" }]]) {
    assert.deepEqual([op, (await run(op, dir, args)).text], [op, "This repository's index is in a format PiDroid cannot read."]);
  }
  assert.ok(fs.readFileSync(path.join(dir, ".git/index")).equals(before));
});

test("a_damaged_index_is_refused_and_left", async () => {
  const dir = repo({ a: "a", b: "b" });
  const file = path.join(dir, ".git/index");
  const whole = fs.readFileSync(file);
  write(dir, { c: "c" });
  const signed = b => Buffer.concat([b, sha1(b)]);
  const body = whole.subarray(0, 12 + 2 * 64);
  const required = signed(Buffer.concat([body, Buffer.from("link\0\0\0\0")]));
  const optional = signed(Buffer.concat([body, Buffer.from("ZZZZ\0\0\0\x04abcd")]));
  for (const [bad, why] of [[whole.with(50, whole[50] ^ 1), /checksum/], [whole.subarray(0, 60), /cut off|checksum/], [Buffer.from("no"), /not one/], [required, /format PiDroid cannot read/]]) {
    fs.writeFileSync(file, bad);
    for (const [op, args] of [["add", { filepath: "c" }], ["commit", { message: "m" }]]) {
      const r = await run(op, dir, args);
      assert.ok(r.isError);
      assert.match(r.text, why);
      assert.ok(fs.readFileSync(file).equals(bad));
    }
  }
  // Zeros in place of a checksum, and what git says may be left out.
  for (const fine of [Buffer.concat([whole.subarray(0, -20), Buffer.alloc(20)]), optional]) {
    fs.writeFileSync(file, fine);
    await good("add", dir, { filepath: "c" });
    assert.deepEqual(staged(dir).map(l => l.split("\t")[1]), ["a", "b", "c"]);
  }
});

test("commit_options_behave_as_before", async () => {
  const dir = repository(fresh());
  assert.ok((await run("commit", dir, { message: "none", disallowEmpty: true })).isError);
  write(dir, { "a/b/c": "1", "a/d": "2", "a.c": "3" });
  await good("add", dir, { filepath: "." });
  const first = await good("commit", dir, { message: "first" });
  assert.equal(text(dir, "show", "-s", "--format=%an|%ae|%cn|%s|%P", first).trim(), "PiDroid agent|agent@pidroid.invalid|PiDroid agent|first|");
  assert.equal(text(dir, "rev-parse", "main").trim(), first);
  assert.match((await run("commit", dir, { message: "same", disallowEmpty: true })).text, /nothing to commit|empty/i);
  assert.ok((await run("commit", dir, {})).isError);
  write(dir, { "a/b/c": "changed" });
  await good("add", dir, { filepath: "a" });
  // Nothing is stored for a dry run.
  const count = () => text(dir, "count-objects").split(" ")[0];
  const before = count();
  const dry = await good("commit", dir, { message: "dry", dryRun: true });
  assert.equal(count(), before);
  assert.throws(() => text(dir, "cat-file", "-e", dry));
  const loose = await good("commit", dir, { message: "loose", noUpdateBranch: true });
  assert.equal(text(dir, "rev-parse", "main").trim(), first);
  assert.equal(text(dir, "rev-parse", `${loose}^`).trim(), first);
  const amended = await good("commit", dir, { amend: true, author: { name: "Ann", email: "ann@e", timestamp: 5, timezoneOffset: 0 }, committer: { name: "Cat", email: "cat@e", timestamp: 6, timezoneOffset: 0 } });
  assert.equal(text(dir, "show", "-s", "--format=%an|%at|%cn|%ct|%s|%P", amended).trim(), "Ann|5|Cat|6|first|");
  assert.equal(text(dir, "show", "HEAD:a/b/c"), "changed");
  const joined = await good("commit", dir, { message: "merge", parent: [first, "main"] });
  assert.equal(text(dir, "show", "-s", "--format=%P", joined).trim(), `${first} ${amended}`);
  const other = await good("commit", dir, { message: "elsewhere", ref: "refs/heads/other" });
  assert.equal(text(dir, "rev-parse", "other").trim(), other);
  assert.equal(text(dir, "rev-parse", "main").trim(), joined);
  const tree = text(dir, "rev-parse", `${first}^{tree}`).trim();
  assert.equal(text(dir, "rev-parse", `${await good("commit", dir, { message: "tree", tree })}^{tree}`).trim(), tree);
  git(dir, ["checkout", "-q", "--detach", "-f", "other"]);
  const detached = await good("commit", dir, { message: "detached" });
  assert.equal(fs.readFileSync(path.join(dir, ".git/HEAD"), "utf8").trim(), detached);
  // A commit of no files.
  await good("remove", dir, { filepath: "." });
  const empty = await good("commit", dir, { message: "empty" });
  assert.equal(text(dir, "ls-tree", empty), "");
  sound(dir);
});

test("a_commit_stores_only_new_folders", async () => {
  const dir = repo(Object.fromEntries(Array.from({ length: 400 }, (_, i) => [`d${i % 4}/e${i % 40}/f${i}`, `${i}`])));
  git(dir, ["repack", "-adq"]);
  await tick();
  write(dir, { "d1/e1/f1": "changed" });
  await good("add", dir, { filepath: "d1/e1/f1" });
  const commit = await good("commit", dir, { message: "m" });
  // The file, three folders and the commit.
  assert.match(text(dir, "count-objects"), /^5 objects/);
  assert.equal(text(dir, "diff-tree", "-r", "--name-only", `${commit}^`, commit), "d1/e1/f1\n");
  assert.equal(text(dir, "status", "--porcelain"), "");
});

test("status_of_one_file_matches_isomorphic_git", async () => {
  const dir = repo({ same: "1", changed: "1", staged: "1", both: "1", removed: "1", "removed-kept": "1", "removed-changed": "1", unstaged: "1", back: "1", "d/in": "1", ".gitignore": "ignored\n" });
  await tick();
  write(dir, { changed: "2", staged: "2", both: "2", added: "2", "added-changed": "2", "added-gone": "2", back: "2", new: "2", ignored: "2" });
  git(dir, ["add", "staged", "both", "added", "added-changed", "added-gone", "back"]);
  git(dir, ["rm", "-q", "--cached", "removed", "removed-kept", "removed-changed"]);
  for (const f of ["removed", "added-gone", "unstaged"]) fs.rmSync(path.join(dir, f));
  await tick();
  write(dir, { both: "3", "added-changed": "3", "removed-changed": "3", back: "1" });
  const before = fs.readFileSync(path.join(dir, ".git/index"));
  const seen = new Set();
  for (const filepath of ["same", "changed", "staged", "both", "removed", "removed-kept", "removed-changed", "unstaged", "back", "d/in", "added", "added-changed", "added-gone", "new", "ignored", "absent"]) {
    const want = await m.iso.status({ fs, dir, filepath, refresh: false });
    assert.equal(await good("status", dir, { filepath }), want, filepath);
    seen.add(want);
  }
  assert.equal(seen.size, 13, [...seen].join());
  assert.ok(fs.readFileSync(path.join(dir, ".git/index")).equals(before));
});

test("remove_a_file_and_a_folder", async () => {
  const dir = repo({ a: "a", "d/x": "x", "d/y/z": "z", "d-e": "e", "d.c": "c", "d0": "0", z: "z" });
  const names = () => staged(dir).map(l => l.split("\t")[1]);
  await good("remove", dir, { filepath: "a" });
  assert.deepEqual(names(), ["d-e", "d.c", "d/x", "d/y/z", "d0", "z"]);
  await good("remove", dir, { filepath: "none" });
  await good("remove", dir, { filepath: ["d", "z", "d/x"] });
  assert.deepEqual(names(), ["d-e", "d.c", "d0"]);
  assert.ok(fs.existsSync(path.join(dir, "a")));
  sound(dir);
});

test("stop_leaves_the_old_index", async () => {
  const dir = repo({ a: "a" });
  write(dir, { b: "b", big: randomBytes(3e6) });
  const before = fs.readFileSync(path.join(dir, ".git/index"));
  for (const at of [/tmp_obj_/, /index\.lock$/, /\/index$/]) {
    const abort = new AbortController();
    const on = watched((name, p) => void (name !== "remove" && name !== "openBinaryReader" && at.test(p) && abort.abort(new Error("stopped"))));
    await assert.rejects(run("add", dir, { filepath: ["b", "big"] }, { on, signal: abort.signal }));
    assert.ok(fs.readFileSync(path.join(dir, ".git/index")).equals(before), String(at));
    assert.ok(!fs.existsSync(path.join(dir, ".git/index.lock")));
    assert.deepEqual(fs.readdirSync(path.join(dir, ".git/objects")).filter(f => f.startsWith("tmp")), []);
  }
});

test("a_leftover_lock_is_replaced", async () => {
  const dir = repo({ a: "a" });
  write(dir, { b: "b", ".git/index.lock": "left ".repeat(1000) });
  await good("add", dir, { filepath: "b" });
  assert.deepEqual(staged(dir).map(l => l.split("\t")[1]), ["a", "b"]);
  assert.ok(!fs.existsSync(path.join(dir, ".git/index.lock")));
});

test("in_shared", async () => {
  const root = fresh();
  fs.mkdirSync(root);
  const on = withShared(env, root);
  const dir = path.join(root, "r");
  await good("init", "/shared/r", { defaultBranch: "main" }, { on });
  write(dir, { a: "a", "d/b": randomBytes(2e6) });
  await good("add", "/shared/r", { filepath: "." }, { on });
  await good("commit", "/shared/r", { message: "one" }, { on });
  await good("remove", "/shared/r", { filepath: "a" }, { on });
  const commit = await good("commit", "/shared/r", { message: "two" }, { on });
  assert.equal(text(dir, "ls-tree", "-r", "--name-only", commit), "d/b\n");
  sound(dir);
  assert.deepEqual(fs.readdirSync(path.join(dir, ".git")).filter(f => f.includes("lock")), []);
  // An index over 32 MiB.
  const long = "n".repeat(200);
  const before = `100644 ${"1".repeat(40)}\t`;
  git(dir, ["update-index", "--index-info"], Array.from({ length: 127_000 }, (_, i) => `${before}${long}${i}\n`).join(""));
  assert.ok(fs.statSync(path.join(dir, ".git/index")).size > 32 << 20);
  write(dir, { a: "again" });
  await good("add", "/shared/r", { filepath: "a" }, { on });
  assert.equal(text(dir, "show", ":a"), "again");
  assert.equal(staged(dir).length, 127_002);
});

test("conflicts_past_the_first_100_are_counted", async () => {
  const dir = repo({ a: "a" });
  const oid = text(dir, "rev-parse", ":a").trim();
  const names = Array.from({ length: 103 }, (_, i) => `f${String(i).padStart(3, "0")}`);
  const stages = names.map(n => `100644 ${oid} 2\t${n}\n100644 ${oid} 3\t${n}\n`).join("");
  git(dir, ["update-index", "--index-info"], stages);
  assert.equal(staged(dir).length, 207);
  const refused = await run("commit", dir, { message: "m" });
  assert.equal(refused.text, `These files are in conflict: ${names.slice(0, 100).join(", ")} and 3 more. Fix them in the work tree and add them, then commit.`);
});
