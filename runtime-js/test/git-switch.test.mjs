// The git tool's own `checkout`, `pull` and `fastForward` (src/builtins/git/switch.ts), checked with isomorphic-git's
// checkout and with real git.
import test, { after } from "node:test";
import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { env, fresh, good, m, run, stoppedText, tick, watched } from "./git-harness.mjs";
import { commitAll, git, repository, withShared } from "./packs.mjs";
import { startGitServer } from "./fixtures/git-server.mjs";

const text = (dir, ...args) => git(dir, args).toString();
const write = (dir, files) => {
  for (const [name, content] of Object.entries(files)) {
    fs.mkdirSync(path.dirname(path.join(dir, name)), { recursive: true });
    fs.writeFileSync(path.join(dir, name), content);
  }
};
const remove = (dir, name) => fs.rmSync(path.join(dir, name), { recursive: true, force: true });
function repo(files = {}) {
  const dir = repository(fresh());
  git(dir, ["config", "core.fileMode", "false"]);
  git(dir, ["config", "core.symlinks", "false"]);
  write(dir, files);
  if (Object.keys(files).length > 0) commitAll(dir);
  return dir;
}
const who = ["-c", "user.name=T", "-c", "user.email=t@e"];
/** Makes the branch `name` with just `files`, and goes back to where it was. */
function branch(dir, name, files) {
  const at = text(dir, "symbolic-ref", "--short", "HEAD").trim();
  git(dir, ["checkout", "-q", "-b", name]);
  git(dir, ["rm", "-rqf", "."]);
  write(dir, files);
  git(dir, ["add", "-Af"]);
  git(dir, [...who, "commit", "-qm", name, "--allow-empty"]);
  git(dir, ["checkout", "-q", at]);
}
const twin = dir => {
  const to = fresh();
  fs.cpSync(dir, to, { recursive: true, preserveTimestamps: true });
  return to;
};
/** The files of the work tree and their content, and the folders. */
function files(dir) {
  const found = {};
  for (const name of fs.readdirSync(dir, { recursive: true }).sort()) {
    if (name === ".git" || name.startsWith(".git/")) continue;
    const full = path.join(dir, name);
    found[name] = fs.statSync(full).isDirectory() ? null : fs.readFileSync(full, "utf8");
  }
  return found;
}
const state = dir => ({ files: files(dir), index: text(dir, "ls-files", "-s"), head: fs.readFileSync(path.join(dir, ".git/HEAD"), "utf8"), refs: text(dir, "for-each-ref") });
const leftovers = dir => fs.readdirSync(path.join(dir, ".git")).filter(f => /^tmp_|\.lock$/.test(f));
/** Runs isomorphic-git's own over Node's files. */
const theirs = async (op, dir, args) => {
  const error = console.error;
  console.error = () => {};
  try {
    await m.iso[op]({ fs, dir, ...args });
    return undefined;
  } catch (e) {
    return e;
  } finally {
    console.error = error;
  }
};

test("every_case_of_analyze_matches", async () => {
  const base = repo({ other: "o" });
  const contents = { a: "a", b: "b", c: "c" };
  branch(base, "none", { other: "o" });
  for (const x of ["a", "b"]) branch(base, x, { other: "o", file: contents[x] });
  let conflicts = 0;
  for (const to of ["none", "a", "b"]) {
    for (const index of ["none", "a", "b"]) {
      for (const work of ["none", "a", "b", "c", "folder"]) {
        const dir = twin(base);
        if (index !== "none") {
          write(dir, { file: contents[index] });
          git(dir, ["add", "file"]);
          remove(dir, "file");
        }
        if (work === "folder") write(dir, { "file/in": "mine" });
        else if (work !== "none") write(dir, { file: contents[work] });
        for (const force of [false, true]) {
          const what = JSON.stringify({ to, index, work, force });
          const mine = twin(dir);
          const other = twin(dir);
          const before = state(mine);
          // Where isomorphic-git would lose a staged change, real git says what is to happen.
          if (!force && index !== "none" && index !== to) {
            let refused = false;
            try {
              git(other, ["checkout", "-q", to]);
            } catch {
              refused = true;
            }
            const r = await run("checkout", mine, { ref: to });
            assert.equal(r.isError, refused, `${what}: ${r.text}`);
            if (refused) {
              conflicts++;
              assert.match(r.text, /: file\. Add and commit, or stash/);
              assert.deepEqual(state(mine), before, what);
            } else assert.deepEqual(state(mine), state(other), what);
            assert.deepEqual(leftovers(mine), []);
            continue;
          }
          const e = await theirs("checkout", other, { ref: to, force });
          const r = await run("checkout", mine, { ref: to, force });
          // isomorphic-git takes a folder for the file whose place it has, and does not replace it even with `force`.
          if (work === "folder" && (index !== "none" || force)) {
            assert.equal(files(mine)["file/in"], force && to !== "none" ? undefined : "mine", what);
            continue;
          }
          assert.equal(r.isError, e !== undefined, `${what}: ${r.text} / ${e}`);
          if (e === undefined) assert.deepEqual(state(mine), state(other), what);
          else {
            conflicts++;
            assert.equal(e.code, "CheckoutConflictError", what);
            assert.match(r.text, /: file\. Add and commit, or stash/);
            assert.deepEqual(state(mine), before, what);
          }
          assert.deepEqual(leftovers(mine), []);
        }
      }
    }
  }
  assert.ok(conflicts > 10);
});

test("a_checkout_leaves_what_real_git_leaves", async () => {
  const dir = repo({
    same: "same", changed: "one", gone: "g", "folder/gone": "g", "folder/deep/gone": "g", "dir/stays": "s", "dir/gone": "g", "a": "a", "a.b": "b", "run.sh": "#!", "é/ü": "u", "with untracked/tracked": "t",
  });
  git(dir, ["update-index", "--chmod=+x", "run.sh"]);
  git(dir, [...who, "commit", "-qm", "mode"]);
  branch(dir, "next", { same: "same", changed: "two", "new": "n", "new folder/deep/new": "n", "dir/stays": "s", "dir/new": "n", "a": "a", "a.b": "c", "run.sh": "#!", "é/ü": "v", "é/new": "n" });
  await tick();
  write(dir, { untracked: "u", "with untracked/untracked": "u" });
  for (const [from, to] of [["main", "next"], ["next", "main"], ["main", "next~0"]]) {
    const other = twin(dir);
    assert.equal(await good("checkout", dir, { ref: to === "next~0" ? text(dir, "rev-parse", "next").trim() : to }), null);
    git(other, ["checkout", "-q", to]);
    const [a, b] = [state(dir), state(other)];
    assert.deepEqual(a, b, `${from} to ${to}`);
    assert.deepEqual(await good("statusMatrix", dir), [["untracked", 0, 2, 0], ["with untracked/untracked", 0, 2, 0]]);
    git(dir, ["fsck", "--strict"]);
  }
  assert.deepEqual(leftovers(dir), []);
});

test("a_folder_becomes_a_file_and_back", async () => {
  const dir = repo({ "x/a": "a", "x/deep/b": "b", "x.y": "xy", "x-y": "xy", z: "z" });
  branch(dir, "file", { x: "file", "x.y": "xy", "z/in": "in" });
  await tick();
  const main = files(dir);
  await good("checkout", dir, { ref: "file" });
  assert.deepEqual(files(dir), { x: "file", "x.y": "xy", z: null, "z/in": "in" });
  assert.equal(text(dir, "status", "--porcelain"), "");
  await good("checkout", dir, { ref: "main" });
  assert.deepEqual(files(dir), main);
  assert.equal(text(dir, "status", "--porcelain"), "");
  // An empty folder below makes way too, and a file that git does not know of does not.
  fs.mkdirSync(path.join(dir, "x/empty/er"), { recursive: true });
  await good("checkout", dir, { ref: "file" });
  await good("checkout", dir, { ref: "main" });
  write(dir, { "x/deep/mine": "m" });
  const before = state(dir);
  assert.match((await run("checkout", dir, { ref: "file" })).text, /: x\. Add and commit, or stash/);
  assert.deepEqual(state(dir), before);
  await good("checkout", dir, { ref: "file", force: true });
  assert.equal(files(dir).x, "file");
  // The reverse: a file that git does not know of where a folder is to be.
  git(dir, ["rm", "-q", "--cached", "x"]);
  write(dir, { x: "mine" });
  assert.match((await run("checkout", dir, { ref: "main" })).text, /: x\. Add and commit, or stash/);
  assert.equal(files(dir).x, "mine");
});

test("force_replaces_it", async () => {
  const dir = repo({ a: "a", b: "b", c: "c" });
  branch(dir, "next", { a: "A", b: "b", d: "d" });
  await tick();
  write(dir, { a: "mine", b: "mine", c: "mine", d: "mine" });
  const r = await run("checkout", dir, { ref: "next" });
  assert.match(r.text, /a, c, d\. Add and commit, or stash/);
  await good("checkout", dir, { ref: "next", force: true });
  assert.deepEqual(files(dir), { a: "A", b: "b", d: "d" });
  assert.equal(text(dir, "status", "--porcelain"), "");
});

test("many_files_in_the_way_are_counted", async () => {
  const names = Array.from({ length: 150 }, (_, i) => `f${String(i).padStart(3, "0")}`);
  const dir = repo({ x: "x" });
  branch(dir, "next", Object.fromEntries(names.map(n => [n, "theirs"])));
  write(dir, Object.fromEntries(names.map(n => [n, "mine"])));
  const r = await run("checkout", dir, { ref: "next" });
  assert.match(r.text, /f098, f099 and 50 more\. Add and commit, or stash/);
});

test("files_can_be_put_back", async () => {
  const dir = repo({ a: "a", "d/b": "b", "d/c": "c" });
  branch(dir, "next", { a: "A", "d/b": "B", "d/e": "e" });
  await tick();
  write(dir, { a: "mine", "d/b": "mine" });
  remove(dir, "d/c");
  // From the index.
  await good("checkout", dir, { filepaths: ["d"], force: true });
  assert.deepEqual(files(dir), { a: "mine", d: null, "d/b": "b", "d/c": "c" });
  // From a commit: the others keep their entries.
  await good("checkout", dir, { ref: "next", filepaths: ["d"], noUpdateHead: true });
  assert.deepEqual(files(dir), { a: "mine", d: null, "d/b": "B", "d/c": "c", "d/e": "e" });
  assert.equal(text(dir, "status", "--porcelain"), " M a\nM  d/b\nA  d/e\n");
  assert.equal(text(dir, "symbolic-ref", "HEAD").trim(), "refs/heads/main");
  await good("checkout", dir, { filepaths: ["a"], force: true });
  assert.equal(files(dir).a, "a");
});

/** Paths to restore from a commit: `next` lacks `d/c`, which the last commit has, and neither has `d/new`. */
const OVERLAID = {
  a_folder_from_HEAD: ["HEAD", ["d"]],
  a_folder_from_another_commit: ["next", ["d"]],
  the_whole_tree_from_HEAD: ["HEAD", ["."]],
  the_whole_tree_from_another_commit: ["next", ["."]],
  files_and_a_folder_from_another_commit: ["next", ["d", "a"]],
};

for (const [name, [ref, filepaths]] of Object.entries(OVERLAID)) {
  for (const force of [false, true]) {
    // What real git keeps of files the commit lacks: a staged new one, and a file the last commit has.
    test(`a_restore_of_${name}_keeps_what_the_commit_lacks${force ? "_with_force" : ""}`, async () => {
      const dir = repo({ a: "a", "d/b": "b", "d/c": "c" });
      branch(dir, "next", { a: "A", "d/b": "B", "d/e": "e" });
      await tick();
      write(dir, { "d/new": "new", "d/b": "mine", "d/untracked": "u" });
      git(dir, ["add", "d/new", "d/b"]);
      const other = twin(dir);
      await good("checkout", dir, { ref, filepaths, force, noUpdateHead: true });
      git(other, ["checkout", ref, "--", ...filepaths]);
      assert.deepEqual(state(dir), state(other));
      assert.equal(files(dir)["d/new"], "new");
    });
  }
}

test("a_restore_of_a_file_the_commit_lacks_leaves_it", async () => {
  const dir = repo({ a: "a" });
  write(dir, { new: "new" });
  git(dir, ["add", "new"]);
  const before = state(dir);
  await good("checkout", dir, { ref: "HEAD", filepaths: ["new"], force: true, noUpdateHead: true });
  assert.deepEqual(state(dir), before);
});

/** A file where the commit has a folder, and the reverse: the one in the way goes, as in real git. */
const MAKING_WAY = {
  a_folder_with_a_staged_file: [{ d: "file" }, dir => write(dir, { "d/y": "y", "d/new": "n" }), true],
  a_staged_folder_that_is_gone_from_the_work_tree: [{ d: "file" }, dir => write(dir, { "d/y": "y", "d/new": "n" }), false],
  a_staged_file: [{ "d/in": "in", "d-x": "x" }, dir => write(dir, { d: "new" }), true],
};

for (const [name, [theirs, change, kept]] of Object.entries(MAKING_WAY)) {
  test(`a_restore_replaces_${name}_in_the_way`, async () => {
    const dir = repo({ a: "a" });
    branch(dir, "next", theirs);
    change(dir);
    git(dir, ["add", "-A"]);
    if (!kept) remove(dir, "d");
    const other = twin(dir);
    await good("checkout", dir, { ref: "next", filepaths: ["."], noUpdateHead: true });
    git(other, ["checkout", "next", "--", "."]);
    assert.deepEqual(state(dir), state(other));
  });
}

test("a_restore_keeps_a_staged_new_file_where_line_endings_are_rewritten", async () => {
  const dir = repo({ "d/b": "b\n" });
  git(dir, ["config", "core.autocrlf", "true"]);
  write(dir, { "d/new": "new\n" });
  git(dir, ["add", "d/new"]);
  write(dir, { "d/b": "mine\n" });
  await good("checkout", dir, { ref: "HEAD", filepaths: ["d"], force: true, noUpdateHead: true });
  assert.equal(files(dir)["d/new"], "new\n");
  // isomorphic-git writes the file as the commit has it.
  assert.equal(files(dir)["d/b"], "b\n");
  assert.equal(text(dir, "status", "--porcelain"), "A  d/new\n");
});

test("a_restore_from_the_index_has_its_new_files_where_line_endings_are_rewritten", async () => {
  const dir = repo({ "d/b": "b\n" });
  git(dir, ["config", "core.autocrlf", "true"]);
  write(dir, { "d/new": "new\n" });
  git(dir, ["add", "d/new"]);
  remove(dir, "d/new");
  await good("checkout", dir, { filepaths: ["d"], force: true });
  assert.equal(files(dir)["d/new"], "new\n");
});

for (const autocrlf of [false, true]) {
  const where = autocrlf ? "_where_line_endings_are_rewritten" : "";
  test(`a_checkout_with_filepaths_leaves_head_where_it_is${where}`, async () => {
    const dir = repo({ a: "a", b: "b" });
    branch(dir, "next", { a: "A", b: "B" });
    if (autocrlf) git(dir, ["config", "core.autocrlf", "true"]);
    await tick();
    const next = text(dir, "rev-parse", "next").trim();
    for (const args of [{ ref: "HEAD" }, { ref: "next" }, { ref: next }, { ref: "next", noUpdateHead: false }, { ref: "next", noCheckout: true }, {}]) {
      const other = twin(dir);
      await good("checkout", dir, { ...args, filepaths: ["a"], force: true });
      if (!args.noCheckout) git(other, ["checkout", ...(args.ref ? [args.ref] : []), "--", "a"]);
      assert.deepEqual(state(dir), state(other), JSON.stringify(args));
    }
  });
}

test("a_checkout_with_filepaths_from_a_remote_branch_makes_no_branch", async () => {
  const dir = repo({ a: "a" });
  branch(dir, "next", { a: "A" });
  git(dir, ["update-ref", "refs/remotes/origin/next", "next"]);
  git(dir, ["branch", "-qD", "next"]);
  const before = state(dir);
  await good("checkout", dir, { ref: "next", filepaths: ["a"] });
  assert.equal(files(dir).a, "A");
  assert.deepEqual([state(dir).head, state(dir).refs], [before.head, before.refs]);
});

test("dry_run_changes_nothing", async () => {
  const dir = repo({ a: "a" });
  branch(dir, "next", { a: "A" });
  const before = state(dir);
  await good("checkout", dir, { ref: "next", dryRun: true });
  assert.deepEqual(state(dir), before);
  write(dir, { a: "mine" });
  assert.match((await run("checkout", dir, { ref: "next", dryRun: true })).text, /: a\. Add and commit, or stash/);
});

test("a_40_mb_file_is_checked_out", async () => {
  const dir = repo({ a: "a", large: "small" });
  const bytes = randomBytes(40e6);
  branch(dir, "next", { a: "a", large: bytes });
  await good("checkout", dir, { ref: "next" });
  assert.ok(fs.readFileSync(path.join(dir, "large")).equals(bytes));
  assert.equal(text(dir, "status", "--porcelain"), "");
  await good("checkout", dir, { ref: "main" });
  assert.equal(files(dir).large, "small");
  assert.deepEqual(leftovers(dir), []);
});

test("a_submodule_becomes_a_folder_and_goes", async () => {
  const dir = repo({ a: "a" });
  git(dir, ["checkout", "-q", "-b", "module"]);
  git(dir, ["update-index", "--add", "--cacheinfo", `160000,${"1".repeat(40)},sub`]);
  git(dir, [...who, "commit", "-qm", "module"]);
  git(dir, ["checkout", "-qf", "main"]);
  branch(dir, "folder", { a: "a", "sub/x": "x" });
  remove(dir, "sub");
  await good("checkout", dir, { ref: "module" });
  assert.deepEqual(files(dir), { a: "a", sub: null });
  assert.equal(text(dir, "ls-files", "-s", "sub").slice(0, 48), `160000 ${"1".repeat(40)} `);
  // What is in it is another repository's.
  write(dir, { "sub/x": "theirs" });
  assert.match((await run("checkout", dir, { ref: "folder" })).text, /: sub\/x\. Add and commit, or stash/);
  remove(dir, "sub/x");
  await good("checkout", dir, { ref: "folder" });
  assert.deepEqual(files(dir), { a: "a", sub: null, "sub/x": "x" });
  await good("checkout", dir, { ref: "module" });
  write(dir, { "sub/x": "theirs" });
  await good("checkout", dir, { ref: "main" });
  assert.equal(files(dir)["sub/x"], "theirs");
});

/** An `env` that fails before the `n`th file is written or removed in `dir`. */
function failing(dir, n, fail, names = ["writeFile", "remove"]) {
  let left = n;
  return watched((_, p) => {
    if (p.startsWith(`${dir}/`) && !p.startsWith(`${dir}/.git/`) && left-- === 0) fail();
  }, names);
}
/** As the file system refuses a write that would take of PiDroid's reserve. */
const full = (message = "/workspace/r/.git/tmp_file_x: PiDroid keeps 128 MB free for its own data: your phone's storage is full") => {
  throw Object.assign(new Error(message), { code: "unknown" });
};
const FULL = "Your phone's storage is full. Free up some space, then run the same command again.";

test("what_a_full_disk_says_is_said_once_and_only_of_a_full_disk", async () => {
  const dir = repo({ a: "one" });
  branch(dir, "next", { a: "two" });
  await tick();
  // A shared file that may be damaged, as `env` and as `envFs` say it: where its content is stays in what is said.
  const cause = "/shared/t/a: it may be damaged, its new content is in /workspace/recovered/a. /shared/t/a: your phone's storage is full";
  for (const [code, message] of [["unknown", cause], ["ENOSPC", `Your phone's storage is full. ${cause}`]]) {
    const at = twin(dir);
    const r = await run("checkout", at, { ref: "next" }, { on: failing(at, 0, () => { throw Object.assign(new Error(message), { code }); }) });
    assert.equal(r.text, `Your phone's storage is full. ${cause}. Free up some space, then run the same command again.`);
  }
  // Text of a server's or a name's that only ends the same way stays as it is.
  const at = twin(dir);
  const theirs = "The server refused: your phone's storage is full";
  assert.equal((await run("checkout", at, { ref: "next" }, { on: failing(at, 0, () => { throw new Error(theirs); }) })).text, theirs);
});

test("stopped_or_full_then_run_again_finishes", async () => {
  const some = (prefix, n, content) => Object.fromEntries(Array.from({ length: n }, (_, i) => [`${prefix}${i}`, content]));
  const dir = repo({ ...some("changed", 60, "one"), ...some("gone/f", 60, "g"), "swap/in": "s" });
  branch(dir, "next", { ...some("changed", 60, "two"), ...some("new/f", 60, "n"), swap: "s" });
  await tick();
  const want = twin(dir);
  git(want, ["checkout", "-q", "next"]);
  for (const n of [0, 30, 60, 62, 100, 180]) {
    const at = twin(dir);
    const before = state(at);
    const r = await run("checkout", at, { ref: "next" }, { on: failing(at, n, full) });
    assert.equal(r.text, FULL);
    const { files: _, ...rest } = state(at);
    const { files: __, ...had } = before;
    assert.deepEqual(rest, had, "the index and HEAD are the old ones");
    assert.deepEqual(leftovers(at), []);
    await good("checkout", at, { ref: "next" });
    assert.deepEqual(state(at), state(want), String(n));
    assert.equal(text(at, "status", "--porcelain"), "");
    // Stop does the same.
    const stopped = twin(dir);
    const stop = new AbortController();
    await assert.rejects(run("checkout", stopped, { ref: "next" }, { on: failing(stopped, n, () => stop.abort(new Error("stopped"))), signal: stop.signal }), /stopped|aborted/);
    assert.deepEqual(leftovers(stopped), []);
    assert.equal(state(stopped).index, before.index);
    await good("checkout", stopped, { ref: "next" });
    assert.deepEqual(state(stopped), state(want), String(n));
  }
});

/** Stops a call at the first of its calls of `names` for which `when` holds of the path; gives the text of its result. */
async function stopAt(op, dir, args, names, when, { parent } = {}) {
  const stop = new AbortController();
  const on = watched((_, p) => {
    if (!when(p)) return;
    stop.abort(new Error("stopped"));
    throw new Error("stopped");
  }, names);
  return stoppedText(op, dir, args, { on, signal: stop.signal, parent });
}
const inTree = dir => p => p.startsWith(`${dir}/`) && !p.startsWith(`${dir}/.git/`);
/** `when` from the `n`th on. */
const nth = (n, when) => p => when(p) && --n <= 0;
const SOME = "Stopped. The branch has not moved, but some files were already changed. Run it again to finish, or check status.";
const NONE = "Stopped. The branch has not moved, and no files were changed.";
const MAYBE = "Stopped. The branch has not moved, but some files may already have been changed. Run it again to finish, or check status.";
const MOVED = "Stopped. The branch may have moved already, and files were changed. Check log and status before running it again.";

test("a_stopped_command_says_what_it_did", async () => {
  const some = content => Object.fromEntries(Array.from({ length: 60 }, (_, i) => [`f${i}`, content]));
  const base = repo({ ...some("one"), k: "k" });
  git(base, ["checkout", "-q", "-b", "next"]);
  write(base, some("two"));
  commitAll(base);
  git(base, ["checkout", "-q", "main"]);
  const next = text(base, "rev-parse", "next").trim();
  const ahead = twin(base);
  write(ahead, { k: "K" });
  commitAll(ahead);
  await tick();
  const commands = [["checkout", { ref: "next" }, base], ["merge", { theirs: "next" }, base], ["merge", { theirs: "next" }, ahead], ["cherryPick", { oid: next }, ahead]];
  for (const [op, args, from] of commands) {
    for (const parent of [undefined, "script"]) {
      const at = twin(from);
      const head = text(at, "rev-parse", "main");
      assert.equal(await stopAt(op, at, args, ["openBinaryReader", "readBinaryFile"], p => p.startsWith(`${at}/.git/`), { parent }), NONE, op);
      assert.equal(text(at, "status", "--porcelain"), "");
      assert.equal(await stopAt(op, at, args, ["writeFile"], nth(1, inTree(at)), { parent }), MAYBE, op);
      assert.equal(await stopAt(op, at, args, ["writeFile"], nth(40, inTree(at)), { parent }), SOME, op);
      assert.notEqual(text(at, "status", "--porcelain"), "");
      assert.equal(text(at, "rev-parse", "main"), head);
      const moves = p => p === `${at}/.git/HEAD` || p.startsWith(`${at}/.git/refs/heads/`);
      assert.equal(await stopAt(op, at, args, ["writeFile"], moves, { parent }), MOVED, op);
    }
  }
});

test("a_stop_while_conflicts_are_written_says_how_to_undo_it", async () => {
  const some = content => Object.fromEntries(Array.from({ length: 60 }, (_, i) => [`f${i}`, content]));
  const dir = repo({ ...some("one"), k: "k" });
  git(dir, ["checkout", "-q", "-b", "next"]);
  write(dir, { ...some("two"), k: "2" });
  commitAll(dir);
  git(dir, ["checkout", "-q", "main"]);
  write(dir, { k: "1" });
  commitAll(dir);
  await tick();
  const args = { theirs: "next", abortOnConflict: false };
  assert.equal(await stopAt("merge", dir, args, ["writeFile"], nth(40, inTree(dir))), `${SOME} To undo it instead, run it again and then abortMerge.`);
  assert.match((await run("merge", dir, args)).text, /conflict/i);
  assert.equal(await stopAt("abortMerge", dir, {}, ["writeFile"], nth(40, inTree(dir))), SOME);
  await good("abortMerge", dir);
  assert.equal(text(dir, "status", "--porcelain"), "");
});

test("a_file_edited_during_the_first_pass_stops_it", async () => {
  const dir = repo({ a: "a", b: "b", removed: "r" });
  branch(dir, "next", { a: "A", b: "B" });
  await tick();
  for (const name of ["a", "removed"]) {
    const at = twin(dir);
    const before = state(at);
    let edited = false;
    // An edit before the file is looked at again.
    const on = watched((what, p) => {
      if (!edited && what === "fileInfo" && p === path.join(at, name)) {
        edited = true;
        write(at, { [name]: "edited meanwhile" });
      }
    }, ["fileInfo"]);
    const r = await run("checkout", at, { ref: "next" }, { on });
    assert.match(r.text, new RegExp(`^${name} changed while`));
    assert.equal(files(at)[name], "edited meanwhile");
    assert.equal(state(at).head, before.head);
    assert.equal(state(at).index, before.index);
    assert.match((await run("checkout", at, { ref: "next" })).text, new RegExp(`: ${name}\\. Add and commit, or stash`));
  }
});

test("a_checkout_in_shared", async () => {
  const root = fresh();
  const on = withShared(env, root);
  const dir = path.join(root, "r");
  const made = repo({ a: "a", "gone/x": "x", swap: "s", "README": "r" });
  branch(made, "next", { a: "A", "new/x": "x", "swap/in": "s", "readme": "r2", large: randomBytes(3e6) });
  fs.cpSync(made, dir, { recursive: true, preserveTimestamps: true });
  await good("checkout", "/shared/r", { ref: "next" }, { on });
  assert.equal(text(dir, "status", "--porcelain"), "");
  assert.deepEqual(Object.keys(files(dir)).sort(), ["a", "large", "new", "new/x", "readme", "swap", "swap/in"]);
  // Two names that are one there: the second stays out, and an unknown one is in the way.
  branch(dir, "both", { a: "a", README: "1", readme: "2" });
  git(dir, ["checkout", "-qf", "next"]);
  const r = await run("checkout", "/shared/r", { ref: "both" }, { on });
  assert.deepEqual(r.value, { skipped: ["readme"] });
  remove(dir, "readme");
  git(dir, ["checkout", "-qf", "main"]);
  git(dir, ["rm", "-q", "--cached", "README"]);
  assert.match((await run("checkout", "/shared/r", { ref: "next" }, { on })).text, /: readme\. Add and commit, or stash/);
});

test("line_endings_that_git_rewrites_still_check_out", async () => {
  const dir = repo({ a: "a\n", b: "b\n" });
  branch(dir, "next", { a: "A\n", b: "b\n" });
  git(dir, ["config", "core.autocrlf", "true"]);
  write(dir, { b: "b\r\n" });
  await good("checkout", dir, { ref: "next" });
  assert.equal(files(dir).a, "A\n");
  assert.equal(files(dir).b, "b\r\n");
});

const server = await startGitServer({ repos: ["demo"], seed: dir => write(dir, { "package.json": "{}" }) });
const url = `${server.url}/demo.git`;
after(() => server.close());

/** A commit on the server's `main` that has `changes`; `null` removes a file. Gives its id. */
async function upstream(changes) {
  const dir = fresh();
  await good("clone", dir, { url });
  for (const [name, content] of Object.entries(changes)) {
    if (content === null) await good("remove", dir, { filepath: name }), remove(dir, name);
    else write(dir, { [name]: content });
  }
  await good("add", dir, { filepath: "." });
  const oid = await good("commit", dir, { message: "upstream" });
  await good("push", dir, { url, ref: "main" });
  return oid;
}

test("pull_moves_the_branch_last", async () => {
  const dir = fresh();
  await good("clone", dir, { url });
  const first = text(dir, "rev-parse", "HEAD").trim();
  const oid = await upstream({ "pulled/a": "a", "pulled/b": "b", "README.md": "pulled\n" });
  await tick();
  // A file in the way: nothing moves.
  write(dir, { "README.md": "mine\n" });
  for (const op of ["pull", "fastForward"]) {
    const before = state(dir);
    const r = await run(op, dir, { url, ref: "main" });
    assert.match(r.text, /README\.md\. If/, op);
    const after = state(dir);
    assert.deepEqual([after.files, after.index, after.head], [before.files, before.index, before.head], op);
    assert.equal(text(dir, "rev-parse", "main").trim(), first, op);
  }
  git(dir, ["checkout", "-q", "README.md"]);
  // A stop half way: the branch is where it was, and the same call finishes.
  for (const op of ["pull", "fastForward"]) {
    const at = twin(dir);
    const r = await run(op, at, { url, ref: "main" }, { on: failing(at, 1, full) });
    assert.equal(r.text, FULL);
    assert.equal(text(at, "rev-parse", "main").trim(), first);
    assert.equal(await good(op, at, { url, ref: "main" }), null);
    assert.equal(text(at, "rev-parse", "main").trim(), oid);
    assert.equal(text(at, "status", "--porcelain"), "");
  }
  // A change to a file that was not pulled stays, also a staged one.
  write(dir, { "package.json": "mine", staged: "s" });
  git(dir, ["add", "staged"]);
  await good("pull", dir, { url, ref: "main" });
  assert.equal(text(dir, "rev-parse", "main").trim(), oid);
  assert.equal(files(dir)["package.json"], "mine");
  assert.match(text(dir, "status", "--porcelain"), /^A  staged$/m);
});

test("pull_does_not_lose_a_staged_change", async () => {
  const dir = fresh();
  await good("clone", dir, { url });
  await upstream({ "README.md": "pulled again\n" });
  write(dir, { "README.md": "staged\n" });
  git(dir, ["add", "README.md"]);
  assert.match((await run("pull", dir, { url, ref: "main" })).text, /README\.md\. If/);
  assert.equal(files(dir)["README.md"], "staged\n");
});

test("pull_merges_what_went_two_ways", async () => {
  const dir = fresh();
  await good("clone", dir, { url });
  write(dir, { mine: "m" });
  await good("add", dir, { filepath: "mine" });
  await good("commit", dir, { message: "mine" });
  const oid = await upstream({ theirs: "t" });
  assert.match((await run("fastForward", dir, { url, ref: "main" })).text, /fast-forward/i);
  await good("pull", dir, { url, ref: "main" });
  assert.equal(text(dir, "rev-parse", "HEAD^2").trim(), oid);
  assert.equal(text(dir, "status", "--porcelain"), "");
  assert.equal(files(dir).mine + files(dir).theirs, "mt");
});

test("a_pull_that_cannot_merge_a_file_says_to_merge_what_it_fetched", async () => {
  const dir = fresh();
  await good("clone", dir, { url });
  write(dir, { both: "\0ours" });
  await good("add", dir, { filepath: "both" });
  await good("commit", dir, { message: "ours" });
  const oid = await upstream({ both: "\0theirs" });
  const said = (await run("pull", dir, { url, ref: "main" })).text;
  assert.ok(said.includes(`Nothing was changed. To write the conflicts out, run merge {theirs: "${oid}", abortOnConflict: false}`), said);
  assert.doesNotMatch(said, /checkout \{/);
  assert.match((await run("merge", dir, { theirs: oid, abortOnConflict: false })).text, /checkout \{/);
  assert.equal(fs.readFileSync(path.join(dir, "both"), "utf8"), "\0ours");
});

test("a_new_branch_from_a_remote_one", async () => {
  const from = fresh();
  await good("clone", from, { url });
  await good("branch", from, { ref: "topic", checkout: true });
  write(from, { topic: "t" });
  await good("add", from, { filepath: "topic" });
  await good("commit", from, { message: "topic" });
  await good("push", from, { url, ref: "topic" });
  const dir = fresh();
  await good("clone", dir, { url, singleBranch: false });
  write(dir, { topic: "mine" });
  assert.match((await run("checkout", dir, { ref: "topic" })).text, /: topic\. Add and commit, or stash/);
  assert.equal(text(dir, "branch", "--list", "topic"), "", "no branch was made");
  remove(dir, "topic");
  await good("checkout", dir, { ref: "topic" });
  assert.equal(text(dir, "rev-parse", "--abbrev-ref", "topic@{upstream}").trim(), "origin/topic");
  assert.equal(text(dir, "status", "--porcelain"), "");
  assert.match((await run("checkout", dir, { ref: "missing" })).text, /missing/);
});

/** A repository without an index and files, whose `main` has `a` and `z`, and `next` other content of `a`. */
function unchecked(files, next) {
  const from = repo(files);
  branch(from, "next", next);
  const dir = fresh();
  git(path.dirname(dir), ["clone", "-q", "--no-checkout", from, dir]);
  git(dir, ["branch", "next", "origin/next"]);
  fs.rmSync(path.join(dir, ".git/index"), { force: true });
  return dir;
}

test("an_edit_during_a_first_checkout_counts_as_one", async () => {
  // Of another size and of the same one, both later than the write.
  for (const mine of ["my edit, longer", "ONE"]) {
    const dir = unchecked({ a: "one", z: "z" }, { a: "two", z: "z" });
    let edited = false;
    const on = watched(async (_, p) => {
      if (edited || p !== dir || !fs.existsSync(path.join(dir, "a"))) return;
      edited = true;
      await tick();
      write(dir, { a: mine });
    }, ["listDir"]);
    await good("checkout", dir, { ref: "main" }, { on });
    assert.ok(edited);
    assert.deepEqual(await good("statusMatrix", dir), [["a", 1, 2, 1]]);
    assert.equal(text(dir, "--no-optional-locks", "status", "--porcelain"), " M a\n");
    assert.match((await run("checkout", dir, { ref: "next" })).text, /overwritten by checkout: a\b/);
    assert.equal(files(dir).a, mine);
    // The file nobody touched need not be read again.
    const read = [];
    await good("statusMatrix", dir, {}, { on: watched((_, p) => read.push(p), ["readBinaryFile", "openBinaryReader"]) });
    assert.ok(!read.includes(path.join(dir, "z")), read.join());
  }
});

test("a_large_file_of_a_first_checkout_gets_its_name_when_it_is_whole", async () => {
  const big = randomBytes(3e6);
  const dir = unchecked({ "in/big": big }, { a: "a" });
  // The app is killed before the file has its name, and an hour later the same command is run again.
  const killed = fresh();
  const on = watched((_, to) => {
    if (to !== path.join(dir, "in/big")) return;
    assert.ok(!fs.existsSync(to));
    fs.cpSync(dir, killed, { recursive: true });
  }, ["renameFile"]);
  await good("checkout", dir, { ref: "main" }, { on });
  assert.ok(fs.readFileSync(path.join(dir, "in/big")).equals(big));
  assert.deepEqual(leftovers(dir), []);
  const [left] = leftovers(killed);
  assert.match(left, /^tmp_file_/);
  const old = new Date(Date.now() - 2 * 3_600_000);
  fs.utimesSync(path.join(killed, ".git", left), old, old);
  await good("checkout", killed, { ref: "main" });
  assert.equal(text(killed, "status", "--porcelain"), "");
  assert.deepEqual(leftovers(killed), []);
});

test("a_small_file_cut_short_by_a_kill_is_replaced_with_force", async () => {
  const dir = repo({ a: "one", b: "one" });
  branch(dir, "next", { a: "two", b: "two", n: "two" });
  await tick();
  for (const name of ["b", "n"]) {
    const at = twin(dir);
    write(at, { a: "two", [name]: "" });
    const r = await run("checkout", at, { ref: "next" });
    assert.ok(r.text.endsWith(`: ${name}. ${ADVICE}`), r.text);
    await good("checkout", at, { ref: "next", force: true });
    assert.equal(text(at, "status", "--porcelain"), "");
  }
});

test("a_stop_leaves_each_file_of_a_switch_whole", async () => {
  const content = x => Object.fromEntries(Array.from({ length: 60 }, (_, i) => [`f${i}`, x.repeat(100)]));
  const base = repo(content("a"));
  branch(base, "next", content("b"));
  await tick();
  // The stop comes as a file in the middle, or the last one, is written.
  for (const n of [40, 60]) {
    const at = twin(base);
    const head = text(at, "symbolic-ref", "HEAD");
    const stop = new AbortController();
    let writes = 0;
    const on = Object.create(env);
    on.writeFile = async (p, data, context) => {
      if (inTree(at)(p) && ++writes === n) stop.abort(new Error("stopped"));
      // A write that a stop reaches can be left part done, as Node's own can.
      if (context.abortSignal?.aborted) fs.writeFileSync(p, "");
      return env.writeFile(p, data, context);
    };
    await stoppedText("checkout", at, { ref: "next" }, { on, signal: stop.signal });
    assert.equal(writes, n, "no file is begun after the stop");
    assert.equal(text(at, "symbolic-ref", "HEAD"), head);
    for (const [name, found] of Object.entries(files(at))) assert.match(found, /^(a{100}|b{100})$/, name);
    await good("checkout", at, { ref: "next" });
    assert.equal(text(at, "status", "--porcelain"), "");
  }
});

test("a_stopped_pull_says_what_it_did", async () => {
  const dir = fresh();
  await good("clone", dir, { url });
  const first = text(dir, "rev-parse", "main");
  const oid = await upstream(Object.fromEntries(Array.from({ length: 60 }, (_, i) => [`stopped/f${i}`, "s"])));
  await tick();
  const args = { url, ref: "main" };
  for (const op of ["pull", "fastForward"]) {
    const at = twin(dir);
    assert.equal(await stopAt(op, at, args, ["writeFile", "appendFile", "renameFile"], p => p.startsWith(`${at}/.git/`)), NONE);
    assert.equal(await stopAt(op, at, args, ["writeFile"], nth(40, inTree(at))), SOME);
    assert.equal(text(at, "rev-parse", "main"), first);
    await good(op, at, args);
    assert.equal(text(at, "rev-parse", "main").trim(), oid);
    assert.equal(text(at, "status", "--porcelain"), "");
  }
});

/** `main` checked out with `a` and `same`, and `next` with other content of `a`. */
function twoBranches() {
  const dir = repo({ a: "one", same: "same" });
  branch(dir, "next", { a: "two", same: "same" });
  return dir;
}

/** Changes that are staged and not committed, to files the two branches differ in or not, with the file to be named. */
const STAGED = {
  a_change: ["a", dir => write(dir, { a: "mine" })],
  a_change_undone_in_the_work_tree: ["a", dir => {
    write(dir, { a: "mine" });
    git(dir, ["add", "a"]);
    write(dir, { a: "one" });
  }],
  a_removal: ["a", dir => git(dir, ["rm", "-q", "a"])],
};

for (const [name, [file, change]] of Object.entries(STAGED)) {
  test(`checkout_keeps_a_staged_${name}_and_force_replaces_it`, async () => {
    const dir = twoBranches();
    change(dir);
    if (name === "a_change") git(dir, ["add", "a"]);
    const before = state(dir);
    for (const args of [{ ref: "next" }, { ref: "next", dryRun: true }]) {
      const r = await run("checkout", dir, args);
      assert.equal(r.isError, true, r.text);
      assert.match(r.text, new RegExp(`: ${file}\\. Add and commit, or stash`));
      assert.deepEqual(state(dir), before);
    }
    await good("checkout", dir, { ref: "next", force: true });
    assert.equal(files(dir).a, "two");
    assert.equal(text(dir, "status", "--porcelain"), "");
  });
}

test("checkout_keeps_what_is_staged_where_the_branches_do_not_differ", async () => {
  const dir = twoBranches();
  write(dir, { same: "mine", "new": "staged and never committed" });
  git(dir, ["add", "same", "new"]);
  const kept = () => {
    assert.equal(files(dir).same, "mine");
    assert.equal(files(dir).new, "staged and never committed");
    assert.equal(text(dir, "status", "--porcelain"), "A  new\nM  same\n");
  };
  for (const args of [{}, { ref: "main" }, { ref: "next" }, { ref: "main" }]) {
    await good("checkout", dir, args);
    kept();
  }
  assert.equal(files(dir).a, "one");
});

test("checkout_refuses_to_leave_a_conflict_that_is_not_resolved", async () => {
  const dir = twoBranches();
  git(dir, ["checkout", "-q", "-b", "topic"]);
  write(dir, { a: "topic" });
  commitAll(dir);
  git(dir, ["checkout", "-q", "main"]);
  write(dir, { a: "main" });
  commitAll(dir);
  git(dir, ["branch", "like-main"]);
  assert.throws(() => git(dir, [...who, "merge", "-q", "topic"]));
  const before = state(dir);
  const r = await run("checkout", dir, { ref: "like-main" });
  assert.equal(r.isError, true, r.text);
  assert.match(r.text, /: a\. Add and commit, or stash/);
  assert.deepEqual(state(dir), before);
});

/** Ways a staged change to `a` can be there, which a restore of `a` from a commit replaces, as real git does. */
const RESTORED = {
  a_staged_edit: dir => {
    write(dir, { a: "mine" });
    git(dir, ["add", "a"]);
  },
  a_staged_removal: dir => git(dir, ["rm", "-q", "a"]),
};

for (const [name, change] of Object.entries(RESTORED)) {
  for (const [ref, content] of [["HEAD", "one"], ["next", "two"]]) {
    test(`checkout_of_a_file_from_${ref}_replaces_${name}`, async () => {
      const dir = twoBranches();
      change(dir);
      await good("checkout", dir, { ref, filepaths: ["a"], noUpdateHead: true });
      assert.equal(files(dir).a, content);
      assert.equal(text(dir, "show", ":a"), content);
    });
  }
}

const ADVICE = "Add and commit, or stash, your changes first. force: true discards all uncommitted changes to tracked and added files, not only to those named here.";
const ADVICE_OF_FILES = "Add and commit, or stash, your changes first. force: true restores everything in filepaths, not only the files named here, and discards the changes it writes over.";

/** The ways out that a refused checkout names, by the tool's own commands. */
const AFTER_A_REFUSAL = {
  commit: async dir => {
    await good("commit", dir, { message: "mine" });
    // What the work tree still has on top of what was staged is a change too.
    if (text(dir, "status", "--porcelain") !== "") {
      await good("add", dir, { filepath: "a" });
      await good("commit", dir, { message: "the rest" });
    }
    await good("checkout", dir, { ref: "next" });
  },
  stash: async dir => {
    await good("stash", dir, { op: "push" });
    await good("checkout", dir, { ref: "next" });
  },
  force: async dir => {
    await good("checkout", dir, { ref: "next", force: true });
  },
};

for (const [way, take] of Object.entries(AFTER_A_REFUSAL)) {
  for (const [name, [file, change]] of Object.entries(STAGED)) {
    test(`after_${way}_a_checkout_refused_over_a_staged_${name}_runs`, async () => {
      const dir = twoBranches();
      git(dir, ["config", "user.name", "T"]);
      git(dir, ["config", "user.email", "t@e"]);
      change(dir);
      if (name === "a_change") git(dir, ["add", "a"]);
      const r = await run("checkout", dir, { ref: "next" });
      assert.ok(r.text.endsWith(`: ${file}. ${ADVICE}`), r.text);
      await take(dir);
      assert.equal(text(dir, "rev-parse", "--abbrev-ref", "HEAD"), "next\n");
      assert.equal(files(dir).a, "two");
    });
  }
}

test("a_commit_clears_an_untracked_file_where_a_folder_goes", async () => {
  const dir = repo({ a: "one" });
  branch(dir, "next", { a: "one", "d/x": "two" });
  write(dir, { d: "mine" });
  const r = await run("checkout", dir, { ref: "next" });
  assert.ok(r.text.endsWith(`: d. ${ADVICE}`), r.text);
  await good("add", dir, { filepath: "d" });
  await good("commit", dir, { message: "mine" });
  await good("checkout", dir, { ref: "next" });
  assert.equal(files(dir)["d/x"], "two");
});

test("force_discards_more_than_a_refused_checkout_names", async () => {
  const dir = repo({ a: "one", same: "same" });
  branch(dir, "next", { a: "two", same: "same" });
  write(dir, { a: "mine", same: "mine", added: "mine", untracked: "mine" });
  git(dir, ["add", "added"]);
  const r = await run("checkout", dir, { ref: "next" });
  assert.ok(r.text.endsWith(`: a. ${ADVICE}`), r.text);
  await good("checkout", dir, { ref: "next", force: true });
  assert.deepEqual(files(dir), { a: "two", same: "same", untracked: "mine" });
});

test("force_restores_all_of_filepaths_and_nothing_else", async () => {
  const dir = repo({ "d/a": "one", "d/b": "one", other: "one" });
  branch(dir, "next", { "d/a": "two", "d/b": "two", other: "two" });
  write(dir, { "d/a": "mine", "d/b": "mine", other: "mine" });
  const args = { ref: "next", filepaths: ["d"], noUpdateHead: true };
  const r = await run("checkout", dir, args);
  assert.ok(r.text.endsWith(`: d/a, d/b. ${ADVICE_OF_FILES}`), r.text);
  await good("checkout", dir, { ...args, force: true });
  assert.deepEqual(files(dir), { d: null, "d/a": "two", "d/b": "two", other: "mine" });
});
