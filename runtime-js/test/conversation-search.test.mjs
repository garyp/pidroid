// `search` of `pidroid:conversations` over a real Harness: which messages match, which one is excerpted, and that a
// long search leaves a running turn moving.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost } from "./fake-host.mjs";

installFakeHost();
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "conversation-search-"));
const out = path.join(tmp, "m.mjs");
await bundleNode({
  contents: [
    'export { bind, SEARCH_BUDGET_CHARS } from "./src/pidroid/conversations.ts";',
    'export { conversationCreated, touch } from "./src/builtins/conversation-meta/index.ts";',
    'export { Harness, MemoryStorage, createRegistry } from "@earendil-works/pi-durable";',
    'export { createModels } from "@earendil-works/pi-ai/models";',
    'export { fauxAssistantMessage, fauxProvider } from "@earendil-works/pi-ai/providers/faux";',
    'export { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";',
  ].join("\n"),
  out,
});
const m = await import(pathToFileURL(out).href);
fs.rmSync(tmp, { recursive: true, force: true });
const ctx = m.BACKGROUND_CONTEXT;
const { search } = m.bind("test");
const usage = { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, totalTokens: 0, cost: { total: 0 } };

async function setup() {
  const faux = m.fauxProvider({ provider: "faux", models: [{ id: "m", contextWindow: 1_000_000_000 }] });
  const models = m.createModels();
  models.setProvider(faux.provider);
  const harness = await m.Harness.open(
    new m.MemoryStorage(),
    { models, registry: m.createRegistry(), conversationCreated: m.conversationCreated },
    ctx,
  );
  const open = async title => {
    const c = await harness.createConversation(
      { ownership: { kind: "ownerless" }, agent: { model: { provider: "faux", modelId: "m" } } },
      ctx,
    );
    await harness.commit(tx => m.touch(tx, String(c.id), title), ctx);
    return c;
  };
  const write = async (c, kind, message, data) => {
    const entry = { kind, model: [{ timestamp: 1, ...message }], ...(data ? { data } : {}) };
    await (await c.submit({ type: "write", entry }, ctx)).wait(ctx);
  };
  const user = (c, text, data) => write(c, "pi.user", { role: "user", content: text }, data);
  const reply = (c, content) =>
    write(c, "pi.assistant", {
      role: "assistant",
      content: typeof content === "string" ? [{ type: "text", text: content }] : content,
      stopReason: "stop",
      usage,
    });
  const find = (words, options) => search(harness, words, ctx, { limit: 50, pick: "latest", ...options });
  return { harness, faux, open, user, reply, write, find };
}

const excerpts = result => result.matches.map(match => match.said?.excerpt);

test("every_word_in_one_message_matches_in_any_order_and_case", async () => {
  const s = await setup();
  const together = await s.open("one");
  await s.reply(together, "The Medlar is ripe by the QUINCE");
  const apart = await s.open("two");
  await s.user(apart, "medlar");
  await s.reply(apart, "quince");
  const r = await s.find(["quince", "medlar"]);
  assert.deepEqual(r.matches.map(match => match.conversation.id), [String(together.id)]);
  assert.equal(r.matches[0].said.who, "assistant");
  await s.harness.close(ctx);
});

test("the_latest_matching_message_gives_the_excerpt_and_first_gives_the_earliest", async () => {
  const s = await setup();
  const c = await s.open("one");
  await s.user(c, "medlar early");
  await s.reply(c, "medlar late");
  assert.deepEqual(excerpts(await s.find(["medlar"])), ["medlar late"]);
  assert.deepEqual(excerpts(await s.find(["medlar"], { pick: "first" })), ["medlar early"]);
  await s.harness.close(ctx);
});

test("words_are_literal_and_no_words_find_nothing", async () => {
  const s = await setup();
  const c = await s.open("one");
  await s.user(c, "abc (d");
  assert.equal((await s.find(["a.c"])).matches.length, 0);
  assert.equal((await s.find(["(d"])).matches.length, 1);
  assert.equal((await s.find([])).matches.length, 0);
  await s.harness.close(ctx);
});

test("a_title_match_has_no_excerpt_and_tool_output_and_extension_messages_are_not_found", async () => {
  const s = await setup();
  const c = await s.open("Loquat notes");
  await s.reply(c, [{ type: "thinking", thinking: "medlar" }, { type: "text", text: "fine" }]);
  await s.write(c, "pi.tool-result", { role: "toolResult", toolCallId: "t", toolName: "x", content: [{ type: "text", text: "medlar" }] });
  await s.user(c, "medlar", { origin: "extension", ext: "acme" });
  assert.equal((await s.find(["medlar"])).matches.length, 0);
  assert.deepEqual(excerpts(await s.find(["loquat"])), [undefined]);
  await s.harness.close(ctx);
});

test("a_bound_hides_the_title_and_the_entries_from_the_given_one_on", async () => {
  const s = await setup();
  const c = await s.open("medlar");
  await s.user(c, "quince");
  await s.user(c, "medlar");
  const all = await s.harness.commit(tx => tx.scanEntries({ conversationId: c.id, order: "ascending" }, 20), ctx);
  const before = all.items.at(-1).id;
  for (const pick of ["first", "latest"]) {
    const bound = { id: String(c.id), before };
    assert.equal((await s.find(["medlar"], { pick, bound })).matches.length, 0, pick);
    assert.equal((await s.find(["quince"], { pick, bound })).matches.length, 1, pick);
  }
  await s.harness.close(ctx);
});

test("a_superseded_search_stops", async () => {
  const s = await setup();
  for (const title of ["one", "two"]) await s.user(await s.open(title), "medlar");
  let asked = 0;
  const r = await s.find(["medlar"], { superseded: () => asked++ > 0 });
  assert.ok(r.matches.length < 2);
  await s.harness.close(ctx);
});

test("a_search_of_a_large_history_lets_a_running_turn_finish_first", async () => {
  const s = await setup();
  const old = await s.open("old");
  for (let i = 0; i < 400; i++) await s.user(old, `filler ${i}`);
  const now = await s.open("now");
  s.faux.setResponses([m.fauxAssistantMessage("streamed reply")]);
  let searched = false;
  const searching = s.find(["absent"]).then(() => (searched = true));
  const done = await (await now.submit({ type: "input", content: "go" }, ctx)).wait(ctx);
  assert.equal(done.status, "done");
  assert.equal(searched, false, "the turn waited for the whole search");
  await searching;
  await s.harness.close(ctx);
});
