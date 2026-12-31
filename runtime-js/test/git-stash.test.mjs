// The `git` built-in's `stash` on stashes made by real git and by the tool.
import test, { after } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { execFileSync } from "node:child_process";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installNativeBytes } from "./native-bytes.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";

installFakeHost();
installNativeBytes();
useHost({});
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "git-stash-"));
// Built as the agent is, so isomorphic-git has its patches.
await bundleNode({
  agent: true,
  nodeExternal: true,
  contents: [
    'export { Git } from "./src/builtins/git/index.ts";',
    'export { NodeExecutionEnv } from "@earendil-works/pi-durable/env/node";',
  ].join("\n"),
  out: path.join(tmp, "git.mjs"),
});
const m = await import(pathToFileURL(path.join(tmp, "git.mjs")).href);
const tool = m.Git.tools.find(t => t.name === "git");
after(() => fs.rmSync(tmp, { recursive: true, force: true }));
const env = new m.NodeExecutionEnv({ cwd: tmp });
let n = 0;

async function run(dir, args, op = "stash") {
  const res = await tool.execute({ op, dir, args }, { env, details: async () => {} }, {});
  return { text: res.output.map(o => o.text).join(""), isError: res.isError === true };
}

const git = (dir, ...args) => execFileSync("git", args, { cwd: dir, encoding: "utf8" });
const write = (dir, file, text) => fs.writeFileSync(path.join(dir, file), text);
const read = (dir, file) => (fs.existsSync(path.join(dir, file)) ? fs.readFileSync(path.join(dir, file), "utf8") : undefined);
/** By the reflog: real git does not list the entries isomorphic-git writes. */
const stashes = dir => (read(dir, ".git/logs/refs/stash") ?? "").split("\n").filter(Boolean).length;
/** The work tree and the index. */
const state = dir => [git(dir, "status", "--porcelain", "--untracked-files=all", "--ignored"), git(dir, "diff"), git(dir, "diff", "--cached")];

function repo() {
  const dir = path.join(tmp, `d${n++}`);
  fs.mkdirSync(dir);
  git(dir, "init", "-q", "-b", "main");
  git(dir, "config", "user.name", "T");
  git(dir, "config", "user.email", "t@e");
  write(dir, "a.txt", "a\n");
  write(dir, "b.txt", "b\n");
  git(dir, "add", "-A");
  git(dir, "commit", "-q", "-m", "one");
  return dir;
}

/** Changes that real git stashes in a form isomorphic-git does not apply in full. */
const UNAPPLIABLE = {
  an_unstaged_change: dir => write(dir, "a.txt", "changed\n"),
  // With `-u`, the commit of the untracked files is there also when there are none.
  an_unstaged_change_with_u: dir => write(dir, "a.txt", "changed\n"),
  a_staged_change_with_u: dir => {
    write(dir, "a.txt", "staged\n");
    git(dir, "add", "a.txt");
  },
  staged_and_unstaged_changes: dir => {
    write(dir, "a.txt", "staged\n");
    git(dir, "add", "a.txt");
    write(dir, "b.txt", "unstaged\n");
  },
  a_staged_change_undone_in_the_work_tree: dir => {
    write(dir, "a.txt", "staged\n");
    git(dir, "add", "a.txt");
    write(dir, "a.txt", "a\n");
  },
  untracked_files: dir => write(dir, "new.txt", "new\n"),
  changes_and_untracked_files: dir => {
    write(dir, "a.txt", "changed\n");
    write(dir, "new.txt", "new\n");
  },
  a_mode_change: dir => {
    fs.chmodSync(path.join(dir, "a.txt"), 0o755);
    git(dir, "add", "a.txt");
  },
  a_mode_and_content_change: dir => {
    write(dir, "a.txt", "changed\n");
    fs.chmodSync(path.join(dir, "a.txt"), 0o755);
    git(dir, "add", "a.txt");
  },
  a_new_executable: dir => {
    write(dir, "run.sh", "true\n");
    fs.chmodSync(path.join(dir, "run.sh"), 0o755);
    git(dir, "add", "run.sh");
  },
  a_new_symlink: dir => {
    fs.symlinkSync("a.txt", path.join(dir, "link"));
    git(dir, "add", "link");
  },
  the_removal_of_an_ignored_file: dir => {
    write(dir, ".git/info/exclude", "a.txt\n");
    git(dir, "rm", "-q", "a.txt");
  },
  the_removal_of_a_folder_with_an_ignored_file: dir => {
    fs.mkdirSync(path.join(dir, "d"));
    write(dir, "d/kept.log", "kept\n");
    git(dir, "add", "-A");
    git(dir, "commit", "-q", "-m", "two");
    write(dir, ".git/info/exclude", "*.log\n");
    git(dir, "rm", "-q", "-r", "d");
  },
  a_staged_file_that_is_ignored: dir => {
    write(dir, ".git/info/exclude", "kept.log\n");
    write(dir, "kept.log", "kept\n");
    git(dir, "add", "-f", "kept.log");
  },
};

for (const [name, change] of Object.entries(UNAPPLIABLE)) {
  test(`a_real_git_stash_of_${name}_is_refused_and_kept`, async () => {
    const dir = repo();
    change(dir);
    git(dir, "stash", "push", "-q", ...(/untracked|_with_u$/.test(name) ? ["-u"] : []));
    const oid = git(dir, "rev-parse", "refs/stash").trim();
    const before = state(dir);
    for (const op of ["pop", "apply"]) {
      const r = await run(dir, { op });
      assert.equal(r.isError, true, `${op}: ${r.text}`);
      assert.ok(r.text.includes(`Nothing was changed and the stash is kept`), r.text);
      assert.ok(r.text.includes(oid), r.text);
      assert.deepEqual(state(dir), before);
      assert.equal(stashes(dir), 1);
    }
    // Real git still has all of it.
    git(dir, "stash", "pop", "-q");
  });
}

test("a_real_git_stash_of_staged_changes_only_is_applied", async () => {
  const dir = repo();
  write(dir, "a.txt", "staged\n");
  write(dir, "new.txt", "new\n");
  git(dir, "add", "-A");
  git(dir, "stash", "push", "-q");
  const r = await run(dir, { op: "pop" });
  assert.equal(r.isError, false, r.text);
  assert.equal(read(dir, "a.txt"), "staged\n");
  assert.equal(read(dir, "new.txt"), "new\n");
  assert.equal(stashes(dir), 0);
});

test("a_stash_whose_ref_is_packed_is_refused_and_kept", async () => {
  const dir = repo();
  write(dir, "a.txt", "staged\n");
  git(dir, "add", "-A");
  git(dir, "stash", "push", "-q");
  git(dir, "pack-refs", "--all");
  assert.equal(fs.existsSync(path.join(dir, ".git/refs/stash")), false);
  for (const op of ["pop", "apply"]) {
    const r = await run(dir, { op });
    assert.equal(r.isError, true, `${op}: ${r.text}`);
    assert.ok(r.text.includes("Nothing was changed and the stash is kept"), r.text);
    assert.equal(stashes(dir), 1);
    assert.equal(read(dir, "a.txt"), "a\n");
  }
});

/** Changes that the tool stashes itself, with what they leave in the files. */
const OWN = {
  an_unstaged_change: [dir => write(dir, "a.txt", "changed\n"), { "a.txt": "changed\n" }],
  a_staged_change: [
    dir => {
      write(dir, "a.txt", "staged\n");
      git(dir, "add", "a.txt");
    },
    { "a.txt": "staged\n" },
  ],
  staged_and_unstaged_changes: [
    dir => {
      write(dir, "a.txt", "staged\n");
      write(dir, "new.txt", "new\n");
      git(dir, "add", "-A");
      write(dir, "a.txt", "then changed\n");
      write(dir, "b.txt", "unstaged\n");
    },
    { "a.txt": "then changed\n", "b.txt": "unstaged\n", "new.txt": "new\n" },
  ],
  a_change_beside_an_untracked_file: [
    dir => {
      write(dir, "a.txt", "changed\n");
      write(dir, "other.txt", "untracked\n");
    },
    { "a.txt": "changed\n", "other.txt": "untracked\n" },
  ],
  a_deleted_file: [dir => git(dir, "rm", "-q", "b.txt"), { "b.txt": undefined }],
  // The tool's stash says 100644 for every file, also for those that are executable in the commit.
  a_change_beside_an_executable_file: [
    dir => {
      fs.chmodSync(path.join(dir, "b.txt"), 0o755);
      git(dir, "commit", "-q", "-a", "-m", "executable");
      write(dir, "a.txt", "changed\n");
    },
    { "a.txt": "changed\n", "b.txt": "b\n" },
  ],
};

for (const [name, [change, files]] of Object.entries(OWN)) {
  test(`the_tools_own_stash_of_${name}_is_applied_and_popped`, async () => {
    const dir = repo();
    change(dir);
    for (const args of [{ op: "push" }, { op: "apply" }]) {
      const r = await run(dir, args);
      assert.equal(r.isError, false, `${args.op}: ${r.text}`);
    }
    for (const [file, text] of Object.entries(files)) assert.equal(read(dir, file), text, file);
    git(dir, "reset", "-q", "--hard");
    const r = await run(dir, { op: "pop" });
    assert.equal(r.isError, false, r.text);
    for (const [file, text] of Object.entries(files)) assert.equal(read(dir, file), text, file);
    assert.equal(stashes(dir), 0);
  });
}

test("the_stash_that_ref_index_names_is_the_one_checked", async () => {
  const dir = repo();
  write(dir, "a.txt", "from git\n");
  git(dir, "stash", "push", "-q");
  write(dir, "b.txt", "from the tool\n");
  assert.equal((await run(dir, { op: "push" })).isError, false);
  const refused = await run(dir, { op: "pop", refIdx: 1 });
  assert.equal(refused.isError, true, refused.text);
  assert.ok(refused.text.includes("stash@{1}"), refused.text);
  assert.equal(stashes(dir), 2);
  const r = await run(dir, { op: "pop" });
  assert.equal(r.isError, false, r.text);
  assert.equal(read(dir, "b.txt"), "from the tool\n");
  assert.equal(stashes(dir), 1);
});

test("a_stash_op_that_is_not_a_string_is_refused", async () => {
  const dir = repo();
  write(dir, "a.txt", "changed\n");
  git(dir, "stash", "push", "-q");
  // isomorphic-git would take it for "pop".
  const r = await run(dir, { op: ["pop"] });
  assert.equal(r.isError, true, r.text);
  assert.equal(stashes(dir), 1);
});

test("a_pop_that_fails_partway_keeps_the_stash", async () => {
  const dir = repo();
  write(dir, "a.txt", "changed\n");
  write(dir, "b.txt", "changed\n");
  assert.equal((await run(dir, { op: "push" })).isError, false);
  // A folder that is not empty stands where the second file goes.
  fs.rmSync(path.join(dir, "b.txt"));
  fs.mkdirSync(path.join(dir, "b.txt/sub"), { recursive: true });
  const r = await run(dir, { op: "pop" });
  assert.equal(r.isError, true, r.text);
  assert.equal(stashes(dir), 1);
});

/** What the tool stashes, what is then changed and not committed, and the file that a pop would overwrite. */
const IN_THE_WAY = {
  an_unstaged_change: [dir => write(dir, "a.txt", "stashed\n"), dir => write(dir, "a.txt", "mine\n"), "a.txt"],
  a_staged_change: [
    dir => write(dir, "a.txt", "stashed\n"),
    dir => {
      write(dir, "a.txt", "mine\n");
      git(dir, "add", "a.txt");
    },
    "a.txt",
  ],
  a_staged_change_undone_in_the_work_tree: [
    dir => {
      write(dir, "a.txt", "stashed\n");
      git(dir, "add", "a.txt");
    },
    dir => {
      write(dir, "a.txt", "mine\n");
      git(dir, "add", "a.txt");
      write(dir, "a.txt", "a\n");
    },
    "a.txt",
  ],
  a_deleted_file: [dir => write(dir, "a.txt", "stashed\n"), dir => fs.rmSync(path.join(dir, "a.txt")), "a.txt"],
  a_change_to_a_file_the_stash_removes: [dir => git(dir, "rm", "-q", "b.txt"), dir => write(dir, "b.txt", "mine\n"), "b.txt"],
  an_untracked_file: [
    dir => {
      write(dir, "new.txt", "stashed\n");
      git(dir, "add", "new.txt");
    },
    dir => write(dir, "new.txt", "mine\n"),
    "new.txt",
  ],
  an_untracked_file_where_a_folder_goes: [
    dir => {
      fs.mkdirSync(path.join(dir, "d"));
      write(dir, "d/new.txt", "stashed\n");
      git(dir, "add", "d");
    },
    dir => {
      fs.rmSync(path.join(dir, "d"), { recursive: true, force: true });
      write(dir, "d", "mine\n");
    },
    "d",
  ],
};

for (const [name, [stashed, mine, file]] of Object.entries(IN_THE_WAY)) {
  test(`a_pop_over_${name}_is_refused_and_changes_nothing`, async () => {
    const dir = repo();
    write(dir, "other.txt", "stashed too\n");
    git(dir, "add", "other.txt");
    stashed(dir);
    assert.equal((await run(dir, { op: "push" })).isError, false);
    mine(dir);
    const before = state(dir);
    const oid = git(dir, "rev-parse", "refs/stash").trim();
    for (const op of ["pop", "apply"]) {
      const r = await run(dir, { op });
      assert.equal(r.isError, true, `${op}: ${r.text}`);
      assert.ok(r.text.includes(`uncommitted changes to these files: ${file}. Nothing was changed and the stash is kept.`), r.text);
      assert.ok(r.text.includes(oid), r.text);
      assert.deepEqual(state(dir), before);
      assert.equal(stashes(dir), 1);
    }
  });
}

test("a_pop_beside_other_uncommitted_changes_keeps_them", async () => {
  const dir = repo();
  write(dir, "a.txt", "stashed\n");
  assert.equal((await run(dir, { op: "push" })).isError, false);
  write(dir, "b.txt", "mine\n");
  write(dir, "new.txt", "mine too\n");
  const r = await run(dir, { op: "pop" });
  assert.equal(r.isError, false, r.text);
  assert.deepEqual(["a.txt", "b.txt", "new.txt"].map(f => read(dir, f)), ["stashed\n", "mine\n", "mine too\n"]);
});

test("a_pop_after_an_apply_has_nothing_to_overwrite", async () => {
  const dir = repo();
  write(dir, "a.txt", "staged\n");
  write(dir, "new.txt", "new\n");
  git(dir, "add", "-A");
  write(dir, "a.txt", "then changed\n");
  git(dir, "rm", "-q", "b.txt");
  for (const op of ["push", "apply", "apply", "pop"]) {
    const r = await run(dir, { op });
    assert.equal(r.isError, false, `${op}: ${r.text}`);
  }
  assert.deepEqual(["a.txt", "b.txt", "new.txt"].map(f => read(dir, f)), ["then changed\n", undefined, "new\n"]);
});

/**
 * The ways out that the refusal names, each by the tool's own commands. `untracked` files are for `move` and `discard`:
 * a stash does not take them, and a committed file cannot become a folder.
 */
const WAYS_OUT = {
  commit: async (dir, file) => {
    const gone = read(dir, file) === undefined;
    assert.equal((await run(dir, { filepath: file }, gone ? "remove" : "add")).isError, false);
    const r = await run(dir, { message: "mine" }, "commit");
    assert.equal(r.isError, false, r.text);
  },
  stash: async dir => {
    const r = await run(dir, { op: "push" });
    assert.equal(r.isError, false, r.text);
    return { refIdx: 1 };
  },
  discard: async (dir, file) => {
    const r = await run(dir, { ref: "HEAD", filepaths: [file], force: true, noUpdateHead: true }, "checkout");
    assert.equal(r.isError, false, r.text);
    assert.equal(git(dir, "rev-parse", "--abbrev-ref", "HEAD"), "main\n");
  },
  move: async (dir, file) => fs.renameSync(path.join(dir, file), path.join(tmp, `moved${n++}`)),
};

for (const [name, [stashed, mine, file]] of Object.entries(IN_THE_WAY)) {
  for (const way of name.startsWith("an_untracked") ? ["move", "discard"] : ["commit", "stash", "discard"]) {
    test(`after_${way}_a_pop_refused_over_${name}_runs`, async () => {
      const dir = repo();
      stashed(dir);
      assert.equal((await run(dir, { op: "push" })).isError, false);
      mine(dir);
      const refused = await run(dir, { op: "pop" });
      assert.equal(refused.isError, true, refused.text);
      const more = await WAYS_OUT[way](dir, file);
      const r = await run(dir, { op: "pop", ...more });
      assert.equal(r.isError, false, r.text);
      assert.equal(stashes(dir), way === "stash" ? 1 : 0);
    });
  }
}

test("the_refusal_names_the_ways_out", async () => {
  const dir = repo();
  write(dir, "a.txt", "stashed\n");
  assert.equal((await run(dir, { op: "push" })).isError, false);
  write(dir, "a.txt", "mine\n");
  const { text } = await run(dir, { op: "pop" });
  for (const way of ["Commit", "`stash push`", "{refIdx: 1}", '{ref: "HEAD", filepaths, force: true, noUpdateHead: true}', "untracked file elsewhere"]) {
    assert.ok(text.includes(way), `${way}: ${text}`);
  }
});

// A restore from HEAD keeps a new file that is staged, so the way out of it is another.
test("after_remove_and_move_a_pop_refused_over_a_staged_new_file_runs", async () => {
  const dir = repo();
  write(dir, "new.txt", "stashed\n");
  git(dir, "add", "new.txt");
  assert.equal((await run(dir, { op: "push" })).isError, false);
  write(dir, "new.txt", "mine\n");
  git(dir, "add", "new.txt");
  const refused = await run(dir, { op: "pop" });
  assert.ok(refused.text.includes("`remove` a new file from the index before you move it"), refused.text);
  assert.equal((await run(dir, { filepath: "new.txt" }, "remove")).isError, false);
  fs.renameSync(path.join(dir, "new.txt"), path.join(tmp, `moved${n++}`));
  const r = await run(dir, { op: "pop" });
  assert.equal(r.isError, false, r.text);
});

/** A clone as the tool makes one: its config names no user. */
async function clone() {
  const origin = repo();
  const dir = path.join(tmp, `d${n++}`);
  git(tmp, "clone", "-q", origin, dir);
  return dir;
}
const identity = (dir, ref) => git(dir, "log", "-1", "--format=%an <%ae>, %cn <%ce>", ref);
const AGENT = "PiDroid agent <agent@pidroid.invalid>";

for (const op of ["push", "create"]) {
  test(`stash_${op}_in_a_clone_with_no_user_name_is_by_the_agent`, async () => {
    const dir = await clone();
    write(dir, "a.txt", "changed\n");
    const config = read(dir, ".git/config");
    const r = await run(dir, { op });
    assert.equal(r.isError, false, r.text);
    assert.equal(read(dir, ".git/config"), config);
    if (op === "create") return;
    assert.equal(identity(dir, "refs/stash"), `${AGENT}, ${AGENT}\n`);
    assert.equal(read(dir, "a.txt"), "a\n");
    assert.equal((await run(dir, { op: "pop" })).isError, false);
    assert.equal(read(dir, "a.txt"), "changed\n");
  });
}

/** What a repository's config can have of a user, and who its stash is by then. */
const USERS = {
  a_name_and_email: [{ "user.name": "T", "user.email": "t@e" }, "T <t@e>"],
  a_name: [{ "user.name": "T" }, "T <>"],
  an_email: [{ "user.email": "t@e" }, "PiDroid agent <t@e>"],
};

for (const [name, [settings, who]] of Object.entries(USERS)) {
  test(`stash_push_with_${name}_in_the_config_keeps_it`, async () => {
    const dir = await clone();
    for (const [key, value] of Object.entries(settings)) git(dir, "config", key, value);
    write(dir, "a.txt", "changed\n");
    const r = await run(dir, { op: "push" });
    assert.equal(r.isError, false, r.text);
    assert.equal(identity(dir, "refs/stash"), `${who}, ${who}\n`);
  });
}
