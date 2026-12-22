// The repository the APK ships: the build commit as a one-commit git pack, written to `dist/repo/`
// (`pack-<hash>.pack`, `pack-<hash>.idx` and `commit`, the 40-hex id of the shipped commit).
// `core/pidroid-core/build.rs` embeds the directory in the base archive. The pack holds the commit object and every
// tree and blob of its tree, never its parents, so the phone's copy is a shallow repository.
//
// - Clean checkout: the commit is HEAD.
// - Tracked files differ from HEAD (staged or unstaged), or `runtime-js/src` has untracked files that `.gitignore`
//   does not exclude: the commit is "Uncommitted changes in this build", a child of HEAD holding HEAD's tree with the
//   working-tree content of the tracked paths and those untracked files (the base archive takes `runtime-js/src` from
//   disk, and the shipped repository matches the shipped JS). Other untracked files are left out. The pack holds both
//   commits.
// - No `.git` at the repository root (a source tarball): a root commit of the files under the root (`.gitignore`
//   applies).
//
// The commit id is reproducible; the pack's bytes, and so its name, may differ between git versions.
// The commits that this script makes are written to a temporary repository that reads the developer's objects as
// an alternate; the developer's repository is never written (objects, refs, index). They carry a fixed author and
// committer and HEAD's committer date, so the same tree gives the same commit.
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";

const MESSAGE = "Uncommitted changes in this build";
/** The JS source the base archive takes from disk, whether git tracks it or not. */
const SRC = "runtime-js/src";
const NO_GIT = "pack-repo: git is needed to build PiDroid's shipped repository";
const IDENTITY = {
  GIT_AUTHOR_NAME: "PiDroid build",
  GIT_AUTHOR_EMAIL: "build@pidroid.invalid",
  GIT_COMMITTER_NAME: "PiDroid build",
  GIT_COMMITTER_EMAIL: "build@pidroid.invalid",
};

/** Variables that would point a child git at the developer's repository, index or objects instead of ours. */
const INHERITED = ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_COMMON_DIR", "GIT_OBJECT_DIRECTORY", "GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_NAMESPACE", "GIT_PREFIX"];

/**
 * Runs git; returns `{status, stdout, stderr}` (stdout without its trailing newline). `env` overrides the child's.
 * A missing git binary throws NO_GIT; a non-zero exit is returned for the caller to judge.
 */
function run(args, { cwd, env = {}, input } = {}) {
  const inherited = { ...process.env };
  for (const k of INHERITED) delete inherited[k];
  const r = spawnSync("git", args, {
    cwd,
    input,
    encoding: "utf8",
    maxBuffer: 1 << 30,
    env: {
      ...inherited,
      // The developer's configuration, hooks and optional locks must not change the result or touch their repo.
      GIT_CONFIG_GLOBAL: "/dev/null",
      GIT_CONFIG_NOSYSTEM: "1",
      GIT_OPTIONAL_LOCKS: "0",
      // git's messages in English whatever the developer's locale (they are only shown, never matched).
      LC_ALL: "C",
      LANGUAGE: "",
      ...env,
    },
  });
  if (r.error) {
    if (r.error.code === "ENOENT") throw new Error(NO_GIT);
    throw r.error;
  }
  return { status: r.status, stdout: r.stdout.replace(/\n$/, ""), stderr: r.stderr };
}

/** Runs git and returns stdout; any non-zero exit throws. */
function git(args, opts) {
  const r = run(args, opts);
  if (r.status !== 0) {
    const command = args.find((a, i) => !a.startsWith("-") && args[i - 1] !== "-c");
    throw new Error(`pack-repo: git ${command} failed (${r.status}): ${r.stderr.trim()}`);
  }
  return r.stdout;
}

const same = (a, b) => fs.realpathSync(a) === fs.realpathSync(b);

/**
 * Packs the build commit of the repository at `repoRoot` into `outDir`.
 * Returns the shipped commit and whether it is a synthetic one (uncommitted changes, or no repository).
 */
export function packRepo(repoRoot, outDirArg) {
  const outDir = path.resolve(outDirArg);
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-pack-repo-"));
  try {
    const tmpGit = path.join(tmp, "repo.git");
    git(["init", "--bare", "-q", tmpGit]);
    const base = { ...IDENTITY, GIT_DIR: tmpGit };

    let head = null;
    let top = fs.realpathSync(repoRoot);
    let commonDir = null;
    let devIndex = null;
    // The developer's repository may belong to another user (a CI container); the global configuration that would
    // list it in `safe.directory` is not read, so the commands that open it trust it on the command line.
    const trusted = ["-c", `safe.directory=${top}`];
    // `repoRoot` is a repository only if it is the top of one: a source tarball unpacked inside another checkout is
    // not. Its `.git` (a directory, or a file in a worktree or submodule) says so.
    if (fs.existsSync(path.join(top, ".git"))) {
      const found = git([...trusted, "rev-parse", "--show-toplevel", "--git-common-dir", "--git-path", "index"], { cwd: top });
      const [toplevel, common, idx] = found.split("\n");
      if (same(toplevel, top)) {
        commonDir = path.resolve(top, common);
        devIndex = path.resolve(top, idx);
        const h = run([...trusted, "rev-parse", "--verify", "-q", "HEAD^{commit}"], { cwd: top });
        if (h.status === 0) head = h.stdout;
        else if (h.status !== 1) throw new Error(`pack-repo: git rev-parse HEAD failed: ${h.stderr.trim()}`);
      }
    }

    // Objects of the shipped commit are listed and packed from a repository that sees the developer's objects
    // read-only: the temporary one, with the developer's object directory as an alternate.
    const env = { ...base };
    if (head !== null) env.GIT_ALTERNATE_OBJECT_DIRECTORIES = path.join(commonDir, "objects");
    // A shallow clone (CI checks out one commit) lacks the parents of its oldest commits; its `shallow` file tells git
    // to treat them as roots. Alternates do not carry it, so the temporary repository gets a copy.
    if (head !== null && fs.existsSync(path.join(commonDir, "shallow"))) {
      fs.copyFileSync(path.join(commonDir, "shallow"), path.join(tmpGit, "shallow"));
    }

    let commit;
    let extra = [];
    let dirty = false;
    if (head === null) {
      // No history: the tracked-or-not files under the root, as `.gitignore` allows.
      const index = path.join(tmp, "index");
      const e = { ...env, GIT_WORK_TREE: top, GIT_INDEX_FILE: index, GIT_COMMITTER_DATE: "1000000000 +0000", GIT_AUTHOR_DATE: "1000000000 +0000" };
      git(["add", "-A"], { cwd: top, env: e });
      const tree = git(["write-tree"], { cwd: top, env: e });
      commit = git(["commit-tree", tree, "-m", MESSAGE], { cwd: top, env: e });
      dirty = true;
    } else {
      // The temporary repository sees the developer's objects and a copy of the developer's index (staged new files
      // are in it); the same environment decides "differs" and builds the commit, so they cannot disagree.
      const date = git([...trusted, "show", "-s", "--format=%cd", "--date=raw", head], { cwd: top });
      const index = path.join(tmp, "index");
      if (fs.existsSync(devIndex)) fs.copyFileSync(devIndex, index);
      const e = { ...env, GIT_WORK_TREE: top, GIT_INDEX_FILE: index, GIT_COMMITTER_DATE: date, GIT_AUTHOR_DATE: date };
      if (!fs.existsSync(index)) git(["read-tree", head], { cwd: top, env: e });
      const diff = run(["diff", "--quiet", "--ignore-submodules", head, "--"], { cwd: top, env: e });
      if (diff.status !== 0 && diff.status !== 1) throw new Error(`pack-repo: git diff failed: ${diff.stderr.trim()}`);
      const untracked = git(["ls-files", "--others", "--exclude-standard", "-z", "--", SRC], { cwd: top, env: e });
      if (diff.status === 0 && untracked === "") {
        commit = head;
      } else {
        // `add -u` takes the working tree's content of every tracked path (staged additions included); `add -A` on
        // `runtime-js/src` adds its untracked files too, as `.gitignore` allows.
        git(["add", "-u"], { cwd: top, env: e });
        if (fs.existsSync(path.join(top, SRC))) git(["add", "-A", "--", SRC], { cwd: top, env: e });
        const tree = git(["write-tree"], { cwd: top, env: e });
        commit = git(["commit-tree", tree, "-p", head, "-m", MESSAGE], { cwd: top, env: e });
        extra = [head];
        dirty = true;
      }
    }

    const objects = git(["rev-list", "--objects", "-n1", commit], { cwd: top, env });
    const list = objects === "" ? [] : objects.split("\n");
    for (const id of extra) list.push(id);

    fs.rmSync(outDir, { recursive: true, force: true });
    fs.mkdirSync(outDir, { recursive: true });
    git(["pack-objects", "-q", "--threads=1", path.join(outDir, "pack")], {
      cwd: top,
      env,
      input: list.join("\n") + "\n",
    });
    // The reverse index is derived data that git rebuilds on demand.
    for (const f of fs.readdirSync(outDir)) if (f.endsWith(".rev")) fs.rmSync(path.join(outDir, f));
    fs.writeFileSync(path.join(outDir, "commit"), commit);
    return { commit, dirty };
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const r = packRepo(process.argv[2] ?? "..", process.argv[3] ?? "dist/repo");
  console.log(`dist/repo: ${r.commit}${r.dirty ? " (uncommitted changes)" : ""}`);
}
