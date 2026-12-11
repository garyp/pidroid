// The `pidroid:*` module plumbing (build-plugin.mjs) and the built-in version stamp (src/builtins/install.ts).
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";
import { pidroidModules } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";

/** Bundles `contents` (a TS module resolved from the package root) for Node and imports it. */
async function bundleAndImport(contents, sourcefile) {
  const out = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-modules-")), "out.mjs");
  await build({
    stdin: { contents, resolveDir: ".", sourcefile, loader: "ts" },
    outfile: out,
    bundle: true,
    format: "esm",
    platform: "node",
    logLevel: "silent",
    plugins: [pidroidModules({ roots: ["test/fixtures/builtins"] })],
  });
  return import(pathToFileURL(out).href);
}

test("each_builtin_gets_its_own_instance", async () => {
  const m = await bundleAndImport(
    'export { ext as a, hasUpdate as aUpdate } from "./test/fixtures/builtins/a/index.ts";\n' +
      'export { ext as b, hasUpdate as bUpdate } from "./test/fixtures/builtins/b/index.ts";\n',
    "entry.ts",
  );
  assert.equal(m.a, "a");
  assert.equal(m.b, "b");
  assert.ok(m.aUpdate && m.bUpdate);
});

test("surface_apply_names_its_extension", async () => {
  // `apply` is exported to every built-in's instance (P6, P7); Rust refuses it to all but the a2ui built-in, so the
  // call must name the instance's extension, as `update` does.
  installFakeHost();
  const calls = [];
  useHost({ surface_apply: async json => (calls.push(JSON.parse(json)), [JSON.stringify({ updated: 1 }), []]) });
  const m = await bundleAndImport('export { apply } from "./test/fixtures/builtins/a/index.ts";\n', "apply.ts");
  const messages = [{ version: "1.0", updateDataModel: { surfaceId: "t", path: "/x", value: 1 } }];
  assert.deepEqual(await m.apply(messages, { conversationId: "2" }), { updated: 1 });
  assert.deepEqual(calls, [{ ext: "a", conversationId: "2", messages }]);
});

test("device_module_exports_calendar", async () => {
  const { PIDROID_MODULES } = await import("../build-plugin.mjs");
  assert.deepEqual(PIDROID_MODULES.device, ["ext", "share", "notify", "open", "calendar"]);
  // A built-in importing `calendar` from pidroid:device gets its instance's wrappers.
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-cal-"));
  fs.mkdirSync(path.join(root, "cal"));
  fs.writeFileSync(
    path.join(root, "cal", "index.ts"),
    'import { calendar, ext } from "pidroid:device";\nexport { calendar, ext };\n',
  );
  const out = path.join(root, "out.mjs");
  installFakeHost();
  await build({
    entryPoints: [path.join(root, "cal", "index.ts")],
    outfile: out,
    bundle: true,
    format: "esm",
    platform: "node",
    logLevel: "silent",
    plugins: [pidroidModules({ roots: [root] })],
  });
  const m = await import(pathToFileURL(out).href);
  assert.equal(m.ext, "cal");
  assert.deepEqual(Object.keys(m.calendar), ["list", "events", "search", "event"]);
  const calls = [];
  useHost({ device_read: async json => (calls.push(JSON.parse(json)), [JSON.stringify({ calendars: [], notAllowed: 0, truncated: false, notes: [] }), []]) });
  await m.calendar.list({});
  assert.deepEqual(calls, [{ ext: "cal", path: "/device/calendar", args: { op: "list" } }]);
  useHost({});
});

test("device_mock_keeps_real_builders", async () => {
  installFakeHost();
  const { pidroidMock, DeviceError } = await bundleAndImport(
    'export { pidroidMock } from "./src/ext-test.ts";\nexport { DeviceError } from "./src/pidroid/device.ts";\n',
    "mock.ts",
  );
  const device = pidroidMock("device", "x");
  assert.deepEqual(Object.keys(device), ["ext", "share", "notify", "open", "calendar"]);
  const events = device.calendar.events;
  // The op is a spy; its builder and schemas are the real ones.
  assert.equal(typeof events.mock, "object");
  assert.equal(events.request.mock, undefined);
  assert.deepEqual(events.request({ from: "a", to: "b" }), { verb: "read", path: "/device/calendar", args: { from: "a", op: "events", to: "b" } });
  assert.deepEqual(device.share.request({ text: "t" }), { verb: "call", path: "/device/share", args: { op: "share", text: "t" } });
  assert.deepEqual(events.schema.required, ["events", "truncated", "notes"]);
  assert.equal(events.toolSchema.oneOf.length, 2);
  // Minimal valid values; `event` rejects, as a calendar the test never allowed would.
  assert.deepEqual(await device.share({ text: "t" }), { shown: "activity" });
  assert.deepEqual(await device.calendar.list({}), { calendars: [], notAllowed: 0, truncated: false, notes: [] });
  assert.deepEqual(await events({ from: "a", to: "b" }), { events: [], truncated: false, notes: [] });
  assert.deepEqual(await device.calendar.search({ query: "q" }), { events: [], truncated: false, notes: [] });
  const e = await device.calendar.event({ calendarId: "1", eventId: "2", begin: "b" }).then(
    () => assert.fail("resolved"),
    e => e,
  );
  assert.ok(e instanceof DeviceError);
  assert.deepEqual(e.data, { code: "device_error", detail: "mock" });
  assert.deepEqual(events.mock.calls, [[{ from: "a", to: "b" }]]);
});

test("import_outside_builtins_fails", async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-outside-"));
  fs.mkdirSync(path.join(dir, "src"));
  const file = path.join(dir, "src", "x.ts");
  fs.writeFileSync(file, 'import { update } from "pidroid:surface";\nexport const u = update;\n');
  await assert.rejects(
    build({
      entryPoints: [file],
      bundle: true,
      write: false,
      format: "esm",
      platform: "neutral",
      logLevel: "silent",
      plugins: [pidroidModules({ roots: ["test/fixtures/builtins"] })],
    }),
    e => {
      const text = e.errors.map(x => x.text).join("\n");
      assert.match(text, /src[\\/]x\.ts/);
      assert.match(text, /pidroid:surface/);
      return true;
    },
  );
});

test("unknown_pidroid_module_fails", async () => {
  await assert.rejects(
    build({
      stdin: { contents: 'import "pidroid:nope";\n', resolveDir: "test/fixtures/builtins/a", sourcefile: "test/fixtures/builtins/a/y.ts", loader: "ts" },
      bundle: true,
      write: false,
      logLevel: "silent",
      plugins: [pidroidModules({ roots: ["test/fixtures/builtins"] })],
    }),
    e => /pidroid:nope/.test(e.errors.map(x => x.text).join("\n")),
  );
});

test("stamp_details_shapes", async () => {
  const { stampDetails } = await bundleAndImport('export { stampDetails } from "./src/builtins/install.ts";\n', "stamp.ts");
  const stamp = { ext: "e", ver: "1.0.0" };
  assert.deepEqual(stampDetails({ n: 1 }, "e", "1.0.0"), { n: 1, _pidroid: stamp });
  assert.deepEqual(stampDetails("s", "e", "1.0.0"), { value: "s", _pidroid: stamp });
  assert.deepEqual(stampDetails(undefined, "e", "1.0.0"), { _pidroid: stamp });
  assert.deepEqual(stampDetails(null, "e", "1.0.0"), { value: null, _pidroid: stamp });
  assert.deepEqual(stampDetails([1], "e", "1.0.0"), { value: [1], _pidroid: stamp });
  // A tool cannot forge another extension's stamp.
  assert.deepEqual(stampDetails({ _pidroid: { ext: "x", ver: "9" } }, "e", "1.0.0"), { _pidroid: stamp });
});

/** Installs a one-tool extension through `installBuiltin` and returns the stamped tool. */
async function stampedTool(execute) {
  // `stampTool` binds an unbound run through the gate (`ensureBound`): a gate that lets every call run.
  installFakeHost();
  useHost({ broker_check: async () => [JSON.stringify({ verdict: "allow", lease: "k" }), []] });
  const { installBuiltin } = await bundleAndImport('export { installBuiltin } from "./src/builtins/install.ts";\n', "install.ts");
  let installed;
  installBuiltin({ install: e => (installed = e) }, "e", { version: "1.0.0" }, { name: "e", tools: [{ name: "t", execute }] });
  return installed.tools[0];
}

/** A fake `api` recording `details()` reports; `wake` set means a run resumed after a park. */
function fakeApi(wake) {
  const reports = [];
  return { reports, api: { wake, details: async v => void reports.push(v) } };
}

test("stamp_fresh_and_resumed_runs", async () => {
  const stamp = { ext: "e", ver: "1.0.0" };
  // Fresh run, no details: the bare stamp.
  const bare = await stampedTool(async () => ({ output: [] }));
  assert.deepEqual((await bare.execute({}, fakeApi(undefined).api, {})).details, { _pidroid: stamp });
  // Resumed run that reports nothing now: unchanged, so Durable keeps the (stamped) details reported before the park.
  const resumed = await bare.execute({}, fakeApi({ reason: "signal" }).api, {});
  assert.equal(resumed.details, undefined);
  // `details()` reports are stamped, and the result then keeps them.
  const reporting = await stampedTool(async (_a, api, ctx) => {
    await api.details({ n: 2 }, ctx);
    return { output: [] };
  });
  const f = fakeApi(undefined);
  const r = await reporting.execute({}, f.api, {});
  assert.deepEqual(f.reports, [{ n: 2, _pidroid: stamp }]);
  assert.equal(r.details, undefined);
  // Result details are stamped; a park (pi-durable 1.6.1: tagged by `kind`, flat) passes through unchanged.
  const explicit = await stampedTool(async () => ({ output: [], details: "x" }));
  assert.deepEqual((await explicit.execute({}, fakeApi({ reason: "signal" }).api, {})).details, { value: "x", _pidroid: stamp });
  for (const park of [{ kind: "sleep", signals: [] }, { kind: "sleep", until: 5 }, { kind: "wait", on: [], policy: "all" }]) {
    const parking = await stampedTool(async () => park);
    assert.equal(await parking.execute({}, fakeApi(undefined).api, {}), park);
  }
});

/** A built-ins root in a temp dir: `{dir: [packageName, extensionName]}`. */
function builtinsRoot(spec) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-root-"));
  for (const [dir, [pkgName, extName]] of Object.entries(spec)) {
    fs.mkdirSync(path.join(root, dir));
    fs.writeFileSync(path.join(root, dir, "package.json"), JSON.stringify({ name: pkgName, version: "1.0.0" }));
    fs.writeFileSync(path.join(root, dir, "index.ts"), `export const X = { name: ${JSON.stringify(extName)}, tools: [] };\n`);
  }
  return root;
}

test("builtin_names_must_agree", async () => {
  const { checkBuiltins } = await import("../build-plugin.mjs");
  assert.deepEqual(await checkBuiltins(builtinsRoot({ x: ["x", "x"], y: ["y", "y"] })), { x: [], y: [] });
  const tools = await checkBuiltins("src/builtins");
  assert.ok(tools["fs-tools"].includes("write"), JSON.stringify(tools));
  assert.deepEqual(tools.stamp, []);
  await assert.rejects(checkBuiltins(builtinsRoot({ x: ["x", "x"], y: ["z", "y"] })), /built-in y: package\.json name/);
  await assert.rejects(checkBuiltins(builtinsRoot({ y: ["y", "other"] })), /built-in y: index\.ts must export one extension named "y"/);
});

// Plan 2c Task 5 (preflight F7): a stamped tool runs with a child of its call's Context, bound to the call's lease
// token as itself and by its signal, so `pidroid:device` (by the Context) and `fetch` (by the signal, through the shim's
// lookup) both name the call; the child is cancelled when the run settles.
test("stamped_run_names_its_call_by_context_and_signal", async () => {
  let lookup;
  globalThis.__pidroidSetCallLookup = f => {
    delete globalThis.__pidroidSetCallLookup;
    lookup = f;
  };
  installFakeHost();
  const calls = [];
  useHost({
    broker_check: async () => [JSON.stringify({ verdict: "allow", lease: "k" }), []],
    device_call: async json => {
      calls.push(JSON.parse(json));
      return [JSON.stringify({ shown: "activity" }), []];
    },
  });
  const { installBuiltin, bindDevice } = await bundleAndImport(
    'export { installBuiltin } from "./src/builtins/install.ts";\n' + 'export { bind as bindDevice } from "./src/pidroid/device.ts";\n',
    "named.ts",
  );
  assert.equal(typeof lookup, "function", "the approvals module registered the lookup");
  let seen;
  const execute = async (_args, _api, ctx) => {
    seen = ctx;
    await bindDevice("e").share({ text: "hi" }, ctx);
    return { output: [] };
  };
  let installed;
  installBuiltin({ install: e => (installed = e) }, "e", { version: "1.0.0" }, { name: "e", tools: [{ name: "t", execute }] });
  const parent = new AbortController();
  const context = { abortSignal: parent.signal, value: () => undefined };
  await installed.tools[0].execute({}, { taskId: 7, wake: undefined, details: async () => {} }, context);
  assert.notEqual(seen, context, "the tool runs with a child Context");
  assert.equal(calls.length, 1);
  assert.equal(calls[0].call, "k", "pidroid:device names the call by the child Context");
  assert.equal(lookup(seen.abortSignal), "k", "the child's signal names the call");
  assert.equal(lookup(parent.signal), undefined, "the parent's signal names nothing");
  assert.equal(seen.abortSignal.aborted, true, "the child is cancelled once the run settled");
  assert.equal(parent.signal.aborted, false);
  useHost({});
});

test("stamp_unbound_run_ends_when_its_gate_fails", async () => {
  const tool = await stampedTool(async () => ({ output: [] }));
  useHost({
    broker_check: async () => {
      throw new Error("Storage: policy.db is locked");
    },
  });
  await assert.rejects(tool.execute({}, fakeApi(undefined).api, {}), /^Error: CapabilityRequired: the call's approval gate failed: Storage/);
  useHost({ broker_check: async () => [JSON.stringify({ verdict: "deny", capability: "x", reason: "default" }), []] });
  await assert.rejects(tool.execute({}, fakeApi(undefined).api, {}), /^Error: CapabilityDenied: Not allowed: x/);
});
