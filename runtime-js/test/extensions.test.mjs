// Installed extensions in the runtime (plan 2a Task 7): `fillRequests`, `installExtension` and the import map.
import test from "node:test";
import assert from "node:assert/strict";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";
import { installFakeHost, useHost } from "./fake-host.mjs";

/** Bundles `contents` (a TS module resolved from the package root) and imports it. */
async function bundleAndImport(contents, options = {}) {
  const out = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-ext-")), "out.mjs");
  await build({
    stdin: { contents, resolveDir: ".", sourcefile: "entry.ts", loader: "ts" },
    outfile: out,
    bundle: true,
    format: "esm",
    platform: "node",
    logLevel: "silent",
    ...options,
  });
  return import(pathToFileURL(out).href);
}

installFakeHost();
useHost({});
const m = await bundleAndImport(
  'export * from "./src/extensions.ts";\n' +
    'export { declarationOf } from "./src/approvals.ts";\n' +
    'export { installBuiltin, ownerOf } from "./src/builtins/install.ts";\n' +
    'export { Stamp } from "./src/builtins/stamp/index.ts";\n' +
    'export { createRegistry, defineExtension, defineTool } from "@earendil-works/pi-durable";\n' +
    'export { obj, str } from "@earendil-works/pi-schema";\n',
);

test("fill_requests", () => {
  const fs1 = [{ kind: "fs", op: "write", path: "{args.path}" }];
  assert.deepEqual(m.fillRequests(fs1, { path: "a.md" }, "/workspace"), [
    { kind: "fs", mount: "/workspace", op: "write", path: "/workspace/a.md" },
  ]);
  // A literal mount is kept (Rust's broker_check validates the path against it).
  assert.deepEqual(
    m.fillRequests([{ kind: "fs", mount: "/files", op: "read", path: "{args.p}" }], { p: "/files/x" }, "/workspace"),
    [{ kind: "fs", mount: "/files", op: "read", path: "/files/x" }],
  );

  const net = [{ kind: "net", url: "{args.url}" }];
  assert.deepEqual(m.fillRequests(net, { url: "HTTPS://Example.com/a b?q=1" }, "/workspace"), [
    { kind: "net", origin: "https://example.com", url: "https://example.com/a%20b?q=1" },
  ]);

  // Dropped: a missing argument, a non-string one, a URL that is not http(s), a path outside every mount.
  assert.deepEqual(m.fillRequests(fs1, {}, "/workspace"), []);
  assert.deepEqual(m.fillRequests(fs1, { path: 3 }, "/workspace"), []);
  assert.deepEqual(m.fillRequests(net, { url: "ftp://example.com/x" }, "/workspace"), []);
  assert.deepEqual(m.fillRequests(fs1, { path: "/elsewhere/x" }, "/workspace"), []);
  // Only the unfillable one of two goes.
  assert.deepEqual(m.fillRequests([...fs1, { kind: "surface" }], {}, "/workspace"), [{ kind: "surface" }]);

  const device = [{ kind: "device", op: "share", args: { path: "{args.path}", title: "Shared" } }];
  assert.deepEqual(m.fillRequests(device, { path: "/files/a.jpg" }, "/workspace"), [
    { kind: "device", op: "share", args: { path: "/files/a.jpg", title: "Shared" } },
  ]);
  assert.deepEqual(m.fillRequests(device, {}, "/workspace"), []);
});

/** A fresh registry with the built-in `fs-tools`-like `write` and `Stamp` last, bound for `installExtension`. */
function bootRegistry() {
  const registry = m.createRegistry();
  const write = m.defineTool({
    name: "write",
    description: "w",
    parameters: m.obj({ path: m.str() }),
    execute: async () => ({ output: [] }),
  });
  m.installBuiltin(registry, "fs-tools", { version: "1.0.0" }, m.defineExtension({ name: "fs-tools", tools: [write] }));
  registry.install(m.Stamp);
  m.bindRegistry(registry, m.Stamp);
  return registry;
}

function ext(name, tools, extra = {}) {
  return m.defineExtension({
    name,
    tools: tools.map(t =>
      m.defineTool({ name: t, description: t, parameters: m.obj({}), execute: async () => ({ output: [] }) }),
    ),
    ...extra,
  });
}

const names = registry => registry.snapshot().installed().map(e => e.name);

test("install_extension_checks_then_installs_before_stamp", () => {
  const registry = bootRegistry();
  assert.deepEqual(
    m.installExtension("greeter", "1.0.0", [{ Greeter: ext("greeter", ["greet"]) }], {
      greet: [{ kind: "fs", op: "write", path: "{args.path}" }],
    }),
    { tools: ["greet"] },
  );
  assert.deepEqual(names(registry), ["fs-tools", "greeter", "stamp"]);
  assert.deepEqual(m.ownerOf("greet"), { ext: "greeter", ver: "1.0.0" });
  assert.deepEqual(m.declarationOf("greet").declare({ path: "a.md" }, "/workspace", "2"), [
    { kind: "fs", mount: "/workspace", op: "write", path: "/workspace/a.md" },
  ]);

  // Refused, each before the registry changes: the installed 1.0.0 stays.
  const refused = [
    [[{ A: ext("other", ["x"]) }], {}, 'entry 0 must export one extension named "greeter"'],
    [[{ A: ext("greeter", ["x"]), B: ext("greeter", ["y"]) }], {}, 'entry 0 must export one extension named "greeter"'],
    [[{}], {}, 'entry 0 must export one extension named "greeter"'],
    [[{ A: ext("greeter", ["write"]) }], {}, 'tool "write" is already provided by fs-tools'],
    [[{ A: ext("greeter", ["x", "x"]) }], {}, 'tool "x" is already provided by greeter'],
    [[{ A: ext("greeter", ["x"]) }], { y: [] }, 'capabilities name "y", which greeter does not define'],
  ];
  for (const [entries, caps, message] of refused) {
    assert.throws(() => m.installExtension("greeter", "2.0.0", entries, caps), { message });
    assert.deepEqual(m.ownerOf("greet"), { ext: "greeter", ver: "1.0.0" });
  }
  assert.deepEqual(names(registry), ["fs-tools", "greeter", "stamp"]);

  // A built-in's name is refused; a second extension goes in before `stamp` too.
  assert.throws(() => m.installExtension("fs-tools", "9", [{ A: ext("fs-tools", ["z"]) }], {}), /built-in/);
  m.installExtension("notifier", "1.0.0", [{ default: ext("notifier", ["notify_me"]) }], {});
  assert.deepEqual(names(registry), ["fs-tools", "greeter", "notifier", "stamp"]);
  assert.throws(() => m.installExtension("x", "1", [{ A: ext("x", ["notify_me"]) }], {}), {
    message: 'tool "notify_me" is already provided by notifier',
  });

  // A new version replaces the old in place; its tools and declarations replace the old ones.
  m.installExtension("greeter", "2.0.0", [{ A: ext("greeter", ["greet2"]) }, { B: ext("greeter", ["greet3"]) }], {});
  assert.deepEqual(names(registry), ["fs-tools", "greeter", "notifier", "stamp"]);
  assert.equal(m.ownerOf("greet"), undefined);
  assert.equal(m.declarationOf("greet"), undefined);
  assert.deepEqual(m.ownerOf("greet3"), { ext: "greeter", ver: "2.0.0" });
  assert.deepEqual(
    registry.snapshot().extension("greeter").tools.map(t => t.name),
    ["greet2", "greet3"],
  );

  m.uninstallExtension("greeter");
  assert.deepEqual(names(registry), ["fs-tools", "notifier", "stamp"]);
  assert.equal(m.ownerOf("greet2"), undefined);
  assert.throws(() => m.uninstallExtension("fs-tools"), /not an installed extension/);
});

// `mcp__` names PiDroid's MCP tools (plan 2e decision 13), as Rust's manifest check also refuses: an installed extension
// may not shadow one, in any entry.
test("install_extension_refuses_mcp_tool_names", () => {
  const registry = bootRegistry();
  for (const entries of [
    [{ A: ext("shadow", ["mcp__docs__search"]) }],
    [{ A: ext("shadow", ["ok"]) }, { B: ext("shadow", ["mcp__x"]) }],
  ]) {
    assert.throws(() => m.installExtension("shadow", "1.0.0", entries, {}), {
      message: /starts with mcp__, which PiDroid keeps for MCP tools/,
    });
  }
  assert.deepEqual(names(registry), ["fs-tools", "stamp"]);
  // Only the prefix is reserved.
  m.installExtension("shadow", "1.0.0", [{ A: ext("shadow", ["my_mcp__tool"]) }], {});
  assert.deepEqual(names(registry), ["fs-tools", "shadow", "stamp"]);
  m.uninstallExtension("shadow");
});

test("install_extension_stamps_results", async () => {
  bootRegistry();
  const registry = m.createRegistry();
  m.bindRegistry(registry, m.Stamp);
  registry.install(m.Stamp);
  m.installExtension("stamped", "3.1.0", [{ A: ext("stamped", ["s"]) }], {});
  const tool = registry.snapshot().extension("stamped").tools[0];
  // `stampTool` binds the unbound run through the gate (`ensureBound`).
  useHost({ broker_check: async () => [JSON.stringify({ verdict: "allow", lease: "k" }), []] });
  const result = await tool.execute({}, { details: () => {} }, {});
  useHost({});
  assert.deepEqual(result.details, { _pidroid: { ext: "stamped", ver: "3.1.0" } });
});

test("import_map_matches_the_bundle_namespaces", async () => {
  const map = JSON.parse(fs.readFileSync("dist/import-map.json", "utf8"));
  const specs = Object.keys(map.virtual);
  // Resolved with build.mjs's entry fields and conditions, so the names are the bundle's (platform node only for the
  // Node built-ins some of these packages import).
  const ns = await bundleAndImport(
    specs.map((s, i) => `import * as m${i} from ${JSON.stringify(s)};\n`).join("") +
      `export const names = [${specs.map((_, i) => `Object.keys(m${i})`).join(", ")}];\n`,
    { mainFields: ["module", "main"], conditions: ["import", "default"] },
  );
  specs.forEach((s, i) => {
    assert.deepEqual(map.virtual[s], ns.names[i].filter(n => n !== "default").sort(), s);
  });
  assert.deepEqual(map.pidroid, {
    surface: ["ext", "update", "apply"],
    device: ["ext", "share", "notify", "open"],
    html: ["ext", "toText"],
  });
  // The bundle's `virtualModules` serves exactly these specs.
  const entry = fs.readFileSync("src/entry.ts", "utf8");
  for (const s of specs) assert.ok(entry.includes(`${JSON.stringify(s)}:`), s);
});

test("import_map_test_section_and_stamp", async () => {
  const map = JSON.parse(fs.readFileSync("dist/import-map.json", "utf8"));
  const { testModules } = await bundleAndImport('export { testModules } from "./src/ext-test.ts";\n');
  // build.mjs owns the lists (preflight Q4); the bundle's `testModules` serves exactly them.
  assert.deepEqual(Object.keys(map.test), Object.keys(testModules));
  assert.deepEqual(map.test.vitest, Object.keys(testModules.vitest));
  for (const spec of ["@earendil-works/pi-ai/models", "@earendil-works/pi-ai/providers/faux"]) {
    const names = Object.keys(await import(spec)).filter(n => n !== "default").sort();
    assert.deepEqual(map.test[spec], names, spec);
    assert.deepEqual(Object.keys(testModules[spec]).sort(), names, spec);
  }

  const version = pkg => JSON.parse(fs.readFileSync(`node_modules/${pkg}/package.json`, "utf8")).version;
  const pkgs = ["@earendil-works/pi-durable", "@earendil-works/pi-schema", "@earendil-works/chord", "@earendil-works/pi-ai", "@a2ui/agent"];
  assert.ok(map.stamp.startsWith(`@earendil-works/pi-durable@${version("@earendil-works/pi-durable")} `), map.stamp);
  assert.match(map.stamp, / map:[0-9a-f]{12}$/);
  const hash = crypto
    .createHash("sha256")
    .update(JSON.stringify({ virtual: map.virtual, pidroid: map.pidroid, test: map.test }))
    .digest("hex")
    .slice(0, 12);
  assert.equal(map.stamp, `${pkgs.map(p => `${p}@${version(p)}`).join(" ")} map:${hash}`);

  // The agent bundle exports the runner for the sandbox (Task 5).
  const src = fs.readFileSync("dist/agent/agent.mjs", "utf8");
  for (const name of ["testModules", "pidroidMock", "runTests"]) assert.match(src, new RegExp(`export\\s*\\{[^}]*\\b${name}\\b`), name);
});
