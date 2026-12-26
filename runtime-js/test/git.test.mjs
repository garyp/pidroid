// The `git` built-in: isomorphic-git over a Node-backed `ExecutionEnv` (real directories in a temp folder) and a
// loopback `git http-backend` server. The pull request path runs with a stubbed `fetch` that stands in for github.com
// (it forwards the git traffic to the loopback server) and for api.github.com.
import test, { after } from "node:test";
import assert from "node:assert/strict";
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
  assert.ok(!push.some(r => r.args?.always_ask !== undefined));
  const del = declare({ op: "push", dir: "repo", args: { url: gh, delete: true, remoteRef: "refs/heads/x" } }, "/files", "c");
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

test("a_pull_request_is_opened_from_the_branch_the_push_lands_on", async () => {
  const dir = fresh();
  await run("clone", dir, { url });
  await run("branch", dir, { ref: "local", checkout: true });
  await run("setConfig", dir, { path: "branch.local.merge", value: "refs/heads/upstream-name" });
  await withGitHub(
    () => [201, { html_url: "https://github.com/o/demo/pull/5" }],
    async seen => {
      const r = await run("push", dir, { ref: "local", url: GH, pullRequest: { title: "T" } });
      assert.equal(r.isError, false, r.text);
      assert.equal(seen[0].body.head, "upstream-name");
      // The upstream name is looked up under the ref as given, so a full `ref` has none.
      const full = await run("push", dir, { ref: "refs/heads/local", url: GH, pullRequest: { title: "T" } });
      assert.equal(full.isError, false, full.text);
      assert.equal(seen[1].body.head, "local");
    },
  );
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

test("push_with_pullRequest_opens_a_pull_request_to_the_default_branch", async () => {
  const dir = fresh();
  await run("clone", dir, { url });
  await run("branch", dir, { ref: "pr", checkout: true });
  fs.writeFileSync(path.join(dir, "p.txt"), "p");
  await run("add", dir, { filepath: "p.txt" });
  await run("commit", dir, { message: "p" });
  const real = globalThis.fetch;
  const seen = [];
  globalThis.fetch = async (u, init = {}) => {
    const target = new URL(String(u));
    seen.push({ url: target.href, method: init.method, headers: init.headers, body: init.body });
    if (target.origin === "https://github.com") {
      const { authorization, ...headers } = init.headers;
      assert.equal(authorization, "Basic pidroid-secret:github-token");
      return real(`${server.url}${target.pathname.replace("/o/demo.git", "/demo.git")}${target.search}`, { ...init, headers });
    }
    if (target.origin === "https://api.github.com") {
      return new Response(JSON.stringify({ html_url: "https://github.com/o/demo/pull/9" }), { status: 201 });
    }
    return real(u, init);
  };
  try {
    const r = await run("push", dir, { ref: "pr", url: "https://github.com/o/demo.git", pullRequest: { title: "T", body: "B" } });
    assert.equal(r.isError, false, r.text);
    assert.equal(r.value.pullRequest.url, "https://github.com/o/demo/pull/9");
    const pr = seen.find(s => s.url === "https://api.github.com/repos/o/demo/pulls");
    assert.ok(pr);
    assert.deepEqual(JSON.parse(pr.body), { title: "T", head: "pr", base: "main", body: "B" });
    assert.equal(pr.headers.authorization, "Bearer pidroid-secret:github-token");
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

test("pull_request_problems_are_found_before_the_push", async () => {
  const dir = fresh();
  await run("clone", dir, { url });
  await run("branch", dir, { ref: "np", checkout: true });
  fs.writeFileSync(path.join(dir, "np.txt"), "1");
  await run("add", dir, { filepath: "np.txt" });
  await run("commit", dir, { message: "np" });
  const r = await run("push", dir, { ref: "np", url, pullRequest: { title: "T" } });
  assert.ok(r.isError && r.text.includes("github.com"));
  assert.equal((await server.refs("demo")).has("refs/heads/np"), false);
});

test("a_failing_pull_request_reports_the_push", async () => {
  const dir = fresh();
  await run("clone", dir, { url });
  await run("branch", dir, { ref: "fp", checkout: true });
  fs.writeFileSync(path.join(dir, "fp.txt"), "1");
  await run("add", dir, { filepath: "fp.txt" });
  await run("commit", dir, { message: "fp" });
  const real = globalThis.fetch;
  globalThis.fetch = async (u, init = {}) => {
    const t = new URL(String(u));
    if (t.origin === "https://github.com") {
      const { authorization, ...headers } = init.headers;
      return real(`${server.url}${t.pathname.replace("/o/demo.git", "/demo.git")}${t.search}`, { ...init, headers });
    }
    if (t.origin === "https://api.github.com") return new Response(JSON.stringify({ message: "nope" }), { status: 422 });
    return real(u, init);
  };
  try {
    // The head comes from remoteRef (a refs/heads/ name), not the local ref.
    const r = await run("push", dir, { ref: "fp", remoteRef: "refs/heads/fp-remote", url: "https://github.com/o/demo.git", pullRequest: { title: "T" } });
    assert.ok(r.isError);
    assert.ok(r.text.includes("push succeeded") && r.text.includes("422"), r.text);
    assert.ok((await server.refs("demo")).has("refs/heads/fp-remote"));
  } finally {
    globalThis.fetch = real;
  }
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

/** Stubs api.github.com with `answer(method, url, body)` (`[status, json]`); git traffic to github.com goes to `server`. */
async function withGitHub(answer, body) {
  const real = globalThis.fetch;
  const seen = [];
  globalThis.fetch = async (u, init = {}) => {
    const t = new URL(String(u));
    if (t.origin === "https://github.com") {
      const { authorization, ...headers } = init.headers;
      return real(`${server.url}${t.pathname.replace("/o/demo.git", "/demo.git")}${t.search}`, { ...init, headers });
    }
    if (t.origin === "https://api.github.com") {
      const sent = init.body === undefined ? undefined : JSON.parse(init.body);
      seen.push({ method: init.method, path: `${t.pathname}${t.search}`, body: sent, headers: init.headers });
      const [status, json] = answer(init.method, t, sent);
      return new Response(JSON.stringify(json), { status });
    }
    return real(u, init);
  };
  try {
    await body(seen);
  } finally {
    globalThis.fetch = real;
  }
}

const GH = "https://github.com/o/demo.git";

test("updatePullRequest_sets_the_title_and_body_of_the_numbered_pull_request", async () => {
  await withGitHub(
    () => [200, { html_url: "https://github.com/o/demo/pull/9", number: 9, title: "New" }],
    async seen => {
      const r = await run("updatePullRequest", fresh(), { url: GH, number: 9, title: " New ", body: "B" });
      assert.equal(r.isError, false, r.text);
      assert.deepEqual(r.value, { pullRequest: { url: "https://github.com/o/demo/pull/9", number: 9, title: "New" } });
      assert.equal(seen.length, 1);
      assert.equal(seen[0].method, "PATCH");
      assert.equal(seen[0].path, "/repos/o/demo/pulls/9");
      assert.deepEqual(seen[0].body, { title: "New", body: "B" });
      assert.equal(seen[0].headers.authorization, "Bearer pidroid-secret:github-token");
    },
  );
});

test("updatePullRequest_sends_only_what_is_given_and_reads_the_remote_from_dir", async () => {
  const dir = fresh();
  await run("clone", dir, { url });
  await run("setConfig", dir, { path: "remote.origin.url", value: GH });
  await withGitHub(
    () => [200, { html_url: "https://github.com/o/demo/pull/9", number: 9, title: "T" }],
    async seen => {
      const r = await run("updatePullRequest", dir, { number: 9, body: "" });
      assert.equal(r.isError, false, r.text);
      assert.deepEqual(seen.map(s => [s.method, s.path, s.body]), [["PATCH", "/repos/o/demo/pulls/9", { body: "" }]]);
    },
  );
});

test("updatePullRequest_refuses_bad_arguments_without_a_request", async () => {
  await withGitHub(
    () => [500, {}],
    async seen => {
      for (const args of [
        { url: GH, title: "T" },
        { url: GH, number: "9", title: "T" },
        { url: GH, number: 0, title: "T" },
        { url: GH, number: 1.5, title: "T" },
        { url: GH, number: 9 },
        { url: GH, number: 9, title: "  " },
        { url: GH, number: 9, body: 5 },
        { url: GH, number: 9, title: "T", state: "closed" },
        { url: "https://example.com/o/demo.git", number: 9, title: "T" },
      ]) {
        const r = await run("updatePullRequest", fresh(), args);
        assert.ok(r.isError, JSON.stringify(args));
      }
      assert.equal(seen.length, 0);
    },
  );
});

test("updatePullRequest_says_what_github_said", async () => {
  await withGitHub(
    () => [404, { message: "Not Found" }],
    async () => {
      const r = await run("updatePullRequest", fresh(), { url: GH, number: 9, title: "T" });
      assert.ok(r.isError && r.text.includes("404") && r.text.includes("Not Found"), r.text);
    },
  );
});

test("updatePullRequest_declares_the_patch_and_says_what_it_updates", () => {
  const { declare, agentSays } = m.declarationOf("git");
  const nets = reqs => reqs.filter(r => r.args?.url !== undefined).map(r => `${r.verb} ${r.args.method} ${r.args.url}`);
  const call = { op: "updatePullRequest", dir: "repo", args: { url: GH, number: 9, title: "T" } };
  const reqs = declare(call, "/files", "c");
  assert.deepEqual(nets(reqs), ["call PATCH https://api.github.com/repos/o/demo/pulls/9"]);
  assert.equal(reqs.length, 1, "nothing in dir is touched when the url names the repository");
  assert.equal(agentSays(call), "Update pull request #9 of o/demo");
  // With no url the repository is read from dir's config.
  const fromDir = declare({ op: "updatePullRequest", dir: "repo", args: { number: 9, title: "T" } }, "/files", "c");
  assert.deepEqual(fromDir, [{ verb: "read", path: "/fs/files/repo" }]);
});

test("a_pull_request_that_is_already_open_is_reported_with_its_url", async () => {
  const dir = fresh();
  await run("clone", dir, { url });
  await run("branch", dir, { ref: "open", checkout: true });
  fs.writeFileSync(path.join(dir, "o.txt"), "1");
  await run("add", dir, { filepath: "o.txt" });
  await run("commit", dir, { message: "o" });
  await withGitHub(
    method =>
      method === "POST"
        ? [422, { message: "Validation Failed" }]
        : [200, [{ html_url: "https://github.com/o/demo/pull/4", number: 4 }]],
    async seen => {
      const r = await run("push", dir, { ref: "open", url: GH, pullRequest: { title: "T" } });
      assert.equal(r.isError, false, r.text);
      assert.equal(r.value.pullRequest.url, "https://github.com/o/demo/pull/4");
      assert.equal(r.value.pullRequest.number, 4);
      assert.equal(r.value.pullRequest.alreadyOpen, true);
      assert.match(r.value.pullRequest.note, /updatePullRequest/);
      assert.equal(seen[1].method, "GET");
      assert.equal(seen[1].path, "/repos/o/demo/pulls?head=o%3Aopen&base=main&state=open");
    },
  );
});

test("a_pull_request_refused_otherwise_is_not_looked_up", async () => {
  const dir = fresh();
  await run("clone", dir, { url });
  await run("branch", dir, { ref: "denied", checkout: true });
  await withGitHub(
    () => [403, { message: "no" }],
    async seen => {
      const r = await run("push", dir, { ref: "denied", url: GH, pullRequest: { title: "T" } });
      assert.ok(r.isError && r.text.includes("403"), r.text);
      assert.deepEqual(seen.map(s => s.method), ["POST"]);
    },
  );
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
