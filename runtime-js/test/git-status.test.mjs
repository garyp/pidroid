// The git tool's walk through trees, index and work tree together (src/builtins/git/walk.ts), and what is written on it
// in status.ts, checked with isomorphic-git's own and with real git.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { env, fresh, good, m, run, tick, watched } from "./git-harness.mjs";
import { commitAll, git, repository, withShared } from "./packs.mjs";

const text = (dir, ...args) => git(dir, args).toString();
const write = (dir, files) => {
  for (const [name, content] of Object.entries(files)) {
    fs.mkdirSync(path.dirname(path.join(dir, name)), { recursive: true });
    fs.writeFileSync(path.join(dir, name), content);
  }
};
const remove = (dir, name) => fs.rmSync(path.join(dir, name), { recursive: true });
function repo(files = {}) {
  const dir = repository(fresh());
  git(dir, ["config", "core.fileMode", "false"]);
  git(dir, ["config", "core.symlinks", "false"]);
  write(dir, files);
  if (Object.keys(files).length > 0) commitAll(dir);
  return dir;
}
const who = ["-c", "user.name=T", "-c", "user.email=t@e"];
const sorted = rows => [...rows].sort((a, b) => Buffer.compare(Buffer.from(a[0]), Buffer.from(b[0])));
const changed = rows => sorted(rows).filter(([, ...has]) => has.some(n => n !== 1));

/** A repository with a change of every kind. */
async function changes() {
  const dir = repo({
    "same": "same", "changed": "a", "size": "aaaa", "dir/one": "1", "dir/two": "2", "dir-x": "x", "dir.c": "c", "dir0": "0", "touched": "t",
    "file-then-folder": "f", "folder-then-file/in/deep": "d", "folder-then-file/x": "d", "folder-then-file.c": "c", "staged": "s", "staged-then-changed": "s",
    "keep.log": "tracked", "é/ü.txt": "u", "gone": "gone", "dir/gone": "gone", "removed": "r", "removed-but-there": "r", ".gitignore": "*.log\n/out/\ndeep/*\n!deep/yes\n",
  });
  git(dir, ["add", "-f", "keep.log"]);
  git(dir, [...who, "commit", "-qm", "first"]);
  git(dir, ["tag", "first"]);
  write(dir, { "dir/one": "one", "later": "l" });
  commitAll(dir);
  for (const name of ["file-then-folder", "folder-then-file", "gone", "dir/gone"]) remove(dir, name);
  write(dir, { "staged": "S", "staged-then-changed": "S", "added": "a", "added-then-gone": "a", "added-then-changed": "a" });
  git(dir, ["add", "staged", "staged-then-changed", "added", "added-then-gone", "added-then-changed"]);
  git(dir, ["rm", "-q", "--cached", "removed", "removed-but-there"]);
  remove(dir, "removed");
  remove(dir, "added-then-gone");
  await tick();
  write(dir, {
    "changed": "longer", "size": "bbbb", "new": "n", "dir/three": "3", "file-then-folder/in": "i", "staged-then-changed": "s", "added-then-changed": "b",
    "folder-then-file": "f", "keep.log": "changed", "other.log": "ignored", "out/built": "ignored", "deep/no": "ignored", "deep/yes": "yes", "deep/yes2/a": "ignored",
    "é/ü.txt": "changed", "é/\u{1f600}": "astral", "é/\uffee": "wide", "日本/語": "j", "touched": "t",
  });
  return dir;
}

test("the_matrix_is_isomorphic_gits", async () => {
  const dir = await changes();
  for (const args of [
    {}, { ref: "first" }, { ignored: true }, { filepaths: ["dir"] }, { filepaths: ["dir/", "é/ü.txt", "nothing"] }, { filepaths: ["."] }, { filepaths: ["dir/one"], ref: "first" },
    { filepaths: ["folder-then-file"] }, { filepaths: ["file-then-folder"] }, { filepaths: ["out"], ignored: true },
  ]) {
    // It lists the git folder too when it is asked for ignored files.
    const theirs = (await m.iso.statusMatrix({ fs, dir, refresh: false, ...args })).filter(([p]) => !p.startsWith(".git/"));
    const r = await run("statusMatrix", dir, { refresh: false, ...args });
    assert.deepEqual(r.value, changed(theirs), JSON.stringify(args));
    assert.equal(r.checked, theirs.length, JSON.stringify(args));
    assert.equal(r.total, r.value.length);
    assert.equal(r.truncated, false);
  }
});

test("status_lists_only_changes_and_the_count", async () => {
  const dir = repo(Object.fromEntries(Array.from({ length: 1200 }, (_, i) => [`d${i % 7}/f${i}`, `${i}`])));
  await tick();
  let r = await run("statusMatrix", dir);
  assert.equal(r.text, "1,200 files checked, none changed. []");
  assert.deepEqual([r.value, r.checked, r.total], [[], 1200, 0]);
  write(dir, { "d3/f3": "changed" });
  r = await run("statusMatrix", dir);
  assert.equal(r.text, '1,200 files checked, 1 changed. [["d3/f3",1,2,1]]');
});

test("a_repository_without_a_commit_has_a_status", async () => {
  const dir = repo();
  write(dir, { a: "a", b: "b" });
  await good("add", dir, { filepath: "a" });
  assert.deepEqual(await good("statusMatrix", dir), [["a", 0, 2, 2], ["b", 0, 2, 0]]);
  assert.match((await run("statusMatrix", dir, { ref: "missing" })).text, /missing/);
});

test("a_long_status_has_pages", async () => {
  const dir = repo({ first: "f" });
  const names = Array.from({ length: 12_000 }, (_, i) => `folder/a-file-with-quite-a-long-name-${i}`);
  write(dir, Object.fromEntries(names.map(n => [n, ""])));
  const seen = [];
  let pages = 0;
  for (let after; ; pages++) {
    const r = await run("statusMatrix", dir, after === undefined ? {} : { after });
    assert.equal(r.isError, false, r.text);
    assert.equal(r.total, 12_000);
    assert.ok(r.text.length < 256 << 10);
    seen.push(...r.value.map(([p]) => p));
    after = r.value.at(-1)[0];
    if (!r.truncated) break;
    assert.ok(r.text.includes(`Only ${r.value.length} of 12000 are here. Pass \`after\`: ${JSON.stringify(after)} for the next.`), r.text.slice(0, 200));
  }
  assert.ok(pages > 1);
  assert.deepEqual(seen, names.sort());
});

test("an_unchanged_file_is_not_read", async () => {
  const dir = repo({ a: "a", "b/c": "c", changed: "one" });
  await tick();
  // The index gets the times as PiDroid has them.
  await good("statusMatrix", dir);
  write(dir, { changed: "longer than before", new: "n" });
  const read = [];
  const on = watched((name, p) => void (p.startsWith(`${dir}/`) && !p.includes("/.git") && read.push(path.relative(dir, p))), ["readBinaryFile", "openBinaryReader"]);
  assert.deepEqual(await good("statusMatrix", dir, {}, { on }), [["changed", 1, 2, 1], ["new", 0, 2, 0]]);
  assert.deepEqual(read, []);
});

test("a_touched_file_is_read_once", async () => {
  const dir = repo({ a: "a", b: "b" });
  await tick();
  fs.utimesSync(path.join(dir, "a"), 1000, 1000);
  await tick();
  const read = [];
  const on = watched((name, p) => void (p === path.join(dir, "a") && read.push(p)), ["readBinaryFile"]);
  const index = path.join(dir, ".git/index");
  const before = fs.readFileSync(index);
  assert.deepEqual(await good("statusMatrix", dir, { refresh: false }, { on }), []);
  assert.deepEqual(fs.readFileSync(index), before);
  assert.deepEqual(await good("statusMatrix", dir, {}, { on }), []);
  assert.equal(read.length, 2);
  assert.deepEqual(await good("statusMatrix", dir, {}, { on }), []);
  assert.equal(read.length, 2);
  assert.equal(text(dir, "status", "--porcelain"), "");
});

test("a_file_not_in_the_work_tree_on_purpose_has_not_changed", async () => {
  const dir = repo({ a: "a", b: "b" });
  git(dir, ["update-index", "--skip-worktree", "a"]);
  remove(dir, "a");
  assert.deepEqual(await good("statusMatrix", dir), []);
  assert.equal(text(dir, "status", "--porcelain"), "");
});

test("a_submodule_is_passed_over", async () => {
  const dir = repo({ a: "a", "module-x": "x" });
  git(dir, ["update-index", "--add", "--cacheinfo", `160000,${"1".repeat(40)},module`]);
  git(dir, [...who, "commit", "-qm", "module"]);
  write(dir, { "module/inside": "i", b: "b" });
  assert.deepEqual(await good("statusMatrix", dir), [["b", 0, 2, 0]]);
});

/** A tree object with `entries`, each a mode, a name and an id, just as they are. */
function rawTree(dir, entries) {
  const b = Buffer.concat(entries.flatMap(([mode, name, oid]) => [Buffer.from(`${mode} `), Buffer.from(name), Buffer.from([0]), Buffer.from(oid, "hex")]));
  return git(dir, ["hash-object", "-w", "-t", "tree", "--stdin", "--literally"], b).toString().trim();
}
const commitOf = (dir, tree) => text(dir, ...who, "commit-tree", tree, "-m", "m").trim();

test("hostile_trees_are_refused", async () => {
  const dir = repo({ a: "a" });
  const blob = text(dir, "rev-parse", ":a").trim();
  const folder = rawTree(dir, [["100644", "a", blob]]);
  const numbers = Array.from({ length: 10_001 }, (_, i) => ["100644", `f${i}`, blob]);
  let deep = folder;
  for (let i = 0; i < 17; i++) deep = rawTree(dir, [["40000", "d".repeat(250), deep]]);
  for (const [entries, want] of [
    [[["40000", "..", folder]], /unsafe name/], [[["40000", ".git", folder]], /unsafe name/], [[["40000", ".GIT", folder]], /unsafe name/],
    [[["100644", "a/b", blob]], /unsafe name/], [[["100644", "", blob]], /unsafe name/], [[["100644", ".", blob]], /unsafe name/],
    [[["100644", "a", blob], ["100644", "a", blob]], /two files with one name/], [numbers, /out of order/], [[["100664", "a", blob], ["10644", "b", blob]], /no known type/],
    [[["40000", "x", deep]], /longer than 4,096 bytes/], [[["40000", "x", blob]], /a folder is not one/],
  ]) {
    git(dir, ["update-ref", "refs/heads/hostile", commitOf(dir, rawTree(dir, entries))]);
    for (const op of ["statusMatrix", "listFiles"]) {
      const r = await run(op, dir, { ref: "hostile" });
      assert.ok(r.isError, op);
      assert.match(r.text, want);
    }
  }
  // Entries that are only out of order are put in order.
  git(dir, ["update-ref", "refs/heads/hostile", commitOf(dir, rawTree(dir, [["100644", "b", blob], ["100644", "a", blob]]))]);
  assert.deepEqual(await good("listFiles", dir, { ref: "hostile" }), ["a", "b"]);
  assert.deepEqual(await good("statusMatrix", dir, { ref: "hostile" }), [["b", 1, 0, 0]]);
});

test("a_hostile_index_is_refused", async () => {
  const dir = repo({ aaa: "a", bbb: "b" });
  const index = path.join(dir, ".git/index");
  const good = fs.readFileSync(index);
  const swap = (from, to) => {
    const b = Buffer.from(good);
    b.write(to, b.indexOf(from), "latin1");
    b.fill(0, b.length - 20);
    fs.writeFileSync(index, b);
  };
  for (const [from, to, want] of [["aaa", "../", /unsafe name/], ["aaa", "zzz", /out of order/], ["bbb", "aaa", /out of order/], ["aaa", "a//", /unsafe name/]]) {
    swap(from, to);
    const r = await run("statusMatrix", dir);
    assert.ok(r.isError);
    assert.match(r.text, want);
  }
});

test("a_repeated_folder_can_be_stopped", async () => {
  const dir = repo({ a: "a" });
  const blob = text(dir, "rev-parse", ":a").trim();
  let twice = rawTree(dir, [["100644", "f", blob]]);
  for (let i = 0; i < 40; i++) twice = rawTree(dir, [["40000", "a", twice], ["40000", "b", twice]]);
  git(dir, ["update-ref", "refs/heads/endless", commitOf(dir, twice)]);
  const stop = new AbortController();
  setTimeout(() => stop.abort(new Error("stopped")), 300);
  await assert.rejects(run("listFiles", dir, { ref: "endless" }, { signal: stop.signal }), /stopped|aborted/);
});

test("listFiles_and_resetIndex_match", async () => {
  const dir = await changes();
  assert.deepEqual(await good("listFiles", dir), text(dir, "ls-files", "-z").split("\0").filter(Boolean));
  assert.deepEqual(await good("listFiles", dir, { ref: "first" }), text(dir, "ls-tree", "-r", "-z", "--name-only", "first").split("\0").filter(Boolean));
  const staged = d => text(d, "ls-files", "-s");
  for (const [args, theirs] of [
    [{ filepath: "staged" }, ["-q", "--", "staged"]], [{ filepath: "added" }, ["-q", "--", "added"]], [{ filepath: "removed" }, ["-q", "--", "removed"]],
    [{ filepath: "dir/one", ref: "first" }, ["-q", "first", "--", "dir/one"]], [{ filepath: "later", ref: "first" }, ["-q", "first", "--", "later"]],
    [{ filepath: "dir", ref: "first" }, ["-q", "first", "--", "dir"]], [{ filepath: ".", ref: "first" }, ["-q", "first", "--", "."]],
  ]) {
    const mine = fresh();
    const other = fresh();
    for (const to of [mine, other]) fs.cpSync(dir, to, { recursive: true, preserveTimestamps: true });
    assert.equal(await good("resetIndex", mine, args), null);
    spawnReset(other, theirs);
    assert.equal(staged(mine), staged(other), JSON.stringify(args));
    assert.equal(text(mine, "status", "--porcelain"), text(other, "status", "--porcelain"), JSON.stringify(args));
  }
});
/** `git reset` gives 1 when files stay changed in some versions. */
function spawnReset(dir, args) {
  try {
    git(dir, ["reset", ...args]);
  } catch (e) {
    if (e.status !== 1) throw e;
  }
}

test("resetIndex_ends_a_conflict", async () => {
  const dir = repo({ a: "a" });
  const [one, two, three] = ["1", "2", "3"].map(x => git(dir, ["hash-object", "-w", "--stdin"], x).toString().trim());
  git(dir, ["update-index", "--index-info"], `0 ${"0".repeat(40)}\ta\n100644 ${one} 1\ta\n100644 ${two} 2\ta\n100644 ${three} 3\ta\n`);
  assert.equal((await good("statusMatrix", dir)).length, 1);
  await good("resetIndex", dir, { filepath: "a" });
  assert.deepEqual(await good("statusMatrix", dir), []);
});

test("a_status_in_shared", async () => {
  const root = fresh();
  const dir = path.join(root, "r");
  fs.cpSync(await changes(), dir, { recursive: true, preserveTimestamps: true });
  const on = withShared(env, root);
  assert.deepEqual(await good("statusMatrix", "/shared/r", { refresh: false }, { on }), changed(await m.iso.statusMatrix({ fs, dir, refresh: false })));
});

test("line_endings_that_git_rewrites_are_left_to_isomorphic_git", async () => {
  const dir = repo({ a: "a\n", b: "b\n" });
  git(dir, ["config", "core.autocrlf", "true"]);
  write(dir, { a: "a\r\n", b: "changed\r\n" });
  const r = await run("statusMatrix", dir);
  assert.equal(r.text, '2 files checked, 1 changed. [["b",1,2,1]]');
});
