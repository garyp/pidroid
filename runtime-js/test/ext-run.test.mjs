// The `ext-run` built-in's `pidroid.ext-run` task: one run of an extension's `onAction` handler per tap (spec §5.6
// "One runner task"). A pi-durable Harness on `MemoryStorage` runs the task; the fake host stands in for Rust's broker
// (the route-bound gate) and its notices.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";

installFakeHost();
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-ext-run-"));
const out = path.join(tmp, "ext-run.mjs");
await bundleNode({
  agent: true,
  nodeExternal: true,
  unchecked: true,
  contents: [
    'export { ExtRun, startRun } from "./src/builtins/ext-run/index.ts";',
    'export { bind } from "./src/pidroid/ui.ts";',
    'export { forgetExtensionUi } from "./src/pidroid/ui.ts";',
    'export { Harness, MemoryStorage, createRegistry } from "@earendil-works/pi-durable";',
    'export { createModels } from "@earendil-works/pi-ai/models";',
    'export { fauxProvider } from "@earendil-works/pi-ai/providers/faux";',
    'export { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";',
  ].join("\n"),
  out,
});
const m = await import(pathToFileURL(out).href);
fs.rmSync(tmp, { recursive: true, force: true });

const ctx = m.BACKGROUND_CONTEXT;

/** The host calls the run made, by name, with their parsed arguments. */
function host() {
  const calls = { broker_check: [], broker_task_ended: [], ui_run_notice: [] };
  useHost({
    broker_check: async json => (calls.broker_check.push(JSON.parse(json)), [JSON.stringify({ verdict: "allow", lease: "lease-1" }), []]),
    broker_task_ended: async json => (calls.broker_task_ended.push(JSON.parse(json)), ["0", []]),
    ui_run_notice: async json => (calls.ui_run_notice.push(JSON.parse(json)), ["{}", []]),
  });
  return calls;
}

/** Runs `request` once in a fresh Harness and resolves with the settled task. */
async function run(request) {
  const faux = m.fauxProvider({ provider: "faux", models: [{ id: "m" }] });
  const models = m.createModels();
  models.setProvider(faux.provider);
  const registry = m.createRegistry();
  registry.install(m.ExtRun);
  const harness = await m.Harness.open(new m.MemoryStorage(), { models, registry }, ctx);
  try {
    const conversation = await harness.createConversation(
      { ownership: { kind: "ownerless" }, agent: { model: { provider: "faux", modelId: "m" } } },
      ctx,
    );
    const taskId = await m.startRun(harness, conversation.id, request, "route-1");
    harness.resume();
    const settled = await harness.waitForTask(taskId, ctx);
    return { settled, conversationId: String(conversation.id), taskId: String(taskId) };
  } finally {
    await harness.close(ctx);
  }
}

const tap = (ext, name, context = {}) => ({
  kind: "action",
  ext,
  version: "1.0.0",
  slot: "aboveComposer",
  key: "btn",
  action: { name, surfaceId: `slot:aboveComposer:${ext}:btn`, sourceComponentId: "go", context },
});

test("onAction_runs_once_per_tap", async () => {
  const calls = host();
  const seen = [];
  m.bind("acme").onAction(async (action, c) => {
    seen.push({ action, conversationId: c.conversationId, signal: c.signal instanceof AbortSignal });
    c.ui.notify("hello", "info");
  });
  try {
    const { settled, conversationId, taskId } = await run(tap("acme", "go", { n: 1 }));
    assert.equal(settled.state.outcome.status, "completed", JSON.stringify(settled));
    assert.deepEqual(seen, [
      { action: { name: "go", context: { n: 1 }, slot: "aboveComposer", key: "btn" }, conversationId, signal: true },
    ]);
    // The first gate presents the route token, under the run's pseudo-tool.
    assert.equal(calls.broker_check.length, 1);
    assert.deepEqual(calls.broker_check[0], {
      taskId,
      conversationId,
      threadId: conversationId,
      tool: "run:acme/action",
      requests: [],
      routeToken: "route-1",
    });
    assert.deepEqual(calls.ui_run_notice, [{ call: "lease-1", message: "hello", level: "info" }]);
    // The run's end ends its lease.
    assert.deepEqual(calls.broker_task_ended, [{ taskId }]);
  } finally {
    m.forgetExtensionUi("acme");
  }
});

test("throwing_handler_ends_run_with_error", async () => {
  const calls = host();
  m.bind("acme").onAction(async () => {
    throw new Error("kaput");
  });
  try {
    const { settled, taskId } = await run(tap("acme", "go"));
    assert.equal(settled.state.outcome.status, "failed", JSON.stringify(settled));
    assert.match(settled.state.outcome.error.message, /kaput/);
    assert.deepEqual(calls.ui_run_notice, [{ call: "lease-1", message: "kaput", level: "error", failed: true }]);
    assert.deepEqual(calls.broker_task_ended, [{ taskId }]);
  } finally {
    m.forgetExtensionUi("acme");
  }
});

test("missing_handler_ends_run", async () => {
  const calls = host();
  const { settled, taskId } = await run(tap("ghost", "go"));
  assert.equal(settled.state.outcome.status, "failed", JSON.stringify(settled));
  assert.equal(calls.ui_run_notice.length, 1);
  assert.equal(calls.ui_run_notice[0].failed, true);
  assert.match(calls.ui_run_notice[0].message, /no handler/);
  assert.deepEqual(calls.broker_task_ended, [{ taskId }]);
});

test("refused_gate_runs_nothing", async () => {
  const calls = host();
  useHost({
    broker_check: async json => (calls.broker_check.push(JSON.parse(json)), [JSON.stringify({ verdict: "invalid", detail: "the run's route is unknown, used or expired" }), []]),
    broker_task_ended: async json => (calls.broker_task_ended.push(JSON.parse(json)), ["0", []]),
    ui_run_notice: async json => (calls.ui_run_notice.push(JSON.parse(json)), ["{}", []]),
  });
  let ran = false;
  m.bind("acme").onAction(async () => {
    ran = true;
  });
  const logged = [];
  const error = console.error;
  console.error = line => logged.push(line);
  try {
    const { settled } = await run(tap("acme", "go"));
    assert.equal(settled.state.outcome.status, "failed", JSON.stringify(settled));
    assert.equal(ran, false);
    // No lease, so no notice: Rust could not name the extension. The refusal is logged.
    assert.deepEqual(calls.ui_run_notice, []);
    assert.match(logged.join("\n"), /did not start: CapabilityDenied: the run's route is unknown/);
  } finally {
    console.error = error;
    m.forgetExtensionUi("acme");
  }
});

test("command_request_dispatches_to_command_seam", async () => {
  const calls = host();
  // No command registry yet: a command run finds no handler and ends with an error.
  const { settled } = await run({ kind: "command", ext: "acme", version: "1.0.0", command: "review", args: "now" });
  assert.equal(settled.state.outcome.status, "failed");
  assert.equal(calls.broker_check[0].tool, "run:acme/review");
  assert.match(calls.ui_run_notice[0].message, /no handler/);
});
