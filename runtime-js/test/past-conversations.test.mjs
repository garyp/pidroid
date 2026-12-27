// The `past-conversations` extension over a real Harness: what it lists, searches and reads, and what it leaves out.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";

installFakeHost();
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "past-conversations-"));
const out = path.join(tmp, "m.mjs");
await bundleNode({
  contents: [
    'export { PastConversations, PAGE_CHARS, MAX_MATCHES } from "./src/builtins/past-conversations/index.ts";',
    'export { conversationCreated, touch } from "./src/builtins/conversation-meta/index.ts";',
    'export { default as pkg } from "./src/builtins/past-conversations/package.json";',
    'export { Approvals } from "./src/builtins/approvals/index.ts";',
    'export { ApprovalResults } from "./src/builtins/approvals/results.ts";',
    'export { installBuiltin } from "./src/builtins/install.ts";',
    'export * as module from "./src/builtins/past-conversations/index.ts";',
    'export { createImageBudget } from "./src/image-budget.ts";',
    'export { Harness, MemoryStorage, createRegistry } from "@earendil-works/pi-durable";',
    'export { createModels } from "@earendil-works/pi-ai/models";',
    'export { fauxAssistantMessage, fauxProvider, fauxToolCall } from "@earendil-works/pi-ai/providers/faux";',
    'export { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";',
  ].join("\n"),
  out,
});
const m = await import(pathToFileURL(out).href);
fs.rmSync(tmp, { recursive: true, force: true });
const ctx = m.BACKGROUND_CONTEXT;

/** Scripted turns: each `say` answers one request. */
async function setup({ verdict = { verdict: "allow", lease: "lease-1" } } = {}) {
  const asked = [];
  useHost({
    broker_check: async json => (asked.push(JSON.parse(json)), [JSON.stringify(verdict), []]),
    broker_task_ended: async () => ["{}", []],
    // Whole values only, and in a cut title the start of one, as Rust does.
    redact_text: async json => {
      const { text, title } = JSON.parse(json);
      let clean = text.replaceAll("sk-SECRET-VALUE", "[redacted]");
      if (title) clean = clean.replace(/sk-SEC[A-Za-z-]*…$/, "[redacted]…");
      return [JSON.stringify({ text: clean }), []];
    },
  });
  const faux = m.fauxProvider({ provider: "faux", models: [{ id: "m" }] });
  const models = m.createModels();
  models.setProvider(faux.provider);
  const registry = m.createRegistry();
  registry.install(m.ApprovalResults);
  m.installBuiltin(registry, "approvals", { version: "1.0.0" }, m.Approvals);
  m.installBuiltin(registry, "past-conversations", m.pkg, m.module.PastConversations, m.module);
  const harness = await m.Harness.open(new m.MemoryStorage(), { models, registry, conversationCreated: m.conversationCreated }, ctx);
  const open = () =>
    harness.createConversation({ ownership: { kind: "ownerless" }, agent: { model: { provider: "faux", modelId: "m" } } }, ctx);
  async function say(conversation, text, reply) {
    faux.setResponses([m.fauxAssistantMessage(reply)]);
    await harness.commit(tx => m.touch(tx, String(conversation.id), text), ctx);
    const done = await (await conversation.submit({ type: "input", content: text }, ctx)).wait(ctx);
    assert.equal(done.status, "done", JSON.stringify(done));
  }
  /** Calls `tool` from `conversation` as the model would; the result's text and error flag. */
  async function call(conversation, tool, args, input = { type: "input", content: "look" }) {
    let result;
    faux.setResponses([
      m.fauxAssistantMessage([m.fauxToolCall(tool, args, { id: "c1" })], { stopReason: "toolUse" }),
      context => {
        result = context.messages.findLast(msg => msg.role === "toolResult");
        return m.fauxAssistantMessage("ok");
      },
    ]);
    const done = await (await conversation.submit(input, ctx)).wait(ctx);
    assert.equal(done.status, "done", JSON.stringify(done));
    return { text: result.content.map(c => c.text).join(""), isError: result.isError };
  }
  return { harness, open, say, call, asked };
}

test("search_finds_a_phrase_from_a_reply_with_an_excerpt", async () => {
  const s = await setup();
  const old = await s.open();
  await s.say(old, "Plan the garden", "Plant the RHUBARB near the north wall.");
  const now = await s.open();
  const r = await s.call(now, "search_conversations", { query: "rhubarb" });
  assert.equal(r.isError, false);
  assert.match(r.text, /external content from outside PiDroid/);
  assert.ok(r.text.includes(`id ${old.id}`) && r.text.includes("Plan the garden"), r.text);
  assert.ok(r.text.includes("Plant the RHUBARB near the north wall."), r.text);
  await s.harness.close(ctx);
});

test("search_says_when_nothing_matches_and_takes_the_query_literally", async () => {
  const s = await setup();
  const old = await s.open();
  await s.say(old, "Plan the garden", "abc");
  const now = await s.open();
  assert.match((await s.call(now, "search_conversations", { query: "a.c" })).text, /No past conversation/);
  assert.equal((await s.call(now, "search_conversations", { query: "   " })).isError, true);
  await s.harness.close(ctx);
});

test("search_returns_at_most_ten_newest_first_and_says_more_exist", async () => {
  const s = await setup();
  for (let i = 0; i < m.module.MAX_MATCHES + 2; i++) await s.say(await s.open(), `trip number ${i}`, "kumquat");
  const r = await s.call(await s.open(), "search_conversations", { query: "kumquat" });
  assert.equal(r.text.match(/^- id /gm).length, m.module.MAX_MATCHES);
  assert.match(r.text, /More conversations match/);
  await s.harness.close(ctx);
});

test("a_search_does_not_find_the_request_that_started_it", async () => {
  const s = await setup();
  const now = await s.open();
  await s.harness.commit(tx => m.touch(tx, String(now.id), "find quince"), ctx);
  // The turn in progress and the title made from it hold the phrase.
  assert.match((await s.call(now, "search_conversations", { query: "look" })).text, /No past conversation/);
  await s.say(now, "the quince is ripe", "yes");
  const r = await s.call(now, "search_conversations", { query: "quince" });
  assert.ok(r.text.includes("User: the quince is ripe"), r.text);
  assert.ok(!r.text.includes("the title matches"), r.text);
  await s.harness.close(ctx);
});

test("a_search_in_a_turn_started_by_a_tap_still_searches_the_message_before_it", async () => {
  const s = await setup();
  const now = await s.open();
  await s.say(now, "the quince is ripe", "yes");
  const tap = { type: "input", content: "tapped", entry: { kind: "pidroid.ui-action", data: { name: "go" } } };
  const r = await s.call(now, "search_conversations", { query: "quince" }, tap);
  assert.ok(r.text.includes("User: the quince is ripe"), r.text);
  await s.harness.close(ctx);
});

test("read_pages_what_was_said_and_nothing_else", async () => {
  const s = await setup();
  const old = await s.open();
  await s.say(old, "Question one", "x".repeat(m.module.PAGE_CHARS));
  await s.say(old, "Question two", "the end");
  const now = await s.open();
  const one = await s.call(now, "read_conversation", { id: String(old.id) });
  assert.ok(one.text.includes("User: Question one"), one.text.slice(0, 500));
  assert.match(one.text, /page 2/);
  assert.ok(!one.text.includes("Question two"));
  const two = await s.call(now, "read_conversation", { id: String(old.id), page: 2 });
  assert.ok(two.text.includes("User: Question two") && two.text.includes("Assistant: the end"), two.text.slice(-500));
  assert.doesNotMatch(two.text, /page 3/);
  // A tool call and its result are not part of what was said.
  const read = await s.call(await s.open(), "read_conversation", { id: String(now.id) });
  assert.ok(!read.text.includes("Question one"), "a tool result is not transcript text");
  await s.harness.close(ctx);
});

test("read_refuses_what_the_chats_list_does_not_show", async () => {
  const s = await setup();
  const now = await s.open();
  for (const id of ["1", "999", "x", "-2"]) {
    const r = await s.call(now, "read_conversation", { id });
    assert.equal(r.isError, true, id);
    assert.match(r.text, /No past conversation has the id/);
  }
  await s.harness.close(ctx);
});

test("saved_secrets_are_scrubbed_from_excerpts_and_pages", async () => {
  const s = await setup();
  const old = await s.open();
  await s.say(old, "my key", "the key sk-SECRET-VALUE is for the mango service");
  const now = await s.open();
  for (const r of [
    await s.call(now, "search_conversations", { query: "mango" }),
    await s.call(await s.open(), "read_conversation", { id: String(old.id) }),
  ]) {
    assert.ok(r.text.includes("[redacted]") && !r.text.includes("sk-SECRET"), r.text);
  }
  await s.harness.close(ctx);
});

test("a_search_for_part_of_a_saved_key_finds_nothing", async () => {
  const s = await setup();
  await s.say(await s.open(), "hello", "the key is sk-SECRET-VALUE");
  const r = await s.call(await s.open(), "search_conversations", { query: "sk-SECRET-V" });
  assert.match(r.text, /No past conversation/);
  await s.harness.close(ctx);
});

test("a_key_cut_off_in_a_title_is_scrubbed", async () => {
  const s = await setup();
  const old = await s.open();
  await s.say(old, `${"a".repeat(47)} sk-SECRET-VALUE`, "noted the papaya");
  const found = await s.call(await s.open(), "search_conversations", { query: "papaya" });
  const read = await s.call(await s.open(), "read_conversation", { id: String(old.id) });
  for (const r of [found, read]) assert.ok(!r.text.includes("sk-SEC"), r.text);
  await s.harness.close(ctx);
});

test("a_long_conversation_is_read_through_every_scan_page", async () => {
  const s = await setup();
  const old = await s.open();
  for (let i = 0; i < 30; i++) await s.say(old, `turn ${i}`, `answer ${i}`);
  const r = await s.call(await s.open(), "read_conversation", { id: String(old.id) });
  assert.ok(r.text.includes("turn 0") && r.text.includes("answer 29"), r.text.slice(-200));
  const found = await s.call(await s.open(), "search_conversations", { query: "answer 29" });
  assert.ok(found.text.includes(`id ${old.id}`), found.text);
  await s.harness.close(ctx);
});

test("each_call_asks_by_name_saying_what_is_searched_or_read", async () => {
  const s = await setup();
  const old = await s.open();
  await s.say(old, "Plan the garden", "rhubarb");
  const now = await s.open();
  await s.call(now, "search_conversations", { query: "rhubarb" });
  await s.call(now, "read_conversation", { id: String(old.id) });
  const [search, read] = s.asked.map(a => a.requests).filter(r => r.length > 0);
  assert.equal(search.length, 1);
  assert.equal(search[0].args.named.key, "search");
  assert.deepEqual(search[0].args.named.rows[0], ["phrase", "rhubarb"]);
  assert.match(search[0].args.named.covers, /every past conversation/);
  assert.equal(read[0].args.named.key, "read");
  assert.deepEqual(read[0].args.named.rows[0], ["conversation", "Plan the garden"]);
  assert.match(read[0].args.named.covers, /any past conversation/);
  for (const r of [search[0], read[0]]) assert.match(JSON.stringify(r.args.named.rows), /model/);
  await s.harness.close(ctx);
});

test("a_denied_call_returns_nothing_from_the_history", async () => {
  const s = await setup({ verdict: { verdict: "deny", reason: "user", capability: "named:search" } });
  await s.say(await s.open(), "Plan the garden", "rhubarb");
  const r = await s.call(await s.open(), "search_conversations", { query: "rhubarb" });
  assert.equal(r.isError, true);
  assert.ok(!r.text.includes("garden") && r.text.includes("CapabilityDenied"), r.text);
  await s.harness.close(ctx);
});

test("a_phrase_the_card_could_not_show_is_refused", async () => {
  const s = await setup();
  const r = await s.call(await s.open(), "search_conversations", { query: "a\u202eb" });
  assert.equal(r.isError, true);
  assert.deepEqual(s.asked[0].requests, []);
  await s.harness.close(ctx);
});
