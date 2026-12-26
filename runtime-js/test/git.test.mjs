// The `git` built-in: isomorphic-git over a Node-backed `ExecutionEnv` (real directories in a temp folder) and a
// loopback `git http-backend` server.
import test, { after } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";
import { startGitServer } from "./fixtures/git-server.mjs";

installFakeHost();
useHost({});
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "git-tool-"));
await bundleNode({
  contents: [
    'export { Git } from "./src/builtins/git/index.ts";',
    'export { ancestry } from "./src/builtins/git/ancestry.ts";',
    'export { describeDerived } from "./src/derived.ts";',
    'export { declarationOf, toolTraits } from "./src/approvals.ts";',
    'export { NodeExecutionEnv } from "@earendil-works/pi-durable/env/node";',
    'export { BACKGROUND_CONTEXT, withAbortSignal } from "@earendil-works/chord/context";',
  ].join("\n"),
  out: path.join(tmp, "git.mjs"),
});
const m = await import(pathToFileURL(path.join(tmp, "git.mjs")).href);
const tool = m.Git.tools.find(t => t.name === "git");
const server = await startGitServer({ repos: ["demo"] });
after(async () => {
  await server.close();
  fs.rmSync(tmp, { recursive: true, force: true });
});

const env = new m.NodeExecutionEnv({ cwd: tmp });
const url = `${server.url}/demo.git`;
let n = 0;
const fresh = () => path.join(tmp, `d${n++}`);

/** Runs the tool; `text` is the output, `value` the parsed result when it is JSON. */
async function run(op, dir, args, ctx = {}, on = env) {
  const res = await tool.execute({ op, dir, ...(args === undefined ? {} : { args }) }, { env: on, details: async () => {} }, ctx);
  const text = res.output.map(o => o.text).join("");
  let value;
  try {
    value = JSON.parse(text);
  } catch {}
  return { text, value, isError: res.isError === true };
}

test("registered_deferred_built_in", () => {
  assert.equal(m.Git.name, "git");
  assert.equal(tool.deferred, true);
  assert.equal(tool.replay, "unsafe");
  assert.deepEqual(m.describeDerived().builtins.git, ["git"]);
  const pkg = JSON.parse(fs.readFileSync("src/builtins/git/package.json", "utf8"));
  assert.equal(pkg.name, "git");
  assert.ok(tool.description.includes("https://isomorphic-git.org/docs/en/alphabetic"));
  assert.ok(tool.description.includes("cherryPick"));
});

test("clone_branch_commit_push_lands_the_branch", async () => {
  const dir = fresh();
  assert.equal((await run("clone", dir, { url, ref: "main" })).isError, false);
  assert.equal(fs.readFileSync(path.join(dir, "README.md"), "utf8"), "# demo\n");
  assert.equal((await run("branch", dir, { ref: "feature", checkout: true })).isError, false);
  fs.writeFileSync(path.join(dir, "a.txt"), "hello\n");
  assert.equal((await run("add", dir, { filepath: "a.txt" })).isError, false);
  const commit = await run("commit", dir, { message: "add a" });
  assert.equal(commit.isError, false);
  const log = await run("log", dir, { depth: 1 });
  assert.equal(log.value[0].commit.author.name, "PiDroid agent");
  assert.equal(log.value[0].commit.author.email, "agent@pidroid.invalid");
  assert.equal(log.value[0].commit.committer.name, "PiDroid agent");
  assert.equal((await run("push", dir, { ref: "feature" })).isError, false);
  assert.equal((await server.refs("demo")).get("refs/heads/feature"), commit.value);
});

test("a_given_author_is_used", async () => {
  const dir = fresh();
  await run("clone", dir, { url });
  fs.writeFileSync(path.join(dir, "b.txt"), "b\n");
  await run("add", dir, { filepath: "b.txt" });
  await run("commit", dir, { message: "b", author: { name: "Ann", email: "ann@example.com" } });
  const log = await run("log", dir, { depth: 1 });
  assert.equal(log.value[0].commit.author.name, "Ann");
});

test("refusals", async () => {
  const dir = fresh();
  for (const op of ["STAGE", "Errors", "default", "rebase", "constructor", "toString", ""]) {
    const r = await run(op, dir, {});
    assert.ok(r.isError && r.text.includes("not an isomorphic-git command"), op);
  }
  for (const key of ["corsProxy", "fs", "http", "dir", "gitdir", "onAuth"]) {
    const r = await run("log", dir, { [key]: "x" });
    assert.ok(r.isError && r.text.includes(key), key);
  }
  const bad = await tool.execute({ op: "log", dir, args: "x" }, { env }, {});
  assert.equal(bad.isError, true);
});

test("a_command_outside_the_usual_set_works", async () => {
  const dir = fresh();
  assert.equal((await run("init", dir, { defaultBranch: "main" })).isError, false);
  assert.ok(fs.existsSync(path.join(dir, ".git/HEAD")));
  fs.writeFileSync(path.join(dir, "t.txt"), "t");
  await run("add", dir, { filepath: "t.txt" });
  const oid = (await run("commit", dir, { message: "t" })).value;
  assert.equal((await run("tag", dir, { ref: "v1" })).isError, false);
  assert.equal((await run("resolveRef", dir, { ref: "v1" })).value, oid);
  assert.equal((await run("annotatedTag", dir, { ref: "v2", message: "m" })).isError, false);
});

test("clone_refuses_a_non_empty_folder_and_accepts_an_empty_one", async () => {
  const full = fresh();
  fs.mkdirSync(full);
  fs.writeFileSync(path.join(full, "keep"), "1");
  const r = await run("clone", full, { url });
  assert.ok(r.isError);
  assert.equal(fs.readFileSync(path.join(full, "keep"), "utf8"), "1");
  const empty = fresh();
  fs.mkdirSync(empty);
  assert.equal((await run("clone", empty, { url })).isError, false);
  assert.ok(fs.existsSync(path.join(empty, "README.md")));
});

test("a_failed_clone_leaves_no_folder", async () => {
  const dir = fresh();
  const r = await run("clone", dir, { url: `${server.url}/missing.git` });
  assert.ok(r.isError);
  assert.equal(fs.existsSync(dir), false);
  const empty = fresh();
  fs.mkdirSync(empty);
  assert.ok((await run("clone", empty, { url: `${server.url}/missing.git` })).isError);
  assert.deepEqual(fs.readdirSync(empty), []);
});

test("read_blob_is_text_or_base64", async () => {
  const dir = fresh();
  await run("clone", dir, { url });
  fs.writeFileSync(path.join(dir, "x.bin"), Buffer.from([0, 255, 254, 1]));
  await run("add", dir, { filepath: "x.bin" });
  await run("commit", dir, { message: "bin" });
  const bin = await run("readBlob", dir, { oid: (await run("resolveRef", dir, { ref: "HEAD" })).value, filepath: "x.bin" });
  assert.equal(bin.value.blob.base64, Buffer.from([0, 255, 254, 1]).toString("base64"));
  const txt = await run("readBlob", dir, { oid: (await run("resolveRef", dir, { ref: "HEAD" })).value, filepath: "README.md" });
  assert.equal(txt.value.blob.text, "# demo\n");
});

test("output_is_capped", async () => {
  const dir = fresh();
  await run("clone", dir, { url });
  fs.writeFileSync(path.join(dir, "big.txt"), "x".repeat(300 * 1024));
  await run("add", dir, { filepath: "big.txt" });
  await run("commit", dir, { message: "big" });
  const oid = (await run("resolveRef", dir, { ref: "HEAD" })).value;
  const r = await run("readBlob", dir, { oid, filepath: "big.txt" });
  assert.ok(r.text.length < 300 * 1024);
  assert.ok(r.text.includes("truncated"));
});

test("force_push_is_allowed_with_a_url_and_is_gated_by_a_declared_request", async () => {
  const dir = fresh();
  await run("clone", dir, { url });
  await run("branch", dir, { ref: "f", checkout: true });
  fs.writeFileSync(path.join(dir, "f1"), "1");
  await run("add", dir, { filepath: "f1" });
  await run("commit", dir, { message: "one" });
  await run("push", dir, { ref: "f", url });
  // Rewrite history: a new commit on a different base, so the push is not a fast-forward.
  await run("checkout", dir, { ref: "main" });
  await run("branch", dir, { ref: "f", force: true, checkout: true });
  fs.writeFileSync(path.join(dir, "f2"), "2");
  await run("add", dir, { filepath: "f2" });
  const two = await run("commit", dir, { message: "two" });
  assert.ok((await run("push", dir, { ref: "f", url })).isError);
  assert.equal((await run("push", dir, { ref: "f", url, remoteRef: "refs/heads/f", force: true })).isError, false);
  assert.equal((await server.refs("demo")).get("refs/heads/f"), two.value);
  const noUrl = await run("push", dir, { ref: "f", remoteRef: "refs/heads/f", force: true });
  assert.ok(noUrl.isError && noUrl.text.includes("url"));
});

test("capabilities_name_the_directory_and_the_remote", () => {
  const { declare } = m.declarationOf("git");
  const gh = "https://github.com/o/r.git";
  const nets = reqs => reqs.filter(r => r.path.startsWith("/net/")).map(r => `${r.verb} ${r.args.method} ${r.args.url}`);
  const push = declare({ op: "push", dir: "repo", args: { url: gh } }, "/files", "c");
  assert.ok(push.some(r => r.verb === "write" && r.path === "/fs/files/repo"), JSON.stringify(push));
  assert.ok(push.some(r => r.verb === "read" && r.path === "/fs/files/repo"), JSON.stringify(push));
  assert.deepEqual(nets(push), [
    `read GET ${gh}/info/refs?service=git-receive-pack`,
    `call POST ${gh}/git-receive-pack`,
  ]);
  assert.ok(!push.some(r => r.path === "/net/https/com.github/"), "no origin-wide request");
  for (const op of ["clone", "fetch", "pull", "getRemoteInfo", "listServerRefs"]) {
    const reqs = declare({ op, dir: "repo", args: { url: gh } }, "/files", "c");
    assert.deepEqual(nets(reqs), [
      `read GET ${gh}/info/refs?service=git-upload-pack`,
      `call POST ${gh}/git-upload-pack`,
    ], op);
  }
  assert.deepEqual(nets(declare({ op: "addRemote", dir: "repo", args: { url: gh, remote: "o" } }, "/files", "c")), []);
  const forced = declare({ op: "push", dir: "repo", args: { url: gh, remoteRef: "refs/heads/x", force: true } }, "/files", "c");
  const f = forced.find(r => JSON.stringify(r).includes("force-push"));
  assert.ok(f && f.verb === "call", JSON.stringify(forced));
  // Only the destructive request is marked: the ordinary ones can be granted as usual.
  assert.deepEqual(forced.filter(r => r.args?.always_ask === true), [f]);
  assert.deepEqual(f, {
    verb: "call",
    path: "/net/https/com.github/o/r.git/force-push",
    args: { method: "POST", url: `${gh}/force-push`, always_ask: true, push: [{ op: "force", ref: "refs/heads/x" }] },
  });
  assert.ok(!push.some(r => r.args?.always_ask !== undefined));
  const del = declare({ op: "push", dir: "repo", args: { url: gh, delete: true, remoteRef: "refs/heads/x" } }, "/files", "c");
  assert.deepEqual(del.find(r => r.args?.always_ask)?.args.push, [{ op: "delete", ref: "refs/heads/x" }]);
  // The repository is named as Rust names it from the push: with no query and no closing slash.
  const odd = declare({ op: "push", dir: "repo", args: { url: `${gh}/?a=1`, delete: true, remoteRef: "refs/heads/x" } }, "/files", "c");
  assert.equal(odd.find(r => r.args?.always_ask)?.args.url, `${gh}/force-push`);
  // A call the tool refuses raises no card for it.
  const unnamed = declare({ op: "push", dir: "repo", args: { url: gh, delete: true, ref: "x" } }, "/files", "c");
  assert.ok(!unnamed.some(r => r.args?.always_ask === true), JSON.stringify(unnamed));
  assert.ok(del.some(r => JSON.stringify(r).includes("force-push") && r.verb === "call"), JSON.stringify(del));
  const local = declare({ op: "commit", dir: "/files/repo", args: {} }, "/files", "c");
  assert.deepEqual(local.map(r => r.verb), ["read", "write"]);
  assert.deepEqual(declare({ op: "log", dir: 5 }, "/files", "c"), []);
  // The declaration and the call name the same folder: a leading `@` is part of the name to both.
  const at = declare({ op: "commit", dir: "@repo", args: {} }, "/files", "c");
  assert.ok(at.every(r => r.path === "/fs/files/@repo"), JSON.stringify(at));
});

test("asks_for_the_folder_so_one_answer_covers_every_file_it_writes", () => {
  const { declare } = m.declarationOf("git");
  const reqs = declare({ op: "clone", dir: "repo", args: {} }, "/files", "c");
  assert.deepEqual(reqs, [
    { verb: "read", path: "/fs/files/repo", args: { folder: true, op: "clone" } },
    { verb: "write", path: "/fs/files/repo", args: { folder: true, op: "clone" } },
  ]);
  // An op that is not a command is not shown on the card.
  const odd = declare({ op: "rm -rf", dir: "repo" }, "/files", "c");
  assert.deepEqual(odd.map(r => r.args), [{ folder: true }, { folder: true }]);
  // A force push still declares its own always-ask request: a folder permission does not answer it.
  const url = "https://github.com/o/r.git";
  const forced = declare({ op: "push", dir: "repo", args: { url, remoteRef: "refs/heads/x", force: true } }, "/files", "c");
  assert.ok(forced.some(r => r.args?.folder) && forced.some(r => r.args?.always_ask), JSON.stringify(forced));
});

/** The commits in the ancestry header of the last push the server got, as `[id, parents]`. */
function provenBy(header) {
  let raw = Buffer.from(header, "base64");
  const out = [];
  while (raw.length > 0) {
    const nul = raw.indexOf(0);
    const end = nul + 1 + Number(raw.subarray("commit ".length, nul).toString());
    const whole = raw.subarray(0, end);
    const parents = [...whole.subarray(nul + 1).toString().matchAll(/^parent (\w+)$/gm)].map(p => p[1]);
    out.push([createHash("sha1").update(whole).digest("hex"), parents]);
    raw = raw.subarray(end);
  }
  return out;
}

// The loopback server stands in for egress, which reads the header and does not send it on.
test("a_push_carries_the_commits_that_prove_it_a_fast_forward", async () => {
  const dir = fresh();
  await run("clone", dir, { url });
  const old = (await server.refs("demo")).get("refs/heads/main");
  const commits = [];
  await run("branch", dir, { ref: "ff", checkout: true });
  for (const name of ["ff1", "ff2"]) {
    fs.writeFileSync(path.join(dir, name), name);
    await run("add", dir, { filepath: name });
    commits.push((await run("commit", dir, { message: name })).value);
  }
  const sent = () => server.requests.filter(r => r.url.endsWith("/git-receive-pack")).at(-1).headers["x-pidroid-git-ancestry"];
  // A new branch replaces nothing, so there is nothing to prove.
  assert.equal((await run("push", dir, { ref: "ff", url })).isError, false);
  assert.equal(sent(), undefined);
  // `main` moves onto commits the remote has: the pack is empty, the header is the proof.
  assert.equal((await run("push", dir, { ref: "ff", remoteRef: "refs/heads/main", url })).isError, false);
  assert.deepEqual(provenBy(sent()), [
    [commits[0], [old]],
    [commits[1], [commits[0]]],
  ]);
  // A forced push claims nothing.
  assert.equal((await run("push", dir, { ref: "main", remoteRef: "refs/heads/main", url, force: true })).isError, false);
  assert.equal(sent(), undefined);
});

test("the_search_for_a_fast_forwards_commits_ends", async () => {
  let reads = 0;
  const oid = i => i.toString(16).padStart(40, "0");
  // A history without end: commit `i` is a child of `i + 1`.
  const git = {
    readObject: async ({ oid: id }) => {
      reads++;
      return { type: "commit", object: Buffer.from(`tree ${oid(0)}\nparent ${oid(parseInt(id, 16) + 1)}\n\nx\n`) };
    },
  };
  const repo = { fs: {}, dir: "/", cache: {} };
  assert.equal(provenBy(await m.ancestry(git, repo, oid(6), oid(1), 5)).length, 5);
  reads = 0;
  assert.equal(await m.ancestry(git, repo, oid(7), oid(1), 5), undefined);
  assert.equal(reads, 5);
  reads = 0;
  assert.equal(await m.ancestry(git, repo, "f".repeat(40), oid(1)), undefined);
  assert.equal(reads, 10_000);
});

test("a_force_push_or_delete_says_which_branch_on_its_card", () => {
  const { agentSays } = m.declarationOf("git");
  const says = extra => agentSays({ op: "push", dir: "repo", args: { url: "https://github.com/o/r.git", ...extra } });
  assert.equal(says({ force: true, ref: "a", remoteRef: "refs/heads/b" }), "Force push to branch b");
  assert.equal(says({ delete: true, remoteRef: "refs/heads/x" }), "Delete remote branch x");
  assert.equal(says({ delete: true, remoteRef: "refs/tags/v1" }), "Delete remote tag v1");
  assert.equal(says({ ref: "a" }), undefined);
  assert.equal(agentSays({ op: "commit", dir: "repo", args: { force: true } }), undefined);
});

// Every way of pushing somewhere or something other than what the card names is refused before anything is sent.
test("a_destructive_push_the_card_could_not_name_is_refused", async () => {
  const dir = fresh();
  await run("clone", dir, { url });
  const head = (await server.refs("demo")).get("refs/heads/main");
  await run("branch", dir, { ref: "victim", checkout: true });
  await run("push", dir, { ref: "victim", url });
  const ref = "refs/heads/victim";
  const credentials = url.replace("://", "://a:b@");
  for (const args of [
    { url: "", remoteRef: ref, delete: true },
    { url: credentials, remoteRef: ref, delete: true },
    { url: "git.test:x/../demo.git", remoteRef: ref, delete: true },
    { url: "https://git.test:x/../demo.git", remoteRef: ref, delete: true },
    { url: "git@github.com:o/demo.git", remoteRef: ref, delete: true },
    { url, delete: true, ref: "victim" },
    { url, force: true, ref: "victim" },
    { url, delete: true, remoteRef: "victim" },
    { url, remoteRef: ref, delete: true, corsProxy: server.url },
    { url, remoteRef: `${ref}\0zzz`, delete: true },
  ]) {
    const r = await run("push", dir, args);
    assert.ok(r.isError, `${JSON.stringify(args)}: ${r.text}`);
  }
  assert.equal((await server.refs("demo")).get(ref), head);
  assert.equal((await run("push", dir, { url, remoteRef: ref, delete: true })).isError, false);
  assert.equal((await server.refs("demo")).has(ref), false);
});

// isomorphic-git looks a name the remote lacks up as `refs/heads/<name>` too, so a ref literally named
// `refs/heads/x` answers for a missing `x`.
test("a_destructive_push_that_resolves_to_another_ref_is_refused", async () => {
  const dir = fresh();
  await run("clone", dir, { url });
  await run("branch", dir, { ref: "decoy", checkout: true });
  const odd = "refs/heads/refs/heads/gone";
  assert.equal((await run("push", dir, { ref: "decoy", url, remoteRef: odd })).isError, false);
  assert.ok((await server.refs("demo")).has(odd), "the oddly named ref exists");
  for (const extra of [{ delete: true }, { force: true }]) {
    const r = await run("push", dir, { ref: "decoy", url, remoteRef: "refs/heads/gone", ...extra });
    assert.ok(r.isError && r.text.includes("refs/heads/gone"), r.text);
  }
  assert.ok((await server.refs("demo")).has(odd));
});

test("a_cors_proxy_in_the_repository_config_is_ignored", async () => {
  const dir = fresh();
  await run("clone", dir, { url });
  await run("setConfig", dir, { path: "http.corsProxy", value: "http://127.0.0.1:9" });
  assert.equal((await run("fetch", dir, { url })).isError, false);
  await run("branch", dir, { ref: "proxied", checkout: true });
  const pushed = await run("push", dir, { ref: "proxied", url });
  assert.equal(pushed.isError, false, pushed.text);
});

test("results_are_declared_untrusted_content", () => {
  assert.equal(m.toolTraits("git").untrustedContent, true);
});

test("an_at_prefixed_dir_is_the_folder_the_card_names", async () => {
  // The `@` is part of the folder's name, as `read` and `write` take a path: the call makes and names that folder.
  const dir = fresh();
  const rel = `@${path.basename(dir)}`;
  const [{ path: card }] = m.declarationOf("git").declare({ op: "init", dir: rel, args: {} }, "/files", "c");
  assert.equal(card, `/fs/files/${rel}`);
  assert.equal((await run("clone", rel, { url })).isError, false);
  assert.ok(!fs.existsSync(path.join(dir, "README.md")));
});

test("a_github_push_refused_with_401_says_to_save_the_token", async () => {
  const dir = fresh();
  await run("clone", dir, { url });
  const real = globalThis.fetch;
  globalThis.fetch = async () => new Response("denied", { status: 401, statusText: "Unauthorized" });
  try {
    const r = await run("push", dir, { ref: "main", url: "https://github.com/o/demo.git" });
    assert.ok(r.isError);
    assert.match(r.text, /Settings → Secrets/);
    const other = await run("push", dir, { ref: "main", url: "https://example.com/o/demo.git" });
    assert.ok(other.isError && !/Settings/.test(other.text), other.text);
  } finally {
    globalThis.fetch = real;
  }
});

test("truthy_force_and_delete_values_are_gated_like_true", async () => {
  const { declare } = m.declarationOf("git");
  const u = "https://github.com/o/r.git";
  for (const extra of [{ force: 1 }, { force: "yes" }, { delete: "true" }, { delete: 1 }]) {
    const reqs = declare({ op: "push", dir: "repo", args: { url: u, remoteRef: "refs/heads/main", ...extra } }, "/files", "c");
    assert.ok(reqs.some(r => JSON.stringify(r).includes("force-push")), JSON.stringify(extra));
    const dir = fresh();
    await run("clone", dir, { url });
    const r = await run("push", dir, { ref: "main", ...extra });
    assert.ok(r.isError && r.text.includes("url"), JSON.stringify(extra));
  }
});

test("clone_into_a_file_refuses_and_keeps_the_file", async () => {
  const f = fresh();
  fs.writeFileSync(f, "mine");
  const r = await run("clone", f, { url });
  assert.ok(r.isError && r.text.includes("not a folder"));
  assert.equal(fs.readFileSync(f, "utf8"), "mine");
});

// The file system has no symlinks: a symlink is a plain file holding its target, and `add` keeps its mode (120000), as
// git does with `core.symlinks` false.
test("add_keeps_a_symlink_entry_that_is_a_plain_file", async () => {
  const dir = fresh();
  assert.equal((await run("init", dir, { defaultBranch: "main" })).isError, false);
  fs.writeFileSync(path.join(dir, "a.txt"), "a\n");
  fs.writeFileSync(path.join(dir, "link"), "a.txt");
  assert.equal((await run("add", dir, { filepath: "a.txt" })).isError, false);
  const oid = (await run("writeBlob", dir, { blob: Array.from(new TextEncoder().encode("a.txt")) })).value;
  assert.equal((await run("updateIndex", dir, { filepath: "link", oid, mode: 0o120000, add: true })).isError, false);
  fs.writeFileSync(path.join(dir, "link"), "b.txt");
  assert.equal((await run("add", dir, { filepath: "." })).isError, false);
  const commit = (await run("commit", dir, { message: "m" })).value;
  const tree = (await run("readTree", dir, { oid: commit })).value.tree;
  const link = tree.find(e => e.path === "link");
  assert.equal(link.mode, "120000");
  assert.equal((await run("readBlob", dir, { oid: link.oid })).value.blob.text, "b.txt");
});

// Pull requests are the `github` built-in's. A call written for PiDroid 2.2.0 is told so before anything is sent.
test("pull_request_calls_are_refused_before_anything_and_raise_no_card", async () => {
  const dir = fresh();
  await run("clone", dir, { url });
  await run("branch", dir, { ref: "old", checkout: true });
  for (const [op, args] of [
    ["push", { ref: "old", url, pullRequest: { title: "T" } }],
    ["updatePullRequest", { url, number: 1, title: "T" }],
  ]) {
    const r = await run(op, dir, args);
    assert.ok(r.isError && r.text.includes("`github` tool"), r.text);
    assert.deepEqual(m.declarationOf("git").declare({ op, dir, args }, "/files", "c"), []);
  }
  assert.equal((await server.refs("demo")).has("refs/heads/old"), false);
});

/** Commits `name` to the loopback server's `demo` repository through a clone of its own. */
async function pushUpstream(name) {
  const dir = fresh();
  await run("clone", dir, { url });
  fs.writeFileSync(path.join(dir, name), `${name}\n`);
  await run("add", dir, { filepath: name });
  await run("commit", dir, { message: name });
  const pushed = await run("push", dir, { url });
  assert.equal(pushed.isError, false, pushed.text);
  return (await run("resolveRef", dir, { ref: "HEAD" })).value;
}

/** Runs `body` with a `fetch` whose upload-pack response stops short of its end by calling `end`. */
async function withCutFetch(end, body) {
  const real = globalThis.fetch;
  globalThis.fetch = async (input, init) => {
    const res = await real(input, init);
    if (init?.method !== "POST" || !String(input).endsWith("/git-upload-pack")) return res;
    const bytes = new Uint8Array(await res.arrayBuffer());
    let sent = false;
    const stream = new ReadableStream({
      pull(c) {
        if (!sent) {
          sent = true;
          c.enqueue(bytes.subarray(0, bytes.length - 100));
          return undefined;
        }
        return end(c);
      },
    });
    return new Response(stream, { status: res.status, headers: res.headers });
  };
  try {
    return await body();
  } finally {
    globalThis.fetch = real;
  }
}

/** What an interrupted fetch must leave as it found it. */
function fetchState(dir) {
  const git = path.join(dir, ".git");
  const read = p => (fs.existsSync(path.join(git, p)) ? fs.readFileSync(path.join(git, p), "utf8") : null);
  return {
    shallow: read("shallow"),
    originMain: read("refs/remotes/origin/main"),
    packs: fs.readdirSync(path.join(git, "objects/pack")).sort(),
  };
}

for (const op of ["fetch", "pull", "fastForward"]) {
  test(`an_interrupted_${op}_leaves_the_repository_as_it_was_and_can_be_retried`, async () => {
    const dir = fresh();
    await run("clone", dir, { url });
    const tip = await pushUpstream(`${op}-cut`);
    const before = fetchState(dir);
    const r = await withCutFetch(c => c.error(new Error("connection lost")), () => run(op, dir, { url, ref: "main" }));
    assert.equal(r.isError, true, r.text);
    assert.match(r.text, /connection lost/);
    assert.deepEqual(fetchState(dir), before);
    const again = await run("fetch", dir, { url, ref: "main", depth: 1 });
    assert.equal(again.isError, false, again.text);
    assert.equal((await run("readCommit", dir, { oid: tip })).isError, false);
  });
}

test("a_cancelled_fetch_leaves_the_repository_as_it_was", async () => {
  const dir = fresh();
  await run("clone", dir, { url });
  await pushUpstream("fetch-cancelled");
  const before = fetchState(dir);
  const abort = new AbortController();
  const context = m.withAbortSignal(abort.signal, m.BACKGROUND_CONTEXT);
  await assert.rejects(
    withCutFetch(
      async c => {
        // Once the fetch has moved the remote branch, so there is something to put back.
        while (fetchState(dir).originMain === before.originMain) await new Promise(r => setTimeout(r, 5));
        abort.abort(new Error("cancelled"));
        c.error(abort.signal.reason);
      },
      () => run("fetch", dir, { url, ref: "main" }, context),
    ),
  );
  assert.deepEqual(fetchState(dir), before);
});

test("a_cancelled_clone_leaves_no_folder", async () => {
  const dir = fresh();
  const abort = new AbortController();
  const context = m.withAbortSignal(abort.signal, m.BACKGROUND_CONTEXT);
  await assert.rejects(
    withCutFetch(
      c => {
        abort.abort(new Error("cancelled"));
        c.error(abort.signal.reason);
      },
      () => run("clone", dir, { url }, context),
    ),
  );
  assert.equal(fs.existsSync(dir), false);
});

test("a_fetch_cancelled_while_indexing_leaves_no_pack_and_the_old_boundary", async () => {
  const dir = fresh();
  await run("clone", dir, { url });
  await pushUpstream("indexing-cancelled");
  const before = fetchState(dir);
  const abort = new AbortController();
  const context = m.withAbortSignal(abort.signal, m.BACKGROUND_CONTEXT);
  // Cancels as soon as the fetch has written its pack, which leaves indexing it.
  let during;
  const watched = Object.create(env);
  watched.writeFile = async (file, data, ctx) => {
    const written = await env.writeFile(file, data, ctx);
    if (file.endsWith(".pack")) {
      during = fetchState(dir);
      abort.abort(new Error("cancelled"));
    }
    return written;
  };
  await assert.rejects(run("fetch", dir, { url, ref: "main", depth: 1 }, context, watched));
  assert.notEqual(during.shallow, before.shallow);
  assert.ok(during.packs.length > before.packs.length);
  assert.deepEqual(fetchState(dir), before);
});

test("an_interrupted_pruning_fetch_restores_a_ref_that_a_folder_of_refs_replaced", async () => {
  const dir = fresh();
  await run("clone", dir, { url });
  const upstream = fresh();
  await run("clone", upstream, { url });
  await run("branch", upstream, { ref: "topic", checkout: true });
  await run("push", upstream, { url });
  await run("fetch", dir, { url, singleBranch: false });
  const read = () => fs.readFileSync(path.join(dir, ".git/refs/remotes/origin/topic"), "utf8");
  const before = read();
  // The remote replaces `topic` with a branch under `topic/`.
  const removed = await run("push", upstream, { url, ref: "topic", remoteRef: "refs/heads/topic", delete: true });
  assert.equal(removed.isError, false, removed.text);
  await run("checkout", upstream, { ref: "main" });
  await run("deleteBranch", upstream, { ref: "topic" });
  await run("branch", upstream, { ref: "topic/two", checkout: true });
  fs.writeFileSync(path.join(upstream, "topic-two"), "two\n");
  await run("add", upstream, { filepath: "topic-two" });
  await run("commit", upstream, { message: "two" });
  const pushed = await run("push", upstream, { url });
  assert.equal(pushed.isError, false, pushed.text);
  const r = await withCutFetch(c => c.error(new Error("connection lost")), () =>
    run("fetch", dir, { url, singleBranch: false, prune: true }));
  assert.equal(r.isError, true, r.text);
  assert.doesNotMatch(r.text, /could not be undone/);
  assert.equal(read(), before);
});
