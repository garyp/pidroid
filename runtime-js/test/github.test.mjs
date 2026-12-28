// The `github` built-in: pull requests over GitHub's REST API, with a stubbed `fetch` standing in for api.github.com.
import test, { after } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";
import { checkStructured } from "./structured.mjs";

installFakeHost();
useHost({});
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "github-tool-"));
await bundleNode({
  contents: [
    'export { default as builtin, GitHub, permissions } from "./src/builtins/github/index.ts";',
    'export { computedDeclaration } from "./src/computed-permissions.ts";',
    'export { default as pkg } from "./src/builtins/github/package.json";',
    'export { describeDerived } from "./src/derived.ts";',
    'export { installBuiltin } from "./src/core/install.ts";',
    'export { Harness, MemoryStorage, ToolResultEntry, createRegistry } from "@earendil-works/pi-durable";',
    'export { createCodemodeExtension } from "@earendil-works/pi-durable/codemode";',
    'export { InlineCodemodeSandbox } from "@earendil-works/pi-codemode";',
    'export { createModels } from "@earendil-works/pi-ai/models";',
    'export { fauxAssistantMessage, fauxProvider, fauxToolCall } from "@earendil-works/pi-ai/providers/faux";',
    'export { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";',
  ].join("\n"),
  out: path.join(tmp, "github.mjs"),
  agent: true,
  nodeExternal: true,
  // It bundles the codemode sandbox, which holds the prelude.
  unchecked: true,
});
const m = await import(pathToFileURL(path.join(tmp, "github.mjs")).href);
const tool = m.GitHub.tools.find(t => t.name === "github");
after(() => fs.rmSync(tmp, { recursive: true, force: true }));

/** Runs the tool; `value` is the parsed result when it is JSON. */
async function run(args) {
  const res = await tool.execute(args, { details: async () => {} }, {});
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

/** Stubs `fetch` with `answer()` (`[status, json, headers?]`), recording each request. */
async function withGitHub(answer, body) {
  const real = globalThis.fetch;
  const seen = [];
  globalThis.fetch = async (u, init = {}) => {
    const sent = init.body === undefined ? undefined : JSON.parse(init.body);
    seen.push({ method: init.method, url: String(u), body: sent, headers: init.headers });
    const [status, json, headers] = answer();
    return new Response(JSON.stringify(json), { status, headers });
  };
  try {
    await body(seen);
  } finally {
    globalThis.fetch = real;
  }
}

const open = { op: "openPullRequest", repository: "o/demo", head: "topic", base: "main", title: "T" };
const update = { op: "updatePullRequest", repository: "o/demo", number: 9, title: "T" };
// The declaration as `installBuiltin` makes it from the built-in's export and manifest.
const declaration = m.computedDeclaration("github", "github", m.permissions.github, m.pkg.pidroid.declares.github);
const declared = args => declaration.declare(args, "/files", "c");

test("registered_deferred_built_in", () => {
  assert.equal(m.GitHub.name, "github");
  assert.equal(tool.deferred, true);
  assert.equal(tool.replay, "unsafe");
  assert.equal(m.permissions.github.untrustedContent, true);
  assert.deepEqual(m.describeDerived().builtins.github, ["github"]);
});

test("opening_a_pull_request_is_one_request_as_the_token", async () => {
  await withGitHub(
    () => [201, { html_url: "https://github.com/o/demo/pull/9", number: 9, title: "T" }],
    async seen => {
      const r = await run({ ...open, title: " T ", body: "B" });
      assert.equal(r.isError, false, r.text);
      assert.deepEqual(r.value, { pullRequest: { url: "https://github.com/o/demo/pull/9", number: 9, title: "T" } });
      assert.equal(seen.length, 1);
      assert.equal(seen[0].method, "POST");
      assert.equal(seen[0].url, "https://api.github.com/repos/o/demo/pulls");
      assert.deepEqual(seen[0].body, { title: "T", head: "topic", base: "main", body: "B" });
      assert.equal(seen[0].headers.authorization, "Bearer pidroid-secret:github-token");
    },
  );
});

test("updating_sends_only_what_is_given", async () => {
  await withGitHub(
    () => [200, { html_url: "https://github.com/o/demo/pull/9", number: 9, title: "T" }],
    async seen => {
      const r = await run({ op: "updatePullRequest", repository: "o/demo", number: 9, body: "" });
      assert.equal(r.isError, false, r.text);
      assert.deepEqual(
        seen.map(s => [s.method, s.url, s.body]),
        [["PATCH", "https://api.github.com/repos/o/demo/pulls/9", { body: "" }]],
      );
    },
  );
});

// The method and address are what a permission saved for the pull request requests names.
test("declares_the_one_request_and_says_what_it_does", async () => {
  const nets = reqs => reqs.map(r => `${r.verb} ${r.args.method} ${r.args.url}`);
  assert.deepEqual(nets((await declared(open))), ["call POST https://api.github.com/repos/o/demo/pulls"]);
  assert.deepEqual(nets((await declared(update))), ["call PATCH https://api.github.com/repos/o/demo/pulls/9"]);
  for (const r of [...(await declared(open)), ...(await declared(update))]) assert.deepEqual(Object.keys(r.args).sort(), ["method", "url"]);
  const { agentSays } = declaration;
  assert.equal(agentSays(open), "Open a pull request on o/demo from topic into main");
  assert.equal(agentSays(update), "Update pull request #9 of o/demo");
});

test("bad_arguments_are_refused_with_no_request_and_no_card", async () => {
  await withGitHub(
    () => [500, {}],
    async seen => {
      for (const args of [
        { ...open, op: "closePullRequest" },
        { ...open, repository: "o" },
        { ...open, repository: "o/.." },
        { ...open, repository: "../demo" },
        { ...open, repository: "o/demo/pulls" },
        { ...open, repository: "o/demo?x" },
        { ...open, head: "" },
        { ...open, head: "a b" },
        { ...open, base: "x".repeat(201) },
        { ...open, base: undefined },
        { ...open, title: "  " },
        { ...open, number: 3 },
        { ...update, number: 0 },
        { ...update, number: 1.5 },
        { ...update, title: undefined },
        { ...update, title: " " },
        { ...update, head: "x" },
      ]) {
        const r = await run(args);
        assert.ok(r.isError, JSON.stringify(args));
        assert.deepEqual((await declared(args)), [], JSON.stringify(args));
      }
      assert.equal(seen.length, 0);
    },
  );
});

test("says_what_github_said", async () => {
  await withGitHub(
    () => [422, { message: "Validation Failed", errors: [{ message: "A pull request already exists for o:topic." }] }],
    async seen => {
      const r = await run(open);
      assert.ok(r.isError && r.text.includes("422") && r.text.includes("already exists"), r.text);
      assert.match(r.text, /updatePullRequest/);
      assert.equal(seen.length, 1);
    },
  );
  await withGitHub(
    () => [403, { message: "no" }],
    async () => {
      const r = await run(update);
      assert.ok(r.isError && r.text.includes("403") && r.text.includes("Settings → Secrets"), r.text);
    },
  );
});

test("a_git_suffix_is_dropped_and_a_bare_error_names_its_field", async () => {
  assert.equal((await declared({ ...open, repository: "o/demo.git" }))[0].args.url, "https://api.github.com/repos/o/demo/pulls");
  await withGitHub(
    () => [422, { message: "Validation Failed", errors: [{ resource: "PullRequest", field: "head", code: "invalid" }] }],
    async () => {
      const r = await run(open);
      assert.ok(r.text.includes("head invalid"), r.text);
    },
  );
});

test("finding_the_open_pull_request_of_a_branch_is_one_read", async () => {
  await withGitHub(
    () => [200, [{ html_url: "https://github.com/o/demo/pull/9", number: 9, title: "T" }]],
    async seen => {
      const r = await run({ op: "findPullRequest", repository: "o/demo", head: "topic" });
      assert.equal(r.isError, false, r.text);
      assert.deepEqual(r.value, { openPullRequests: [{ url: "https://github.com/o/demo/pull/9", number: 9, title: "T" }] });
      assert.deepEqual(
        seen.map(s => [s.method, s.url, s.body]),
        [["GET", "https://api.github.com/repos/o/demo/pulls?head=o%3Atopic&state=open", undefined]],
      );
    },
  );
});

test("a_fork_branch_and_base_are_passed_through_and_declared", async () => {
  const args = { op: "findPullRequest", repository: "o/demo", head: "me:topic", base: "main" };
  const url = "https://api.github.com/repos/o/demo/pulls?head=me%3Atopic&base=main&state=open";
  assert.deepEqual((await declared(args)).map(r => [r.verb, r.args.method, r.args.url]), [["read", "GET", url]]);
  await withGitHub(
    () => [200, []],
    async seen => {
      const r = await run(args);
      assert.deepEqual(r.value, { openPullRequests: [] });
      assert.equal(seen[0].url, url);
    },
  );
});

// --- structured results ---------------------------------------------------------------------------------------------------

const answered = { html_url: "https://github.com/o/demo/pull/9", number: 9, title: "T", body: "not shown" };
const pr = { url: "https://github.com/o/demo/pull/9", number: 9, title: "T" };
const find = { op: "findPullRequest", repository: "o/demo", head: "topic" };

test("a_script_gets_the_pull_request_opened_or_updated_and_the_text_is_unchanged", async () => {
  for (const [args, status] of [[open, 201], [update, 200]]) {
    await withGitHub(
      () => [status, answered],
      async () => {
        const r = await run(args);
        assert.deepEqual(r.structured, { mode: "pullRequest", pullRequest: pr });
        assert.equal(r.text, '{"pullRequest":{"url":"https://github.com/o/demo/pull/9","number":9,"title":"T"}}');
      },
    );
  }
});

test("a_script_gets_the_list_and_whether_github_had_more_pages", async () => {
  const next = { link: '<https://api.github.com/repositories/1/pulls?page=2>; rel="next", <https://api.github.com/x?page=2>; rel="last"' };
  const prev = { link: '<https://api.github.com/repositories/1/pulls?page=1>; rel="prev"' };
  for (const [list, headers, truncated] of [
    [[answered], undefined, false],
    [[answered], next, true],
    [[answered], prev, false],
    [[], undefined, false],
  ]) {
    await withGitHub(
      () => [200, list, headers],
      async () => {
        const r = await run(find);
        const shown = list.map(() => pr);
        assert.deepEqual(r.structured, { mode: "openPullRequests", openPullRequests: shown, truncated });
        assert.equal(r.text, JSON.stringify({ openPullRequests: shown }));
      },
    );
  }
});

// --- from a code mode script ----------------------------------------------------------------------------------------------

/** Runs one model turn that calls `codemode` with `code`, the built-in installed; returns the script's result text. */
async function script(code) {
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
    m.fauxAssistantMessage([m.fauxToolCall("codemode", { code }, { id: "call_0" })], { stopReason: "toolUse" }),
    m.fauxAssistantMessage("done"),
  ]);
  const registry = m.createRegistry();
  registry.install(m.createCodemodeExtension({ sandbox: new m.InlineCodemodeSandbox({ wasm }), models: false }));
  m.installBuiltin(registry, "github", m.pkg, m.builtin);
  const ctx = m.BACKGROUND_CONTEXT;
  const harness = await m.Harness.open(new m.MemoryStorage(), { models, registry }, ctx);
  try {
    const conversation = await harness.createConversation(
      { ownership: { kind: "ownerless" }, agent: { model: { provider: "faux", modelId: "m" } } },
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

/** A pull request as GitHub's REST API answers it, cut to a sample of its fields. */
const restPullRequest = {
  url: "https://api.github.com/repos/o/demo/pulls/9",
  id: 2000000001,
  node_id: "PR_kwDOAAAAAc5AAAAB",
  html_url: "https://github.com/o/demo/pull/9",
  diff_url: "https://github.com/o/demo/pull/9.diff",
  issue_url: "https://api.github.com/repos/o/demo/issues/9",
  number: 9,
  state: "open",
  locked: false,
  title: "T",
  user: { login: "o", id: 1, type: "User" },
  body: null,
  created_at: "2027-01-04T10:00:00Z",
  head: { label: "o:topic", ref: "topic", sha: "a".repeat(40) },
  base: { label: "o:main", ref: "main", sha: "b".repeat(40) },
  draft: false,
  merged: false,
};

test("a_code_mode_script_reads_fields_of_the_returned_object", async () => {
  let restCalls = 0;
  await withGitHub(
    () => (restCalls++ === 0 ? [201, restPullRequest] : [200, [restPullRequest]]),
    async seen => {
      const out = await script(`
        const opened = await tools.github(${JSON.stringify(open)});
        const found = await tools.github(${JSON.stringify(find)});
        text([opened.mode, opened.pullRequest.number, opened.pullRequest.url].join(" "));
        text([found.mode, found.openPullRequests[0].number, found.truncated].join(" "));
      `);
      assert.match(out, /pullRequest 9 https:\/\/github\.com\/o\/demo\/pull\/9/);
      assert.match(out, /openPullRequests 9 false/);
      assert.equal(seen.length, 2);
    },
  );
});

test("a_code_mode_script_catches_what_github_refused", async () => {
  await withGitHub(
    () => [404, { message: "Not Found", documentation_url: "https://docs.github.com/rest", status: "404" }],
    async () => {
      const out = await script(`
        try {
          await tools.github(${JSON.stringify(update)});
        } catch (e) {
          text("caught " + e.message);
        }
      `);
      assert.match(out, /caught GitHub answered 404 to PATCH \/repos\/o\/demo\/pulls\/9: Not Found\./);
    },
  );
});
