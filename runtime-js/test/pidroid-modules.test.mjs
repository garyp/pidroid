// The `pidroid:*` module plumbing (build-plugin.mjs) and the built-in version stamp (src/core/install.ts).
import zlib from "node:zlib";
import { installNativeBytes } from "./native-bytes.mjs";
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { OUTSIDE_IMPORTS, bundleNode, checkBuiltinImports } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";

/**
 * Bundles `contents` (a TS module resolved from the package root) for Node and imports it. The fixture built-ins under
 * test/fixtures/builtins are laid over src/builtins in the bundler's tree, so `./src/builtins/a/index.ts` is a fixture.
 */
async function bundleAndImport(contents, _name, overlay = "test/fixtures/builtins") {
  const out = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-modules-")), "out.mjs");
  await bundleNode({ contents, out, overlay: path.resolve(overlay) });
  return import(pathToFileURL(out).href);
}

test("each_builtin_gets_its_own_instance", async () => {
  const m = await bundleAndImport(
    'export { ext as a, hasUpdate as aUpdate } from "./src/builtins/a/index.ts";\n' +
      'export { ext as b, hasUpdate as bUpdate } from "./src/builtins/b/index.ts";\n',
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
  const m = await bundleAndImport('export { apply } from "./src/builtins/a/index.ts";\n', "apply.ts");
  const messages = [{ version: "1.0", updateDataModel: { surfaceId: "t", path: "/x", value: 1 } }];
  assert.deepEqual(await m.apply(messages, { conversationId: "2" }), { updated: 1 });
  assert.deepEqual(calls, [{ ext: "a", conversationId: "2", messages }]);
});

test("device_module_exports_calendar", async () => {
  const { PIDROID_MODULES } = await import("../build-plugin.mjs");
  assert.deepEqual(PIDROID_MODULES.device, ["ext", "share", "notify", "NotificationTapped", "open", "calendar", "DeviceError", "toolResult", "errorResult"]);
  // A built-in importing `calendar` from pidroid:device gets its instance's wrappers.
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-cal-"));
  fs.mkdirSync(path.join(root, "cal"));
  fs.writeFileSync(
    path.join(root, "cal", "index.ts"),
    'import { calendar, ext } from "pidroid:device";\nexport { calendar, ext };\n',
  );
  installFakeHost();
  const m = await bundleAndImport('export { calendar, ext } from "./src/builtins/cal/index.ts";\n', "cal.ts", root);
  assert.equal(m.ext, "cal");
  assert.deepEqual(Object.keys(m.calendar), ["list", "events", "search", "event"]);
  const calls = [];
  useHost({ device_read: async json => (calls.push(JSON.parse(json)), [JSON.stringify({ calendars: [], notAllowed: 0, truncated: false, notes: [] }), []]) });
  await m.calendar.list({});
  assert.deepEqual(calls, [{ ext: "cal", path: "/device/calendar", args: { op: "list" } }]);
  useHost({});
});

test("model_module_exports_provider_fetch_and_key", async () => {
  const { PIDROID_MODULES } = await import("../build-plugin.mjs");
  assert.deepEqual(PIDROID_MODULES.model, ["ext", "providerFetch", "providerKey"]);
});

test("device_mock_keeps_real_builders", async () => {
  installFakeHost();
  const { pidroidMock, DeviceError } = await bundleAndImport(
    'export { pidroidMock } from "./src/ext-test.ts";\nexport { DeviceError } from "./src/pidroid/device.ts";\n',
    "mock.ts",
  );
  const device = pidroidMock("device", "x");
  assert.deepEqual(Object.keys(device), ["ext", "NotificationTapped", "DeviceError", "toolResult", "errorResult", "share", "notify", "open", "calendar"]);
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
  // The error class and the result helpers are the real ones.
  assert.equal(device.DeviceError, DeviceError);
  assert.equal(device.toolResult.mock, undefined);
  const refused = await device.toolResult(() => device.calendar.event({ calendarId: "1", eventId: "2", begin: "b" }));
  assert.deepEqual(refused.structuredOutput, { error: { code: "device_error", detail: "mock" } });
  assert.deepEqual(device.errorResult(e.data), refused);
});

test("import_outside_builtins_fails", async () => {
  // A file outside src/builtins/<ext>/ imports a `pidroid:*` module.
  await assert.rejects(
    bundleNode({ entry: "src/x.ts", contents: 'import { update } from "pidroid:surface";\nexport const u = update;\n' }),
    e => {
      assert.match(e.message, /src[\\/]x\.ts/);
      assert.match(e.message, /pidroid:surface/);
      assert.match(e.message, /only a built-in extension/);
      return true;
    },
  );
});

test("unknown_pidroid_module_fails", async () => {
  await assert.rejects(
    bundleNode({ entry: "src/builtins/a/y.ts", contents: 'import "pidroid:nope";\n', overlay: path.resolve("test/fixtures/builtins") }),
    e => /pidroid:nope/.test(e.message),
  );
});

test("stamp_details_shapes", async () => {
  const { stampDetails } = await bundleAndImport('export { stampDetails } from "./src/core/install.ts";\n', "stamp.ts");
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
  const { installBuiltin } = await bundleAndImport('export { installBuiltin } from "./src/core/install.ts";\n', "install.ts");
  let installed;
  installBuiltin({ install: e => (installed = e) }, "e", { version: "1.0.0" }, { name: "e", tools: [{ name: "t", execute }] });
  return installed.tools[0];
}

/** A fake `api` recording `details()` reports; `wake` set means a run resumed after a park. */
function fakeApi(wake) {
  const reports = [];
  return { reports, api: { wake, details: async v => void reports.push(v), memo: async () => undefined, snapshot: async () => undefined } };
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
  const tools = await checkBuiltins();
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
    'export { installBuiltin } from "./src/core/install.ts";\n' + 'export { bind as bindDevice } from "./src/pidroid/device.ts";\n',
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
  await installed.tools[0].execute({}, { taskId: 7, wake: undefined, details: async () => {}, memo: async () => undefined, snapshot: async () => undefined }, context);
  assert.notEqual(seen, context, "the tool runs with a child Context");
  assert.equal(calls.length, 1);
  assert.equal(calls[0].call, "k", "pidroid:device names the call by the child Context");
  assert.equal(lookup(seen.abortSignal), "k", "the child's signal names the call");
  assert.equal(lookup(parent.signal), undefined, "the parent's signal names nothing");
  assert.equal(seen.abortSignal.aborted, true, "the child is cancelled once the run settled");
  assert.equal(parent.signal.aborted, false);
  useHost({});
});

// A tool's files through `pidroid:files` are its call's: the call's environment names the lease, and `envFs` runs under
// the call's Context.
test("files_module_runs_an_fs_call_under_the_tools_lease", async () => {
  installFakeHost();
  const calls = [];
  useHost({
    broker_check: async () => [JSON.stringify({ verdict: "allow", lease: "k" }), []],
    vfs_info: async json => {
      calls.push(JSON.parse(json));
      return [JSON.stringify({ ok: false, error: { code: "not_found", message: "no" } }), []];
    },
  });
  const { installBuiltin, bindFiles, vfsEnv } = await bundleAndImport(
    'export { installBuiltin } from "./src/core/install.ts";\n' +
      'export { bind as bindFiles } from "./src/pidroid/files.ts";\n' +
      'export { vfsEnv } from "./src/vfs-env.ts";\n',
    "files.ts",
  );
  let code;
  const execute = async (_args, _api, ctx) => {
    const { promises } = bindFiles("e").envFs(vfsEnv({ cwd: "/files" }, ctx), ctx);
    code = await promises.stat("/files/x").catch(e => e.code);
    return { output: [] };
  };
  let installed;
  installBuiltin({ install: e => (installed = e) }, "e", { version: "1.0.0" }, { name: "e", tools: [{ name: "t", execute }] });
  const context = { abortSignal: new AbortController().signal, value: () => undefined };
  await installed.tools[0].execute({}, { taskId: 7, wake: undefined, details: async () => {}, memo: async () => undefined, snapshot: async () => undefined }, context);
  assert.equal(code, "ENOENT");
  // With the call's lease, and an id by which its Context's signal cancels it.
  assert.deepEqual(calls.map(({ path, call, abortId }) => [path, call, typeof abortId]), [["/files/x", "k", "string"]]);
  useHost({});
});

test("files_mock_is_the_real_module", async () => {
  installFakeHost();
  const { pidroidMock } = await bundleAndImport('export { pidroidMock } from "./src/ext-test.ts";\n', "files-mock.ts");
  const files = pidroidMock("files", "x");
  assert.deepEqual(Object.keys(files), ["ext", "resolvePath", "envFs"]);
  assert.equal(files.resolvePath("a/../b", "/files"), "/files/b");
  const env = { readTextFile: async () => ({ ok: true, value: "hi" }) };
  assert.equal(await files.envFs(env, {}).promises.readFile("/f", "utf8"), "hi");
});

test("time_module_calls_the_hosts_time_functions", async () => {
  installFakeHost();
  const calls = [];
  const at = { ms: 5, local: "2027-03-14T03:30", zone: "America/New_York", offset: "-04:00" };
  const answer = fn => async json => (calls.push([fn, JSON.parse(json)]), [JSON.stringify(at), []]);
  useHost({ time_now: answer("time_now"), time_local: answer("time_local"), time_resolve: answer("time_resolve") });
  const { bindTime } = await bundleAndImport('export { bind as bindTime } from "./src/pidroid/time.ts";\n', "time.ts");
  const time = bindTime("x");
  assert.deepEqual(Object.keys(time), ["ext", "now", "local", "resolve"]);
  await time.now();
  await time.local(5);
  // A wall time the clocks skip comes back as the host moved it.
  assert.deepEqual(await time.resolve("2027-03-14T02:30"), at);
  await time.resolve("2027-03-14T02:30", "Europe/Paris");
  assert.deepEqual(calls, [
    ["time_now", {}],
    ["time_local", { ms: 5 }],
    ["time_resolve", { local: "2027-03-14T02:30" }],
    ["time_resolve", { local: "2027-03-14T02:30", zone: "Europe/Paris" }],
  ]);
  // The host's error text is the rejection's.
  useHost({
    time_resolve: async () => {
      throw new Error('BadHandle: unknown time zone "No/Where"');
    },
  });
  await assert.rejects(time.resolve("2027-01-04T09:00", "No/Where"), { message: 'BadHandle: unknown time zone "No/Where"' });
  useHost({});
});

test("images_module_prepares_through_the_host", async () => {
  installFakeHost();
  const { bindImages } = await bundleAndImport('export { bind as bindImages } from "./src/pidroid/images.ts";\n', "images.ts");
  const images = bindImages("x");
  assert.deepEqual(Object.keys(images), ["ext", "MAX_IMAGE_BYTES", "imageProcessor"]);
  assert.equal(images.MAX_IMAGE_BYTES, 32 * 1024 * 1024);
  // Each binding has its own frozen processor, so no extension can change what another, or the core, calls.
  assert.ok(Object.isFrozen(images.imageProcessor));
  assert.notEqual(images.imageProcessor, bindImages("y").imageProcessor);
  assert.notEqual(images.imageProcessor.prepare, bindImages("y").imageProcessor.prepare);
  const limits = { maxWidth: 10, maxHeight: 10, maxBytes: 100 };
  const prepare = reply => {
    useHost({ image_prepare: async () => [JSON.stringify(reply), []] });
    return images.imageProcessor.prepare(new Uint8Array([1]), "image/png", limits);
  };
  assert.deepEqual(await prepare({ data: "AQ==", mimeType: "image/png" }), { data: "AQ==", mimeType: "image/png" });
  // Undefined: the image cannot be decoded. A throw: why it cannot be prepared.
  assert.equal(await prepare({}), undefined);
  await assert.rejects(prepare({ error: "too complex" }), { message: "too complex" });
  useHost({});
});

// The converter takes one image at a time for everyone, so an extension has one of its calls there at once.
test("images_module_prepares_one_at_a_time_per_extension", async () => {
  installFakeHost();
  const { bindImages } = await bundleAndImport('export { bind as bindImages } from "./src/pidroid/images.ts";\n', "images-turns.ts");
  const started = [];
  const pending = [];
  useHost({
    image_prepare: (json, bufs) => {
      started.push(JSON.parse(json).limits.maxWidth);
      return new Promise((resolve, reject) => pending.push({ resolve: () => resolve([JSON.stringify({}), []]), reject }));
    },
  });
  const settle = () => new Promise(r => setTimeout(r, 0));
  const prepare = (images, id) =>
    images.imageProcessor.prepare(new Uint8Array([1]), "image/png", { maxWidth: id, maxHeight: 1, maxBytes: 1 });
  const first = prepare(bindImages("x"), 1);
  // A later binding of the same extension (a reload) waits its turn too; another extension does not.
  const second = prepare(bindImages("x"), 2);
  const third = prepare(bindImages("x"), 3);
  const other = prepare(bindImages("y"), 4);
  await settle();
  assert.deepEqual(started, [1, 4]);
  // A failed call gives up its turn.
  const failed = assert.rejects(first, /boom/);
  pending[0].reject(new Error("boom"));
  await failed;
  await settle();
  assert.deepEqual(started, [1, 4, 2]);
  pending[2].resolve();
  await second;
  await settle();
  assert.deepEqual(started, [1, 4, 2, 3]);
  pending[3].resolve();
  pending[1].resolve();
  await Promise.all([third, other]);
  useHost({});
});

test("time_and_images_mocks_are_spies", async () => {
  installFakeHost();
  const { pidroidMock } = await bundleAndImport('export { pidroidMock } from "./src/ext-test.ts";\n', "time-mock.ts");
  const time = pidroidMock("time", "x");
  assert.deepEqual(Object.keys(time), ["ext", "now", "local", "resolve"]);
  const at = { ms: Date.parse("2027-01-04T09:00Z"), local: "2027-01-04T09:00", zone: "UTC", offset: "+00:00" };
  assert.deepEqual(await time.now(), { ...at, date: "2027-01-04", weekday: "Monday" });
  assert.deepEqual(await time.local(0), at);
  assert.deepEqual(await time.resolve("2027-06-01T12:00"), at);
  assert.deepEqual(time.resolve.mock.calls, [["2027-06-01T12:00"]]);
  const images = pidroidMock("images", "x");
  assert.deepEqual(Object.keys(images), ["ext", "MAX_IMAGE_BYTES", "imageProcessor"]);
  assert.equal(images.MAX_IMAGE_BYTES, 32 * 1024 * 1024);
  const limits = { maxWidth: 10, maxHeight: 10, maxBytes: 100 };
  assert.deepEqual(await images.imageProcessor.prepare(new Uint8Array([1]), "image/jpeg", limits), { data: "AQ==", mimeType: "image/jpeg" });
  assert.equal(images.imageProcessor.prepare.mock.calls.length, 1);
});

test("bytes_module_and_its_mock_are_the_real_one", async () => {
  installFakeHost();
  installNativeBytes();
  const { bindBytes, pidroidMock } = await bundleAndImport(
    'export { bind as bindBytes } from "./src/pidroid/bytes.ts";\nexport { pidroidMock } from "./src/ext-test.ts";\n',
    "bytes.ts",
  );
  const streams = Buffer.concat([zlib.deflateSync("one"), zlib.deflateSync("two")]);
  for (const bytes of [bindBytes("x"), pidroidMock("bytes", "x")]) {
    assert.deepEqual(Object.keys(bytes), ["ext", "Inflater", "Hasher", "crc32"]);
    const z = new bytes.Inflater();
    assert.equal(Buffer.from(z.push(streams)).toString(), "one");
    assert.ok(z.done);
    const { used } = z;
    z.reset();
    assert.equal(Buffer.from(z.push(streams, used)).toString(), "two");
    z.close();
    assert.throws(() => z.push(streams), { name: "TypeError", message: "closed" });
    assert.equal(Buffer.from(new bytes.Hasher("SHA-1").update("a").update(Buffer.from("bc")).finish()).toString("hex"), "a9993e364706816aba3e25717850c26c9cd0d89d");
    assert.equal(bytes.crc32(Buffer.from("123456789")), 0xcbf43926);
  }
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

/** A built-ins directory in a temp dir holding `files` (`{ "<ext>/<file>": contents }`). */
function builtinSources(files) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-imports-"));
  for (const [file, contents] of Object.entries(files)) {
    fs.mkdirSync(path.dirname(path.join(root, file)), { recursive: true });
    fs.writeFileSync(path.join(root, file), contents);
  }
  return root;
}

test("built_ins_import_nothing_from_outside_their_folder_but_the_listed", async () => {
  await checkBuiltinImports();
});

test("an_import_from_outside_a_built_ins_folder_fails_in_any_form", async () => {
  for (const line of [
    'import { a } from "../../a.ts";',
    'import type { A } from "../../a.ts";',
    'import "../../a.ts";',
    'export * from "../../a.ts";',
    'export type { A } from "../../a.ts";',
    'export type A = import("../../a.ts").A;',
    'export let a: typeof import("../../a.ts");',
    'export const a = () => import("../../a.ts");',
    'export const a = () => `${import("../../a.ts")}`;',
    'const a = require("../../a.ts");',
    'import a = require("../../a.ts");',
    '/// <reference path="../../a.ts" />',
    'import { a } from "../other/index.ts";',
    'import { a } from "/abs/a.ts";',
    'import { a } from "file:///abs/a.ts";',
    'export * as ns from "../../a.ts";',
    // A replacement character or a backtick in a regex earlier in the file hides nothing.
    'export const s = "\uFFFD";\nimport "../../a.ts";',
    'export const r = /[`]/g;\nexport const a = () => import("../../a.ts");',
    'declare module "../../a.ts" {}',
    '/// <reference path="sub/../../../a.ts" />',
    '/// <reference types="../../a.ts" />',
    'import { a } from "..";',
  ]) {
    for (const file of ["x/index.ts", "x/types.d.ts", "x/index.js"]) {
      await assert.rejects(checkBuiltinImports(builtinSources({ [file]: `${line}\n` }), {}), e => e.message.includes(`${file} imports `), `${file}: ${line}`);
    }
  }
});

test("a_built_in_may_import_its_folder_packages_and_pidroid_modules", async () => {
  const root = builtinSources({
    "x/lib/deep.ts": 'import { a } from "../index.ts";\nimport { c } from "..";\nimport "../";\nimport "yaml";\nimport type { B } from "@scope/b/c";\n',
    "x/index.ts": 'import { list } from "pidroid:conversations";\nimport "./lib/deep.ts";\n// import "../../a.ts";\nexport const s = \'from "../../a.ts"\';\n',
  });
  await checkBuiltinImports(root, {});
});

test("the_allow_list_holds_only_what_is_still_imported", async () => {
  const root = builtinSources({ "x/index.ts": 'import "../../a.ts";\n' });
  const at = path.posix.relative("src", path.posix.join("src/builtins/x", "../../a.ts"));
  await checkBuiltinImports(root, { "x/index.ts": [at] });
  await assert.rejects(checkBuiltinImports(root, { "x/index.ts": [at, "b.ts"] }), /x\/index\.ts no longer imports b\.ts/);
  await assert.rejects(checkBuiltinImports(root, { "x/index.ts": [at], "y/index.ts": [at] }), /y\/index\.ts no longer imports a\.ts/);
  assert.ok(!("past-conversations/index.ts" in OUTSIDE_IMPORTS) && !("fs-search/index.ts" in OUTSIDE_IMPORTS));
});
