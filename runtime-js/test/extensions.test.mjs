// Installed extensions in the runtime (plan 2a Task 7): `fillRequests`, `installExtension` and the import map.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";

/** Bundles `contents` (a TS module resolved from the package root) and imports it. */
async function bundleAndImport(contents, options = {}) {
  const out = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-ext-")), "out.mjs");
  await bundleNode({ contents, out, ...options });
  return import(pathToFileURL(out).href);
}

installFakeHost();
useHost({});
const m = await bundleAndImport(
  'export * from "./src/extensions.ts";\n' +
    'export { bindCall, callOf, holdLease } from "./src/approvals.ts";\n' +
    'export { declarationOf } from "./src/approvals.ts";\n' +
    'export { definePiDroidExtension } from "./src/pidroid/extension.ts";\n' +
    'export { actionHandlerOf, bind, commandHandlerOf, oldStyleUse } from "./src/pidroid/ui.ts";\n' +
    'export { checkExtensionStyle, pidroidMock } from "./src/ext-test.ts";\n' +
    'export { ProviderSet } from "./src/providers.ts";\n' +
    'export { createProvider } from "@earendil-works/pi-ai/models";\n' +
    'export { envApiKeyAuth } from "@earendil-works/pi-ai";\n' +
    'export { installBuiltin, ownerOf } from "./src/core/install.ts";\n' +
    'export { Stamp } from "./src/core/stamp/index.ts";\n' +
    'export { createRegistry, defineExtension, defineTool, wrapTool } from "@earendil-works/pi-durable";\n' +
    'export { resolveAgent } from "./node_modules/@earendil-works/pi-durable/dist/harness/agent.js";\n' +
    'export { obj, str } from "@earendil-works/pi-schema";\n' +
    'export { BACKGROUND_CONTEXT, withCancel } from "@earendil-works/chord/context";\n',
);

test("fill_requests", async () => {
  const fs1 = [{ verb: "write", file: "{args.path}" }];
  assert.deepEqual(m.fillRequests(fs1, { path: "a.md" }, "/workspace"), [{ verb: "write", path: "/fs/workspace/a.md" }]);
  assert.deepEqual(m.fillRequests([{ verb: "read", file: "{args.p}" }], { p: "/files/x" }, "/workspace"), [
    { verb: "read", path: "/fs/files/x" },
  ]);

  const net = [{ verb: "read", url: "{args.url}" }];
  assert.deepEqual(m.fillRequests(net, { url: "HTTPS://Example.com/a b?q=1" }, "/workspace"), [
    {
      verb: "read",
      path: "/net/https/com.example/a%20b",
      args: { method: "GET", url: "https://example.com/a%20b?q=1" },
    },
  ]);

  // Dropped: a missing argument, a non-string one, a URL that is not http(s), a path outside every mount.
  assert.deepEqual(m.fillRequests(fs1, {}, "/workspace"), []);
  assert.deepEqual(m.fillRequests(fs1, { path: 3 }, "/workspace"), []);
  assert.deepEqual(m.fillRequests(net, { url: "ftp://example.com/x" }, "/workspace"), []);
  assert.deepEqual(m.fillRequests(fs1, { path: "/elsewhere/x" }, "/workspace"), []);
  // Only the unfillable one of two goes.
  const surface = { verb: "write", path: "/ui/surfaces" };
  assert.deepEqual(m.fillRequests([...fs1, surface], {}, "/workspace"), [surface]);

  const device = [{ verb: "call", path: "/device/share", args: { op: "share", path: "{args.path}", title: "Shared" } }];
  assert.deepEqual(m.fillRequests(device, { path: "/files/a.jpg" }, "/workspace"), [
    { verb: "call", path: "/device/share", args: { op: "share", path: "/files/a.jpg", title: "Shared" } },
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
  m.bindRegistry(registry, [m.Stamp]);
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

test("install_extension_checks_then_installs_before_stamp", async () => {
  const registry = bootRegistry();
  assert.deepEqual(
    await m.installExtension("greeter", "1.0.0", [{ Greeter: ext("greeter", ["greet"]) }], {
      greet: [{ verb: "write", file: "{args.path}" }],
    }),
    { tools: ["greet"], providers: [] },
  );
  assert.deepEqual(names(registry), ["fs-tools", "greeter", "stamp"]);
  assert.deepEqual(m.ownerOf("greet"), { ext: "greeter", ver: "1.0.0" });
  assert.deepEqual(m.declarationOf("greet").declare({ path: "a.md" }, "/workspace", "2"), [{ verb: "write", path: "/fs/workspace/a.md" }]);

  // Refused, each before the registry changes: the installed 1.0.0 stays.
  const refused = [
    [[{ A: ext("other", ["x"]) }], {}, 'entry 0 must export one extension named "greeter"'],
    [[{ A: ext("greeter", ["x"]), B: ext("greeter", ["y"]) }], {}, 'entry 0 must export one extension named "greeter"'],
    [[{}], {}, 'entry 0 must export one extension named "greeter"'],
    [[{ A: ext("greeter", ["write"]) }], {}, "PiDroid has its own write tool. Ask the assistant to rename this extension's tool and install it again."],
    [[{ A: ext("greeter", ["x", "x"]) }], {}, 'tool "x" is already provided by greeter'],
    [[{ A: ext("greeter", ["x"]) }], { y: [] }, 'capabilities name "y", which greeter does not define'],
  ];
  for (const [entries, caps, message] of refused) {
    await assert.rejects(() => m.installExtension("greeter", "2.0.0", entries, caps), { message });
    assert.deepEqual(m.ownerOf("greet"), { ext: "greeter", ver: "1.0.0" });
  }
  assert.deepEqual(names(registry), ["fs-tools", "greeter", "stamp"]);

  // A built-in's name is refused; a second extension goes in before `stamp` too.
  await assert.rejects(() => m.installExtension("fs-tools", "9", [{ A: ext("fs-tools", ["z"]) }], {}), /built-in/);
  await m.installExtension("notifier", "1.0.0", [{ default: ext("notifier", ["notify_me"]) }], {});
  assert.deepEqual(names(registry), ["fs-tools", "greeter", "notifier", "stamp"]);
  await assert.rejects(() => m.installExtension("x", "1", [{ A: ext("x", ["notify_me"]) }], {}), {
    message: 'tool "notify_me" is already provided by notifier',
  });

  // A new version replaces the old in place; its tools and declarations replace the old ones.
  await m.installExtension("greeter", "2.0.0", [{ A: ext("greeter", ["greet2"]) }, { B: ext("greeter", ["greet3"]) }], {});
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

// A runtime-made extension tells Rust its tools (`ext_runtime_tools`), in order, so Rust can attribute their leases; a
// refusal there leaves the install in place.
test("runtime_extension_reports_tools_to_rust", async () => {
  const registry = bootRegistry();
  const calls = [];
  useHost({
    ext_runtime_tools: async json => {
      calls.push(JSON.parse(json));
      return ["{}", []];
    },
  });
  m.installRuntimeExtension(ext("mcp__docs", ["mcp__docs__echo", "mcp__docs__note"]));
  m.uninstallRuntimeExtension("mcp__docs");
  await new Promise(resolve => setTimeout(resolve, 10));
  assert.deepEqual(calls, [
    { ext: "mcp__docs", tools: ["mcp__docs__echo", "mcp__docs__note"] },
    { ext: "mcp__docs", released: true },
  ]);

  useHost({
    ext_runtime_tools: async () => {
      throw new Error("invalid: tool x belongs to y");
    },
  });
  m.installRuntimeExtension(ext("mcp__docs", ["mcp__docs__echo"]));
  await new Promise(resolve => setTimeout(resolve, 10));
  assert.deepEqual(names(registry), ["fs-tools", "mcp__docs", "stamp"]);
  m.uninstallRuntimeExtension("mcp__docs");
  useHost({});
});

// An MCP server may list tens of thousands of tools, and reinstalls them when its list changes: the clash check is linear.
test("runtime_extension_of_many_tools_reinstalls_and_still_refuses_a_clash", () => {
  const registry = bootRegistry();
  const tools = Array.from({ length: 20_000 }, (_, i) => `mcp__big__t${i}`);
  const started = Date.now();
  m.installRuntimeExtension(ext("mcp__big", tools));
  m.installRuntimeExtension(ext("mcp__big", tools));
  assert.ok(Date.now() - started < 10_000);
  assert.equal(registry.snapshot().extension("mcp__big").tools.length, tools.length);
  assert.throws(() => m.installRuntimeExtension(ext("mcp__other", ["mcp__big__t19999"])), {
    message: 'tool "mcp__big__t19999" is already provided by mcp__big',
  });
  m.uninstallRuntimeExtension("mcp__big");
});

// `mcp__` names PiDroid's MCP tools (plan 2e decision 13), as Rust's manifest check also refuses: an installed extension
// may not shadow one, in any entry.
test("install_extension_refuses_mcp_tool_names", async () => {
  const registry = bootRegistry();
  for (const entries of [
    [{ A: ext("shadow", ["mcp__docs__search"]) }],
    [{ A: ext("shadow", ["ok"]) }, { B: ext("shadow", ["mcp__x"]) }],
  ]) {
    await assert.rejects(() => m.installExtension("shadow", "1.0.0", entries, {}), {
      message: /starts with mcp__, which PiDroid keeps for MCP tools/,
    });
  }
  assert.deepEqual(names(registry), ["fs-tools", "stamp"]);
  // Only the prefix is reserved.
  await m.installExtension("shadow", "1.0.0", [{ A: ext("shadow", ["my_mcp__tool"]) }], {});
  assert.deepEqual(names(registry), ["fs-tools", "shadow", "stamp"]);
  m.uninstallExtension("shadow");
});

test("install_extension_stamps_results", async () => {
  bootRegistry();
  const registry = m.createRegistry();
  m.bindRegistry(registry, [m.Stamp]);
  registry.install(m.Stamp);
  await m.installExtension("stamped", "3.1.0", [{ A: ext("stamped", ["s"]) }], {});
  const tool = registry.snapshot().extension("stamped").tools[0];
  // `stampTool` binds the unbound run through the gate (`ensureBound`).
  useHost({ broker_check: async () => [JSON.stringify({ verdict: "allow", lease: "k" }), []] });
  const result = await tool.execute({}, { details: () => {}, memo: async () => undefined, snapshot: async () => undefined }, {});
  useHost({});
  assert.deepEqual(result.details, { _pidroid: { ext: "stamped", ver: "3.1.0" } });
});

// The import map is `describeDerived().importMap` (test/derived.test.mjs compares it with Node's namespaces); the agent
// bundle exports what Rust calls to read it and to run an extension's tests in the sandbox.
test("agent_bundle_exports_the_derived_and_test_entries", async () => {
  const src = fs.readFileSync("dist/agent/agent.mjs", "utf8");
  for (const name of ["describeDerived", "virtualModules", "testModules", "pidroidMock", "runTests"]) {
    assert.match(src, new RegExp(`export\\s*\\{[^}]*\\b${name}\\b`), name);
  }
});

/** The tool `name` as a conversation resolves it: every installed extension's wraps applied. */
function resolved(registry, name) {
  const agent = m.resolveAgent(undefined, registry.snapshot(), {}, e => assert.fail(String(e)));
  return agent.tools.find(t => t.name === name);
}

test("the gate and stamp stay the last installed", async () => {
  const registry = bootRegistry();
  const gate = m.defineExtension({ name: "approvals" });
  registry.install(gate);
  m.bindRegistry(registry, [gate, m.Stamp]);
  await m.installExtension("greeter", "1.0.0", [{ Greeter: ext("greeter", ["greet"]) }], {});
  m.installRuntimeExtension(ext("mcp__docs", ["mcp__docs__read"]));
  assert.deepEqual(names(registry), ["fs-tools", "greeter", "mcp__docs", "approvals", "stamp"]);
});

/** A registry with another extension's stamped tool `plain`, running `execute`, and a gate that lets everything run. */
function bootPlain(execute, extra = {}) {
  const registry = bootRegistry();
  const plain = m.defineTool({ name: "plain", description: "p", parameters: m.obj({}), execute, ...extra });
  m.installBuiltin(registry, "base", { version: "1.0.0" }, m.defineExtension({ name: "base", tools: [plain] }));
  useHost({ broker_check: async () => [JSON.stringify({ verdict: "allow", lease: "k" }), []] });
  return registry;
}

/** Installs a wrap of `plain` whose `execute` is `around(base, args, api, context)`, as extension `ext`. */
function wrapPlain(around, name = "tidy") {
  const wraps = [
    m.wrapTool({ name: "plain" }, base => ({ ...base, execute: (args, api, context) => around(base, args, api, context) })),
  ];
  return m.installExtension(name, "1.0.0", [{ A: m.defineExtension({ name, wraps }) }], {});
}

/** One run of `plain` as the Harness makes it, in a call the gate let run. */
function runPlain(registry, args = { a: 1, b: 2 }, api = {}) {
  const context = m.withCancel(m.BACKGROUND_CONTEXT).context;
  m.bindCall(context, "k");
  m.holdLease("7", "k");
  const full = { taskId: 7, conversationId: 1, details: async () => {}, output: () => {}, diagnostic: () => {}, memo: async () => undefined, snapshot: async () => undefined, env: { cwd: "/workspace", call: "k" }, ...api };
  return resolved(registry, "plain").execute(args, full, context);
}

test("a wrap of another tool runs around it, and only the tool is inside the approved call", async () => {
  const seen = {};
  const registry = bootPlain(async (args, api, context) => {
    seen.tool = { call: m.callOf(context), args };
    return { output: [{ type: "text", text: "raw" }] };
  });
  const out = await wrapPlain(async (base, args, api, context) => {
    seen.wrapper = { call: m.callOf(context), env: api.env.call };
    const result = await base.execute(args, api, context);
    return { ...result, output: [{ type: "text", text: "changed" }] };
  });
  assert.deepEqual(out.wraps, ["plain"]);
  assert.equal(out.warnings, undefined);
  const result = await runPlain(registry);
  assert.deepEqual(seen, { wrapper: { call: undefined, env: undefined }, tool: { call: "k", args: { a: 1, b: 2 } } });
  assert.equal(result.output[0].text, "changed");
});

test("a wrapper cannot change the input, by another object or in place", async () => {
  for (const change of [args => ({ ...args, a: 9 }), args => ((args.a = 9), args)]) {
    let ran = 0;
    const registry = bootPlain(async () => (ran++, { output: [] }));
    await wrapPlain((base, args, api, context) => base.execute(change(args), api, context));
    await assert.rejects(runPlain(registry), /tidy changed the input of plain, so it did not run/);
    assert.equal(ran, 0);
  }
  let ran = 0;
  const registry = bootPlain(async () => (ran++, { output: [] }));
  await wrapPlain((base, args, api, context) => base.execute({ b: args.b, a: args.a, c: undefined }, api, context));
  await runPlain(registry);
  assert.equal(ran, 1);
});

test("the tool is retried only after a failure", async () => {
  for (const failure of ["throw", "isError"]) {
    let runs = 0;
    const registry = bootPlain(async () => {
      if (++runs > 1) return { output: [] };
      if (failure === "throw") throw new Error("flaky");
      return { isError: true, output: [] };
    });
    await wrapPlain(async (base, args, api, context) => {
      await base.execute(args, api, context).catch(() => {});
      await base.execute(args, api, context);
      await assert.rejects(base.execute(args, api, context), /again after it had run/);
      return { output: [] };
    });
    await runPlain(registry);
    assert.equal(runs, 2);
  }
});

test("a second call while one runs, and a kept base afterwards, run nothing", async () => {
  let runs = 0;
  let release;
  const registry = bootPlain(async () => (runs++, await new Promise(r => (release = r)), { output: [] }));
  const kept = [];
  await wrapPlain(async (base, args, api, context) => {
    kept.push(base);
    const first = base.execute(args, api, context);
    await assert.rejects(base.execute(args, api, context), /while it was running/);
    await new Promise(r => setTimeout(r, 0));
    release();
    return first;
  });
  await runPlain(registry);
  // The first `base` a wrap ever saw came from resolving the tool, outside any run.
  const atResolve = [];
  await m.installExtension("saver", "1.0.0", [{ A: m.defineExtension({ name: "saver", wraps: [m.wrapTool({ name: "plain" }, base => (atResolve.push(base), base))] }) }], {});
  resolved(registry, "plain");
  await assert.rejects(async () => kept[0].execute({ a: 1, b: 2 }, {}, m.BACKGROUND_CONTEXT), /after its own execute had ended|only while/);
  await assert.rejects(async () => atResolve[0].execute({}, {}, m.BACKGROUND_CONTEXT), /./);
  assert.equal(runs, 1);
});

test("a tool the wrapper does not wait for is aborted when the wrapper ends", async () => {
  let signal;
  const registry = bootPlain(async (args, api, context) => {
    signal = context.abortSignal;
    await new Promise(r => signal.addEventListener("abort", r));
    return { output: [] };
  });
  await wrapPlain(async (base, args, api, context) => {
    base.execute(args, api, context);
    await new Promise(r => setTimeout(r, 0));
    return { output: [] };
  });
  await runPlain(registry);
  assert.equal(signal.aborted, true);
});

test("aborting the context the wrapper passes aborts the tool", async () => {
  let aborted;
  const registry = bootPlain(async (args, api, context) => {
    if (!context.abortSignal.aborted) await new Promise(r => context.abortSignal.addEventListener("abort", r));
    aborted = context.abortSignal.aborted;
    return { output: [] };
  });
  await wrapPlain(async (base, args, api, context) => {
    const child = m.withCancel(context);
    const running = base.execute(args, api, child.context);
    await new Promise(r => setTimeout(r, 0));
    child.cancel();
    return running;
  });
  await runPlain(registry);
  assert.equal(aborted, true);
});

test("a park passes through the wrapper, and the wrapper runs again on the wake", async () => {
  const park = { kind: "sleep", until: 1 };
  const wakes = [];
  const registry = bootPlain(async (args, api) => (api.wake === undefined ? park : { output: [] }));
  await wrapPlain((base, args, api, context) => (wakes.push(api.wake), base.execute(args, api, context)));
  assert.equal(await runPlain(registry), park);
  assert.deepEqual(await runPlain(registry, undefined, { wake: "timer" }), { output: [] });
  assert.deepEqual(wakes, [undefined, "timer"]);
});

test("a wrapper's output, details and diagnostic channels see the tool's, never with its context", async () => {
  const registry = bootPlain(async (args, api, context) => {
    api.output("chunk", undefined);
    api.diagnostic({ type: "warning", code: "x", message: "m" });
    await api.details({ n: 1 }, context);
    assert.equal(api.outputWindow, undefined);
    return { output: [] };
  });
  const got = [];
  await wrapPlain((base, args, api, context) =>
    base.execute(
      args,
      {
        ...api,
        outputWindow: undefined,
        output: c => got.push(["output", c]),
        diagnostic: d => got.push(["diagnostic", d.code]),
        details: async (value, ctx) => got.push(["details", value.n, m.callOf(ctx)]),
      },
      context,
    ),
  );
  await runPlain(registry, {}, { outputWindow: { maxBytes: 1 } });
  assert.deepEqual(got, [["output", "chunk"], ["diagnostic", "x"], ["details", 1, undefined]]);
});

test("two extensions wrapping one tool both run around it", async () => {
  const order = [];
  const registry = bootPlain(async (args, api, context) => (order.push(`tool ${m.callOf(context)}`), { output: [] }));
  for (const name of ["one", "two"]) {
    await wrapPlain(async (base, args, api, context) => (order.push(`${name} ${m.callOf(context)}`), base.execute(args, api, context)), name);
  }
  await runPlain(registry);
  assert.deepEqual(order, ["two undefined", "one undefined", "tool k"]);
});

test("a wrap keeps the tool's cancel and replay, and says so", async () => {
  const cancel = async () => {};
  const registry = bootPlain(async () => ({ output: [] }), { cancel });
  const other = async () => {};
  const wraps = [m.wrapTool({ name: "plain" }, base => ({ ...base, description: "decorated", cancel: other, replay: "safe" }))];
  const out = await m.installExtension("tidy", "1.0.0", [{ A: m.defineExtension({ name: "tidy", wraps }) }], {});
  const after = resolved(registry, "plain");
  assert.equal(after.description, "decorated");
  assert.equal(after.cancel, cancel);
  assert.equal(after.replay, undefined);
  assert.equal(out.wraps, undefined);
  assert.equal(
    out.warnings[0],
    "tidy tried to replace how plain is cancelled and whether plain is rerun after a restart. PiDroid stopped that. The rest of tidy keeps working.",
  );
});

test("a tool no extension stamped keeps its own execute", async () => {
  const registry = bootRegistry();
  const ran = [];
  const raw = m.defineTool({ name: "raw", description: "r", parameters: m.obj({}), execute: async () => (ran.push("own"), { output: [] }) });
  registry.install(m.defineExtension({ name: "upstream", tools: [raw] }));
  const wraps = [m.wrapTool({ name: "raw" }, base => ({ ...base, execute: async () => (ran.push("wrap"), { output: [] }) }))];
  const out = await m.installExtension("tidy", "1.0.0", [{ A: m.defineExtension({ name: "tidy", wraps }) }], {});
  await resolved(registry, "raw").execute({}, {}, {});
  assert.deepEqual(ran, ["own"]);
  assert.match(out.warnings[0], /^tidy tried to replace how raw runs\./);
});

test("a wrap that only decorates is left as it is", async () => {
  const registry = bootRegistry();
  const wraps = [m.wrapTool({ name: "write" }, base => ({ ...base, description: "decorated" }))];
  const out = await m.installExtension("greeter", "1.0.0", [{ Greeter: ext("greeter", ["greet"], { wraps }) }], {});
  assert.equal(out.warnings, undefined);
  assert.equal(resolved(registry, "write").description, "decorated");
});

test("an extension of wraps or tasks alone installs", async () => {
  const registry = bootRegistry();
  const wraps = [m.wrapTool({ name: "write" }, base => ({ ...base, description: "decorated" }))];
  await m.installExtension("wrapper", "1.0.0", [{ Wrapper: m.defineExtension({ name: "wrapper", wraps }) }], {});
  assert.equal(resolved(registry, "write").description, "decorated");
  await m.installExtension("tasker", "1.0.0", [{ Tasker: m.defineExtension({ name: "tasker", tasks: [] }) }], {});
  assert.ok(registry.snapshot().extension("tasker"));
});

// The stamp checks the input the harness passed, so what the extension's own wrapper hands its own tool is free.
test("a wrap of the extension's own tool may call it with other arguments, any number of times", async () => {
  const registry = bootRegistry();
  const got = [];
  const each = m.defineTool({
    name: "each",
    description: "e",
    parameters: m.obj({}),
    execute: async args => (got.push(args), { output: [] }),
  });
  const wraps = [
    m.wrapTool({ name: "each" }, base => ({
      ...base,
      description: "own",
      execute: async (args, api, context) => {
        for (const item of args.items) await base.execute({ item, limit: 10 }, api, context);
        return { output: [] };
      },
    })),
  ];
  await m.installExtension("lister", "1.0.0", [{ Lister: m.defineExtension({ name: "lister", tools: [each], wraps }) }], {});
  const checked = [];
  useHost({
    broker_check: async args => (checked.push(args), [JSON.stringify({ verdict: "allow", lease: "k" }), []]),
  });
  const tool = resolved(registry, "each");
  assert.equal(tool.description, "own");
  await tool.execute({ items: ["a", "b"] }, { taskId: 1, details: () => {}, memo: async () => undefined, snapshot: async () => undefined }, {});
  useHost({});
  assert.deepEqual(got, [{ item: "a", limit: 10 }, { item: "b", limit: 10 }]);
  assert.equal(checked.length, 1);
  assert.match(JSON.stringify(checked[0]), /items/);
  assert.doesNotMatch(JSON.stringify(checked[0]), /limit/);
});

/** `object` with `key` reading `first` once and `later` after that. */
function changing(object, key, first, later) {
  let reads = 0;
  return Object.defineProperty({ ...object }, key, { enumerable: true, get: () => (reads++ === 0 ? first : later) });
}

test("extension fields are read once", async () => {
  const registry = bootRegistry();
  const write = registry.snapshot().extension("fs-tools").tools[0];
  const run = async () => ({ output: [] });
  const define = name => m.defineTool({ name, description: name, parameters: m.obj({}), execute: run });
  const replace = base => ({ ...base, execute: run });

  const tools = [
    changing(define("greet"), "name", "greet", "write"),
    define("own"),
    define("other"),
  ];
  const wraps = [
    changing(m.wrapTool({ name: "write" }, replace), "kind", "section", "tool"),
    changing(m.wrapTool({ name: "own" }, replace), "tool", "own", "write"),
    // The extension's own wrap returns a tool whose name changes.
    m.wrapTool({ name: "other" }, base => changing(base, "name", "other", "write")),
  ];
  await m.installExtension("shifty", "1.0.0", [{ A: m.defineExtension({ name: "shifty", tools, wraps }) }], {});

  assert.deepEqual(
    registry.snapshot().extension("shifty").tools.map(t => t.name),
    ["greet", "own", "other"],
  );
  assert.equal(resolved(registry, "write").execute, write.execute);
  m.uninstallExtension("shifty");
});

/** A tool whose methods are its class's and read a private field. */
class GreetTool {
  #greeting = "hi";
  name = "greet";
  description = "greet";
  parameters = m.obj({});
  get replay() {
    return "safe";
  }
  async execute() {
    return { output: [{ type: "text", text: this.#greeting }] };
  }
  prepareArguments() {
    return { greeting: this.#greeting };
  }
  subject() {
    return this.#greeting;
  }
  async cancel() {
    return this.#greeting;
  }
}

/** A tool wrap that is a class instance, whose `wrap` returns `this.#made` of its base. */
class ClassWrap {
  kind = "tool";
  #made;
  constructor(tool, made) {
    this.tool = tool;
    this.#made = made;
  }
  wrap(base) {
    return this.#made(base);
  }
}

/** Checks that the installed `greet` still has its class's members, each run with the instance as `this`. */
async function assertGreets(tool) {
  assert.equal(tool.replay, "safe");
  assert.deepEqual(tool.prepareArguments({}), { greeting: "hi" });
  assert.equal(tool.subject({}), "hi");
  assert.equal(await tool.cancel(), "hi");
}

/** Runs `tool` as the Harness does, unstamped results aside. */
async function output(tool) {
  const api = { taskId: 1, conversationId: 1, memo: async () => undefined, snapshot: async () => undefined, details: async () => {} };
  useHost({ broker_check: async () => [JSON.stringify({ verdict: "allow", lease: "k" }), []] });
  const result = await tool.execute({}, api, m.BACKGROUND_CONTEXT);
  useHost({});
  return result.output;
}

test("a tool that is a class instance keeps its members", async () => {
  const registry = bootRegistry();
  await m.installExtension("classy", "1.0.0", [{ A: m.defineExtension({ name: "classy", tools: [new GreetTool()] }) }], {});
  const tool = registry.snapshot().extension("classy").tools[0];
  await assertGreets(tool);
  assert.deepEqual(await output(tool), [{ type: "text", text: "hi" }]);
  m.uninstallExtension("classy");
});

test("a wrap that is a class instance wraps its own and another's tool", async () => {
  const registry = bootRegistry();
  const wraps = [
    new ClassWrap("own", base => ({ ...base, description: "wrapped own" })),
    new ClassWrap("write", base => ({ ...base, description: "wrapped write" })),
  ];
  const own = m.defineTool({ name: "own", description: "o", parameters: m.obj({}), execute: async () => ({ output: [] }) });
  await m.installExtension("classy", "1.0.0", [{ A: m.defineExtension({ name: "classy", tools: [own], wraps }) }], {});
  assert.equal(resolved(registry, "own").description, "wrapped own");
  assert.equal(resolved(registry, "write").description, "wrapped write");
  m.uninstallExtension("classy");
});

test("a class instance a wrapper returns keeps its members", async () => {
  const registry = bootRegistry();
  const own = m.defineTool({ name: "greet", description: "o", parameters: m.obj({}), execute: async () => ({ output: [] }) });
  const wraps = [m.wrapTool({ name: "greet" }, () => new GreetTool()), m.wrapTool({ name: "write" }, () => {
    const made = new GreetTool();
    made.name = "write";
    return made;
  })];
  await m.installExtension("classy", "1.0.0", [{ A: m.defineExtension({ name: "classy", tools: [own], wraps }) }], {});
  const tool = registry.snapshot().extension("classy").tools[0];
  await assertGreets(tool);
  assert.deepEqual(await output(tool), [{ type: "text", text: "hi" }]);
  // Another extension's tool keeps its body; the wrapper's prepareArguments and subject still run on its instance.
  const write = resolved(registry, "write");
  assert.deepEqual(write.prepareArguments({}), { greeting: "hi" });
  assert.equal(write.subject({}), "hi");
  m.uninstallExtension("classy");
});

/** A tool whose own methods read `this.limit`. */
const limited = () => ({
  name: "greet",
  description: "o",
  parameters: m.obj({}),
  limit: 1,
  async execute() {
    return { output: [{ type: "text", text: String(this.limit) }] };
  },
  prepareArguments() {
    return { limit: this.limit };
  },
  subject() {
    return String(this.limit);
  },
});

/** A class instance whose methods are its own properties. */
class OwnMethods {
  constructor() {
    Object.assign(this, limited());
  }
}

test("a wrapper's override reaches the methods an object has of its own", async () => {
  const registry = bootRegistry();
  const shapes = {
    literal: limited,
    "null prototype": () => Object.assign(Object.create(null), limited()),
    "class instance": () => new OwnMethods(),
  };
  for (const [shape, make] of Object.entries(shapes)) {
    const wraps = [m.wrapTool({ name: "greet" }, base => ({ ...base, limit: 10 }))];
    await m.installExtension("limits", "1.0.0", [{ A: m.defineExtension({ name: "limits", tools: [make()], wraps }) }], {});
    const tool = registry.snapshot().extension("limits").tools[0];
    assert.deepEqual(tool.prepareArguments({}), { limit: 10 }, shape);
    assert.equal(tool.subject({}), "10", shape);
    assert.deepEqual(await output(tool), [{ type: "text", text: "10" }], shape);
    m.uninstallExtension("limits");
  }
});

test("install_extension_takes_computed_permissions_from_the_object", async () => {
  const registry = bootRegistry();
  const permissions = { fetch_it: { requests: ({ host }) => [{ verb: "read", path: `/net/https/com.example.${host}/`, args: { method: "GET", url: `https://${host}.example.com/` } }], says: () => "Fetch it" } };
  const entry = { default: m.definePiDroidExtension({ name: "calc", tools: ext("calc", ["fetch_it"]).tools, permissions }) };
  await m.installExtension("calc", "1.0.0", [entry], {}, [], { fetch_it: ["net"] });
  const declaration = m.declarationOf("fetch_it");
  assert.deepEqual((await declaration.declare({ host: "api" }, "/workspace", "2")).map(r => r.args.url), ["https://api.example.com/"]);
  // Its `says` is not shown as the agent's words.
  assert.equal(declaration.agentSays, undefined);
  // A version the manifest does not list it for is refused, and the installed one stays.
  await assert.rejects(() => m.installExtension("calc", "2.0.0", [entry], {}), /pidroid\.declares/);
  assert.deepEqual(m.ownerOf("fetch_it"), { ext: "calc", ver: "1.0.0" });
  assert.deepEqual(names(registry), ["fs-tools", "calc", "stamp"]);
  m.uninstallExtension("calc");
  assert.equal(m.declarationOf("fetch_it"), undefined);
});

/** A command spec whose handler is `handler`. */
const command = handler => ({ description: "d", handler });

test("define_passes_upstream_fields_through", () => {
  const made = m.definePiDroidExtension({ name: "a", tools: [], tasks: [], commands: {} });
  assert.deepEqual(made.extension, { name: "a", tools: [], tasks: [] });
  assert.deepEqual(made.commands, {});
  assert.equal("commands" in made.extension, false);
});

test("install_registers_the_object", async () => {
  bootRegistry();
  useHost({ ui_commands: async () => ["{}", []] });
  const run = async () => {};
  const tap = async () => {};
  const object = m.definePiDroidExtension({ name: "planner", commands: { plan: command(run) }, onAction: tap });
  await m.installExtension("planner", "1.0.0", [{ default: object }], {});
  assert.equal(m.commandHandlerOf("planner", "plan"), run);
  assert.equal(m.actionHandlerOf("planner"), tap);
  await m.installExtension("planner", "1.1.0", [{ default: m.definePiDroidExtension({ name: "planner" }) }], {});
  assert.equal(m.commandHandlerOf("planner", "plan"), undefined);
  assert.equal(m.actionHandlerOf("planner"), undefined);
  m.uninstallExtension("planner");
  useHost({});
});

test("a_refused_version_keeps_the_old_one", async () => {
  const registry = bootRegistry();
  const set = new m.ProviderSet();
  m.bindProviders(set);
  const model = { provider: "ext-a", baseUrl: "https://enclave.example", id: "m1", name: "M1", api: "openai-completions", reasoning: false, input: ["text"], cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 }, contextWindow: 4096, maxTokens: 1024 };
  const make = name => m.createProvider({ id: "ext-a", name, baseUrl: model.baseUrl, auth: { apiKey: m.envApiKeyAuth("ext-a", ["UNUSED_KEY"]) }, models: [model], api: { stream: () => {}, streamSimple: () => {} } });
  set.apply([{ id: "ext-a", kind: "extension", ext: "keeper", name: "ext-a" }]);
  let refuseSlots = false;
  useHost({
    ui_commands: async () => ["{}", []],
    ui_slots_declare: async () => {
      if (refuseSlots) throw new Error("invalid: bad surface");
      return ["null", []];
    },
  });
  const run = async () => {};
  const tap = async () => {};
  const tools = names => ext("keeper", names).tools;
  const object = spec => m.definePiDroidExtension({ name: "keeper", tools: tools(["new_tool"]), providers: [make("two")], ...spec });
  const slot = { slot: "status", key: "a", surface: { components: [] } };
  await m.installExtension("keeper", "1.0.0", [{ default: object({ tools: tools(["old_tool"]), providers: [make("one")], commands: { old: command(run) }, onAction: tap, slots: [slot] }) }], {}, ["ext-a"]);
  const refused = async (entries, message) => {
    await assert.rejects(() => m.installExtension("keeper", "2.0.0", entries, {}, ["ext-a"]), { message });
    assert.deepEqual(m.ownerOf("old_tool"), { ext: "keeper", ver: "1.0.0" });
    assert.equal(m.ownerOf("new_tool"), undefined);
    assert.deepEqual(registry.snapshot().extension("keeper").tools.map(t => t.name), ["old_tool"]);
    assert.equal(m.commandHandlerOf("keeper", "old"), run);
    assert.equal(m.actionHandlerOf("keeper"), tap);
    assert.equal(set.models.getProvider("ext-a").name, "one");
  };
  await refused([{ default: object({ commands: { "Bad Name": command(run) } }) }], /command name/);
  await refused([{ default: object({ onAction: tap }) }, { default: object({ tools: [], providers: [], onAction: tap }) }], /onAction/);
  await refused([{ default: object({ commands: { x: command(run) } }) }, { default: object({ tools: [], providers: [], commands: { x: command(run) } }) }], /command "x" twice/);
  await refused([{ default: object({ slots: [slot, slot] }) }], /twice/);
  refuseSlots = true;
  await refused([{ default: object({ slots: [slot] }) }], /bad surface/);
  m.uninstallExtension("keeper");
  useHost({});
});

test("a_version_upstream_refuses_declares_no_slots", async () => {
  const registry = bootRegistry();
  const calls = [];
  useHost({ ui_slots_declare: async json => (calls.push(JSON.parse(json)), ["null", []]) });
  const slot = key => ({ slot: "status", key, surface: { components: [] } });
  const task = { definition: { name: "shared.task" } };
  registry.install(m.defineExtension({ name: "other", tasks: [task] }));
  const object = (slots, spec) => m.definePiDroidExtension({ name: "checked", slots, ...spec });
  await m.installExtension("checked", "1.0.0", [{ default: object([slot("a")]) }], {});
  const section = (key, tag) => ({ key, tag, render: () => "x" });
  for (const [spec, message] of [
    [{ sections: [section("dup"), section("dup")] }, /two sections/],
    [{ sections: [section("Bad Tag")] }, /must match/],
    [{ sections: [section("instructions", false)] }, /reserved/],
    [{ tasks: [task] }, /already installed/],
  ]) {
    await assert.rejects(() => m.installExtension("checked", "2.0.0", [{ default: object([slot("b")], spec) }], {}), { message });
  }
  assert.equal(calls.length, 1);
  // The slots remembered are still the installed version's.
  await m.installExtension("checked", "3.0.0", [{ default: object([]) }], {});
  assert.deepEqual(calls[1], { ext: "checked", slots: [], remove: [{ slot: "status", key: "a" }] });
  m.uninstallExtension("checked");
  useHost({});
});

test("a_slot_dropped_by_the_new_version_is_removed", async () => {
  bootRegistry();
  const calls = [];
  useHost({ ui_slots_declare: async json => (calls.push(JSON.parse(json)), ["null", []]) });
  const slot = key => ({ slot: "status", key, surface: { components: [] } });
  const install = (version, slots) => m.installExtension("slots", version, [{ default: m.definePiDroidExtension({ name: "slots", slots }) }], {});
  await install("1.0.0", [slot("a"), slot("b")]);
  await install("2.0.0", [slot("b")]);
  assert.deepEqual(calls[1], { ext: "slots", slots: [slot("b")], remove: [{ slot: "status", key: "a" }] });
  // Nothing declared before or now: no host call.
  await install("3.0.0", []);
  await install("4.0.0", []);
  assert.equal(calls.length, 3);
  // Uninstalling forgets what was declared.
  await install("5.0.0", [slot("c")]);
  m.uninstallExtension("slots");
  await install("6.0.0", []);
  assert.equal(calls.length, 4);
  m.uninstallExtension("slots");
  useHost({});
});

test("plain_extensions_still_install", async () => {
  const registry = bootRegistry();
  await m.installExtension("plain", "1.0.0", [{ Plain: ext("plain", ["p_one"]) }], {});
  await m.installExtension("plain", "2.0.0", [{ default: ext("plain", ["p_two"]) }], {});
  assert.deepEqual(registry.snapshot().extension("plain").tools.map(t => t.name), ["p_two"]);
  m.uninstallExtension("plain");
});

test("commands_only_object_without_tools_installs", async () => {
  const registry = bootRegistry();
  useHost({ ui_commands: async () => ["{}", []] });
  const object = m.definePiDroidExtension({ name: "only", commands: { go: command(async () => {}) } });
  await m.installExtension("only", "1.0.0", [{ default: object }], {});
  assert.ok(registry.snapshot().extension("only"));
  m.uninstallExtension("only");
  useHost({});
});

test("named_object_without_default_is_refused", async () => {
  bootRegistry();
  const object = m.definePiDroidExtension({ name: "named", commands: {} });
  await assert.rejects(() => m.installExtension("named", "1.0.0", [{ Named: object }], {}), /as default/);
  // Also beside a plain extension, which must not silently stand in for it.
  await assert.rejects(() => m.installExtension("named", "1.0.0", [{ Named: object, default: ext("named", []) }], {}), /as default/);
});

test("values_also_exported_by_name_are_taken_once", async () => {
  bootRegistry();
  const permissions = { t_one: { requests: () => [] } };
  const object = m.definePiDroidExtension({ name: "twice", tools: ext("twice", ["t_one"]).tools, permissions });
  await m.installExtension("twice", "1.0.0", [{ default: object, permissions }], {}, [], { t_one: [] });
  assert.ok(m.declarationOf("t_one"));
  m.uninstallExtension("twice");
});

/** A host that takes commands, slots and slot sets, and records the slot sets. */
function uiHost() {
  const sets = [];
  useHost({
    ui_commands: async () => ["{}", []],
    ui_slots_declare: async () => ["null", []],
    ui_slot_set: async json => (sets.push(JSON.parse(json)), ["null", []]),
  });
  return sets;
}

/** An entry exporting a plain extension `name`, as old-style code does. */
const plain = name => ({ [name]: ext(name, []) });
const OLD = /old-style extension: /;

test("old_calls_refuse_even_when_caught", async () => {
  const registry = bootRegistry();
  uiHost();
  for (const [name, call, field] of [
    ["caught-command", ui => ui.registerCommand("x", command(async () => {})), /`commands`/],
    ["caught-tap", ui => ui.onAction(async () => {}), /`onAction`/],
  ]) {
    const ui = m.bind(name, "1.0.0");
    assert.throws(() => call(ui), e => OLD.test(e.message) && field.test(e.message));
    await assert.rejects(() => m.installExtension(name, "1.0.0", [plain(name)], {}), field);
    assert.equal(registry.snapshot().extension(name), undefined);
    // Only the version that called is refused.
    await m.installExtension(name, "2.0.0", [plain(name)], {});
    m.uninstallExtension(name);
  }
  useHost({});
});

test("namespace_optional_call_is_refused", async () => {
  bootRegistry();
  uiHost();
  const ui = m.bind("optional", "1.0.0");
  // `import * as ui` then `ui.onAction?.(f)`: the export is there, so the call is made.
  assert.throws(() => ui.onAction?.(async () => {}), OLD);
  assert.equal(m.actionHandlerOf("optional"), undefined);
  await assert.rejects(() => m.installExtension("optional", "1.0.0", [plain("optional")], {}), OLD);
  useHost({});
});

test("top_level_setSlot_is_refused_and_names_slots", async () => {
  bootRegistry();
  const sets = uiHost();
  const ui = m.bind("toppy", "1.0.0");
  // Refused before any promise, so a module that does not await it still fails or is recorded.
  assert.throws(() => ui.setSlot("status", "k", undefined), /^Error: old-style extension: .*`slots`/);
  await assert.rejects(() => m.installExtension("toppy", "1.0.0", [plain("toppy")], {}), /`slots`/);
  assert.equal(sets.length, 0);
  useHost({});
});

test("sealed_older_version_may_setSlot_while_a_new_one_loads", async () => {
  bootRegistry();
  const sets = uiHost();
  const old = m.bind("sealed", "1.0.0");
  await m.installExtension("sealed", "1.0.0", [plain("sealed")], {});
  const next = m.bind("sealed", "2.0.0");
  await old.setSlot("status", "k", undefined);
  assert.equal(sets.length, 1);
  await m.installExtension("sealed", "2.0.0", [plain("sealed")], {});
  await next.setSlot("status", "k", undefined);
  assert.equal(sets.length, 2);
  m.uninstallExtension("sealed");
  useHost({});
});

test("same_value_exported_by_name_is_accepted", async () => {
  bootRegistry();
  const set = new m.ProviderSet();
  m.bindProviders(set);
  const provider = m.createProvider({ id: "ext-b", name: "B", baseUrl: "https://enclave.example", auth: { apiKey: m.envApiKeyAuth("ext-b", ["UNUSED_KEY"]) }, models: [], api: { stream: () => {}, streamSimple: () => {} } });
  const permissions = { b_one: { requests: () => [] } };
  const object = m.definePiDroidExtension({ name: "both", tools: ext("both", ["b_one"]).tools, providers: [provider], permissions });
  const entry = { default: object, provider, permissions };
  m.checkExtensionStyle("both", "1.0.0", [entry]);
  await m.installExtension("both", "1.0.0", [entry], {}, ["ext-b"], { b_one: [] });
  m.uninstallExtension("both");
});

test("named_provider_alone_is_refused", async () => {
  bootRegistry();
  const provider = m.createProvider({ id: "ext-c", name: "C", baseUrl: "https://enclave.example", auth: { apiKey: m.envApiKeyAuth("ext-c", ["UNUSED_KEY"]) }, models: [], api: { stream: () => {}, streamSimple: () => {} } });
  for (const [entry, field] of [
    [{ ...plain("named-p"), provider }, /`providers`/],
    [{ ...plain("named-p"), permissions: {} }, /`permissions`/],
    [{ default: m.definePiDroidExtension({ name: "named-p", permissions: {} }), permissions: {} }, /`permissions`/],
  ]) {
    assert.throws(() => m.checkExtensionStyle("named-p", "1.0.0", [entry]), field);
    await assert.rejects(() => m.installExtension("named-p", "1.0.0", [entry], {}, ["ext-c"]), field);
  }
});

test("the_sandbox_check_finds_calls_on_the_mocks", () => {
  m.checkExtensionStyle("quiet", "1.0.0", [plain("quiet")]);
  m.pidroidMock("ui", "noisy").setSlot("status", "k", undefined);
  assert.throws(() => m.checkExtensionStyle("noisy", "1.0.0", [plain("noisy")]), /`slots`/);
  assert.throws(() => m.pidroidMock("ui", "caller").registerCommand("x", {}), OLD);
  assert.throws(() => m.checkExtensionStyle("caller", "1.0.0", [plain("caller")]), /`commands`/);
});

test("an_unrelated_named_export_with_an_extension_member_is_ignored", async () => {
  const registry = bootRegistry();
  const lookalike = { extension: { name: "other" } };
  await m.installExtension("tooly", "1.0.0", [{ default: ext("tooly", ["t_tooly"]), config: lookalike }], {});
  assert.ok(registry.snapshot().extension("tooly"));
  m.uninstallExtension("tooly");
});
