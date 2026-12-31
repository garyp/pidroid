// The git tool's own merge of trees (src/builtins/git/merge.ts), and `merge`, `cherryPick` and `abortMerge` on it, checked
// with isomorphic-git's and with real git.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fresh, good, m, run, tick, watched } from "./git-harness.mjs";
import { commitAll, git, repository } from "./packs.mjs";

const text = (dir, ...args) => git(dir, args).toString();
const who = ["-c", "user.name=T", "-c", "user.email=t@e"];
const write = (dir, files) => {
  for (const [name, content] of Object.entries(files)) {
    fs.mkdirSync(path.dirname(path.join(dir, name)), { recursive: true });
    fs.writeFileSync(path.join(dir, name), content);
  }
};
/** A repository whose `main` and `other` have the files `ours` and `theirs`, and whose last common commit has `base`. */
function diverged(base, ours, theirs) {
  const dir = repository(fresh());
  git(dir, ["config", "core.fileMode", "false"]);
  write(dir, base);
  commitAll(dir);
  git(dir, ["branch", "base"]);
  for (const [name, files] of [["other", theirs], ["main", ours]]) {
    git(dir, name === "main" ? ["checkout", "-q", "main"] : ["checkout", "-q", "-b", name]);
    git(dir, ["rm", "-rqf", "--ignore-unmatch", "."]);
    write(dir, files);
    git(dir, ["add", "-A"]);
    git(dir, [...who, "commit", "-qm", name, "--allow-empty"]);
  }
  return dir;
}
const twin = dir => {
  const to = fresh();
  fs.cpSync(dir, to, { recursive: true, preserveTimestamps: true });
  return to;
};
const stages = dir => text(dir, "ls-files", "-s");
const author = { name: "T", email: "t@e", timestamp: 1, timezoneOffset: 0 };
const lines = (n, at = {}) => Array.from({ length: n }, (_, i) => at[i] ?? `line ${i}`).join("\n") + "\n";
const quiet = async run => {
  const { error } = console;
  console.error = () => {};
  try {
    return await run();
  } finally {
    console.error = error;
  }
};

test("merges_match_isomorphic_gits", async () => {
  const cases = {
    "each its own file": [{ a: "a" }, { a: "a", mine: "m" }, { a: "a", theirs: "t" }],
    "in one folder": [{ "d/a": "a", "d/b": "b" }, { "d/a": "A", "d/b": "b", "d/m": "m" }, { "d/a": "a", "d/b": "B", "d/t": "t" }],
    "one text, two places": [{ a: lines(50) }, { a: lines(50, { 3: "mine" }) }, { a: lines(50, { 40: "theirs" }) }],
    "one text, one place": [{ a: lines(50), k: "k" }, { a: lines(50, { 3: "mine" }), k: "k" }, { a: lines(50, { 3: "theirs" }), k: "k", n: "n" }],
    "the same change": [{ a: "a" }, { a: "b", c: "c" }, { a: "b", d: "d" }],
    "both add a file": [{ k: "k" }, { k: "k", a: "mine\n" }, { k: "k", a: "theirs\n" }],
    "both add one file": [{ k: "k" }, { k: "k", a: "same" }, { k: "k", a: "same", b: "b" }],
    "we delete, they change": [{ a: "a", k: "k" }, { k: "k" }, { a: "A", k: "k" }],
    "they delete, we change": [{ a: "a", k: "k" }, { a: "A", k: "k" }, { k: "k" }],
    "both delete": [{ a: "a", k: "k" }, { k: "k", m: "m" }, { k: "k", t: "t" }],
    "a folder goes": [{ "d/a": "a", "d/e/b": "b", k: "k" }, { k: "k", m: "m" }, { "d/a": "a", "d/e/b": "b", k: "K" }],
    "a folder is emptied from both sides": [{ "d/a": "a", "d/b": "b", k: "k" }, { "d/a": "a", k: "k" }, { "d/b": "b", k: "k" }],
    "a file becomes a folder": [{ x: "x", k: "k" }, { x: "x", k: "K" }, { "x/in": "in", k: "k" }],
    "a folder becomes a file": [{ "x/in": "in", k: "k" }, { "x/in": "in", k: "K" }, { x: "x", k: "k" }],
    "a file we change becomes a folder": [{ x: "x", k: "k" }, { x: "X", k: "K" }, { "x/in": "in", k: "k" }],
    "a file and a folder are added": [{ k: "k" }, { x: "X", k: "k" }, { "x/in": "in", k: "k" }],
    "names that sort by their slash": [{ "a/x": "1", "a.b": "1", "a-b": "1" }, { "a/x": "2", "a.b": "1", "a-b": "1", a0: "m" }, { "a/x": "1", "a.b": "2", "a-b": "2", "a/y": "t" }],
    "several conflicts": [{ a: "a\n", "d/b": "b", "d/c": "c", k: "k" }, { a: "1\n", "d/b": "B", k: "k" }, { a: "2\n", "d/c": "C", k: "K" }],
  };
  let merged = 0;
  for (const [what, [base, ours, theirs]] of Object.entries(cases)) {
    const dir = diverged(base, ours, theirs);
    const want = twin(dir);
    const before = [text(dir, "rev-parse", "main"), stages(dir)];
    const args = { theirs: "other", author, committer: author };
    const e = await m.iso.merge({ fs, dir: want, ...args }).then(() => undefined, e => e);
    const r = await run("merge", dir, args);
    assert.equal(r.isError, e !== undefined, `${what}: ${r.text}`);
    if (e === undefined) {
      merged++;
      assert.equal(text(dir, "rev-parse", "main^{tree}"), text(want, "rev-parse", "main^{tree}"), what);
      assert.equal(text(dir, "rev-parse", "main"), text(want, "rev-parse", "main"), what);
      assert.equal(text(dir, "status", "--porcelain"), "", what);
      git(dir, ["fsck", "--strict"]);
      continue;
    }
    if (e.code === "MergeConflictError") {
      // isomorphic-git lists them as it comes to them.
      const listed = t => /files: (.*)\. Fix/.exec(t)[1].split(",").sort();
      assert.deepEqual(listed(r.text), listed(e.message), what);
    } else assert.equal(r.text, e.message, what);
    assert.deepEqual([text(dir, "rev-parse", "main"), stages(dir)], before, what);
    assert.equal(text(dir, "status", "--porcelain"), "", what);
    if (e.code !== "MergeConflictError") continue;
    // Written out: the files with the marks of both sides, and the stages.
    const again = twin(dir);
    const other = twin(dir);
    const written = await quiet(() => m.iso.merge({ fs, dir: other, ...args, abortOnConflict: false }).catch(e => e));
    const mine = await run("merge", again, { ...args, abortOnConflict: false });
    assert.equal(mine.isError, true, what);
    assert.equal(written.code, "MergeConflictError", what);
    const conflicts = dir => stages(dir).split("\n").filter(l => !/ 0\t/.test(l)).join("\n");
    assert.equal(conflicts(again), conflicts(other), what);
    assert.notEqual(conflicts(again), "", what);
    for (const name of [...e.data.bothModified, ...e.data.deleteByUs, ...e.data.deleteByTheirs]) {
      assert.equal(fs.readFileSync(path.join(again, name), "utf8"), fs.readFileSync(path.join(other, name), "utf8"), `${what}: ${name}`);
    }
    // What merged without a conflict is there, staged.
    assert.equal(text(again, "diff", "--name-only", "--diff-filter=ACDMRT").split("\n").filter(n => n !== "" && !e.data.filepaths.includes(n)).join(), "", what);
    assert.match((await run("commit", again, { message: "m" })).text, /in conflict/);
    // And away again.
    await good("abortMerge", again);
    assert.equal(text(again, "status", "--porcelain"), "", what);
    assert.equal(stages(again), before[1], what);
  }
  assert.ok(merged > 8, String(merged));
});

test("what_one_side_deletes_and_the_other_changes_in_a_folder", async () => {
  const dir = diverged({ "d/a": "a", "d/b": "b", k: "k" }, { k: "k" }, { "d/a": "A", "d/b": "b", k: "k" });
  const r = await run("merge", dir, { theirs: "other", abortOnConflict: false });
  assert.match(r.text, /following files: d\/a\./);
  assert.equal(text(dir, "status", "--porcelain"), "DU d/a\n");
});

test("an_unchanged_folder_is_not_read", async () => {
  const dir = diverged({ "same/a": "s", "ours/a": "o", "theirs/a": "t" }, { "same/a": "s", "ours/a": "O", "theirs/a": "t" }, { "same/a": "s", "ours/a": "o", "theirs/a": "T" });
  // Missing objects: a merge that looks at them fails.
  for (const at of ["main:same", "main:ours", "other:theirs", "base:ours"]) {
    const oid = text(dir, "rev-parse", at).trim();
    fs.renameSync(path.join(dir, ".git/objects", oid.slice(0, 2), oid.slice(2)), path.join(dir, ".git", oid));
  }
  await good("merge", dir, { theirs: "other", noUpdateBranch: true });
});

test("a_text_past_the_limit_is_a_conflict", async () => {
  const shuffled = (n, seed) => {
    const all = Array.from({ length: n }, (_, i) => `line ${i}`);
    for (let i = n - 1, x = seed; i > 0; i--) {
      x = (x * 1103515245 + 12345) % 2 ** 31;
      const j = x % (i + 1);
      [all[i], all[j]] = [all[j], all[i]];
    }
    return all.join("\n");
  };
  const cases = {
    shuffled: [shuffled(4000, 1), shuffled(4000, 2), shuffled(4000, 3)],
    long: [lines(100_000), lines(100_000, { 1: "mine" }), lines(100_000, { 90_000: "theirs" })],
    binary: ["a\0b\nc\n", "A\0b\nc\n", "a\0b\nC\n"],
    "not UTF-8": [1, 2, 3].map(n => Buffer.from([0xe9, 10, 97, 10, 98, 10, 99, 10, 48 + n, 10])),
  };
  for (const [what, [base, ours, theirs]] of Object.entries(cases)) {
    const dir = diverged({ f: base, k: "k" }, { f: ours, k: "k" }, { f: theirs, k: "K" });
    const at = Date.now();
    const r = await run("merge", dir, { theirs: "other" });
    assert.match(r.text, /Automatic merge failed .*: f\./, what);
    assert.ok(Date.now() - at < 5000, what);
    assert.match((await run("merge", dir, { theirs: "other", abortOnConflict: false })).text, /Automatic merge failed/);
    // Ours is there, the rest is merged, and git shows both sides.
    assert.ok(fs.readFileSync(path.join(dir, "f")).equals(Buffer.from(ours)), what);
    assert.equal(fs.readFileSync(path.join(dir, "k"), "utf8"), "K");
    assert.equal(text(dir, "status", "--porcelain"), "UU f\nM  k\n");
    git(dir, ["checkout", "--theirs", "f"]);
    assert.ok(fs.readFileSync(path.join(dir, "f")).equals(Buffer.from(theirs)), what);
    git(dir, ["add", "f"]);
    await good("commit", dir, { message: "merged", parent: ["main", "other"].map(b => text(dir, "rev-parse", b).trim()) });
    assert.equal(text(dir, "status", "--porcelain"), "");
  }
});

test("many_conflicts_are_counted", async () => {
  const all = to => Object.fromEntries(Array.from({ length: 150 }, (_, i) => [`f${i}`, to]));
  const dir = diverged(all("a"), all("b"), all("c"));
  assert.match((await run("merge", dir, { theirs: "other" })).text, /150 files are in conflict; these are the first 100\.$/);
  await run("merge", dir, { theirs: "other", abortOnConflict: false });
  assert.equal(stages(dir).trim().split("\n").length, 450);
});

test("a_changed_file_stops_a_merge", async () => {
  const dir = diverged({ a: "a", b: "b", c: "c" }, { a: "a", b: "b", c: "C" }, { a: "A", b: "b", c: "c", n: "n" });
  await tick();
  const main = text(dir, "rev-parse", "main");
  for (const [name, stage] of [["a", false], ["a", true], ["n", false]]) {
    const at = twin(dir);
    write(at, { [name]: "mine" });
    if (stage) git(at, ["add", name]);
    const index = stages(at);
    assert.match((await run("merge", at, { theirs: "other" })).text, new RegExp(`: ${name}\\. If`));
    assert.equal(text(at, "rev-parse", "main"), main);
    assert.equal(stages(at), index);
    assert.equal(fs.readFileSync(path.join(at, name), "utf8"), "mine");
  }
  // One that the merge leaves alone stays.
  write(dir, { b: "mine", c: "mine" });
  await good("merge", dir, { theirs: "other" });
  assert.equal(text(dir, "status", "--porcelain"), " M b\n M c\n");
  assert.notEqual(text(dir, "rev-parse", "main"), main);
});

test("a_merge_that_only_looks_changes_nothing", async () => {
  const dir = diverged({ a: "a" }, { a: "a", m: "m" }, { a: "A" });
  const state = () => [text(dir, "for-each-ref"), stages(dir), text(dir, "status", "--porcelain")];
  const before = state();
  for (const only of [{ dryRun: true }, { noUpdateBranch: true }]) {
    const r = await good("merge", dir, { theirs: "other", ...only });
    assert.match(r.oid, /^[0-9a-f]{40}$/);
    assert.deepEqual(state(), before);
    assert.match(await good("cherryPick", dir, { oid: text(dir, "rev-parse", "other").trim(), ...only }), /^[0-9a-f]{40}$/);
    assert.deepEqual(state(), before);
  }
  // Another branch than the one checked out: only it moves.
  git(dir, ["branch", "third", "main"]);
  const { oid } = await good("merge", dir, { ours: "third", theirs: "other" });
  assert.equal(text(dir, "rev-parse", "third").trim(), oid);
  assert.deepEqual(state().slice(1), before.slice(1));
  // Nothing to merge.
  assert.equal((await good("merge", dir, { theirs: "base" })).alreadyMerged, true);
  // A fast-forward.
  git(dir, ["checkout", "-q", "-b", "behind", "base"]);
  assert.equal((await good("merge", dir, { theirs: "main" })).fastForward, true);
  assert.equal(text(dir, "rev-parse", "behind"), text(dir, "rev-parse", "main"));
  assert.equal(text(dir, "status", "--porcelain"), "");
});

test("a_merge_that_stopped_can_be_run_again", async () => {
  const many = to => Object.fromEntries(Array.from({ length: 30 }, (_, i) => [`f${i}`, to]));
  const dir = diverged({ ...many("a"), k: "k" }, { ...many("a"), k: "K" }, { ...many("b"), k: "k" });
  await tick();
  const main = text(dir, "rev-parse", "main");
  let left = 10;
  const on = watched((_, p) => {
    if (p.startsWith(`${dir}/f`) && left-- === 0) throw Object.assign(new Error("your phone's storage is full"), { code: "unknown" });
  }, ["writeFile"]);
  assert.match((await run("merge", dir, { theirs: "other" }, { on })).text, /^Your phone's storage is full\. /);
  assert.equal(text(dir, "rev-parse", "main"), main);
  await good("merge", dir, { theirs: "other" });
  assert.equal(text(dir, "status", "--porcelain"), "");
  assert.equal(text(dir, "log", "--merges", "--format=%s").trim(), "Merge branch 'other' into main");
});

test("a_merge_that_failed_while_its_conflicts_were_written_can_be_undone", async () => {
  const many = to => Object.fromEntries(Array.from({ length: 30 }, (_, i) => [`f${i}`, to]));
  const dir = diverged({ ...many("a\n"), k: "k\n" }, { ...many("a\n"), k: "1\n" }, { ...many("b\n"), k: "2\n" });
  await tick();
  for (const [op, args] of [["merge", { theirs: "other" }], ["cherryPick", { oid: text(dir, "rev-parse", "other").trim() }]]) {
    const at = twin(dir);
    let left = 10;
    const on = watched((_, p) => {
      if (p.startsWith(`${at}/f`) && left-- === 0) throw Object.assign(new Error("your phone's storage is full"), { code: "unknown" });
    }, ["writeFile"]);
    const r = await run(op, at, { ...args, abortOnConflict: false }, { on });
    assert.equal(r.text, `Your phone's storage is full. Some files of the ${op} may be written already. To undo them, free up some space, run the same ${op} again and then abortMerge.`);
    assert.notEqual(text(at, "status", "--porcelain"), "");
    assert.match((await run(op, at, { ...args, abortOnConflict: false })).text, /conflict/i);
    await good("abortMerge", at);
    assert.equal(text(at, "status", "--porcelain"), "");
  }
});

test("a_merge_that_may_have_damaged_a_shared_file_says_it_once", async () => {
  const dir = diverged({ f: "a\n", k: "k\n" }, { f: "a\n", k: "1\n" }, { f: "b\n", k: "2\n" });
  await tick();
  const cause = "/shared/t/f: it may be damaged, its new content is in /workspace/recovered/f. /shared/t/f: your phone's storage is full";
  const on = watched((_, p) => {
    if (p === `${dir}/f`) throw Object.assign(new Error(cause), { code: "unknown" });
  }, ["writeFile"]);
  const r = await run("merge", dir, { theirs: "other", abortOnConflict: false }, { on });
  assert.equal(r.text, `Your phone's storage is full. ${cause}. Some files of the merge may be written already. To undo them, free up some space, run the same merge again and then abortMerge.`);
});

test("abort_after_a_conflict", async () => {
  const dir = diverged({ a: "a\n", b: "b", c: "c", d: "d" }, { a: "1\n", b: "b", c: "c", d: "d" }, { a: "2\n", b: "B", d: "d", n: "n" });
  await tick();
  // A change that was there before stays.
  write(dir, { d: "mine", untracked: "u" });
  await run("merge", dir, { theirs: "other", abortOnConflict: false });
  assert.equal(text(dir, "status", "--porcelain"), "UU a\nM  b\nD  c\n M d\nA  n\n?? untracked\n");
  const at = twin(dir);
  await good("abortMerge", dir);
  assert.equal(text(dir, "status", "--porcelain"), " M d\n?? untracked\n");
  assert.equal(fs.readFileSync(path.join(dir, "a"), "utf8"), "1\n");
  // One that was changed after the merge had it stops it, and nothing moves.
  write(at, { b: "after" });
  const before = stages(at);
  assert.match((await run("abortMerge", at)).text, /'b' is not up to date/);
  assert.equal(stages(at), before);
  assert.equal(fs.readFileSync(path.join(at, "n"), "utf8"), "n");
});

test("cherry_pick_a_change", async () => {
  const dir = diverged({ a: lines(30), "d/x": "x", gone: "g" }, { a: lines(30, { 2: "mine" }), "d/x": "x", gone: "g", m: "m" }, { a: lines(30, { 20: "theirs" }), "d/x": "x", "d/n": "n" });
  await tick();
  const pick = text(dir, "rev-parse", "other").trim();
  const want = twin(dir);
  git(want, [...who, "cherry-pick", pick]);
  write(dir, { "d/n": "mine" });
  const main = text(dir, "rev-parse", "main");
  assert.match((await run("cherryPick", dir, { oid: pick })).text, /d\/n/);
  assert.equal(text(dir, "rev-parse", "main"), main);
  fs.rmSync(path.join(dir, "d/n"));
  const oid = await good("cherryPick", dir, { oid: pick });
  assert.equal(text(dir, "rev-parse", "HEAD").trim(), oid);
  assert.equal(text(dir, "rev-parse", "HEAD^{tree}"), text(want, "rev-parse", "HEAD^{tree}"));
  assert.equal(text(dir, "rev-parse", "HEAD^"), main);
  assert.equal(text(dir, "log", "-1", "--format=%an"), "T\n");
  assert.equal(text(dir, "status", "--porcelain"), "");
  // Off a branch.
  git(dir, ["checkout", "-q", "--detach", "base"]);
  const at = text(dir, "rev-parse", "main");
  const detached = await good("cherryPick", dir, { oid: pick });
  assert.equal(fs.readFileSync(path.join(dir, ".git/HEAD"), "utf8").trim(), detached);
  assert.equal(text(dir, "rev-parse", "main"), at);
  assert.equal(text(dir, "status", "--porcelain"), "");
  // A conflict, written out.
  git(dir, ["checkout", "-q", "main"]);
  write(dir, { a: lines(30, { 20: "another" }) });
  commitAll(dir);
  assert.match((await run("cherryPick", dir, { oid: pick, abortOnConflict: false })).text, /following files: a\./);
  assert.match(fs.readFileSync(path.join(dir, "a"), "utf8"), /<<<<<<< HEAD\nanother\n=======\ntheirs\n>>>>>>> /);
  await good("abortMerge", dir);
  assert.equal(text(dir, "status", "--porcelain"), "");
});

test("line_endings_that_git_rewrites_still_merge", async () => {
  const dir = diverged({ a: "a\n" }, { a: "a\n", m: "m\n" }, { a: "A\n" });
  git(dir, ["config", "core.autocrlf", "input"]);
  await good("merge", dir, { theirs: "other" });
  assert.equal(fs.readFileSync(path.join(dir, "a"), "utf8"), "A\n");
  assert.equal(text(dir, "status", "--porcelain"), "");
  assert.match((await run("merge", dir, { theirs: "other", abortOnConflict: false })).text, /core\.autocrlf/);
});

test("trees_that_git_would_not_write", async () => {
  const dir = diverged({ a: "a", b: "b" }, { a: "A", b: "b" }, { a: "a", b: "B" });
  const blob = text(dir, "rev-parse", "main:a").trim();
  const theirs = (...entries) => {
    const tree = git(dir, ["hash-object", "-t", "tree", "--literally", "-w", "--stdin"], Buffer.concat(entries.map(([mode, name, oid = blob]) => Buffer.concat([Buffer.from(`${mode} ${name}\0`), Buffer.from(oid, "hex")])))).toString().trim();
    git(dir, ["update-ref", "refs/heads/bad", git(dir, ["commit-tree", tree, "-p", "base", "-m", "bad"]).toString().trim()]);
  };
  const base = text(dir, "rev-parse", "base:a").trim();
  const before = [stages(dir), text(dir, "rev-parse", "main")];
  for (const [entries, want] of [
    [[["100644", ".."]], /unsafe name/], [[["100644", ".git"]], /unsafe name/], [[["100644", "x/y"]], /unsafe name/], [[["100644", "a"], ["100644", "a"]], /two files with one name/],
  ]) {
    theirs(...entries);
    assert.match((await run("merge", dir, { theirs: "bad" })).text, want);
    assert.deepEqual([stages(dir), text(dir, "rev-parse", "main")], before);
  }
  // Out of order only: a merge that went through it as it is would miss that `a` is there.
  theirs(["100644", "b"], ["100644", "a", base]);
  await good("merge", dir, { theirs: "bad" });
  assert.equal(text(dir, "show", "main:b"), "A");
  assert.equal(text(dir, "show", "main:a"), "A");
  assert.equal(text(dir, "status", "--porcelain"), "");
});

/** A file that cannot be merged as text, as each side has it. */
const binary = side => `\0${side}`;
const many = (side, count, name = i => `d/${1000 + i}`) => Object.fromEntries(Array.from({ length: count }, (_, i) => [name(i), binary(side)]));

test("a_refused_merge_says_how_to_get_the_conflicts_written", async () => {
  const dir = diverged({ d: binary("base") }, { d: binary("ours") }, { d: binary("theirs") });
  const theirs = text(dir, "rev-parse", "other").trim();
  const said = (await run("merge", dir, { theirs: "other" })).text;
  assert.match(said, /Nothing was changed\. .*this merge again with abortOnConflict: false/);
  assert.match(said, new RegExp(`Not merged as text: d\\. Their version of each is in ${theirs}`));
  // To put their file in place now would stage it, outside of any merge.
  assert.doesNotMatch(said, /checkout \{/);
  assert.match((await run("merge", dir, { theirs: "other", abortOnConflict: false })).text, /checkout \{[^}]*\}.*discards our changes/);
});

test("a_merge_of_a_branch_that_is_not_checked_out_says_to_check_it_out", async () => {
  const dir = diverged({ d: binary("base") }, { d: binary("ours") }, { d: binary("theirs") });
  git(dir, ["checkout", "-q", "base"]);
  const said = (await run("merge", dir, { ours: "main", theirs: "other", abortOnConflict: false })).text;
  assert.match(said, /check out main, then run .*abortOnConflict: false/);
  assert.doesNotMatch(said, /checkout \{/);
});

test("a_cherry_pick_says_where_their_version_is", async () => {
  const dir = diverged({ d: binary("base") }, { d: binary("ours") }, { d: binary("theirs") });
  const oid = text(dir, "rev-parse", "other").trim();
  assert.match((await run("cherryPick", dir, { oid })).text, /Nothing was changed\. .*this cherryPick again with abortOnConflict: false/);
  const written = (await run("cherryPick", dir, { oid, abortOnConflict: false })).text;
  assert.match(written, /discards our changes.*also holds their changes that this cherryPick did not pick/);
  const [, at] = written.match(/Their version of each is in ([0-9a-f]{40})/);
  await good("checkout", dir, { ref: at, filepaths: ["d"], force: true, noUpdateHead: true });
  assert.equal(fs.readFileSync(path.join(dir, "d"), "utf8"), binary("theirs"));
  assert.equal(text(dir, "symbolic-ref", "HEAD").trim(), "refs/heads/main");
});

test("a_written_merge_names_every_file_without_markers", async () => {
  // More of each than isomorphic-git's message lists: `a` has markers, `d/` cannot be merged, and `e/` we delete.
  const e = to => Object.fromEntries(Array.from({ length: 101 }, (_, i) => [`e/${1000 + i}`, to]));
  const dir = diverged({ ...many("base", 101), ...e("base"), a: "a\n" }, { ...many("ours", 101), a: "1\n" }, { ...many("theirs", 101), ...e("theirs"), a: "2\n" });
  const theirs = text(dir, "rev-parse", "other").trim();
  const written = (await run("merge", dir, { theirs: "other", abortOnConflict: false })).text;
  const named = written.slice(0, written.indexOf("Automatic merge failed"));
  for (const name of ["d/1000", "d/1100", "e/1000", "e/1100"]) assert.match(named, new RegExp(`[ :]${name}[,.]`), name);
  assert.doesNotMatch(named, /[ :]a[,.]/);
  assert.equal(fs.readFileSync(path.join(dir, "d/1100"), "utf8"), binary("ours"));
  // As the message says.
  await good("checkout", dir, { ref: theirs, filepaths: ["d/1000"], force: true, noUpdateHead: true });
  assert.equal(fs.readFileSync(path.join(dir, "d/1000"), "utf8"), binary("theirs"));
  assert.equal(text(dir, "symbolic-ref", "HEAD").trim(), "refs/heads/main");
});

test("a_merge_with_more_files_than_it_can_name_writes_nothing", async () => {
  // Names of 36 KB together, where one result holds 50 KB.
  const long = i => `${"n".repeat(196)}${1000 + i}`;
  const dir = diverged(many("base", 180, long), many("ours", 180, long), many("theirs", 180, long));
  const before = [stages(dir), text(dir, "rev-parse", "main")];
  const said = (await run("merge", dir, { theirs: "other", abortOnConflict: false })).text;
  assert.match(said, /Nothing was changed\..*180 files would hold only one side's version.*cannot all be named/);
  assert.deepEqual([stages(dir), text(dir, "rev-parse", "main")], before);
  assert.equal(text(dir, "status", "--porcelain"), "");
  // As the message says: with some of them theirs already, the rest can all be named.
  git(dir, ["checkout", "other", "--", ...Array.from({ length: 60 }, (_, i) => long(i))]);
  git(dir, [...who, "commit", "-qm", "theirs for some"]);
  assert.match((await run("merge", dir, { theirs: "other", abortOnConflict: false })).text, new RegExp(long(179)));
});
