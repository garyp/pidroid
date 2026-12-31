// The `git` built-in: isomorphic-git over a Node-backed `ExecutionEnv` (real directories in a temp folder) and a
// loopback `git http-backend` server.
import test, { after } from "node:test";
import { boundOutput } from "@earendil-works/chord/output";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { execFileSync } from "node:child_process";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installNativeBytes } from "./native-bytes.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";
import { startGitServer } from "./fixtures/git-server.mjs";
import { checkStructured } from "./structured.mjs";

installFakeHost();
installNativeBytes();
useHost({});
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "git-tool-"));
// Built as the agent is, so isomorphic-git has its patches.
await bundleNode({
  agent: true,
  nodeExternal: true,
  contents: [
    'export { Git, permissions } from "./src/builtins/git/index.ts";',
    'export { computedDeclaration } from "./src/computed-permissions.ts";',
    'export { default as pkg } from "./src/builtins/git/package.json";',
    'export { describeDerived } from "./src/derived.ts";',
    'export { NodeExecutionEnv } from "@earendil-works/pi-durable/env/node";',
    'export { BACKGROUND_CONTEXT, withAbortSignal } from "@earendil-works/chord/context";',
    'export { default as builtin } from "./src/builtins/git/index.ts";',
    'export { installBuiltin } from "./src/core/install.ts";',
    'export { Harness, MemoryStorage, ToolResultEntry, createRegistry } from "@earendil-works/pi-durable";',
    'export { createCodemodeExtension } from "@earendil-works/pi-durable/codemode";',
    'export { InlineCodemodeSandbox } from "@earendil-works/pi-codemode";',
    'export { createModels } from "@earendil-works/pi-ai/models";',
    'export { fauxAssistantMessage, fauxProvider, fauxToolCall } from "@earendil-works/pi-ai/providers/faux";',
  ].join("\n"),
  out: path.join(tmp, "git.mjs"),
  // It bundles the codemode sandbox, which holds the prelude.
  unchecked: true,
});
const m = await import(pathToFileURL(path.join(tmp, "git.mjs")).href);
const tool = m.Git.tools.find(t => t.name === "git");
// The declaration as `installBuiltin` makes it from the built-in's export and manifest.
const declaration = m.computedDeclaration("git", "git", m.permissions.git, m.pkg.pidroid.declares.git);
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
  const isError = res.isError === true;
  // An error carries no object: a script's call rejects with the text.
  if (isError) assert.equal(res.structuredOutput, undefined);
  const structured = isError ? undefined : checkStructured(tool, res.structuredOutput);
  return { text, value, structured, isError };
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

test("capabilities_name_the_directory_and_the_remote", async () => {
  const { declare } = declaration;
  const gh = "https://github.com/o/r.git";
  const nets = reqs => reqs.filter(r => r.path.startsWith("/net/")).map(r => `${r.verb} ${r.args.method} ${r.args.url}`);
  const push = await declare({ op: "push", dir: "repo", args: { url: gh } }, "/files", "c");
  assert.ok(push.some(r => r.verb === "write" && r.path === "/fs/files/repo"), JSON.stringify(push));
  assert.ok(push.some(r => r.verb === "read" && r.path === "/fs/files/repo"), JSON.stringify(push));
  assert.deepEqual(nets(push), [
    `read GET ${gh}/info/refs?service=git-receive-pack`,
    `call POST ${gh}/git-receive-pack`,
  ]);
  assert.ok(!push.some(r => r.path === "/net/https/com.github/"), "no origin-wide request");
  for (const op of ["clone", "fetch", "pull", "getRemoteInfo", "listServerRefs"]) {
    const reqs = await declare({ op, dir: "repo", args: { url: gh } }, "/files", "c");
    assert.deepEqual(nets(reqs), [
      `read GET ${gh}/info/refs?service=git-upload-pack`,
      `call POST ${gh}/git-upload-pack`,
    ], op);
  }
  assert.deepEqual(nets(await declare({ op: "addRemote", dir: "repo", args: { url: gh, remote: "o" } }, "/files", "c")), []);
  const forced = await declare({ op: "push", dir: "repo", args: { url: gh, remoteRef: "refs/heads/x", force: true } }, "/files", "c");
  const own = reqs => reqs.filter(r => r.path.startsWith("/ext/"));
  const covers = "Every force push to, and delete of, any branch or tag in this repository. Such changes may not be reversible.";
  assert.deepEqual(own(forced), [
    {
      verb: "call",
      path: "/ext/git/force-push/https/github.com/o/r.git",
      args: {
        card: {
          title: "Delete or overwrite branches and tags",
          rows: [["repository", gh], ["branch to overwrite", "x"]],
          covers,
          listed: `Delete or overwrite branches and tags in ${gh}`,
        },
      },
    },
  ]);
  assert.deepEqual(own(push), []);
  const del = await declare({ op: "push", dir: "repo", args: { url: gh, delete: true, remoteRef: "refs/heads/x" } }, "/files", "c");
  assert.deepEqual(own(del)[0].args.card.rows, [["repository", gh], ["branch to delete", "x"]]);
  const tag = await declare({ op: "push", dir: "repo", args: { url: gh, delete: true, remoteRef: "refs/tags/v1" } }, "/files", "c");
  assert.deepEqual(own(tag)[0].args.card.rows, [["repository", gh], ["tag to delete", "v1"]]);
  // The repository is named with no query and no closing slash.
  const odd = await declare({ op: "push", dir: "repo", args: { url: `${gh}/?a=1`, delete: true, remoteRef: "refs/heads/x" } }, "/files", "c");
  assert.equal(own(odd)[0].path, "/ext/git/force-push/https/github.com/o/r.git");
  // The line Settings lists is cut to what a grant's label holds.
  const long = `https://github.com/o/${"r".repeat(300)}.git`;
  const cut = await declare({ op: "push", dir: "repo", args: { url: long, delete: true, remoteRef: "refs/heads/x" } }, "/files", "c");
  const { listed, rows } = own(cut)[0].args.card;
  assert.equal([...listed].length, 200);
  assert.ok(listed.endsWith("\u2026"));
  assert.equal(rows[0][1], long);
  // The paths are the ones the 2.4.0 permissions move to (the shared vectors).
  const vectors = JSON.parse(fs.readFileSync("../core/schema/tests/path-vectors.json", "utf8")).forcePush;
  for (const { repository, path: moved } of vectors) {
    const reqs = await declare({ op: "push", dir: "repo", args: { url: repository, delete: true, remoteRef: "refs/heads/x" } }, "/files", "c");
    assert.equal(own(reqs)[0]?.path, moved, repository);
  }
  // A call the tool refuses raises no card for it.
  const unnamed = await declare({ op: "push", dir: "repo", args: { url: gh, delete: true, ref: "x" } }, "/files", "c");
  assert.deepEqual(own(unnamed), []);
  assert.ok(del.some(r => r.path.startsWith("/ext/git/force-push/") && r.verb === "call"), JSON.stringify(del));
  const local = await declare({ op: "commit", dir: "/files/repo", args: {} }, "/files", "c");
  assert.deepEqual(local.map(r => r.verb), ["read", "write"]);
  assert.deepEqual(await declare({ op: "log", dir: 5 }, "/files", "c"), []);
  // The declaration and the call name the same folder: a leading `@` is part of the name to both.
  const at = await declare({ op: "commit", dir: "@repo", args: {} }, "/files", "c");
  assert.ok(at.every(r => r.path === "/fs/files/@repo"), JSON.stringify(at));
});

test("asks_for_the_folder_so_one_answer_covers_every_file_it_writes", async () => {
  const { declare } = declaration;
  const reqs = await declare({ op: "clone", dir: "repo", args: {} }, "/files", "c");
  assert.deepEqual(reqs, [
    { verb: "read", path: "/fs/files/repo", args: { folder: true, op: "clone" } },
    { verb: "write", path: "/fs/files/repo", args: { folder: true, op: "clone" } },
  ]);
  // An op that is not a command is not shown on the card.
  const odd = await declare({ op: "rm -rf", dir: "repo" }, "/files", "c");
  assert.deepEqual(odd.map(r => r.args), [{ folder: true }, { folder: true }]);
  // A force push still declares its own request: a folder permission does not answer it.
  const url = "https://github.com/o/r.git";
  const forced = await declare({ op: "push", dir: "repo", args: { url, remoteRef: "refs/heads/x", force: true } }, "/files", "c");
  assert.ok(forced.some(r => r.args?.folder) && forced.some(r => r.path.startsWith("/ext/git/")), JSON.stringify(forced));
});

test("a_force_push_to_an_address_the_card_cannot_name_is_refused", async () => {
  const dir = fresh();
  await run("clone", dir, { url });
  const { declare } = declaration;
  for (const at of [`${url}//x`, `${url}/a/b/c/d/e/f/g/h/i/j/k/l/m/n`]) {
    const extra = { url: at, remoteRef: "refs/heads/main", force: true };
    const reqs = await declare({ op: "push", dir: "repo", args: extra }, "/files", "c");
    assert.ok(!reqs.some(r => r.path.startsWith("/ext/")), at);
    const r = await run("push", dir, { ref: "main", ...extra });
    assert.ok(r.isError && /empty part|too deep/.test(r.text), r.text);
  }
});

test("a_force_push_or_delete_says_which_branch_on_its_card", () => {
  const { agentSays } = declaration;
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
    // A name git does not take, and one longer than a card names.
    { url, remoteRef: `${ref}\u00a0zzz`, delete: true },
    { url, remoteRef: `refs/heads/${"x".repeat(300)}`, delete: true },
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
  assert.equal(m.permissions.git.untrustedContent, true);
});

test("an_at_prefixed_dir_is_the_folder_the_card_names", async () => {
  // The `@` is part of the folder's name, as `read` and `write` take a path: the call makes and names that folder.
  const dir = fresh();
  const rel = `@${path.basename(dir)}`;
  const [{ path: card }] = await declaration.declare({ op: "init", dir: rel, args: {} }, "/files", "c");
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
  const { declare } = declaration;
  const u = "https://github.com/o/r.git";
  for (const extra of [{ force: 1 }, { force: "yes" }, { delete: "true" }, { delete: 1 }]) {
    const reqs = await declare({ op: "push", dir: "repo", args: { url: u, remoteRef: "refs/heads/main", ...extra } }, "/files", "c");
    assert.ok(reqs.some(r => r.path.startsWith("/ext/git/force-push/")), JSON.stringify(extra));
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
    assert.deepEqual(await declaration.declare({ op, dir, args }, "/files", "c"), []);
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

for (const [first, second] of [["fetch", "fetch"], ["pull", "fetch"], ["fastForward", "fetch"]]) {
  test(`a_${first}_and_a_${second}_at_once_both_keep_their_shallow_boundary`, async () => {
    const dir = fresh();
    await run("clone", dir, { url });
    // `main` and another branch, each two commits on.
    const other = `beside-${first}`;
    const refs = ["main", other];
    const work = fresh();
    await run("clone", work, { url });
    for (const ref of refs) {
      if (ref !== "main") await run("branch", work, { ref, checkout: true });
      for (const i of [1, 2]) await run("commit", work, { message: `${ref} ${i}` });
      const pushed = await run("push", work, { url, ref });
      assert.equal(pushed.isError, false, pushed.text);
    }
    // An answer that takes a while, so that the other call gets as far as it can meanwhile.
    const real = globalThis.fetch;
    globalThis.fetch = async (input, init) => {
      const res = await real(input, init);
      if (init?.method === "POST") await new Promise(resolve => setTimeout(resolve, 200));
      return res;
    };
    try {
      const done = await Promise.all([first, second].map((op, i) => run(op, dir, { url, ref: refs[i], singleBranch: true, ...(op === "fetch" ? { depth: 1 } : {}) })));
      for (const r of done) assert.equal(r.isError, false, r.text);
    } finally {
      globalThis.fetch = real;
    }
    execFileSync("git", ["-C", dir, "fsck", "--full"], { stdio: "pipe" });
    for (const ref of refs) {
      const log = await run("log", dir, { ref: `refs/remotes/origin/${ref}` });
      assert.equal(log.isError, false, log.text);
    }
  });
}

test("a_fetch_that_waits_for_another_can_be_stopped_and_a_failed_one_lets_the_next_go", async () => {
  const dir = fresh();
  await run("clone", dir, { url });
  await pushUpstream("fetch-turns");
  const args = { url, ref: "main", depth: 1 };
  /** A fetch, and when it starts to wait. */
  const queue = context => {
    let done;
    const waits = new Promise(resolve => {
      const details = async v => void (v.phase === "Waiting for another git download to finish" && resolve());
      done = tool.execute({ op: "fetch", dir, args }, { env, details }, context);
    });
    return { done, waits };
  };
  const real = globalThis.fetch;
  let next;
  const first = await withCutFetch(
    async c => {
      // Only the first fetch is cut off.
      globalThis.fetch = real;
      const abort = new AbortController();
      const stopped = queue(m.withAbortSignal(abort.signal, m.BACKGROUND_CONTEXT));
      await stopped.waits;
      abort.abort(new Error("stopped"));
      // It ends while the first fetch still has its turn.
      await assert.rejects(stopped.done, /stopped/);
      next = queue({});
      await next.waits;
      c.error(new Error("connection lost"));
    },
    () => run("fetch", dir, args),
  );
  assert.match(first.text, /connection lost/);
  assert.notEqual((await next.done).isError, true);
  execFileSync("git", ["-C", dir, "fsck", "--full"], { stdio: "pipe" });
});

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
        // The fetch has taken the first part of the pack.
        assert.deepEqual(fetchState(dir), before);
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
  // Cancels as soon as the fetch has written its pack, which leaves its index.
  let during;
  const watched = Object.create(env);
  watched.writeFile = async (file, data, ctx) => {
    const written = await env.writeFile(file, data, ctx);
    if (path.basename(file).startsWith("tmp_pack_")) {
      during = fetchState(dir);
      abort.abort(new Error("cancelled"));
    }
    return written;
  };
  await assert.rejects(run("fetch", dir, { url, ref: "main", depth: 1 }, context, watched));
  assert.equal(during.shallow, before.shallow);
  assert.equal(during.originMain, before.originMain);
  assert.ok(during.packs.length > before.packs.length);
  assert.deepEqual(fetchState(dir), before);
});

test("an_interrupted_pruning_fetch_keeps_a_ref_that_a_folder_of_refs_would_replace", async () => {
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
  assert.equal(read(), before);
});

test("a_folder_of_too_many_files_is_named", async () => {
  const rest = " has more than 3,000 files. That is too large for git stash in PiDroid. Other git commands still work.";
  for (const [folder, named] of [["", "The top folder of this repository"], ["a/b/", "The folder a/b"]]) {
    const dir = fresh();
    fs.mkdirSync(path.join(dir, folder), { recursive: true });
    for (let i = 0; i <= 3000; i++) fs.writeFileSync(path.join(dir, folder, `f${i}`), "");
    const real = (...args) => execFileSync("git", ["-c", "user.name=T", "-c", "user.email=t@e", ...args], { cwd: dir });
    real("init", "-q");
    real("add", "-A");
    real("commit", "-q", "-m", "wide");
    const r = await run("stash", dir, { op: "push" });
    assert.equal(r.isError, true, r.text);
    assert.ok(r.text.includes(named + rest), r.text);
  }
});

// --- what a script and the model get --------------------------------------------------------------------------------------

/** A clone of `demo` with a branch, two commits by two authors, an uncommitted change and an untracked file. */
async function workedRepo() {
  const dir = fresh();
  await run("clone", dir, { url });
  await run("branch", dir, { ref: "topic", checkout: true });
  fs.mkdirSync(path.join(dir, "src"));
  fs.writeFileSync(path.join(dir, "src/app.js"), "export const n = 1;\n");
  await run("add", dir, { filepath: "src/app.js" });
  await run("commit", dir, { message: "Add the app", author: { name: "Ann", email: "ann@example.com" } });
  fs.writeFileSync(path.join(dir, "src/app.js"), "export const n = 2;\n");
  await run("add", dir, { filepath: "src/app.js" });
  await run("commit", dir, { message: "Count to two" });
  fs.writeFileSync(path.join(dir, "README.md"), "# demo\nchanged\n");
  fs.writeFileSync(path.join(dir, "notes.txt"), "new\n");
  return dir;
}

test("every_success_path_returns_the_value_beside_whether_it_is_cut", async () => {
  const dir = await workedRepo();
  const whole = async (op, args, on = dir) => {
    const r = await run(op, on, args);
    assert.equal(r.isError, false, r.text);
    assert.deepEqual(r.structured, { result: JSON.parse(r.text), truncated: false }, op);
    return r.structured.result;
  };
  assert.equal(await whole("currentBranch"), "topic");
  assert.deepEqual(await whole("listBranches"), ["main", "topic"]);
  assert.equal(await whole("status", { filepath: "notes.txt" }), "*added");
  // Commands that return nothing, and a clone that wrote every file.
  assert.equal(await whole("add", { filepath: "notes.txt" }), null);
  assert.equal(await whole("remove", { filepath: "notes.txt" }), null);
  assert.equal(await whole("tag", { ref: "v1" }), null);
  assert.equal(await whole("init", { defaultBranch: "main" }, fresh()), null);
  assert.equal(await whole("clone", { url }, fresh()), null);
  assert.equal(await whole("clone", { url, noCheckout: true }, fresh()), null);
  const packs = path.join(dir, ".git/objects/pack");
  const pack = fs.readdirSync(packs).find(name => name.endsWith(".pack"));
  fs.copyFileSync(path.join(packs, pack), path.join(dir, "copy.pack"));
  assert.equal(typeof (await whole("indexPack", { filepath: "copy.pack" })).objects, "number");
});

/** `text` as Pi Durable gives it to the model: the head, within 50 KB and 2,000 lines. */
const atDurableCut = text => boundOutput(text, { maxBytes: 50 * 1024, maxLines: 2000, retain: "head" }).text;

test("a_result_over_the_cap_is_left_out_and_says_how_to_ask_for_less", async () => {
  const dir = fresh();
  await run("clone", dir, { url });
  fs.writeFileSync(path.join(dir, "big.txt"), "x".repeat(300 * 1024));
  await run("add", dir, { filepath: "big.txt" });
  await run("commit", dir, { message: "big" });
  const oid = (await run("resolveRef", dir, { ref: "HEAD" })).value;
  const blob = await run("readBlob", dir, { oid, filepath: "big.txt" });
  assert.ok(tool.description.includes("In code mode, no `result` with `truncated: true` means it was too big: ask for less."));
  assert.deepEqual(blob.structured, { truncated: true, note: "`result` is absent: the file is 307200 bytes, and `result` holds at most 262144. For a file of the work tree, read it in parts with `read` or search it with `grep`." });
  assert.match(blob.text, /\[truncated: the file is 307200 bytes; only the first 262144 bytes of the result are shown\. .*`grep`/);
  await run("commit", dir, { message: "m".repeat(200 * 1024) });
  const log = await run("log", dir);
  assert.equal(log.structured.truncated, true);
  assert.match(log.structured.note, /^`result` is absent: the result is \d+ bytes.*Pass a smaller `depth`/);
  assert.match(log.text, /shown\. Pass a smaller `depth`/);
  // What the model reads of each, after Pi Durable's cut at its default limits.
  for (const [text, hint] of [[blob.text, "`grep`"], [log.text, "Pass a smaller `depth`"]]) {
    const seen = atDurableCut(text);
    assert.ok(seen.includes(hint), seen.slice(0, 300));
    assert.ok(seen.length > 40 * 1024, `the start of the result is kept, not only the note: ${seen.length}`);
  }
});

test("a_commit_with_a_malformed_timestamp_is_read_with_null_for_it", async () => {
  const dir = fresh();
  await run("clone", dir, { url });
  const tree = (await run("readCommit", dir, { oid: (await run("resolveRef", dir, { ref: "HEAD" })).value })).value.commit.tree;
  const commit = `tree ${tree}\nauthor a <b@c> x +0000\ncommitter a <b@c> x +0000\n\nodd\n`;
  const oid = execFileSync("git", ["hash-object", "-t", "commit", "-w", "--stdin", "--literally"], { cwd: dir, input: commit }).toString().trim();
  await run("writeRef", dir, { ref: "refs/heads/main", value: oid, force: true });
  for (const [op, args] of [["readCommit", { oid }], ["log", { depth: 1 }]]) {
    const r = await run(op, dir, args);
    assert.equal(r.isError, false, r.text);
    assert.deepEqual(r.structured, { result: JSON.parse(r.text), truncated: false }, op);
    assert.equal([r.structured.result].flat()[0].commit.author.timestamp, null);
  }
});

test("a_log_of_only_the_newest_commits_says_it_is_truncated", async () => {
  const dir = fresh();
  await run("clone", dir, { url });
  let parent = (await run("resolveRef", dir, { ref: "HEAD" })).value;
  const tree = (await run("readCommit", dir, { oid: parent })).value.commit.tree;
  const who = { name: "a", email: "a@b", timestamp: 1, timezoneOffset: 0 };
  // One more than `log` gives unasked, short enough to stay under the cap on the text.
  for (let i = 0; i < 1000; i++) {
    parent = (await run("writeCommit", dir, { commit: { tree, parent: [parent], author: who, committer: who, message: "c" } })).value;
  }
  await run("writeRef", dir, { ref: "refs/heads/main", value: parent, force: true });
  const log = await run("log", dir);
  assert.match(log.text, /Only the newest 1,000 commits/);
  assert.equal(log.structured.truncated, true);
  const asked = await run("log", dir, { depth: 5 });
  assert.deepEqual([asked.structured.result.length, asked.structured.truncated], [5, false]);
});

/** Runs one model turn that makes the call `name(args)`, the built-in installed; returns the result's text. */
async function turn(name, args) {
  // The built-in's gate asks the host about each call; this one allows it.
  useHost({
    broker_check: async () => [JSON.stringify({ verdict: "allow", lease: "lease-1" }), []],
    broker_task_ended: async () => ["{}", []],
  });
  const wasm = await WebAssembly.compile(fs.readFileSync("node_modules/quickjs-wasi/quickjs.wasm"));
  const faux = m.fauxProvider({ provider: "faux", models: [{ id: "m" }] });
  const models = m.createModels();
  models.setProvider(faux.provider);
  faux.setResponses([
    m.fauxAssistantMessage([m.fauxToolCall(name, args, { id: "call_0" })], { stopReason: "toolUse" }),
    m.fauxAssistantMessage("done"),
  ]);
  const registry = m.createRegistry();
  registry.install(m.createCodemodeExtension({ sandbox: new m.InlineCodemodeSandbox({ wasm }), models: false }));
  m.installBuiltin(registry, "git", m.pkg, m.builtin);
  const ctx = m.BACKGROUND_CONTEXT;
  const harness = await m.Harness.open(new m.MemoryStorage(), { models, registry, env: () => env }, ctx);
  try {
    const conversation = await harness.createConversation(
      // `git` offered directly, as it is once `tool_search` has loaded it.
      { ownership: { kind: "ownerless" }, agent: { model: { provider: "faux", modelId: "m" }, modelTools: [tool, { name: "codemode" }] } },
      ctx,
    );
    const done = await (await conversation.submit({ type: "input", content: "go" }, ctx)).wait(ctx);
    assert.equal(done.status, "done", JSON.stringify(done));
    const page = await conversation.entries({ order: "ascending" }, 100, undefined, ctx);
    const [result] = page.items.filter(e => m.ToolResultEntry.is(e)).flatMap(e => e.model ?? []);
    const text = result.content.map(b => b.text ?? "").join("");
    assert.notEqual(result.isError, true, text);
    return text;
  } finally {
    await harness.close(ctx);
  }
}

test("a_code_mode_script_reads_fields_of_git_results", async () => {
  const dir = await workedRepo();
  const out = await turn("codemode", {
    code: `
      const dir = ${JSON.stringify(dir)};
      const git = async (op, args) => (await tools.git({ op, dir, args })).result;
      const log = await git("log", { depth: 2 });
      text(log.map(c => c.commit.author.name + ": " + c.commit.message.trim()).join("; "));
      const changed = (await git("statusMatrix")).filter(([, head, workdir]) => head !== workdir).map(([path]) => path);
      text("changed " + changed.join(","));
      const blob = await git("readBlob", { oid: log[0].oid, filepath: "src/app.js" });
      text(blob.blob.text.trim());
      text("tagged " + JSON.stringify(await tools.git({ op: "tag", dir, args: { ref: "v9" } })));
    `,
  });
  assert.match(out, /PiDroid agent: Count to two; Ann: Add the app/);
  assert.match(out, /changed README\.md,notes\.txt/);
  assert.match(out, /export const n = 2;/);
  assert.match(out, /tagged \{"result":null,"truncated":false\}/);
});
