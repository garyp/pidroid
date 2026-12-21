import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import { packRepo } from "../scripts/pack-repo.mjs";

const ENV = {
  ...process.env,
  GIT_CONFIG_GLOBAL: "/dev/null",
  GIT_CONFIG_NOSYSTEM: "1",
  GIT_AUTHOR_NAME: "dev",
  GIT_AUTHOR_EMAIL: "dev@example.com",
  GIT_COMMITTER_NAME: "dev",
  GIT_COMMITTER_EMAIL: "dev@example.com",
};
const git = (cwd, ...args) => execFileSync("git", args, { cwd, env: ENV, encoding: "utf8" }).trim();
const tmp = () => fs.mkdtempSync(path.join(os.tmpdir(), "pack-repo-test-"));

/** A repository with two commits. */
function fixture() {
  const dir = tmp();
  git(dir, "init", "-q", "-b", "main");
  fs.mkdirSync(path.join(dir, "runtime-js"));
  fs.writeFileSync(path.join(dir, "a.txt"), "one\n");
  git(dir, "add", "-A");
  git(dir, "commit", "-q", "-m", "first");
  fs.writeFileSync(path.join(dir, "runtime-js/b.txt"), "two\n");
  git(dir, "add", "-A");
  git(dir, "commit", "-q", "-m", "second");
  return dir;
}

const snapshot = (dir) => ({
  objects: git(dir, "count-objects", "-v"),
  all: git(dir, "cat-file", "--batch-all-objects", "--batch-check"),
  refs: git(dir, "for-each-ref"),
  head: git(dir, "rev-parse", "HEAD"),
  index: fs.readFileSync(path.join(dir, ".git/index")).toString("hex"),
  status: git(dir, "status", "--porcelain"),
});

/** Unpacks `out` into an empty repository whose HEAD is the shipped commit, shallow at `shallow` (default the commit). */
function unpack(out, shallow) {
  const commit = fs.readFileSync(path.join(out, "commit"), "utf8");
  const dest = tmp();
  git(dest, "init", "-q", "-b", "main");
  const packs = path.join(dest, ".git/objects/pack");
  for (const f of fs.readdirSync(out)) if (f.startsWith("pack-")) fs.copyFileSync(path.join(out, f), path.join(packs, f));
  fs.writeFileSync(path.join(dest, ".git/shallow"), (shallow ?? commit) + "\n");
  git(dest, "update-ref", "refs/heads/main", commit);
  return { dest, commit };
}

test("packs_head_of_a_clean_repo", () => {
  const repo = fixture();
  const out = path.join(tmp(), "repo");
  const { commit, dirty } = packRepo(repo, out);
  assert.equal(dirty, false);
  assert.equal(commit, git(repo, "rev-parse", "HEAD"));
  assert.match(commit, /^[0-9a-f]{40}$/);
  assert.equal(fs.readFileSync(path.join(out, "commit"), "utf8").trim(), commit);
  const pack = fs.readdirSync(out).find((f) => f.endsWith(".pack"));
  assert.ok(fs.existsSync(path.join(out, pack.replace(/\.pack$/, ".idx"))));
  git(out, "index-pack", "--verify", pack);
  const kinds = execFileSync("git", ["verify-pack", "-v", path.join(out, pack)], { env: ENV, encoding: "utf8" })
    .split("\n")
    .map((l) => l.split(" ")[1])
    .filter((k) => ["commit", "tree", "blob"].includes(k));
  assert.equal(kinds.filter((k) => k === "commit").length, 1);
  const { dest } = unpack(out);
  assert.equal(git(dest, "log", "--format=%H").split("\n").length, 1);
  assert.equal(git(dest, "show", "HEAD:runtime-js/b.txt"), "two");
  assert.equal(git(dest, "fsck", "--no-dangling"), "");
});

test("packs_dirty_tree_as_a_commit_on_head", () => {
  const repo = fixture();
  const head = git(repo, "rev-parse", "HEAD");
  fs.writeFileSync(path.join(repo, "runtime-js/b.txt"), "edited\n");
  fs.writeFileSync(path.join(repo, "a.txt"), "staged\n");
  git(repo, "add", "a.txt");
  fs.writeFileSync(path.join(repo, "untracked.txt"), "x\n");
  const before = snapshot(repo);
  const out = path.join(tmp(), "repo");
  const { commit, dirty } = packRepo(repo, out);
  assert.equal(dirty, true);
  assert.notEqual(commit, head);
  assert.deepEqual(snapshot(repo), before);
  const { dest } = unpack(out, head);
  assert.equal(git(dest, "log", "-1", "--format=%s", commit), "Uncommitted changes in this build");
  assert.equal(git(dest, "log", "-1", "--format=%P", commit), head);
  assert.equal(git(dest, "log", "-1", "--format=%an <%ae>", commit), "PiDroid build <build@pidroid.invalid>");
  assert.equal(git(dest, "show", `${commit}:runtime-js/b.txt`), "edited");
  assert.equal(git(dest, "show", `${commit}:a.txt`), "staged");
  assert.throws(() => git(dest, "cat-file", "-e", `${commit}:untracked.txt`));
  // Reproducible: the same tree gives the same commit.
  assert.equal(packRepo(repo, path.join(tmp(), "again")).commit, commit);
});

test("never_writes_into_the_developer_repo", () => {
  const repo = fixture();
  fs.writeFileSync(path.join(repo, "a.txt"), "changed\n");
  const before = snapshot(repo);
  packRepo(repo, path.join(tmp(), "repo"));
  const after = snapshot(repo);
  assert.deepEqual(after, before);
  assert.equal(git(repo, "rev-list", "--all", "--count"), "2");
});

test("packs_a_tree_without_git_as_a_root_commit", () => {
  const dir = tmp();
  fs.writeFileSync(path.join(dir, "a.txt"), "one\n");
  fs.writeFileSync(path.join(dir, ".gitignore"), "skip.txt\n");
  fs.writeFileSync(path.join(dir, "skip.txt"), "no\n");
  const out = path.join(tmp(), "repo");
  const { commit, dirty } = packRepo(dir, out);
  assert.equal(dirty, true);
  const { dest } = unpack(out);
  assert.equal(git(dest, "log", "-1", "--format=%s %P", commit), "Uncommitted changes in this build");
  assert.equal(git(dest, "show", `${commit}:a.txt`), "one");
  assert.throws(() => git(dest, "cat-file", "-e", `${commit}:skip.txt`));
});

test("replaces_older_output", () => {
  const repo = fixture();
  const out = path.join(tmp(), "repo");
  fs.mkdirSync(out);
  fs.writeFileSync(path.join(out, "pack-old.pack"), "x");
  packRepo(repo, out);
  assert.ok(!fs.existsSync(path.join(out, "pack-old.pack")));
});

test("a_staged_new_file_is_in_the_dirty_commit", () => {
  const repo = fixture();
  fs.writeFileSync(path.join(repo, "new.txt"), "added\n");
  git(repo, "add", "new.txt");
  const before = snapshot(repo);
  const out = path.join(tmp(), "repo");
  const { commit, dirty } = packRepo(repo, out);
  assert.equal(dirty, true);
  assert.deepEqual(snapshot(repo), before);
  const { dest } = unpack(out, git(repo, "rev-parse", "HEAD"));
  assert.equal(git(dest, "show", `${commit}:new.txt`), "added");
});

test("a_tree_inside_another_checkout_is_not_that_checkout", () => {
  const outer = fixture();
  const inner = path.join(outer, "extracted");
  fs.mkdirSync(inner);
  fs.writeFileSync(path.join(inner, "c.txt"), "tarball\n");
  const { commit, dirty } = packRepo(inner, path.join(tmp(), "repo"));
  assert.equal(dirty, true);
  assert.notEqual(commit, git(outer, "rev-parse", "HEAD"));
});

test("inherited_git_variables_are_ignored", () => {
  const repo = fixture();
  const other = fixture();
  process.env.GIT_DIR = path.join(other, ".git");
  try {
    assert.equal(packRepo(repo, path.join(tmp(), "repo")).commit, git(repo, "rev-parse", "HEAD"));
  } finally {
    delete process.env.GIT_DIR;
  }
});

// The base archive takes `runtime-js/src` from disk, so an untracked file there is in the shipped commit too (one that
// `.gitignore` excludes is in neither); untracked files elsewhere are not.
test("untracked_files_under_runtime_js_src_are_in_the_dirty_commit", () => {
  const repo = fixture();
  fs.mkdirSync(path.join(repo, "runtime-js/src/sub"), { recursive: true });
  fs.writeFileSync(path.join(repo, "runtime-js/src/sub/new.ts"), "export const n = 1;\n");
  fs.writeFileSync(path.join(repo, "runtime-js/src/scratch.log"), "x\n");
  fs.writeFileSync(path.join(repo, ".gitignore"), "*.log\n");
  git(repo, "add", ".gitignore");
  git(repo, "commit", "-q", "-m", "ignore logs");
  fs.writeFileSync(path.join(repo, "elsewhere.txt"), "x\n");
  const head = git(repo, "rev-parse", "HEAD");
  const before = snapshot(repo);
  const out = path.join(tmp(), "repo");
  const { commit, dirty } = packRepo(repo, out);
  assert.equal(dirty, true);
  assert.deepEqual(snapshot(repo), before);
  const { dest } = unpack(out, head);
  assert.equal(git(dest, "log", "-1", "--format=%P", commit), head);
  assert.equal(git(dest, "show", `${commit}:runtime-js/src/sub/new.ts`), "export const n = 1;");
  assert.throws(() => git(dest, "cat-file", "-e", `${commit}:runtime-js/src/scratch.log`));
  assert.throws(() => git(dest, "cat-file", "-e", `${commit}:elsewhere.txt`));
  assert.equal(packRepo(repo, path.join(tmp(), "again")).commit, commit);
});

test("packs_head_of_a_shallow_clone", () => {
  const repo = fixture();
  const clone = path.join(tmp(), "clone");
  execFileSync("git", ["clone", "-q", "--depth", "1", `file://${repo}`, clone], { env: ENV });
  const out = path.join(tmp(), "repo");
  const { commit, dirty } = packRepo(clone, out);
  assert.equal(dirty, false);
  assert.equal(commit, git(clone, "rev-parse", "HEAD"));
  const { dest } = unpack(out);
  assert.equal(git(dest, "show", "HEAD:runtime-js/b.txt"), "two");
  fs.writeFileSync(path.join(clone, "a.txt"), "changed\n");
  const dirtyPack = packRepo(clone, out);
  assert.equal(dirtyPack.dirty, true);
  assert.equal(git(unpack(out, git(clone, "rev-parse", "HEAD")).dest, "show", "HEAD:a.txt"), "changed");
});
