// The repository the APK ships: the build commit as a one-commit git pack, written to `dist/repo/`
// (`pack-<hash>.pack`, `pack-<hash>.idx` and `commit`, the 40-hex id of the shipped commit).
// `core/pidroid-core/build.rs` embeds the directory in the base archive. The pack holds the commit object and every
// tree and blob of its tree, never its parents, so the phone's copy is a shallow repository.
//
// - Clean checkout: the commit is HEAD.
// - Tracked files differ from HEAD (staged or unstaged): the commit is "Uncommitted changes in this build", a child
//   of HEAD holding HEAD's tree with the working-tree content of the tracked paths. Untracked files are left out.
//   The pack holds both commits.
// - No `.git` (a source tarball): a root commit of the files under the repository root (`.gitignore` applies).
//
// The commits that this script makes are written to a temporary repository that reads the developer's objects as
// an alternate; the developer's repository is never written (objects, refs, index). They carry a fixed author and
// committer and HEAD's committer date, so the same tree gives the same commit.
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const MESSAGE = "Uncommitted changes in this build";
const NO_GIT = "pack-repo: git is needed to build PiDroid's shipped repository";
const IDENTITY = {
  GIT_AUTHOR_NAME: "PiDroid build",
  GIT_AUTHOR_EMAIL: "build@pidroid.invalid",
  GIT_COMMITTER_NAME: "PiDroid build",
  GIT_COMMITTER_EMAIL: "build@pidroid.invalid",
};

/** Runs git; returns stdout (utf8, trailing newline removed). `env` overrides the child's. */
function git(args, { cwd, env = {}, input } = {}) {
  try {
    return execFileSync("git", args, {
      cwd,
      input,
      encoding: "utf8",
      maxBuffer: 1 << 30,
      stdio: ["pipe", "pipe", "pipe"],
      env: {
        ...process.env,
        // The developer's configuration, hooks and optional locks must not change the result or touch their repo.
        GIT_CONFIG_GLOBAL: "/dev/null",
        GIT_CONFIG_NOSYSTEM: "1",
        GIT_OPTIONAL_LOCKS: "0",
        ...env,
      },
    }).replace(/\n$/, "");
  } catch (e) {
    if (e.code === "ENOENT") throw new Error(NO_GIT);
    throw e;
  }
}

/** Like `git`, but null when git exits non-zero. */
function tryGit(args, opts) {
  try {
    return git(args, opts);
  } catch (e) {
    if (e.message === NO_GIT) throw e;
    return null;
  }
}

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
    let top = path.resolve(repoRoot);
    let commonDir = null;
    const found = tryGit(["rev-parse", "--show-toplevel", "--git-common-dir"], { cwd: top });
    if (found !== null) {
      const [toplevel, common] = found.split("\n");
      top = toplevel;
      commonDir = path.resolve(top, common);
      head = tryGit(["rev-parse", "--verify", "-q", "HEAD^{commit}"], { cwd: top });
    }

    // Objects of the shipped commit are listed and packed from a repository that sees the developer's objects
    // read-only: the temporary one, with the developer's object directory as an alternate.
    const env = { ...base };
    if (commonDir) env.GIT_ALTERNATE_OBJECT_DIRECTORIES = path.join(commonDir, "objects");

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
    } else if (tryGit(["diff", "--quiet", "--ignore-submodules", "HEAD", "--"], { cwd: top }) !== null) {
      commit = head;
    } else {
      // The temporary repository's index starts as HEAD's tree; `add -u` takes the working tree's content of the
      // tracked paths.
      const date = git(["show", "-s", "--format=%cd", "--date=raw", head], { cwd: top });
      const index = path.join(tmp, "index");
      const e = { ...env, GIT_WORK_TREE: top, GIT_INDEX_FILE: index, GIT_COMMITTER_DATE: date, GIT_AUTHOR_DATE: date };
      git(["read-tree", head], { cwd: top, env: e });
      git(["add", "-u"], { cwd: top, env: e });
      const tree = git(["write-tree"], { cwd: top, env: e });
      commit = git(["commit-tree", tree, "-p", head, "-m", MESSAGE], { cwd: top, env: e });
      extra = [head];
      dirty = true;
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

if (import.meta.url === `file://${process.argv[1]}`) {
  const r = packRepo(process.argv[2] ?? "..", process.argv[3] ?? "dist/repo");
  console.log(`dist/repo: ${r.commit}${r.dirty ? " (uncommitted changes)" : ""}`);
}
