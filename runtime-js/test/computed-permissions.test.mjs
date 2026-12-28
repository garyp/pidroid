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
    'export { netRequest, fsRequest, namedRequest, toolTraits } from "./src/approvals.ts";\n' +
    'export { installBuiltin } from "./src/core/install.ts";\n' +
    'export { createRegistry, defineExtension } from "@earendil-works/pi-durable";\n',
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

const named = { key: "do-it", title: "Do it", rows: [["what", "all of it"]], covers: "Doing it." };
const POST = { method: "POST", url: "https://api.example.com/x" };

test("a_named_request_asks_every_time_for_an_address_or_for_nothing", () => {
  assert.deepEqual(m.namedRequest(named, POST), {
    verb: "call",
    path: "/net/https/com.example.api/x",
    args: { method: "POST", url: POST.url, always_ask: true, named },
  });
  assert.deepEqual(m.namedRequest(named), { verb: "call", path: "/ext", args: { always_ask: true, named } });
  // A page that is only read is not asked about under a name.
  assert.throws(() => m.namedRequest(named, { method: "GET", url: POST.url }), /change/);
});

test("a_named_request_is_declared_only_when_the_manifest_lists_its_key", async () => {
  const net = m.namedRequest(named, POST);
  const bare = m.namedRequest(named);
  const give = (r, declares) => one(declares, { requests: () => [r] });
  assert.deepEqual(await give(net, ["net", "named:do-it"]), [net]);
  assert.deepEqual(await give(net, ["net:https://api.example.com", "named:do-it"]), [net]);
  assert.deepEqual(await give(bare, ["named:do-it"]), [bare]);
  // The key, and for an address its origin too.
  await assert.rejects(give(net, ["net"]), /t declares no permission to ask for named:do-it/);
  await assert.rejects(give(net, ["named:do-it"]), /declares no permission/);
  await assert.rejects(give(net, ["net:https://other.example.com", "named:do-it"]), /declares no permission/);
  await assert.rejects(give(bare, ["net", "fs", "named:other"]), /declares no permission to ask for named:do-it/);
});

test("a_named_request_has_the_shape_the_helper_gives", async () => {
  const net = m.namedRequest(named, POST);
  const bare = m.namedRequest(named);
  const give = r => one(["net", "fs", "named:do-it"], { requests: () => [r] });
  for (const bad of [
    { ...bare, path: "/ext/other/do-it" },
    { ...bare, verb: "write" },
    { ...bare, args: { named } },
    { ...bare, args: { always_ask: true } },
    { ...bare, args: { ...bare.args, extra: 1 } },
    { ...bare, args: { always_ask: true, named: "do-it" } },
    { ...net, args: { ...net.args, always_ask: "yes" } },
    { ...net, args: { method: "POST", url: POST.url, named } },
    { ...net, verb: "read", args: { ...net.args, method: "GET" } },
    { ...net, path: "/net/https/com.example.other/x" },
  ]) {
    await assert.rejects(give(bad), /t's permissions/, JSON.stringify(bad));
  }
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

// An extension's built-ins stand alone: they use what every extension has (owner decision 35).

/** What a built-in still imports from outside its folder, types included. An entry goes when its import does. */
const OUTSIDE_IMPORTS = {
  "calendar/index.ts": ["approvals.ts", "device-tool.ts", "host.ts"],
  "device/index.ts": ["approvals.ts", "device-tool.ts", "vfs-env.ts"],
  "fs-search/index.ts": ["vfs-env.ts"],
  "fs-tools/index.ts": ["image-processor.ts"],
  "past-conversations/index.ts": ["pidroid/conversations.ts"],
  "tickets/index.ts": ["approvals.ts"],
};

test("built_ins_import_nothing_from_outside_their_folder_but_the_listed", () => {
  // Every static, side-effect, dynamic and `import("...")` type import, and every re-export, of a relative path.
  const specifiers = /(?:\bfrom|\bimport)\s*\(?\s*["'](\.[^"']*)["']/g;
  const found = {};
  for (const file of fs.readdirSync("src/builtins", { recursive: true }).filter(f => f.endsWith(".ts"))) {
    const at = file.split(path.sep).join("/");
    const folder = at.split("/")[0];
    for (const [, spec] of fs.readFileSync(path.join("src/builtins", at), "utf8").matchAll(specifiers)) {
      const target = path.posix.join("src/builtins", path.posix.dirname(at), spec);
      if (target.startsWith(`src/builtins/${folder}/`)) continue;
      (found[at] ??= new Set()).add(path.posix.relative("src", target));
    }
  }
  assert.deepEqual(Object.fromEntries(Object.entries(found).map(([f, s]) => [f, [...s].sort()])), OUTSIDE_IMPORTS);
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
  const declaration = m.computedDeclaration("a", found.get("a"), ["net"]);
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
