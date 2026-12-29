// Phase 6a Task 6: the gate attributes each call to its conversation and thread (design "Conversation attribution",
// P10, P23). Rust checks the ids and matches `conversation` grants on the thread (core/pidroid-core/tests/
// conversation_grants.rs); these tests pin what the runtime sends with `broker_check`.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";

// `src/host.ts` takes the host table as the bundle loads.
installFakeHost();
const bundled = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "gate-")), "gate.mjs");
await bundleNode({
  contents: [
    'export { declareCapabilities } from "./src/approvals.ts";',
    'export { callInput, callOf, ensureBound, gateCall, leaseOf, forgetLease, threadOf } from "./src/approvals.ts";',
    'export { stampTool } from "./src/core/install.ts";',
    'export { Approvals } from "./src/core/approvals/index.ts";',
  ].join("\n"),
  out: bundled,
});
const m = await import(pathToFileURL(bundled).href);

/** A fake host whose `broker_check` records its arguments and lets every call run under `lease`. */
function recordingHost(lease = "lease-1") {
  const checks = [];
  useHost({
    broker_check: async json => {
      checks.push(JSON.parse(json));
      return [JSON.stringify({ verdict: "allow", lease }), []];
    },
  });
  return checks;
}

/** A tool as the agent resolves it: what the gate validates a call's arguments against. */
const NO_DECLARATION = { name: "no_declaration", description: "", parameters: { type: "object", properties: {} } };

/** A Durable API with no documents: no `AgentDoc`, and no `pidroid.node` (Phase 7-0 has not landed). */
function api(conversationId, taskId = 11) {
  const agent = async () => ({ tools: [NO_DECLARATION], callable: [] });
  return { taskId, conversationId, memo: async () => undefined, snapshot: async () => undefined, agent };
}

function context() {
  return { abortSignal: new AbortController().signal, value: () => undefined };
}

test("threadOf returns the conversation id without pidroid.node", async () => {
  assert.equal(await m.threadOf(api(7), context()), "7");
  assert.equal(await m.threadOf(api("12"), context()), "12");
});

test("the gate sends conversationId and threadId", async () => {
  const checks = recordingHost();
  const out = await m.gateCall("t1", "8", "5", "write", [], "why");
  assert.deepEqual(out, { kind: "run", lease: "lease-1" });
  assert.deepEqual(checks, [
    { taskId: "t1", conversationId: "8", threadId: "5", tool: "write", requests: [], agentSays: "why" },
  ]);

  // The `beforeTool` hook reports the call's conversation and its thread (`threadOf`).
  checks.length = 0;
  const { beforeTool } = m.Approvals.hooks[0].handlers;
  const ctx = context();
  const r = await beforeTool({ name: "no_declaration", arguments: {} }, api(9, 21), ctx);
  assert.equal(r, undefined);
  assert.equal(checks.length, 1);
  assert.equal(checks[0].taskId, "21");
  assert.equal(checks[0].conversationId, "9");
  assert.equal(checks[0].threadId, "9");
  assert.equal(m.callOf(ctx), "lease-1");
  assert.equal(checks[0].input, '{"args":{},"cwd":"/workspace","owner":null,"tool":"no_declaration"}');
  m.forgetLease("21");
});

test("ensureBound sends them", async () => {
  const checks = recordingHost("lease-2");
  const ctx = context();
  await m.ensureBound("31", "8", "5", "write", ctx, "in");
  assert.deepEqual(checks, [{ taskId: "31", conversationId: "8", threadId: "5", tool: "write", requests: [], input: "in" }]);
  assert.equal(m.callOf(ctx), "lease-2");
  assert.equal(m.leaseOf("31"), "lease-2");
  m.forgetLease("31");

  // A context already bound reports its input again, and keeps its token.
  checks.length = 0;
  await m.ensureBound("31", "8", "5", "write", ctx, "in");
  assert.equal(checks.length, 1);
});

/** A fake host whose `broker_check` answers `verdict`. */
function answering(verdict) {
  useHost({ broker_check: async () => [JSON.stringify(verdict), []] });
}

test("a typed device error reaches the agent without the CapabilityDenied label", async () => {
  // Android's permission off, an empty pick: the typed error (B46) is the refusal, not the user's "no".
  for (const detail of [
    'DeviceError {"code":"permission_off","source":"/device/test-items","permission":"app.pidroid.permission.TEST_ITEMS"}',
    'DeviceError {"code":"none_allowed","items":["2"]}',
    'DeviceError {"code":"unsupported","source":"/device/test-items"}',
    'DeviceError {"code":"invalid_args","arg":"ext","rule":"unknown"}',
  ]) {
    answering({ verdict: "invalid", detail });
    assert.deepEqual(await m.gateCall("41", "8", "8", "tool", [], undefined), { kind: "refused", text: detail });
  }
  // Every other invalid verdict, and a real denial, keep the label.
  answering({ verdict: "invalid", detail: "invalid capability request: bad path" });
  assert.deepEqual(await m.gateCall("41", "8", "8", "tool", [], undefined), {
    kind: "refused",
    text: "CapabilityDenied: invalid capability request: bad path",
  });
  answering({ verdict: "invalid", detail: "DeviceError not json" });
  assert.deepEqual(await m.gateCall("41", "8", "8", "tool", [], undefined), {
    kind: "refused",
    text: "CapabilityDenied: DeviceError not json",
  });
  answering({ verdict: "deny", capability: "read /device/test-items", reason: "answer" });
  assert.deepEqual(await m.gateCall("41", "8", "8", "tool", [], undefined), {
    kind: "refused",
    text: "CapabilityDenied: Denied by the user: read /device/test-items",
  });
});

test("a call's input sorts object keys at every depth", () => {
  const a = m.callInput("t", { ext: "e", ver: "1" }, { b: [{ d: 1, c: 2 }], a: "x" }, "/workspace");
  assert.equal(a, '{"args":{"a":"x","b":[{"c":2,"d":1}]},"cwd":"/workspace","owner":{"ext":"e","ver":"1"},"tool":"t"}');
});

test("a run reports its input and gets a copy of the arguments", async () => {
  const checks = recordingHost();
  let got;
  const tool = m.stampTool(
    { name: "t", description: "", parameters: {}, execute: async args => ((got = args), { output: [] }) },
    "e",
    "1",
  );
  const given = { b: 1, a: { c: 2 } };
  const run = tool.execute(given, { ...api(8, 51), details: async () => {} }, context());
  given.a.c = 3;
  await run;
  assert.equal(checks[0].input, '{"args":{"a":{"c":2},"b":1},"cwd":"/workspace","owner":{"ext":"e","ver":"1"},"tool":"t"}');
  assert.deepEqual(got, { b: 1, a: { c: 2 } });
  m.forgetLease("51");
});

test("a call whose declaration fails does not run and asks the broker nothing", async () => {
  const checks = recordingHost();
  const { beforeTool } = m.Approvals.hooks[0].handlers;
  m.declareCapabilities("no_declaration", async () => {
    throw new Error("its permissions failed");
  });
  const ctx = context();
  assert.deepEqual(await beforeTool({ name: "no_declaration", arguments: {} }, api(9, 41), ctx), { block: "its permissions failed" });
  assert.deepEqual(checks, []);
  assert.equal(m.callOf(ctx), undefined);
});
