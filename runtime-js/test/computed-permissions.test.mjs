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
    'export { deviceRequest, netRequest, fsRequest, extRequest, toolTraits } from "./src/approvals.ts";\n' +
    'export { installBuiltin } from "./src/core/install.ts";\n' +
    'export { createRegistry, defineExtension } from "@earendil-works/pi-durable";\n',
  out,
});
const m = await import(pathToFileURL(out).href);

const ctx = ["/workspace", "c1"];
const fetching = { requests: ({ url }) => [m.netRequest("GET", url)] };
const one = (declares, value = fetching, args = { url: "https://api.example.com/x" }) =>
  m.computedDeclaration("demo", "t", value, declares).declare(args, ...ctx);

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
    [{ ...net, args: { ...net.args, card: {} } }],
    [{ ...net, args: { ...net.args, pages: ["https://b.example.com/"] } }],
    // The path and the origin checked are the URL's own, so another host cannot hide behind them.
    [{ ...net, path: "/fs/files/a" }],
  ]) {
    await assert.rejects(give(bad), /t's permissions/, JSON.stringify(bad));
  }
});

const card = { title: "Do it", rows: [["what", "all of it"]], covers: "Doing it." };
const POST = { method: "POST", url: "https://api.example.com/x" };
const OWN = "/ext/demo/publish";
const ADDRESSED = `${OWN}/@net/https/com.example.api/x`;
const own = (segments = ["publish"], verb = "call", net, ext = "demo") => m.extRequest(ext, verb, segments, card, net);

test("an_extensions_request_is_a_path_of_its_own_with_its_card", () => {
  assert.deepEqual(own(), { verb: "call", path: OWN, args: { card } });
  assert.deepEqual(own(["a/b", ".."  + "x"], "read"), { verb: "read", path: "/ext/demo/a%2Fb/..x", args: { card } });
  assert.deepEqual(own(["publish"], "call", POST), { verb: "call", path: ADDRESSED, args: { card, method: "POST", url: POST.url } });
  // An address is for a request that can change things.
  assert.throws(() => own(["publish"], "call", { method: "GET", url: POST.url }), /change/);
  assert.throws(() => own(["publish"], "write", POST), /change/);
  for (const segments of [[], [""], ["."], ["k", ".."]]) assert.throws(() => own(segments), /invalid path/, JSON.stringify(segments));
});

test("the_wider_scope_is_a_parent_of_the_requests_path", () => {
  const wider = { path: ["conversations"], name: "all", covers: "All of them.", listed: "All" };
  const made = m.extRequest("demo", "read", ["conversations", "4"], { ...card, wider });
  assert.deepEqual(made.args.card.wider, { ...wider, path: "/ext/demo/conversations" });
  for (const path of [[], ["conversations", "4"], ["search"], ["conversations", "4", "x"]]) {
    assert.throws(() => m.extRequest("demo", "read", ["conversations", "4"], { ...card, wider: { ...wider, path } }), /wider|invalid path/, JSON.stringify(path));
  }
  assert.throws(() => m.extRequest("demo", "call", ["conversations", "4"], { ...card, wider }, POST), /wider/);
});

test("an_own_request_is_declared_only_when_the_manifest_lists_its_verb_and_a_path_over_it", async () => {
  const net = own(["publish"], "call", POST);
  const bare = own();
  const give = (r, declares) => one(declares, { requests: () => [r] });
  const item = "call /ext/demo/publish";
  assert.deepEqual(await give(bare, [item]), [bare]);
  assert.deepEqual(await give(net, ["net", item]), [net]);
  assert.deepEqual(await give(net, ["net:https://api.example.com", item]), [net]);
  // The path and everything below it, at a segment boundary.
  const below = own(["publish", "site"]);
  assert.deepEqual(await give(below, [item]), [below]);
  await assert.rejects(give(own(["publish2"]), [item]), /t declares no permission to ask for call \/ext\/demo\/publish2/);
  await assert.rejects(give(bare, ["call /ext/demo/publish/site"]), /declares no permission/);
  // The verb too, and for an address its origin.
  await assert.rejects(give(own(["publish"], "read"), [item]), /declares no permission to ask for read \/ext\/demo\/publish/);
  await assert.rejects(give(net, ["net"]), /declares no permission/);
  await assert.rejects(give(net, [item]), /declares no permission/);
  await assert.rejects(give(net, ["net:https://other.example.com", item]), /declares no permission/);
  // A wider scope survives the rebuild.
  const wider = m.extRequest("demo", "call", ["publish", "a"], { ...card, wider: { path: ["publish"], name: "n", covers: "c", listed: "l" } });
  assert.deepEqual(await give(wider, [item]), [wider]);
});

test("an_own_request_has_the_shape_the_helper_gives", async () => {
  const net = own(["publish"], "call", POST);
  const bare = own();
  const give = r => one(["net", "fs", "call /ext/demo/publish", "call /ext/other/publish"], { requests: () => [r] });
  for (const bad of [
    own(["publish"], "call", undefined, "other"),
    { ...bare, path: "/ext/demo" },
    { ...bare, path: "/ext/demo/%70ublish" },
    { ...bare, verb: "delete" },
    { ...bare, args: {} },
    { ...bare, args: { card: "publish" } },
    { ...bare, args: { card, extra: 1 } },
    { ...bare, args: { card, always_ask: true } },
    { ...bare, args: { card, method: "POST", url: POST.url } },
    { ...net, args: { card } },
    { ...net, verb: "read" },
    { ...net, args: { ...net.args, method: "GET" } },
    { ...net, path: "/ext/demo/publish/@net/https/com.example.other/x" },
    { ...bare, args: { card: { ...card, wider: { path: "/ext/other/a", name: "n", covers: "c", listed: "l" } } } },
  ]) {
    await assert.rejects(give(bad), /t's permissions/, JSON.stringify(bad));
  }
});

test("a_device_request_is_declared_only_when_the_manifest_lists_its_verb_and_source", async () => {
  const share = m.deviceRequest("call", "/device/share", "share", { path: "/files/a" });
  const events = m.deviceRequest("read", "/device/calendar", "events", { from: "a", to: "b" });
  const give = (r, declares) => one(declares, { requests: () => [r] });
  assert.deepEqual(await give(share, ["call /device/share"]), [share]);
  assert.deepEqual(await give(events, ["net", "read /device/calendar"]), [events]);
  for (const declares of [[], ["fs", "net"], ["read /device/share"], ["call /device/open"], ["call /device"]]) {
    await assert.rejects(give(share, declares), /t declares no permission to ask for call \/device\/share/, JSON.stringify(declares));
  }
  // The source itself, not what is below it.
  const below = { ...events, path: "/device/calendar/2" };
  await assert.rejects(give(below, ["read /device/calendar"]), /declares no permission to ask for read \/device\/calendar\/2/);
  await assert.rejects(give({ ...share, verb: "read" }, ["call /device/share"]), /declares no permission/);
});

test("a_device_request_is_rebuilt_and_its_op_and_arguments_are_left_to_rust", async () => {
  const give = r => one(["call /device/share", "write /device/share"], { requests: () => [r] });
  // Keys sorted, and nothing beside the verb, path and arguments.
  const given = { verb: "call", path: "/device/share", args: { text: "x", op: "nope", card: 1 }, always_ask: true };
  const [made] = await give(given);
  assert.deepEqual(made, { verb: "call", path: "/device/share", args: { card: 1, op: "nope", text: "x" } });
  assert.deepEqual(Object.keys(made.args), ["card", "op", "text"]);
  for (const bad of [
    { verb: "call", path: "/device/share" },
    { verb: "call", path: "/device/share", args: {} },
    { verb: "call", path: "/device/share", args: { op: 1 } },
    { verb: "call", path: "/device/share", args: ["op"] },
    { verb: "write", path: "/device/share", args: { op: "share" } },
    { verb: "delete", path: "/device/share", args: { op: "share" } },
  ]) {
    await assert.rejects(give(bad), /t's permissions gave something/, JSON.stringify(bad));
  }
});

test("an_empty_list_declares_a_tool_that_asks_for_nothing", async () => {
  assert.deepEqual(await one([], { requests: () => [] }), []);
  await assert.rejects(one([]), /declares no permission/);
  await assert.rejects(one([], { requests: () => [own()] }), /declares no permission/);
});

test("a_built_ins_computed_permissions_declare_its_untrusted_content", () => {
  const tool = name => ({ name, description: name, parameters: { type: "object", properties: {} }, execute: async () => ({ output: [] }) });
  const registry = m.createRegistry();
  const extension = m.defineExtension({ name: "x", tools: [tool("x_web"), tool("x_own")] });
  const permissions = { x_web: { requests: () => [], untrustedContent: true }, x_own: { requests: () => [] } };
  m.installBuiltin(registry, "x", { version: "1.0.0", pidroid: { declares: { x_web: [], x_own: [] } } }, { extension, permissions });
  assert.deepEqual(m.toolTraits("x_web"), { untrustedContent: true });
  assert.deepEqual(m.toolTraits("x_own"), {});
});

test("a_requests_function_that_throws_or_never_returns_refuses_the_call", async () => {
  await assert.rejects(one(["net"], { requests: () => { throw new Error("boom"); } }), /boom/);
  const never = { requests: () => new Promise(() => {}) };
  await assert.rejects(m.computedDeclaration("demo", "t", never, ["net"], 20).declare({}, ...ctx), /took too long/);
});

test("says_is_the_calls_account_and_a_failing_one_gives_none", () => {
  const says = v => m.computedDeclaration("demo", "t", v, ["net"]).agentSays?.({ n: 1 });
  assert.equal(says({ requests: () => [], says: ({ n }) => `number ${n}` }), "number 1");
  assert.equal(says({ requests: () => [], says: () => 3 }), undefined);
  assert.equal(says({ requests: () => [], says: () => { throw new Error("x"); } }), undefined);
  assert.equal(says({ requests: () => [] }), undefined);
});

test("collect_takes_only_the_extensions_own_tools_each_declared_once", () => {
  const value = { requests: () => [] };
  assert.throws(
    () => m.collectComputed("x", [{ a: { ...value, untrustedContent: "yes" } }], ["a"], {}, { a: [] }),
    /untrustedContent/,
  );
  const collect = (permissions, tools, templates = {}, declares = { a: ["net"] }) =>
    m.collectComputed("x", permissions, tools, templates, declares);
  assert.deepEqual([...collect([{ a: value }], ["a", "b"]).keys()], ["a"]);
  assert.equal(collect([undefined], ["a"], {}, {}).size, 0);
  assert.throws(() => collect([{ z: value }], ["a"]), /"z", which x does not define/);
  assert.throws(() => collect([{ a: {} }], ["a"]), /requests/);
  assert.throws(() => collect([{ a: value }], ["a"], { a: [] }), /both/);
  assert.throws(() => collect([{ a: value }], ["a"], {}, {}), /pidroid\.declares/);
  assert.throws(() => collect([{ a: value }, { a: value }], ["a"]), /twice/);
  // Listed and not computed: the manifest says more than the code does.
  assert.throws(() => collect([undefined], ["a"]), /pidroid\.declares names "a"/);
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
  const found = m.collectComputed("x", [{ a: value }], ["a"], {}, { a: ["net"] });
  const declaration = m.computedDeclaration("demo", "a", found.get("a"), ["net"]);
  assert.equal((await declaration.declare({}, ...ctx)).length, 1);
  assert.equal(declaration.agentSays({}), value.url);
});

// `installBuiltin` reads `permissions` from the object it is given, so a built-in whose manifest declares computed
// permissions is installed with its default export.
test("every_built_in_that_declares_computed_permissions_is_installed_with_its_object", () => {
  const adapter = fs.readFileSync("src/harness-adapter.ts", "utf8");
  for (const [root, name] of ["builtins", "core"].flatMap(r => fs.readdirSync(`src/${r}`).map(n => [r, n]))) {
    const file = path.join("src", root, name, "package.json");
    if (!fs.existsSync(file) || JSON.parse(fs.readFileSync(file, "utf8")).pidroid?.declares === undefined) continue;
    const imported = new RegExp(`import (\\w+) from "./${root}/${name}/index.ts";`).exec(adapter);
    assert.ok(imported, name);
    assert.match(adapter, new RegExp(`installBuiltin\\(registry, "${name}", \\w+, ${imported[1]}\\)`), name);
  }
});
