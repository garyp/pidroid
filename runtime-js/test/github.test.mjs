// The `github` built-in (Phase 7 Task 17): `open_pull_request` turns the active overlay generation into a pull request
// through GitHub's Git Data API. Rust's `js_overlay_export` supplies the generation and does its own checks; the fetches
// go to Rust's egress, which swaps the placeholder for the sealed token. This covers what the JS owns, with a fake `net`
// (a stand-in for the global `fetch`, which acts as egress does: it substitutes a fake token on the wire and records
// what the "server" saw): the order and bodies of the requests, the refusals, and that the token is never in a result.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";

installFakeHost();
useHost({});
const out = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "github-")), "github.mjs");
await bundleNode({
  contents: [
    'export { Github } from "./src/builtins/github/index.ts";',
    'export { describeDerived } from "./src/derived.ts";',
  ].join("\n"),
  out,
});
const m = await import(pathToFileURL(out).href);
const tool = m.Github.tools.find(t => t.name === "open_pull_request");

const FAKE_TOKEN = "test-key";
const BASE = "0123456789abcdef0123456789abcdef01234567";
const TREE = "tree0000000000000000000000000000000000aa";
const PLACEHOLDER = "pidroid-secret:github-token";

/** What Rust's `js_overlay_export` answers for a generation that edits one file, adds one and deletes one. */
const exported = (over = {}) => ({
  generation: 4,
  baseCommit: BASE,
  buildCommit: BASE,
  files: [
    { path: "src/agent.ts", content: Buffer.from("export const a = 1;\n").toString("base64") },
    { path: "src/builtins/new/index.ts", content: Buffer.from("export {};\n").toString("base64") },
    { path: "src/old.ts", content: null },
  ],
  smoke: [
    { name: "boot", passed: true },
    { name: "turn", passed: true },
    { name: "tool_views", passed: false, detail: "a view is wrong" },
  ],
  ...over,
});

function useExport(value) {
  const calls = [];
  useHost({
    js_overlay_export: async json => {
      calls.push(JSON.parse(json));
      if (value instanceof Error) throw value;
      return [JSON.stringify(value), []];
    },
  });
  return calls;
}

/**
 * A fake `net`: `routes` maps "METHOD /path" to `(body) => [status, json]`. It records each request as JS made it (the
 * placeholder in the header), and what the server would see after egress substituted the token.
 */
function fakeNet(routes) {
  const sent = [];
  const wire = [];
  const real = globalThis.fetch;
  globalThis.fetch = async (url, init = {}) => {
    const u = new URL(url);
    const headers = Object.fromEntries(Object.entries(init.headers ?? {}).map(([k, v]) => [k.toLowerCase(), v]));
    const body = init.body === undefined ? undefined : JSON.parse(init.body);
    sent.push({ method: init.method ?? "GET", origin: u.origin, path: u.pathname, search: u.search, headers, body });
    const key = `${init.method ?? "GET"} ${u.pathname}`;
    if (headers.authorization !== `Bearer ${PLACEHOLDER}`) throw new Error("PlaceholderMisuse: the header is not the placeholder");
    wire.push({ key, authorization: headers.authorization.replace(PLACEHOLDER, FAKE_TOKEN) });
    const route = routes[key];
    assert.ok(route, `unexpected request ${key}`);
    const [status, json] = route(body);
    return new Response(JSON.stringify(json), { status, headers: { "content-type": "application/json" } });
  };
  return { sent, wire, restore: () => (globalThis.fetch = real) };
}

const REPO = "/repos/garyp/pidroid";
const okRoutes = (over = {}) => ({
  [`GET ${REPO}/compare/main...${BASE}`]: () => [200, { status: "behind", ahead_by: 0, behind_by: 9, commits: [], files: [] }],
  [`GET ${REPO}/git/commits/${BASE}`]: () => [200, { sha: BASE, tree: { sha: TREE } }],
  [`POST ${REPO}/git/blobs`]: body => [201, { sha: `blob-${Buffer.from(body.content, "base64").length}` }],
  [`POST ${REPO}/git/trees`]: () => [201, { sha: "newtree" }],
  [`POST ${REPO}/git/commits`]: () => [201, { sha: "newcommit" }],
  [`POST ${REPO}/git/refs`]: () => [201, { ref: "ok" }],
  [`POST ${REPO}/pulls`]: () => [201, { html_url: "https://github.com/garyp/pidroid/pull/77" }],
  ...over,
});

const run = async args => {
  const res = await tool.execute(args, {}, {});
  return { text: res.output.map(o => o.text).join(""), isError: res.isError === true, details: res.details };
};

async function withNet(routes, exportValue, f) {
  const calls = useExport(exportValue);
  const net = fakeNet(routes);
  try {
    return await f({ net, calls });
  } finally {
    net.restore();
    useHost({});
  }
}

test("registered_as_a_built_in", () => {
  assert.equal(m.Github.name, "github");
  assert.deepEqual(m.describeDerived().builtins.github, ["open_pull_request"]);
  const pkg = JSON.parse(fs.readFileSync("src/builtins/github/package.json", "utf8"));
  assert.equal(pkg.name, "github");
  assert.deepEqual(Object.keys(pkg.pidroid.toolViews), ["open_pull_request"]);
  assert.equal(tool.replay, "unsafe");
});

test("pr_flow_calls_the_git_data_api_in_order", async () => {
  await withNet(okRoutes(), exported(), async ({ net, calls }) => {
    const r = await run({ title: "Tidy the agent", body: "Because." });
    assert.ok(!r.isError, r.text);
    assert.deepEqual(calls, [{ ext: "github" }]);
    assert.deepEqual(
      net.sent.map(s => `${s.method} ${s.path}`),
      [
        `GET ${REPO}/compare/main...${BASE}`,
        `GET ${REPO}/git/commits/${BASE}`,
        `POST ${REPO}/git/blobs`,
        `POST ${REPO}/git/blobs`,
        `POST ${REPO}/git/trees`,
        `POST ${REPO}/git/commits`,
        `POST ${REPO}/git/refs`,
        `POST ${REPO}/pulls`,
      ],
    );
    assert.ok(net.sent.every(s => s.origin === "https://api.github.com"));
    // Every request carries the placeholder, which egress turns into the token; nothing else holds one.
    assert.ok(net.sent.every(s => s.headers.authorization === `Bearer ${PLACEHOLDER}`));
    assert.ok(net.sent.every(s => s.headers["user-agent"] === "PiDroid"));
    const [, , blob1, blob2, tree, commit, ref, pr] = net.sent;
    assert.deepEqual(blob1.body, { content: Buffer.from("export const a = 1;\n").toString("base64"), encoding: "base64" });
    assert.equal(blob2.body.encoding, "base64");
    // The overlay's `src/...` is `runtime-js/src/...` in the repository; the base tree is the commit's.
    assert.equal(tree.body.base_tree, TREE);
    assert.deepEqual(tree.body.tree[0], { path: "runtime-js/src/agent.ts", mode: "100644", type: "blob", sha: "blob-20" });
    assert.equal(tree.body.tree[1].path, "runtime-js/src/builtins/new/index.ts");
    assert.equal(commit.body.tree, "newtree");
    assert.deepEqual(commit.body.parents, [BASE]);
    assert.equal(commit.body.message, "Tidy the agent");
    assert.match(ref.body.ref, /^refs\/heads\/pidroid\/edit-4-\d+$/);
    assert.equal(ref.body.sha, "newcommit");
    assert.equal(pr.body.title, "Tidy the agent");
    assert.equal(pr.body.head, ref.body.ref.replace("refs/heads/", ""));
    assert.equal(pr.body.base, "main");
    assert.match(r.text, /https:\/\/github\.com\/garyp\/pidroid\/pull\/77/);
    assert.equal(r.details.url, "https://github.com/garyp/pidroid/pull/77");
  });
});

test("deleted_file_is_a_null_sha_tree_entry", async () => {
  await withNet(okRoutes(), exported(), async ({ net }) => {
    await run({ title: "t" });
    const tree = net.sent.find(s => s.path.endsWith("/git/trees")).body.tree;
    assert.deepEqual(tree[2], { path: "runtime-js/src/old.ts", mode: "100644", type: "blob", sha: null });
    // No blob is made for a deletion: two blobs for two files with content.
    assert.equal(net.sent.filter(s => s.path.endsWith("/git/blobs")).length, 2);
  });
});

test("refuses_when_the_commit_is_unknown_dirty_or_not_on_main", async () => {
  for (const baseCommit of ["unknown", `${BASE}-dirty`, "", "not-a-sha"]) {
    await withNet({}, exported({ baseCommit }), async ({ net }) => {
      const r = await run({ title: "t" });
      assert.ok(r.isError, baseCommit);
      assert.match(r.text, /cannot be sent as a pull request/);
      assert.equal(net.sent.length, 0, `no request for ${JSON.stringify(baseCommit)}`);
    });
  }
  // A commit the repository does not have, one only on another branch (main is behind it) and a diverged one.
  const compare = `GET ${REPO}/compare/main...${BASE}`;
  const cases = [
    [404, { message: "Not Found" }],
    [200, { status: "ahead", ahead_by: 2, behind_by: 0 }],
    [200, { status: "diverged", ahead_by: 1, behind_by: 3 }],
  ];
  for (const [status, json] of cases) {
    await withNet({ [compare]: () => [status, json] }, exported(), async ({ net }) => {
      const r = await run({ title: "t" });
      assert.ok(r.isError, JSON.stringify(json));
      assert.match(r.text, /not on main of garyp\/pidroid/);
      assert.equal(net.sent.length, 1, "only the compare request was made");
    });
  }
  // Ahead and identical are fine.
  await withNet(okRoutes({ [compare]: () => [200, { status: "identical", commits: [], files: [] }] }), exported(), async () => {
    assert.ok(!(await run({ title: "t" })).isError);
  });
});

test("the_ancestry_check_does_not_read_main_s_changed_files", async () => {
  // Comparing base...main would carry every file main changed (final review I3): 300 files with patches is over the
  // 1 MiB read cap. The flow asks main...base instead, whose answer is small, and reads the tree from the commit.
  const huge = { status: "ahead", files: Array.from({ length: 300 }, (_, i) => ({ filename: `f${i}`, patch: "x".repeat(8000) })) };
  const routes = okRoutes({ [`GET ${REPO}/compare/${BASE}...main`]: () => [200, huge] });
  await withNet(routes, exported(), async ({ net }) => {
    const r = await run({ title: "t" });
    assert.ok(!r.isError, r.text);
    assert.ok(!net.sent.some(s => s.path.endsWith(`/compare/${BASE}...main`)), "base...main is never requested");
    assert.ok(net.sent.some(s => s.path.endsWith(`/compare/main...${BASE}`)));
  });
});

test("refuses_without_an_overlay", async () => {
  await withNet({}, new Error("There are no edits to send: no change to PiDroid's source is installed."), async ({ net }) => {
    const r = await run({ title: "t" });
    assert.ok(r.isError);
    assert.match(r.text, /no edits to send/);
    assert.equal(net.sent.length, 0);
  });
  // An overlay of no files is refused here too.
  await withNet({}, exported({ files: [] }), async ({ net }) => {
    const r = await run({ title: "t" });
    assert.ok(r.isError);
    assert.match(r.text, /no edits to send/);
    assert.equal(net.sent.length, 0);
  });
});

test("no_token_gives_a_clear_message", async () => {
  // With no token saved egress refuses the placeholder as misuse: the first request fails, before any byte is sent.
  useExport(exported());
  const real = globalThis.fetch;
  globalThis.fetch = async () => {
    throw new Error(`PlaceholderMisuse: ${PLACEHOLDER} is only allowed as the whole value of its bound header, not in header "authorization"`);
  };
  try {
    const r = await run({ title: "t" });
    assert.ok(r.isError);
    assert.match(r.text, /no GitHub token/i);
    assert.match(r.text, /Settings/);
  } finally {
    globalThis.fetch = real;
    useHost({});
  }
  // A token GitHub refuses names Settings too.
  await withNet(okRoutes({ [`GET ${REPO}/compare/main...${BASE}`]: () => [401, { message: "Bad credentials" }] }), exported(), async () => {
    const r = await run({ title: "t" });
    assert.ok(r.isError);
    assert.match(r.text, /Settings/);
  });
});

test("body_lists_generation_commit_and_smoke", async () => {
  await withNet(okRoutes(), exported({ buildCommit: "b".repeat(40) }), async ({ net }) => {
    await run({ title: "t", body: "My reason." });
    const body = net.sent.find(s => s.path.endsWith("/pulls")).body.body;
    assert.match(body, /^My reason\./);
    assert.match(body, /generation 4/i);
    assert.ok(body.includes(BASE));
    assert.ok(body.includes("b".repeat(40)), "the build commit too");
    assert.match(body, /boot: passed/);
    assert.match(body, /tool_views: failed.*a view is wrong/);
    // Without a body the PR still says where it came from.
    net.sent.length = 0;
    await run({ title: "t" });
    assert.match(net.sent.find(s => s.path.endsWith("/pulls")).body.body, /generation 4/i);
  });
});

test("a_github_error_is_the_tool_error", async () => {
  await withNet(okRoutes({ [`POST ${REPO}/git/refs`]: () => [422, { message: "Reference already exists" }] }), exported(), async ({ net }) => {
    const r = await run({ title: "t" });
    assert.ok(r.isError);
    assert.match(r.text, /422/);
    assert.match(r.text, /Reference already exists/);
    assert.ok(!net.sent.some(s => s.path.endsWith("/pulls")), "no pull request after a failed ref");
  });
});

test("an_empty_title_is_refused_before_anything_is_sent", async () => {
  await withNet({}, exported(), async ({ net, calls }) => {
    const r = await run({ title: "   " });
    assert.ok(r.isError);
    assert.equal(net.sent.length, 0);
    assert.equal(calls.length, 0);
  });
});

test("token_never_appears_in_any_tool_result", async () => {
  const texts = [];
  const hostArgs = [];
  const scenarios = [
    [okRoutes(), exported()],
    [okRoutes({ [`POST ${REPO}/git/trees`]: () => [403, { message: "Resource not accessible by personal access token" }] }), exported()],
    [okRoutes({ [`GET ${REPO}/compare/main...${BASE}`]: () => [401, { message: "Bad credentials" }] }), exported()],
    [{}, exported({ baseCommit: "unknown" })],
  ];
  for (const [routes, value] of scenarios) {
    await withNet(routes, value, async ({ net, calls }) => {
      const res = await tool.execute({ title: "t", body: "b" }, {}, {});
      texts.push(JSON.stringify(res));
      hostArgs.push(JSON.stringify(calls));
      // The server received the token, JS never held it.
      for (const s of net.sent) assert.ok(!JSON.stringify(s).includes(FAKE_TOKEN));
      assert.ok(net.wire.every(w => w.authorization === `Bearer ${FAKE_TOKEN}`));
    });
  }
  for (const t of [...texts, ...hostArgs]) assert.ok(!t.includes(FAKE_TOKEN), t);
});

test("a_pulls_failure_names_the_orphan_branch", async () => {
  const failures = [
    () => [422, { message: "No commits between main and pidroid/edit-4-1" }],
    () => [502, {}],
    () => {
      throw new Error("Network: connection reset");
    },
  ];
  for (const f of failures) {
    await withNet(okRoutes({ [`POST ${REPO}/pulls`]: f }), exported(), async ({ net }) => {
      const r = await run({ title: "t" });
      assert.ok(r.isError);
      const branch = net.sent.find(s => s.path.endsWith("/git/refs")).body.ref.replace("refs/heads/", "");
      assert.ok(r.text.endsWith(`Branch \`${branch}\` was created on garyp/pidroid and has no pull request; open one from it or delete it.`), r.text);
    });
  }
  // A failure before the ref says nothing about a branch.
  await withNet(okRoutes({ [`POST ${REPO}/git/refs`]: () => [422, { message: "x" }] }), exported(), async () => {
    assert.ok(!(await run({ title: "t" })).text.includes("Branch"));
  });
});

test("the_pr_body_is_capped_however_long_the_smoke_details_are", async () => {
  const smoke = Array.from({ length: 40 }, (_, i) => ({ name: `step${i}`, passed: false, detail: "d".repeat(5000) }));
  await withNet(okRoutes(), exported({ smoke }), async ({ net }) => {
    await run({ title: "t", body: "b".repeat(100_000) });
    const body = net.sent.find(s => s.path.endsWith("/pulls")).body.body;
    assert.ok(body.length < 65_536, String(body.length));
    assert.ok(!body.includes("d".repeat(301)));
    assert.match(body, /step39: failed \(d{300}…\)/);
  });
});
