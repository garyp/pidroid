// The git tool's clone (src/builtins/git/checkout.ts): real git checks what it writes, and a loopback
// `git http-backend` serves it.
import test, { after } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";
import { startGitServer } from "./fixtures/git-server.mjs";
import { installNativeBytes } from "./native-bytes.mjs";
import { git, oidOf, withShared } from "./packs.mjs";

installFakeHost();
installNativeBytes();
useHost({});
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "git-checkout-"));
await bundleNode({
  agent: true,
  nodeExternal: true,
  entry: "src/builtins/git/probe.ts",
  contents: [
    'export { Git } from "./index.ts";',
    'export { NodeExecutionEnv } from "@earendil-works/pi-durable/env/node";',
    'export { BACKGROUND_CONTEXT, withAbortSignal } from "@earendil-works/chord/context";',
  ].join("\n"),
  out: path.join(tmp, "checkout.mjs"),
});
const m = await import(pathToFileURL(path.join(tmp, "checkout.mjs")).href);
const tool = m.Git.tools.find(t => t.name === "git");

const line = text => git(bare, ["hash-object", "-w", "--stdin"], text).toString().trim();
let bare;
/** Stores a tree of `[mode, name, oid]` just as given, and gives its id. */
function tree(...entries) {
  const bytes = Buffer.concat(entries.map(([mode, name, oid]) => Buffer.concat([Buffer.from(`${mode} `), Buffer.from(name), Buffer.from([0]), Buffer.from(oid, "hex")])));
  return git(bare, ["hash-object", "-w", "-t", "tree", "--literally", "--stdin"], bytes).toString().trim();
}
/** Makes `branch` a commit of `root`. */
function branch(name, root) {
  git(bare, ["update-ref", `refs/heads/${name}`, git(bare, ["commit-tree", root, "-m", name]).toString().trim()]);
}
const long = "n".repeat(256);
const server = await startGitServer({
  repos: ["demo"],
  finish(dir) {
    bare = dir;
    const x = line("x\n");
    const dirOf = (...entries) => tree(...entries);
    branch("modes", tree(
      ["100644", "a.c", x], ["40000", "a", dirOf(["100644", "b", x], ["40000", "deep", dirOf(["100755", "run.sh", line("#!/bin/sh\n")])])],
      ["100644", "a0", line("")], ["120000", "link", line("a/b")], ["160000", "module", "1".repeat(40)], ["100644", "é ü.txt", x],
    ));
    git(bare, ["tag", "-a", "v1", "modes", "-m", "v1"]);
    git(bare, ["tag", "light", "modes"]);
    // A file of 300 kB that changes in each of 8 commits.
    const random = Buffer.from(Array.from({ length: 6000 }, (_, i) => `${i} ${Math.sin(i)} ${Math.cos(i)}\n`).join(""));
    let parent = [];
    for (let i = 0; i < 8; i++) {
      const big = git(bare, ["hash-object", "-w", "--stdin"], Buffer.concat([random, Buffer.from(`${i}\n`)])).toString().trim();
      const small = Array.from({ length: 200 }, (_, k) => ["100644", String(k).padStart(3, "0"), line(`${k}`.repeat(k))]);
      parent = ["-p", git(bare, ["commit-tree", tree(["100644", "big", big], ["40000", "small", dirOf(...small)]), ...parent, "-m", `${i}`]).toString().trim()];
    }
    git(bare, ["update-ref", "refs/heads/history", parent[1]]);
    branch("dotdot", tree(["40000", "..", dirOf(["100644", "evil", x])]));
    branch("dot", tree(["40000", ".", dirOf(["100644", "evil", x])]));
    branch("dotgit", tree(["40000", "sub", dirOf(["40000", ".GIT", dirOf(["100644", "config", x])])]));
    branch("dotgit-file", tree(["100644", ".git", x]));
    branch("slash", tree(["100644", "../evil", x]));
    branch("backslash", tree(["100644", "..\\evil", x]));
    branch("twice", tree(["100644", "a", x], ["100644", "a", line("y")]));
    branch("unordered", tree(["100644", "b", x], ["100644", "a", x]));
    branch("unstorable", tree(
      ["100644", Buffer.from([0x66, 0xff]), x], ["100644", "good", x], ["100644", long, x], ["40000", Buffer.from([0x7a, 0xfe]), dirOf(["100644", "in", x])],
    ));
    branch("many-unstorable", tree(...Array.from({ length: 150 }, (_, i) => ["100644", `${long}${String(i).padStart(3, "0")}`, x])));
    branch("case", tree(["40000", "Dir", dirOf(["100644", "one", x])], ["100644", "README", x], ["40000", "dir", dirOf(["100644", "two", x])], ["100644", "readme", line("other")]));
    let deep = dirOf(["100644", "f", x]);
    for (let i = 0; i < 17; i++) deep = dirOf(["40000", "d".repeat(250), deep]);
    branch("long-path", tree(["100644", "good", x], ["40000", "x", deep]));
    let folders = dirOf(["100644", Buffer.from([0x66, 0xff]), x]);
    for (let i = 0; i < 17; i++) folders = dirOf(["40000", "d".repeat(250), folders]);
    branch("long-unstorable", folders);
    git(bare, ["symbolic-ref", "refs/heads/other", "refs/heads/main"]);
  },
});
const empty = path.join(path.dirname(bare), "empty.git");
git(path.dirname(bare), ["init", "-q", "--bare", "--initial-branch=trunk", empty]);
after(async () => {
  await server.close();
  fs.rmSync(tmp, { recursive: true, force: true });
});
const env = new m.NodeExecutionEnv({ cwd: tmp });
const url = `${server.url}/demo.git`;
let n = 0;
const fresh = () => path.join(tmp, `d${n++}`);

async function run(op, dir, args = {}, { on = env, signal, details = async () => {} } = {}) {
  const context = signal === undefined ? m.BACKGROUND_CONTEXT : m.withAbortSignal(signal, m.BACKGROUND_CONTEXT);
  const res = await tool.execute({ op, dir, args }, { env: on, details }, context);
  const text = res.output.map(o => o.text).join("");
  let value;
  try {
    value = JSON.parse(text);
  } catch {}
  return { text, value, isError: res.isError === true };
}
async function good(...args) {
  const r = await run(...args);
  assert.equal(r.isError, false, r.text);
  return r.value;
}
// It leaves the index as it is: git would note its own numbers of each file there.
const status = dir => git(dir, ["--no-optional-locks", "status", "--porcelain", "-z"]).toString();

test("real_git_sees_a_clean_status", async () => {
  for (const ref of ["modes", "v1", "light"]) {
    const dir = fresh();
    assert.equal(await good("clone", dir, { url, ref }), null);
    // The index has the files' times and sizes, so a status needs to read none of them.
    const { mtimeMs, size } = fs.statSync(path.join(dir, "a/b"));
    const noted = git(dir, ["ls-files", "--debug", "a/b"]).toString();
    assert.match(noted, new RegExp(`mtime: ${Math.floor(mtimeMs / 1000)}:`));
    assert.match(noted, new RegExp(`size: ${size}\\b`));
    assert.equal(await good("status", dir, { filepath: "a/b" }), "unmodified");
    assert.equal(status(dir), "", ref);
    git(dir, ["fsck", "--strict"]);
    assert.equal(git(dir, ["ls-files", "-s"]).toString(), git(dir, ["-c", "core.quotePath=true", "ls-tree", "-r", "HEAD"]).toString().replace(/^(\d+) \w+ (\w+)\t/gm, "$1 $2 0\t"));
    assert.equal(fs.readFileSync(path.join(dir, "link"), "utf8"), "a/b");
    assert.deepEqual(fs.readdirSync(path.join(dir, "module")), []);
    assert.equal(fs.readFileSync(path.join(dir, "a/deep/run.sh"), "utf8"), "#!/bin/sh\n");
    assert.deepEqual(fs.readdirSync(path.join(dir, ".git")).filter(f => /pidroid|lock|tmp/.test(f)), []);
    const head = git(dir, ["rev-parse", "HEAD"]).toString().trim();
    assert.equal(head, git(bare, ["rev-parse", "modes^{commit}"]).toString().trim());
    if (ref === "modes") assert.equal(git(dir, ["symbolic-ref", "HEAD"]).toString().trim(), "refs/heads/modes");
  }
  const none = fresh();
  await good("clone", none, { url: `${server.url}/empty.git` });
  assert.equal(status(none), "");
  assert.deepEqual(fs.readdirSync(none), [".git"]);
  const bareOf = fresh();
  await good("clone", bareOf, { url, noCheckout: true });
  assert.deepEqual(fs.readdirSync(bareOf), [".git"]);
  assert.ok(!fs.existsSync(path.join(bareOf, ".git/index")));
});

test("a_tree_out_of_order_is_checked_out", async () => {
  const dir = fresh();
  await good("clone", dir, { url, ref: "unordered" });
  assert.equal(git(dir, ["ls-files"]).toString(), "a\nb\n");
});

test("unsafe_names_fail_the_clone", async () => {
  for (const ref of ["dotdot", "dot", "dotgit", "dotgit-file", "slash", "backslash", "twice"]) {
    const dir = path.join(fresh(), "in");
    const r = await run("clone", dir, { url, ref });
    assert.ok(r.isError, `${ref}: ${r.text}`);
    assert.match(r.text, /^The repository's data is damaged: /, ref);
    assert.equal(fs.existsSync(dir), false, ref);
    assert.deepEqual(fs.readdirSync(path.dirname(dir)), [], ref);
  }
});

test("names_that_cannot_be_stored_are_listed", async () => {
  const dir = fresh();
  const r = await good("clone", dir, { url, ref: "unstorable" });
  assert.deepEqual(r, { skipped: ["f\ufffd", long, "z\ufffd/in"] });
  assert.deepEqual(fs.readdirSync(dir).sort(), [".git", "good"]);
  // They stay in the index, so that a commit keeps them, and are not seen as deleted.
  assert.equal(status(dir), "");
  const root = git(dir, ["rev-parse", "HEAD^{tree}"]).toString();
  assert.equal(git(dir, ["write-tree"]).toString(), root);
  const many = await good("clone", fresh(), { url, ref: "many-unstorable" });
  assert.equal(many.skipped.length, 100);
  assert.equal(many.count, 150);
});

test("a_path_longer_than_storage_takes_fails_the_clone", async () => {
  for (const ref of ["long-path", "long-unstorable"]) {
    const dir = fresh();
    const r = await run("clone", dir, { url, ref });
    assert.deepEqual([r.isError, r.text], [true, "This repository has a file with a path longer than 4,096 bytes, more than storage takes. Clone it with noCheckout."]);
    assert.equal(fs.existsSync(dir), false);
    await good("clone", dir, { url, ref, noCheckout: true });
  }
});

test("names_that_differ_by_case_in_shared", async () => {
  const root = fresh();
  fs.mkdirSync(root);
  const on = withShared(env, root);
  assert.deepEqual(await good("clone", "/shared/r", { url, ref: "case" }, { on }), { skipped: ["dir/two", "readme"] });
  assert.deepEqual(fs.readdirSync(path.join(root, "r")).sort(), [".git", "Dir", "README"]);
  assert.equal(status(path.join(root, "r")), "");
  const dir = fresh();
  assert.equal(await good("clone", dir, { url, ref: "case" }), null);
  assert.equal(fs.readFileSync(path.join(dir, "readme"), "utf8"), "other");
});

test("an_unfinished_clone_is_named_and_replaced", async () => {
  const dir = fresh();
  // The app is killed in the middle: what is on storage then is what a later call finds.
  const killed = fresh();
  const on = Object.create(env);
  on.writeFile = async (p, ...rest) => {
    if (p === path.join(dir, "link")) fs.cpSync(dir, killed, { recursive: true });
    return env.writeFile(p, ...rest);
  };
  await good("clone", dir, { url, ref: "modes" }, { on });
  assert.ok(fs.existsSync(path.join(killed, ".git/HEAD")));
  fs.writeFileSync(path.join(killed, "left"), "over");
  for (const op of ["status", "log", "add", "fetch", "commit"]) {
    const r = await run(op, killed, { filepath: "a.c", message: "m" });
    assert.deepEqual([r.isError, r.text], [true, `The clone in ${killed} did not finish. Clone it again.`]);
  }
  await good("clone", killed, { url, ref: "modes" });
  assert.equal(status(killed), "");
  assert.ok(!fs.existsSync(path.join(killed, "left")));
  assert.equal((await good("log", killed)).length, 1);
});

test("a_command_during_a_clone_waits_for_it", async () => {
  const dir = fresh();
  const calls = [];
  const on = Object.create(env);
  on.writeFile = async (p, ...rest) => {
    if (p === path.join(dir, "link")) {
      calls.push(good("log", dir), run("clone", dir, { url }));
      await new Promise(resolve => setTimeout(resolve, 50));
    }
    return env.writeFile(p, ...rest);
  };
  await good("clone", dir, { url, ref: "modes" }, { on });
  const [log, second] = await Promise.all(calls);
  assert.equal(log.length, 1);
  assert.match(second.text, /already has files/);
  assert.equal(status(dir), "");
});

test("a_failed_checkout_leaves_nothing", async () => {
  const dir = fresh();
  fs.mkdirSync(dir);
  for (const [what, want] of [["disk full", /^No$/], ["your phone's storage is full", /^Your phone's storage is full\. The files need \d+ kB\.$/]]) {
    const on = Object.create(env);
    on.writeFile = async (p, ...rest) => {
      if (p === path.join(dir, "link")) return { ok: false, error: Object.assign(new Error(what === "disk full" ? "No" : `${p}: ${what}`), { code: "unknown" }) };
      return env.writeFile(p, ...rest);
    };
    const r = await run("clone", dir, { url, ref: "modes" }, { on });
    assert.ok(r.isError);
    assert.match(r.text, want);
    assert.deepEqual(fs.readdirSync(dir), []);
  }
});

test("stop_during_the_checkout_leaves_nothing", async () => {
  for (const at of ["a.c", "link", ".git/index.lock"]) {
    const dir = fresh();
    const abort = new AbortController();
    const on = Object.create(env);
    on.writeFile = async (p, ...rest) => {
      if (p === path.join(dir, at)) abort.abort(new Error("stopped"));
      return env.writeFile(p, ...rest);
    };
    await assert.rejects(run("clone", dir, { url, ref: "modes" }, { on, signal: abort.signal }));
    assert.equal(fs.existsSync(dir), false, at);
  }
});

// The app's env answers a stopped write at once, while the host still carries it out (src/vfs-env.ts).
test("a_clone_stopped_during_writes_leaves_nothing_once_they_end", async () => {
  for (const at of ["a.c", ".git/index.lock"]) {
    const dir = fresh();
    const abort = new AbortController();
    const pending = [];
    const on = Object.create(env);
    on.writeFile = (p, content, context) => {
      const signal = context.abortSignal;
      const gone = { ok: false, error: Object.assign(new Error("aborted"), { code: "aborted" }) };
      if (signal?.aborted) return Promise.resolve(gone);
      if (p !== path.join(dir, at) && pending.length === 0) return env.writeFile(p, content, context);
      const written = new Promise(resolve => setTimeout(resolve, 50)).then(() => env.writeFile(p, content, m.BACKGROUND_CONTEXT));
      pending.push(written);
      const answer = new Promise(resolve => {
        signal?.addEventListener("abort", () => resolve(gone), { once: true });
        void written.then(resolve);
      });
      if (p === path.join(dir, at)) abort.abort(new Error("stopped"));
      return answer;
    };
    await assert.rejects(run("clone", dir, { url, ref: "modes" }, { on, signal: abort.signal }), undefined, at);
    await Promise.all(pending);
    assert.equal(fs.existsSync(dir), false, at);
  }
});

/**
 * `withShared` over a new folder, aborting `abort` during the first write to `target`. `writes` and `closes` say what
 * that file got, and `temps` are the temporary files made.
 */
function stoppedInCopy(target, abort) {
  const root = fresh();
  fs.mkdirSync(root);
  const shared = withShared(env, root);
  const on = Object.create(shared);
  const seen = { writes: 0, closes: [], temps: [] };
  on.createTempFile = async (...args) => {
    const made = await env.createTempFile(...args);
    seen.temps.push(made.value);
    return made;
  };
  on.openFile = async (p, ...rest) => {
    const opened = await shared.openFile(p, ...rest);
    if (p !== target || rest[0] !== "w") return opened;
    const file = opened.value;
    const { write, close } = file;
    file.write = (...args) => {
      seen.writes++;
      abort.abort(new Error("stopped"));
      return write(...args);
    };
    file.close = (commit, context) => {
      seen.closes.push(commit);
      return close(commit, context);
    };
    return opened;
  };
  return { on, root, seen };
}

test("stop_ends_the_copy_of_a_large_file_into_shared", async () => {
  branch("large", tree(["100644", "film.bin", line(Buffer.alloc(3 << 20, "film "))]));
  // An index of more than one piece is copied to its place as well.
  const x = line("x\n");
  branch("large-index", tree(...Array.from({ length: 4000 }, (_, i) => ["100644", `${"i".repeat(240)}${String(i).padStart(4, "0")}`, x])));
  for (const [ref, file] of [["large", "film.bin"], ["large-index", ".git/index"]]) {
    const abort = new AbortController();
    const { on, root, seen } = stoppedInCopy(`/shared/r/${file}`, abort);
    await assert.rejects(run("clone", "/shared/r", { url, ref }, { on, signal: abort.signal }), undefined, ref);
    // One piece, and then what was written is discarded: nothing takes the file's place.
    assert.deepEqual([seen.writes, seen.closes], [1, [false]], ref);
    assert.ok(seen.temps.length > 0, ref);
    assert.deepEqual(seen.temps.filter(f => fs.existsSync(f)), [], ref);
    assert.equal(fs.existsSync(path.join(root, "r")), false, ref);
  }
});

// A stopped write answers at once while it is still carried out, so none of the checkout's takes the signal.
test("the_temporary_objects_of_a_checkout_are_written_without_the_stop_signal", async () => {
  const base = Buffer.from(Array.from({ length: 800_000 }, (_, i) => `line ${i}\n`).join(""));
  assert.ok(base.length > 8 << 20);
  branch("deltified", tree(["100644", "a", line(base)], ["100644", "b", line(Buffer.concat([base, Buffer.from("more\n")]))]));
  const abort = new AbortController();
  const root = fresh();
  const shared = withShared(env, root);
  const on = Object.create(shared);
  let checkingOut = false;
  const signals = [];
  let writes = 0;
  const temporary = p => checkingOut && p.includes("/objects/pack");
  on.createDir = (p, options, context) => {
    if (temporary(p)) signals.push(context.abortSignal);
    return shared.createDir(p, options, context);
  };
  on.openFile = async (p, ...rest) => {
    const opened = await shared.openFile(p, ...rest);
    if (!temporary(p) || rest[0] !== "w") return opened;
    const file = opened.value;
    const { write } = file;
    file.write = (offset, data, context) => {
      signals.push(context.abortSignal);
      writes++;
      abort.abort(new Error("stopped"));
      return write(offset, data, context);
    };
    return opened;
  };
  const details = async v => {
    checkingOut ||= v.phase === "Updating workdir";
  };
  const dir = fresh();
  await assert.rejects(run("clone", dir, { url, ref: "deltified" }, { on, signal: abort.signal, details }));
  assert.equal(writes, 1);
  assert.ok(signals.length > 1);
  assert.deepEqual(signals.filter(s => s !== undefined), []);
  assert.equal(fs.existsSync(dir), false);
});

test("a_checkout_waits_for_another_large_job", async () => {
  const phases = [];
  let waits;
  const waiting = new Promise(resolve => (waits = resolve));
  const details = async v => {
    phases.push(v.phase);
    if (v.phase === "Waiting for another git download to finish") waits();
  };
  let second;
  const on = Object.create(env);
  on.writeFile = async (p, ...rest) => {
    if (p.endsWith("/link")) {
      second = good("clone", fresh(), { url, ref: "modes" }, { details });
      await waiting;
    }
    return env.writeFile(p, ...rest);
  };
  await good("clone", fresh(), { url, ref: "modes" }, { on });
  await second;
  assert.ok(phases.includes("Waiting for another git download to finish"), phases.join());
});

test("a_clone_that_waits_for_another_says_so_and_stop_ends_it", async () => {
  const [long, second] = [fresh(), fresh()];
  const abort = new AbortController();
  const rows = [];
  let stopped;
  const on = Object.create(env);
  on.writeFile = async (p, ...rest) => {
    if (p === path.join(long, "link")) {
      // The first clone goes on only when the second one, stopped while it waits, has ended.
      let waits;
      const waiting = new Promise(resolve => (waits = resolve));
      const details = async v => {
        rows.push(v.progress);
        if (v.progress.startsWith("· Waiting")) waits();
      };
      stopped = run("clone", second, { url, ref: "modes", depth: 0 }, { details, signal: abort.signal }).then(() => "cloned", e => e.message);
      await waiting;
      abort.abort(new Error("stopped"));
      assert.match(await stopped, /stopped/);
      assert.equal(fs.existsSync(second), false);
    }
    return env.writeFile(p, ...rest);
  };
  await good("clone", long, { url, ref: "modes" }, { on });
  assert.equal(rows.at(-1), "· Waiting for another git download to finish");
  assert.equal(status(long), "");
  await good("clone", second, { url, ref: "modes" });
});

/** The bytes of the files below `dir`. */
const used = dir =>
  fs.existsSync(dir) ? fs.readdirSync(dir, { recursive: true, withFileTypes: true }).reduce((sum, e) => sum + (e.isFile() ? fs.statSync(path.join(e.parentPath, e.name)).size : 0), 0) : 0;

/** `env` where the files below `dir` may take `room` bytes. `most` is told of what they take. */
function withRoom(dir, room, most = () => {}) {
  const on = withShared(env, "/nowhere");
  const check = (p, bytes) => {
    const total = used(dir) + bytes;
    if (total > room) return { ok: false, error: Object.assign(new Error(`${p}: PiDroid keeps 128 MB free for its own data: your phone's storage is full`), { code: "unknown" }) };
    most(total);
  };
  const { writeFile, openFile } = on;
  on.writeFile = async (p, data, ...rest) => check(p, data.length) ?? writeFile(p, data, ...rest);
  on.openFile = async (p, ...rest) => {
    const r = await openFile(p, ...rest);
    if (r.ok) {
      const { write } = r.value;
      r.value.write = async (at, b, ...more) => check(p, b.length) ?? write.call(r.value, at, b, ...more);
    }
    return r;
  };
  return on;
}

// Receiving, making the index and checking out: whatever fills storage, the folder goes.
test("a_whole_clone_that_fills_storage_says_so_and_leaves_nothing", async () => {
  const dir = fresh();
  let peak = 0;
  await good("clone", dir, { url, ref: "history", depth: 0 }, { on: withRoom(dir, Infinity, n => (peak = Math.max(peak, n))) });
  const phases = new Set();
  for (let i = 0; i < 60; i++) {
    const at = fresh();
    let phase;
    const r = await run("clone", at, { url, ref: "history", depth: 0 }, { on: withRoom(at, Math.floor((peak * i) / 60)), details: async v => void (phase = v.phase) });
    assert.equal(r.isError, true, `${i}: ${r.text}`);
    assert.equal(fs.existsSync(at), false);
    phases.add(phase);
    // The first small files of the git folder and the work tree's index are told of by their path (pid-jf9e).
    assert.match(r.text, phase === "Connecting" || phase === "Finishing" ? /your phone's storage is full$/i : /^Your phone's storage is full\. [^:]*\.$/, `${phase}`);
  }
  for (const phase of ["Receiving objects", "Writing the index", "Updating workdir", "Finishing"]) assert.ok(phases.has(phase), phase);
});

test("progress_never_pauses_for_a_second", async () => {
  git(bare, ["fast-import", "--quiet", "--force"], ["commit refs/heads/wide\ncommitter T <t@e> 1 +0000\ndata 1\nm\n",
    ...Array.from({ length: 6000 }, (_, i) => `M 100644 inline d${i % 100}/${i}\ndata ${String(i).length}\n${i}\n`)].join(""));
  const dir = fresh();
  const seen = [];
  const start = Date.now();
  await good("clone", dir, { url, ref: "wide" }, { details: async v => {
    seen.push([v.phase, Date.now(), v.loaded, v.total, v.progress.replace(/^· | \d+%$/g, "")]);
    assert.match(v.progress, v.total ? /^· [A-Z][A-Za-z ]+ (\d\d?|100)%$/ : /^· [A-Z][A-Za-z ]+$/);
  } });
  let last = start;
  for (const [phase, at] of [...seen, ["the end", Date.now()]]) {
    assert.ok(at - last < 1000, `${at - last} ms before ${phase}`);
    last = at;
  }
  const phases = seen.map(s => s[0]).filter((p, i, all) => p !== all[i - 1]);
  const order = ["Connecting", "Counting objects", "Receiving objects", "Writing the index", "Finding files", "Updating workdir", "Finishing"];
  assert.deepEqual(phases.filter(p => order.includes(p)), order, phases.join());
  // The row says each phase in plain words.
  const words = Object.fromEntries(seen.map(s => [s[0], s[4]]));
  assert.deepEqual(order.map(p => words[p]), ["Connecting", "Preparing", "Receiving", "Saving", "Finding files", "Writing files", "Finishing"]);
  assert.ok(seen.filter(s => s[0] === "Updating workdir").every(s => s[3] === 6000));
  assert.equal(status(dir), "");
});

test("a_file_over_32_mb_is_checked_out_and_pulled", async () => {
  const dir = fresh();
  const big = Buffer.alloc(33 << 20, "big ");
  const oid = line(big);
  branch("big", tree(["40000", "media", tree(["100644", "film.bin", oid])]));
  const film = path.join(dir, "media/film.bin");
  await good("clone", dir, { url, ref: "big" });
  assert.equal(status(dir), "");
  assert.ok(fs.readFileSync(film).equals(big));
  await good("fetch", dir, { url, ref: "main", singleBranch: true });
  await good("checkout", dir, { ref: "main" });
  assert.ok(!fs.existsSync(film));
  await good("checkout", dir, { ref: "big" });
  assert.ok(fs.readFileSync(film).equals(big));
  await good("checkout", dir, { ref: "main" });
  const media = git(bare, ["rev-parse", "big:media"]).toString().trim();
  const root = Buffer.concat([git(bare, ["ls-tree", "main"]), Buffer.from(`40000 tree ${media}\tmedia\n`)]);
  const top = git(bare, ["mktree"], root).toString().trim();
  git(bare, ["update-ref", "refs/heads/main", git(bare, ["commit-tree", top, "-p", "main", "-m", "big"]).toString().trim()]);
  await good("pull", dir, { url, ref: "main" });
  assert.ok(fs.readFileSync(film).equals(big));
  assert.equal(status(dir), "");
});
