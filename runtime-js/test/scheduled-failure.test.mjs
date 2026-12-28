// `scheduled-failure.ts` through a pi-durable Harness on `MemoryStorage` with a provider whose auth the test switches
// off: the `onRunEnd` hook that tells the user a scheduled run could not run for want of a model provider.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";

installFakeHost();
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-scheduled-failure-"));
const out = path.join(tmp, "scheduled-failure.mjs");
await bundleNode({
  agent: true,
  nodeExternal: true,
  unchecked: true,
  contents: [
    'export { ScheduledFailure, lacksProvider } from "./src/scheduled-failure.ts";',
    'export { SCHEDULED_INPUT_KIND } from "./src/ui-feed.ts";',
    'export { Harness, MemoryStorage, createRegistry } from "@earendil-works/pi-durable";',
    'export { createModels, ModelsError } from "@earendil-works/pi-ai/models";',
    'export { fauxAssistantMessage, fauxProvider } from "@earendil-works/pi-ai/providers/faux";',
    'export { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";',
  ].join("\n"),
  out,
});
const m = await import(pathToFileURL(out).href);
fs.rmSync(tmp, { recursive: true, force: true });

const ctx = m.BACKGROUND_CONTEXT;
const NOTICE = { title: "Check", text: "Rust's text" };

/**
 * Runs one input (`scheduled`: a delivered prompt) in a new conversation and resolves with what the host was told:
 * the `run_failed` arguments and the notifications. `keyed`: the model's provider has auth; `gone`: the model is not
 * listed; `broken`: reading the provider's auth fails, as a failed OAuth refresh does.
 */
async function run({ scheduled = true, keyed = false, gone = false, seen = false, broken = false, errorMessage, skipped = false } = {}) {
  const failed = [];
  const notified = [];
  useHost({
    run_failed: async json => {
      failed.push(JSON.parse(json));
      return [JSON.stringify(seen ? {} : NOTICE), []];
    },
    device_call: async json => {
      notified.push(JSON.parse(json).args);
      return [JSON.stringify({ shown: "notification" }), []];
    },
  });
  const faux = m.fauxProvider();
  faux.setResponses([
    errorMessage === undefined
      ? m.fauxAssistantMessage("hi")
      : m.fauxAssistantMessage("", { stopReason: "error", errorMessage }),
  ]);
  const resolve = broken
    ? async () => {
        throw new Error("the refresh failed");
      }
    : async () => undefined;
  const provider = keyed ? faux.provider : { ...faux.provider, auth: { apiKey: { name: "none", resolve } } };
  const models = m.createModels();
  models.setProvider(provider);
  const registry = m.createRegistry();
  registry.install(m.ScheduledFailure);
  const harness = await m.Harness.open(new m.MemoryStorage(), { models, registry, settings: { retry: { maxRetries: 0 } } }, ctx);
  const conversation = await harness.createConversation(
    {
      ownership: { kind: "ownerless" },
      agent: { model: { provider: faux.getModel().provider, modelId: gone ? "gone" : faux.getModel().id } },
    },
    ctx,
  );
  const submission = await conversation.submit(
    {
      type: "input",
      content: "go",
      ...(scheduled ? { entry: { kind: m.SCHEDULED_INPUT_KIND, data: { scheduleId: "s", label: "Check", dueAt: 0, ...(skipped ? { skipped: true } : {}) } } } : {}),
    },
    ctx,
  );
  await submission.wait(ctx);
  await new Promise(resolve => setTimeout(resolve, 100));
  await harness.close(ctx);
  return { failed, notified, conversationId: String(conversation.id) };
}

test("a scheduled run with no provider auth tells Rust once and posts its text", async () => {
  const { failed, notified, conversationId } = await run();
  assert.equal(failed.length, 1);
  assert.equal(failed[0].reason, "no_provider");
  assert.equal(failed[0].label, "Check");
  assert.equal(failed[0].conversationId, conversationId);
  assert.match(failed[0].taskId, /^\d+$/u);
  assert.deepEqual(notified, [{ op: "post", title: "Check", text: "Rust's text", conversationId }]);
});

test("a scheduled run whose model its provider does not list says the model could not be had", async () => {
  const { failed, notified } = await run({ keyed: true, gone: true });
  assert.equal(failed.length, 1);
  assert.equal(failed[0].reason, "model_unavailable");
  assert.equal(notified.length, 1);
});

test("a notice Rust already added posts no notification", async () => {
  const { notified } = await run({ seen: true });
  assert.deepEqual(notified, []);
});

test("a run of the user's own input, an answered run and another model error add nothing", async () => {
  for (const options of [{ scheduled: false }, { keyed: true }, { keyed: true, errorMessage: "400 bad request" }]) {
    const { failed, notified } = await run(options);
    assert.deepEqual([failed, notified], [[], []], JSON.stringify(options));
  }
});

test("auth that cannot be read is not a missing provider", async () => {
  const { failed, notified } = await run({ broken: true });
  assert.deepEqual([failed, notified], [[], []]);
  const model = { provider: "p", id: "m" };
  const api = {
    snapshot: async () => ({ model: { provider: "p", modelId: "m" } }),
    models: {
      getModel: () => model,
      getAuth: async () => {
        throw new m.ModelsError("oauth", "OAuth refresh failed for p");
      },
    },
  };
  assert.equal(await m.lacksProvider("model_error", 1, api, ctx), false);
});

test("a run skipped for want of a network says so, whatever the request's error was", async () => {
  for (const options of [{ keyed: true, errorMessage: "fetch failed" }, {}, { keyed: true, gone: true }]) {
    const { failed, notified } = await run({ ...options, skipped: true });
    assert.equal(failed.length, 1, JSON.stringify(options));
    assert.equal(failed[0].reason, "offline");
    assert.equal(failed[0].label, "Check");
    assert.equal(notified.length, 1);
  }
});

test("a skipped run that got through after all adds nothing", async () => {
  const { failed, notified } = await run({ keyed: true, skipped: true });
  assert.deepEqual([failed, notified], [[], []]);
});
