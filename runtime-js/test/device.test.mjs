// The `device` built-in (plan 1d Task 9): what its tools declare. The host calls, their validation and the cards are
// tested in core/pidroid-core/tests/device.rs; the declared arguments must be exactly what the tools send.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { compile } from "@earendil-works/pi-schema";
import { formats } from "@earendil-works/pi-schema/formats";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";

// `src/host.ts` takes the host table as the bundle loads.
installFakeHost();
const bundled = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "device-")), "device.mjs");
await bundleNode({
  contents: [
    'export * from "./src/builtins/device/index.ts";',
    'export { bindCall, declarationOf } from "./src/approvals.ts";',
    'export { bind as bindDevice, DeviceError } from "./src/pidroid/device.ts";',
    'export { modelJson } from "./src/pidroid/device-result.ts";',
  ].join("\n"),
  out: bundled,
});
const m = await import(pathToFileURL(bundled).href);

test("share_declares_its_host_args", () => {
  const declare = m.declarationOf("share").declare;
  assert.deepEqual(declare({ path: "notes/a.txt" }, "/files", "1"), [
    { verb: "call", path: "/device/share", args: { op: "share", path: "/files/notes/a.txt" } },
  ]);
  assert.deepEqual(declare({ text: "hi", title: "T" }, "/workspace", "1"), [
    { verb: "call", path: "/device/share", args: { op: "share", text: "hi", title: "T" } },
  ]);
  // Both, or neither: nothing declared, and the tool refuses the call.
  assert.deepEqual(declare({ path: "/files/a", text: "x" }, "/workspace", "1"), []);
  assert.deepEqual(declare({ path: "/files/a", title: "x" }, "/workspace", "1"), []);
  assert.deepEqual(declare({}, "/workspace", "1"), []);
  assert.deepEqual(m.shareArgs({ path: "/files/a" }, "/workspace"), { path: "/files/a" });
});

test("notify_declares_its_conversation", () => {
  const declare = m.declarationOf("notify").declare;
  assert.deepEqual(declare({ title: "Done", text: "x" }, "/workspace", "7"), [
    { verb: "call", path: "/device/notify", args: { conversationId: "7", op: "post", text: "x", title: "Done" } },
  ]);
});

test("open_url_declares_its_url", () => {
  const declare = m.declarationOf("open_url").declare;
  for (const url of ["https://a.example/x", "mailto:a@b", "intent://x#Intent;end"]) {
    assert.deepEqual(declare({ url }, "/workspace", "1"), [{ verb: "call", path: "/device/open", args: { op: "open", url } }]);
  }
  assert.deepEqual(declare({}, "/workspace", "1"), []);
});

/** A tool call's context bound to lease token `lease`. */
function callContext(lease) {
  const context = { abortSignal: new AbortController().signal, value: () => undefined };
  m.bindCall(context, lease);
  return context;
}

/**
 * Answers `device_call` and `device_read` with `answer(args)` (a value, or a thrown host error), recording each call
 * as `{fn, ...args}`.
 */
function deviceHost(answer) {
  const calls = [];
  const answering = fn => async json => {
    const args = JSON.parse(json);
    calls.push({ fn, ...args });
    return [JSON.stringify(await answer(args)), []];
  };
  useHost({ device_call: answering("device_call"), device_read: answering("device_read") });
  return calls;
}

/** `calls` without their abort ids (each the call's own, `hostCallUntil`), checking each is a string. */
function withoutAbortIds(calls) {
  return calls.map(({ abortId, ...rest }) => {
    if (abortId !== undefined) assert.equal(typeof abortId, "string");
    return rest;
  });
}

test("signatures unchanged", async () => {
  const calls = deviceHost(() => ({ shown: "activity" }));
  const device = m.bindDevice("ext1");
  const context = callContext("lease-1");
  assert.deepEqual(await device.share({ text: "t" }, context), { shown: "activity" });
  assert.deepEqual(await device.share({ path: "/files/a.txt" }), { shown: "activity" });
  assert.deepEqual(await device.notify({ title: "t", text: "x", conversationId: "2" }), { shown: "activity" });
  assert.deepEqual(await device.open({ url: "mailto:a@b" }, context), { shown: "activity" });
  assert.deepEqual(withoutAbortIds(calls), [
    { fn: "device_call", ext: "ext1", call: "lease-1", path: "/device/share", args: { op: "share", text: "t" } },
    { fn: "device_call", ext: "ext1", path: "/device/share", args: { op: "share", path: "/files/a.txt" } },
    { fn: "device_call", ext: "ext1", path: "/device/notify", args: { conversationId: "2", op: "post", text: "x", title: "t" } },
    { fn: "device_call", ext: "ext1", call: "lease-1", path: "/device/open", args: { op: "open", url: "mailto:a@b" } },
  ]);
  // Keys sorted, as Rust stores the request (P3).
  assert.deepEqual(Object.keys(calls[2].args), ["conversationId", "op", "text", "title"]);
  useHost({});
});

test("notify_passes_tap_through", async () => {
  const calls = deviceHost(() => ({ shown: "notification" }));
  const device = m.bindDevice("ext1");
  const tap = { taskId: "42", key: "0123456789abcdef" };
  await device.notify({ title: "t", text: "x", conversationId: "2", tap });
  assert.deepEqual(withoutAbortIds(calls), [
    { fn: "device_call", ext: "ext1", path: "/device/notify", args: { conversationId: "2", op: "post", tap, text: "x", title: "t" } },
  ]);
  // The request (what a grant would match) carries it unchanged too.
  assert.deepEqual(m.bindDevice("e").notify.request({ title: "t", text: "x", conversationId: "2", tap }).args.tap, tap);
  useHost({});
});

test("notify_tap_requires_conversation", async () => {
  // Rust refuses a tap without its conversation; the refusal reaches the caller as a typed error.
  refusingHost({ code: "invalid_args", arg: "tap", rule: "together" });
  const e = await m.bindDevice("ext1").notify({ title: "t", text: "x", tap: { taskId: "42", key: "0123456789abcdef" } }).then(
    () => assert.fail("resolved"),
    e => e,
  );
  assert.ok(e instanceof m.DeviceError);
  assert.deepEqual(e.data, { code: "invalid_args", arg: "tap", rule: "together" });
  useHost({});
});

test("ops route by verb", async () => {
  const events = { events: [], truncated: false, notes: [] };
  const calls = deviceHost(() => events);
  const device = m.bindDevice("ext1");
  const context = callContext("lease-2");
  const from = "2027-01-01T00:00:00Z";
  const to = "2027-01-08T00:00:00Z";
  assert.deepEqual(await device.calendar.events({ to, from, calendars: ["2"] }, context), events);
  await device.share({ text: "t" }, context);
  assert.deepEqual(withoutAbortIds(calls), [
    { fn: "device_read", ext: "ext1", call: "lease-2", path: "/device/calendar", args: { calendars: ["2"], from, op: "events", to } },
    { fn: "device_call", ext: "ext1", call: "lease-2", path: "/device/share", args: { op: "share", text: "t" } },
  ]);
  assert.deepEqual(Object.keys(calls[0].args), ["calendars", "from", "op", "to"]);
  // Every calendar op reads; the source's ops are one object.
  assert.deepEqual(Object.keys(device.calendar), ["list", "events", "search", "event"]);
  calls.length = 0;
  await device.calendar.list({});
  await device.calendar.search({ query: "standup" });
  await device.calendar.event({ calendarId: "2", eventId: "7:1", begin: from });
  assert.deepEqual(
    calls.map(c => [c.fn, c.path, c.args.op]),
    [
      ["device_read", "/device/calendar", "list"],
      ["device_read", "/device/calendar", "search"],
      ["device_read", "/device/calendar", "event"],
    ],
  );
  useHost({});
});

test("request builders", () => {
  const device = m.bindDevice("ext1");
  assert.deepEqual(device.calendar.events.request({ from: "a", to: "b" }), {
    verb: "read",
    path: "/device/calendar",
    args: { from: "a", op: "events", to: "b" },
  });
  assert.deepEqual(device.notify.request({ title: "t", text: "x" }), {
    verb: "call",
    path: "/device/notify",
    args: { op: "post", text: "x", title: "t" },
  });
  assert.deepEqual(device.open.request({ url: "https://a.example/" }), {
    verb: "call",
    path: "/device/open",
    args: { op: "open", url: "https://a.example/" },
  });
  // A builder makes no host call and needs no extension: the same functions on every binding.
  assert.deepEqual(m.bindDevice("other").calendar.event.request({ calendarId: "2", eventId: "e", begin: "b" }), {
    verb: "read",
    path: "/device/calendar",
    args: { begin: "b", calendarId: "2", eventId: "e", op: "event" },
  });
});

/** `schema` compiled exactly as Durable compiles a tool's `structuredOutputSchema` (`harness/tool.js`, preflight H19). */
function durableValidator(schema) {
  return compile(schema, { formats, unresolvedRefs: "reject" });
}

/** The golden calendar fixture (core/schema/tests/device/calendar/fixtures/mapped.json): named Events and Calendars. */
const mapped = JSON.parse(
  fs.readFileSync(new URL("../../core/schema/tests/device/calendar/fixtures/mapped.json", import.meta.url), "utf8"),
);

test("toolSchema accepts value and error", () => {
  const device = m.bindDevice("ext1");
  const events = durableValidator(device.calendar.events.toolSchema);
  assert.ok(events.check({ events: [], truncated: false, notes: [] }));
  assert.ok(events.check({ error: { code: "rate_limited", source: "/device/calendar", retryAfterMs: 1 } }));
  assert.ok(!events.check({ events: "x" }));
  assert.ok(!events.check({ error: { code: "rate_limited", source: "/device/calendar" } }), "retryAfterMs is required");
  assert.ok(!events.check({ error: { code: "no_such_code" } }));
  // Every fixture event, wrapped as an events result (T7 re-runs this when the fixture changes).
  const fixtureEvents = Object.entries(mapped).filter(([, v]) => v["@type"] === "Event");
  assert.ok(fixtureEvents.length >= 10, `${fixtureEvents.length} fixture events`);
  for (const [name, event] of fixtureEvents) {
    assert.ok(events.check({ events: [event], truncated: false, notes: [] }), `${name}: ${JSON.stringify(events.errors({ events: [event], truncated: false, notes: [] }))}`);
    assert.ok(durableValidator(device.calendar.event.toolSchema).check({ event }), name);
  }
  // The schema is the result's, without the error branch; the calendars validate as a list result.
  const calendars = Object.values(mapped).filter(v => v["@type"] !== "Event");
  assert.ok(durableValidator(device.calendar.list.schema).check({ calendars, notAllowed: 0, truncated: false, notes: [] }));
  assert.ok(!durableValidator(device.calendar.list.schema).check({ error: { code: "device_error", detail: "x" } }));
  assert.ok(durableValidator(device.share.toolSchema).check({ shown: "activity" }));
  assert.ok(durableValidator(device.share.toolSchema).check({ error: { code: "device_error", detail: "x" } }));
  assert.ok(!durableValidator(device.share.toolSchema).check({ shown: "x" }));
  // Shared by every extension's binding, so frozen all the way down.
  const events0 = device.calendar.events.toolSchema;
  assert.equal(events0, m.bindDevice("other").calendar.events.toolSchema);
  assert.ok(Object.isFrozen(events0) && Object.isFrozen(events0.oneOf[0].properties.events.items));
  assert.throws(() => {
    "use strict";
    events0.oneOf[0].required.push("x");
  }, TypeError);
  // Every op's schemas are self-contained: no reference, base URI or dialect left for Durable to resolve (H19).
  const ops = [device.share, device.notify, device.open, ...Object.values(device.calendar)];
  for (const op of ops) {
    for (const schema of [op.schema, op.toolSchema]) {
      assert.doesNotMatch(JSON.stringify(schema), /"\$(ref|id|schema|defs|dynamicRef|anchor)"/);
    }
  }
});

test("each error code passes the error branch", () => {
  const share = durableValidator(m.bindDevice("e").share.toolSchema);
  for (const error of [
    { code: "capability_required", verb: "call", path: "/device/share" },
    { code: "capability_denied", verb: "read", path: "/device/calendar/2" },
    { code: "none_allowed", items: ["2"] },
    { code: "permission_off", source: "/device/calendar", permission: "android.permission.READ_CALENDAR" },
    { code: "rate_limited", source: "/device/notify", retryAfterMs: 1200 },
    { code: "invalid_args", arg: "from", rule: "required" },
    { code: "unsupported", source: "/device/calendar" },
    { code: "device_error", detail: "x" },
  ]) {
    assert.ok(share.check({ error }), error.code);
    const { code, ...fields } = error;
    for (const field of Object.keys(fields)) {
      const missing = { ...error };
      delete missing[field];
      assert.ok(!share.check({ error: missing }), `${code} without ${field}`);
    }
  }
});

test("typed errors", async () => {
  deviceHost(() => {
    throw new Error('DeviceError {"code":"none_allowed","items":["5"]}');
  });
  const device = m.bindDevice("device");
  const e = await device.calendar.events({ from: "a", to: "b", calendars: ["5"] }).then(
    () => assert.fail("resolved"),
    e => e,
  );
  assert.ok(e instanceof m.DeviceError);
  assert.equal(e.code, "none_allowed");
  assert.deepEqual(e.data, { code: "none_allowed", items: ["5"] });
  useHost({});
});

test("typed_host_error_becomes_device_error", async () => {
  deviceHost(() => {
    throw new Error('DeviceError {"code":"rate_limited","source":"/device/notify","retryAfterMs":1200}');
  });
  const device = m.bindDevice("device");
  const e = await device.notify({ title: "t", text: "x" }).then(
    () => assert.fail("resolved"),
    e => e,
  );
  assert.ok(e instanceof m.DeviceError);
  assert.equal(e.code, "rate_limited");
  assert.deepEqual(e.data, { code: "rate_limited", source: "/device/notify", retryAfterMs: 1200 });
  assert.equal(e.message, "rate_limited");
  assert.equal(String(e), "DeviceError: rate_limited");
  // Any other host error (an abort, a broken host) passes through as it was.
  deviceHost(() => {
    throw new Error("BadHandle: unknown host function device_call");
  });
  await assert.rejects(device.notify({ title: "t", text: "x" }), e2 => !(e2 instanceof m.DeviceError) && /^BadHandle/.test(e2.message));
  useHost({});
});

/** The `device` built-in's tool `name`. */
function tool(name) {
  const found = m.Device.tools.find(t => t.name === name);
  assert.ok(found, name);
  return found;
}

/** A tool call's api in conversation "7", whose folder is /workspace. */
const toolApi = { conversationId: "7", env: { cwd: "/workspace" }, details: async () => {} };

/** Runs tool `name` with `args` in a call bound to a lease. */
async function runTool(name, args) {
  return tool(name).execute(args, toolApi, callContext("lease-t"));
}

/** A host that refuses every device call with typed error `data` (Rust's `DeviceError <json>`, P29). */
function refusingHost(data) {
  return deviceHost(() => {
    throw new Error(`DeviceError ${JSON.stringify(data)}`);
  });
}

/** `result` is exactly the error result of `data`: `{error: data}` as value and as the model's text (B47). */
function assertErrorResult(result, data) {
  assert.equal(result.isError, true);
  assert.deepEqual(result.structuredOutput, { error: data });
  assert.deepEqual(Object.keys(result.structuredOutput), ["error"]);
  assert.deepEqual(result.output, [{ type: "text", text: JSON.stringify({ error: data }, null, 1) }]);
  assert.equal(result.details, undefined);
}

test("share returns structured shown", async () => {
  const calls = deviceHost(() => ({ shown: "activity" }));
  const r = await runTool("share", { text: "hi", title: "T" });
  assert.deepEqual(r.structuredOutput, { shown: "activity" });
  assert.equal(r.output[0].text, '{\n "shown": "activity"\n}');
  assert.equal(r.output.length, 1);
  assert.notEqual(r.isError, true);
  assert.deepEqual(r.details, { shown: "activity" });
  assert.deepEqual(withoutAbortIds(calls), [
    { fn: "device_call", ext: "device", call: "lease-t", path: "/device/share", args: { op: "share", text: "hi", title: "T" } },
  ]);
  // A file: its resolved path in the details, as before.
  deviceHost(() => ({ shown: "notification" }));
  const f = await runTool("share", { path: "notes/a.txt" });
  assert.deepEqual(f.structuredOutput, { shown: "notification" });
  assert.deepEqual(f.details, { path: "/workspace/notes/a.txt", shown: "notification" });
  useHost({});
});

test("share resolves a path in the call's folder, and needs one", async () => {
  const calls = deviceHost(() => ({ shown: "activity" }));
  await tool("share").execute({ path: "a.txt" }, { ...toolApi, env: { cwd: "/files/trip" } }, callContext("l"));
  assert.deepEqual(calls.map(c => c.args), [{ op: "share", path: "/files/trip/a.txt" }]);
  const none = await tool("share").execute({ path: "a.txt" }, { ...toolApi, env: undefined }, callContext("l"));
  assertErrorResult(none, { code: "device_error", detail: "No execution environment is configured" });
  assert.equal(calls.length, 1);
  useHost({});
});

test("toolResult and errorResult are the module's own", async () => {
  const { DeviceError, errorResult, toolResult } = m.bindDevice("ext1");
  assert.equal(DeviceError, m.DeviceError);
  const value = { events: [{ id: "1" }, { id: "2" }], truncated: true };
  assert.deepEqual(await toolResult(async () => value), {
    output: [{ type: "text", text: JSON.stringify(value, null, 1) }],
    structuredOutput: value,
  });
  assert.deepEqual(await toolResult(async () => value, { details: v => ({ count: v.events.length }), listPointer: "/events" }), {
    output: [{ type: "text", text: '{"truncated":true,"events":[\n{"id":"1"},\n{"id":"2"}\n]}' }],
    structuredOutput: value,
    details: { count: 2 },
  });
  const limit = { code: "rate_limited", source: "/device/notify", retryAfterMs: 1 };
  assertErrorResult(errorResult(limit), limit);
  assertErrorResult(await toolResult(async () => { throw new DeviceError(limit); }), limit);
  await assert.rejects(toolResult(async () => { throw new Error("other"); }), /^Error: other$/);
  // Every extension gets this class, so none can change it for the others.
  assert.ok(Object.isFrozen(DeviceError) && Object.isFrozen(DeviceError.prototype));
});

test("notify rate limit is data", async () => {
  deviceHost(() => ({ shown: "notification" }));
  const ok = await runTool("notify", { title: "Done", text: "x" });
  assert.deepEqual(ok.structuredOutput, { shown: "notification" });
  assert.equal(ok.output[0].text, '{\n "shown": "notification"\n}');
  const limit = { code: "rate_limited", source: "/device/notify", retryAfterMs: 1200 };
  refusingHost(limit);
  assertErrorResult(await runTool("notify", { title: "Done", text: "x" }), limit);
  useHost({});
});

test("open_url no app is device_error data", async () => {
  const calls = deviceHost(() => ({ shown: "activity" }));
  const ok = await runTool("open_url", { url: "https://a.example/t" });
  assert.deepEqual(ok.structuredOutput, { shown: "activity" });
  assert.deepEqual(ok.details, { url: "https://a.example/t", shown: "activity" });
  assert.deepEqual(calls.map(c => c.args), [{ op: "open", url: "https://a.example/t" }]);
  const noApp = { code: "device_error", detail: "No app on this device can open tel: links." };
  refusingHost(noApp);
  assertErrorResult(await runTool("open_url", { url: "tel:123" }), noApp);
  // A refusal by the device call itself is data too (the gate's No on the card never reaches the tool: it is text).
  const denied = { code: "capability_denied", verb: "call", path: "/device/open/tel/123" };
  refusingHost(denied);
  assertErrorResult(await runTool("open_url", { url: "tel:123" }), denied);
  useHost({});
});

test("share bad args is invalid_args data", async () => {
  const calls = deviceHost(() => ({ shown: "activity" }));
  const invalid = { code: "invalid_args", arg: "path", rule: "oneOf" };
  for (const args of [{ path: "/files/a", text: "x" }, { path: "/files/a", title: "x" }, {}]) {
    assertErrorResult(await runTool("share", args), invalid);
  }
  assert.deepEqual(calls, [], "no host call");
  useHost({});
});

test("any other error is thrown", async () => {
  deviceHost(() => {
    throw new Error("BadHandle: unknown host function device_call");
  });
  await assert.rejects(tool("notify").execute({ title: "t", text: "x" }, toolApi, callContext("l")), /^Error: BadHandle/);
  useHost({});
});

test("structured output validates against toolSchema", async () => {
  const device = m.bindDevice("other");
  const byTool = { share: device.share, notify: device.notify, open_url: device.open };
  for (const name of Object.keys(byTool)) {
    // Each tool declares its op's tool schema: the shared frozen one.
    assert.equal(tool(name).structuredOutputSchema, byTool[name].toolSchema, name);
  }
  // Each kind of result, made here: success, Rust's refusals and the tool's own argument check.
  const results = [];
  const run = async (name, args) => results.push([name, (await runTool(name, args)).structuredOutput]);
  deviceHost(() => ({ shown: "activity" }));
  await run("share", { text: "hi" });
  await run("open_url", { url: "https://a.example/" });
  deviceHost(() => ({ shown: "notification" }));
  await run("notify", { title: "t", text: "x" });
  await run("share", {});
  for (const [name, args, error] of [
    ["notify", { title: "t", text: "x" }, { code: "rate_limited", source: "/device/notify", retryAfterMs: 1200 }],
    ["open_url", { url: "tel:123" }, { code: "device_error", detail: "No app on this device can open tel: links." }],
    ["open_url", { url: "tel:123" }, { code: "capability_denied", verb: "call", path: "/device/open/tel/123" }],
  ]) {
    refusingHost(error);
    await run(name, args);
  }
  useHost({});
  const kinds = results.map(([name, v]) => `${name}:${v.error?.code ?? v.shown}`);
  assert.deepEqual(kinds, [
    "share:activity",
    "open_url:activity",
    "notify:notification",
    "share:invalid_args",
    "notify:rate_limited",
    "open_url:device_error",
    "open_url:capability_denied",
  ]);
  for (const [name, value] of results) {
    const v = durableValidator(tool(name).structuredOutputSchema);
    assert.ok(v.check(value), `${name}: ${JSON.stringify(value)} ${JSON.stringify(v.errors?.(value))}`);
  }
});

test("modelJson puts a list one entry a line", () => {
  const value = { a: 1, page: { items: [{ x: 1 }, { y: [2, 3] }], more: false }, b: "z" };
  // No pointer, or one naming no array: a line to each property and element (final review I2).
  const flat = JSON.stringify(value, null, 1);
  assert.equal(m.modelJson(value), flat);
  assert.equal(m.modelJson(value, "/a"), flat);
  assert.equal(m.modelJson(value, "/missing"), flat);
  assert.deepEqual(JSON.parse(flat), value);
  assert.equal(m.modelJson([1, 2], "/0"), "[\n 1,\n 2\n]");
  // A nested list: each entry a line, the keys on the way after their siblings; it parses back to the value.
  const text = m.modelJson(value, "/page/items");
  assert.equal(text, '{"a":1,"b":"z","page":{"more":false,"items":[\n{"x":1},\n{"y":[2,3]}\n]}}');
  assert.deepEqual(JSON.parse(text), value);
  // Pointer escapes (RFC 6901).
  const odd = { "a/b": [1], "c~d": [2] };
  assert.equal(m.modelJson(odd, "/a~1b"), '{"c~d":[2],"a/b":[\n1\n]}');
  assert.equal(m.modelJson(odd, "/c~0d"), '{"a/b":[1],"c~d":[\n2\n]}');
  assert.equal(m.modelJson({ events: [] }, "/events"), '{"events":[]}');
});
