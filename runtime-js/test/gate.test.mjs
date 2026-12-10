// Phase 6a Task 6: the gate attributes each call to its conversation and thread (design "Conversation attribution",
// P10, P23). Rust checks the ids and matches `conversation` grants on the thread (core/pidroid-core/tests/
// conversation_grants.rs); these tests pin what the runtime sends with `broker_check`.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";
import { installFakeHost, useHost } from "./fake-host.mjs";

// `src/host.ts` takes the host table as the bundle loads.
installFakeHost();
const bundled = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "gate-")), "gate.mjs");
await build({
  stdin: {
    contents: [
      'export { callOf, ensureBound, gateCall, leaseOf, forgetLease, threadOf } from "./src/approvals.ts";',
      'export { Approvals } from "./src/builtins/approvals/index.ts";',
    ].join("\n"),
    resolveDir: ".",
    sourcefile: "gate-entry.ts",
    loader: "ts",
  },
  outfile: bundled,
  format: "esm",
  bundle: true,
  platform: "neutral",
  mainFields: ["module", "main"],
  logLevel: "silent",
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

/** A Durable API with no documents: no `AgentDoc`, and no `pidroid.node` (Phase 7-0 has not landed). */
function api(conversationId, taskId = 11) {
  return { taskId, conversationId, snapshot: async () => undefined };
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
  m.forgetLease("21");
});

test("ensureBound sends them", async () => {
  const checks = recordingHost("lease-2");
  const ctx = context();
  await m.ensureBound("31", "8", "5", "write", ctx);
  assert.deepEqual(checks, [{ taskId: "31", conversationId: "8", threadId: "5", tool: "write", requests: [] }]);
  assert.equal(m.callOf(ctx), "lease-2");
  assert.equal(m.leaseOf("31"), "lease-2");
  m.forgetLease("31");

  // A context already bound is not gated again.
  checks.length = 0;
  await m.ensureBound("31", "8", "5", "write", ctx);
  assert.deepEqual(checks, []);
});
