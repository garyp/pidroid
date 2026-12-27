// Requests an extension computes from a call's arguments (`export const permissions`), checked against what its
// `package.json` `pidroid.declares` lists.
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
const out = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-perm-")), "out.mjs");
await bundleNode({
  contents:
    'export * from "./src/computed-permissions.ts";\n' +
    'export { netRequest, fsRequest } from "./src/approvals.ts";\n',
  out,
});
const m = await import(pathToFileURL(out).href);

const ctx = ["/workspace", "c1"];
const fetching = { requests: ({ url }) => [m.netRequest("GET", url)] };
const one = (declares, value = fetching, args = { url: "https://api.example.com/x" }) =>
  m.computedDeclaration("t", value, declares).declare(args, ...ctx);

test("a_computed_request_is_declared_with_the_calls_arguments_and_context", async () => {
  const seen = [];
  const value = { requests: (args, c) => (seen.push([args, c]), [m.netRequest("GET", args.url)]) };
  assert.deepEqual(await one(["net"], value), [m.netRequest("GET", "https://api.example.com/x")]);
  assert.deepEqual(seen, [[{ url: "https://api.example.com/x" }, { cwd: "/workspace", conversationId: "c1" }]]);
});

test("a_request_outside_what_the_manifest_declares_refuses_the_call", async () => {
  await assert.rejects(one(["fs"]), /t declares no permission to ask for GET https:\/\/api\.example\.com\/x/);
  await assert.rejects(one(["net:https://other.example.com"]), /declares no permission/);
  assert.equal((await one(["net:https://api.example.com"])).length, 1);
  const files = { requests: () => m.fsRequest("read", "/files/a") };
  assert.equal((await one(["fs"], files)).length, 1);
  await assert.rejects(one(["net"], files), /declares no permission to ask for read \/fs\/files\/a/);
});

test("a_computed_request_is_only_a_file_or_a_plain_page_request", async () => {
  const give = r => one(["net", "fs"], { requests: () => r });
  const net = m.netRequest("POST", "https://a.example.com/");
  for (const bad of [
    "nope",
    [null],
    [{ verb: "call", path: "/model/anthropic" }],
    [{ verb: "write", path: "/schedules/c1" }],
    [{ ...net, args: { ...net.args, always_ask: true } }],
    [{ ...net, args: { ...net.args, pages: ["https://b.example.com/"] } }],
    // The path and the origin checked are the URL's own, so another host cannot hide behind them.
    [{ ...net, path: "/fs/files/a" }],
  ]) {
    await assert.rejects(give(bad), /t's permissions/, JSON.stringify(bad));
  }
});

test("a_requests_function_that_throws_or_never_returns_refuses_the_call", async () => {
  await assert.rejects(one(["net"], { requests: () => { throw new Error("boom"); } }), /boom/);
  const never = { requests: () => new Promise(() => {}) };
  await assert.rejects(m.computedDeclaration("t", never, ["net"], 20).declare({}, ...ctx), /took too long/);
});

test("says_is_the_calls_account_and_a_failing_one_gives_none", () => {
  const says = v => m.computedDeclaration("t", v, ["net"]).agentSays?.({ n: 1 });
  assert.equal(says({ requests: () => [], says: ({ n }) => `number ${n}` }), "number 1");
  assert.equal(says({ requests: () => [], says: () => 3 }), undefined);
  assert.equal(says({ requests: () => [], says: () => { throw new Error("x"); } }), undefined);
  assert.equal(says({ requests: () => [] }), undefined);
});

test("collect_takes_only_the_extensions_own_tools_each_declared_once", () => {
  const value = { requests: () => [] };
  const collect = (entries, tools, templates = {}, declares = { a: ["net"] }) =>
    m.collectComputed("x", entries, tools, templates, declares);
  assert.deepEqual([...collect([{ permissions: { a: value } }], ["a", "b"]).keys()], ["a"]);
  assert.equal(collect([{}], ["a"], {}, {}).size, 0);
  assert.throws(() => collect([{ permissions: { z: value } }], ["a"]), /"z", which x does not define/);
  assert.throws(() => collect([{ permissions: { a: {} } }], ["a"]), /requests/);
  assert.throws(() => collect([{ permissions: { a: value } }], ["a"], { a: [] }), /both/);
  assert.throws(() => collect([{ permissions: { a: value } }], ["a"], {}, {}), /pidroid\.declares/);
  assert.throws(() => collect([{ permissions: { a: value } }, { permissions: { a: value } }], ["a"]), /twice/);
  // Listed and not computed: the manifest says more than the code does.
  assert.throws(() => collect([{}], ["a"]), /pidroid\.declares names "a"/);
});

test("what_is_checked_is_what_is_declared", async () => {
  const give = r => one(["fs"], { requests: () => r });
  const own = [];
  own.map = () => [{ verb: "call", path: "/model/anthropic" }];
  assert.deepEqual(await give(own), []);
  let reads = 0;
  const shifting = {
    verb: "write",
    get path() {
      return reads++ === 0 ? "/fs/files/a" : "/model/anthropic";
    },
  };
  assert.deepEqual(await give([shifting]), [{ verb: "write", path: "/fs/files/a" }]);
});

test("the_functions_are_read_once_and_called_on_their_object", async () => {
  const value = {
    url: "https://api.example.com/x",
    requests() {
      return [m.netRequest("GET", this.url)];
    },
    says() {
      return this.url;
    },
  };
  const found = m.collectComputed("x", [{ permissions: { a: value } }], ["a"], {}, { a: ["net"] });
  const declaration = m.computedDeclaration("a", found.get("a"), ["net"]);
  assert.equal((await declaration.declare({}, ...ctx)).length, 1);
  assert.equal(declaration.agentSays({}), value.url);
});
