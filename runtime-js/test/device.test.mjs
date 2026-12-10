// The `device` built-in (plan 1d Task 9): what its tools declare. The host calls, their validation and the cards are
// tested in core/pidroid-core/tests/device.rs; the declared arguments must be exactly what the tools send.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";
import { pidroidModules } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";

// `src/host.ts` takes the host table as the bundle loads.
installFakeHost();
const bundled = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "device-")), "device.mjs");
await build({
  stdin: {
    contents: [
      'export * from "./src/builtins/device/index.ts";',
      'export { bindCall, declarationOf } from "./src/approvals.ts";',
      'export { bind as bindDevice, DeviceError } from "./src/pidroid/device.ts";',
    ].join("\n"),
    resolveDir: ".",
    sourcefile: "device-entry.ts",
    loader: "ts",
  },
  outfile: bundled,
  format: "esm",
  bundle: true,
  platform: "neutral",
  mainFields: ["module", "main"],
  logLevel: "silent",
  plugins: [pidroidModules({ roots: ["src/builtins"] })],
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

/** Answers `device_call` with `answer(args)` (a value, or a thrown host error), recording each call's arguments. */
function deviceHost(answer) {
  const calls = [];
  useHost({
    device_call: async json => {
      const args = JSON.parse(json);
      calls.push(args);
      return [JSON.stringify(await answer(args)), []];
    },
  });
  return calls;
}

test("wrappers_send_path_and_sorted_args", async () => {
  const calls = deviceHost(() => ({ shown: "activity" }));
  const device = m.bindDevice("ext1");
  const context = callContext("lease-1");
  assert.deepEqual(await device.share({ text: "hi", title: "T" }, context), { shown: "activity" });
  assert.deepEqual(await device.notify({ title: "t", text: "x", conversationId: "2" }), { shown: "activity" });
  assert.deepEqual(await device.open({ url: "mailto:a@b" }, context), { shown: "activity" });
  // The abort id is the call's own (`hostCallUntil`); everything else is the request.
  for (const c of calls) {
    if (c.abortId !== undefined) {
      assert.equal(typeof c.abortId, "string");
      delete c.abortId;
    }
  }
  assert.deepEqual(calls, [
    { ext: "ext1", call: "lease-1", path: "/device/share", args: { op: "share", text: "hi", title: "T" } },
    { ext: "ext1", path: "/device/notify", args: { conversationId: "2", op: "post", text: "x", title: "t" } },
    { ext: "ext1", call: "lease-1", path: "/device/open", args: { op: "open", url: "mailto:a@b" } },
  ]);
  // Keys sorted, as Rust stores the request (P3).
  assert.deepEqual(Object.keys(calls[1].args), ["conversationId", "op", "text", "title"]);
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

test("device_error_text_keeps_todays_texts", () => {
  const text = data => m.deviceErrorText(new m.DeviceError(data));
  assert.equal(
    text({ code: "rate_limited", source: "/device/notify", retryAfterMs: 1 }),
    "LimitExceeded: at most 20 agent notifications per hour",
  );
  assert.equal(
    text({ code: "rate_limited", source: "/device/x", retryAfterMs: 90_000 }),
    "LimitExceeded: too many calls to /device/x in the last hour; try again in 2 minutes",
  );
  // One minute is singular (final review M7).
  assert.equal(
    text({ code: "rate_limited", source: "/device/x", retryAfterMs: 30_000 }),
    "LimitExceeded: too many calls to /device/x in the last hour; try again in 1 minute",
  );
  assert.equal(text({ code: "capability_required", verb: "call", path: "/device/share" }), "CapabilityRequired: call /device/share");
  assert.equal(
    text({ code: "capability_denied", verb: "call", path: "/device/open/https/example.a/x" }),
    "CapabilityDenied: Not allowed: call /device/open/https/example.a/x",
  );
  assert.equal(text({ code: "device_error", detail: "No app on this device can open tel: links." }), "DeviceFailed: No app on this device can open tel: links.");
  assert.equal(text({ code: "unsupported", source: "/device/share" }), "Unsupported: no device provider");
  assert.equal(
    text({ code: "permission_off", source: "/device/x", permission: "android.permission.X" }),
    "Unsupported: Android's permission android.permission.X is off",
  );
  assert.equal(text({ code: "none_allowed", items: ["1"] }), "CapabilityDenied: Not allowed: none of the items asked for");
  assert.equal(text({ code: "invalid_args", arg: "title", rule: "required" }), "invalid: title is required");
  assert.equal(text({ code: "invalid_args", arg: "extra", rule: "unknown" }), "invalid: unknown argument extra");
  assert.equal(text({ code: "invalid_args", arg: "path", rule: "oneOf" }), "invalid: path breaks the oneOf rule");
  assert.equal(text({ code: "invalid_args", arg: "title", rule: "text" }), "invalid: title is not a valid text");
  assert.equal(text({ code: "something_new" }), "DeviceFailed: something_new");
});
