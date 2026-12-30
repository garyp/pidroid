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
    'export { bind, searchMessages, matchesBefore, SEARCH_BUDGET_CHARS, COUNT_BUDGET_CHARS } from "./src/pidroid/conversations.ts";',
    'export { conversationCreated, touch, setMeta } from "./src/core/conversation-meta/index.ts";',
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
const { list, search, said, isSpoken } = m.bind("test");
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
  /** The core's own entry of a question and its answer. */
  const exchange = (c, data) =>
    harness.commit(tx => tx.appendEntry(c.id, { kind: "pidroid.exchange", data: { asker: "Assistant", atMs: 5, ...data } }), ctx);
  const find = (words, options) => search(harness, words, ctx, { limit: 50, pick: "latest", ...options });
  const archive = c => harness.commit(tx => m.setMeta(tx, String(c.id), { archived: true }), ctx);
  return { harness, faux, open, archive, user, reply, write, exchange, find };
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

const answered = {
  question: "Plant the medlar?",
  answer: { fields: [{ label: "Where", value: "by the quince" }, { value: "soon" }], button: "Approve" },
};
const entryOf = (data, more = {}) => ({
  id: 9,
  conversationId: 2,
  kind: "pidroid.exchange",
  data: { asker: "Assistant", atMs: 5, ...data },
  ...more,
});

test("a_question_is_said_by_the_assistant_and_its_answer_by_the_user", () => {
  assert.deepEqual(said(entryOf(answered)), [
    { who: "assistant", text: "Plant the medlar?" },
    { who: "user", text: "Where: by the quince\nsoon\nApprove" },
  ]);
  assert.deepEqual(said(entryOf({ question: "Plant it?" })), [{ who: "assistant", text: "Plant it?" }]);
  assert.equal(isSpoken(entryOf(answered)), true);
  // Appended by a tool, or of another shape: not the core's word.
  for (const forged of [entryOf(answered, { byTaskId: 4 }), entryOf({ question: 1 })]) {
    assert.deepEqual(said(forged), []);
    assert.equal(isSpoken(forged), false);
  }
});

test("a_search_finds_a_question_and_its_answer_in_their_entry", async () => {
  const s = await setup();
  const c = await s.open("one");
  await s.user(c, "go");
  await s.exchange(c, answered);
  const page = await s.harness.commit(tx => tx.scanEntries({ conversationId: c.id, order: "descending" }, 1), ctx);
  for (const [word, who] of [["medlar", "assistant"], ["quince", "user"], ["approve", "user"]]) {
    const { matches } = await s.find([word]);
    assert.equal(matches.length, 1, word);
    assert.equal(matches[0].said.who, who, word);
    assert.equal(matches[0].said.entryId, page.items[0].id, word);
  }
  await s.harness.close(ctx);
});

test("a_question_and_its_answer_count_against_the_search_budget", async () => {
  const s = await setup();
  const c = await s.open("one");
  await s.user(c, "medlar");
  const half = "x".repeat(m.SEARCH_BUDGET_CHARS / 2);
  await s.exchange(c, { question: half, answer: { fields: [{ value: half }] } });
  const r = await s.find(["medlar"]);
  assert.deepEqual([r.matches.length, r.unsearched], [0, true]);
  await s.harness.close(ctx);
});

test("archived_conversations_are_scanned_after_the_others_and_say_so", async () => {
  const s = await setup();
  const made = [];
  // By title and by message, archived ones the latest.
  for (const title of ["medlar one", "two", "medlar three", "four"]) {
    const c = await s.open(title);
    await s.user(c, "medlar");
    made.push(c);
    await new Promise(resolve => setTimeout(resolve, 2));
  }
  await s.archive(made[2]);
  await s.archive(made[3]);
  const ids = result => result.matches.map(match => match.conversation.id);
  const [a, b, c, d] = made.map(it => String(it.id));
  const all = await s.find(["medlar"]);
  assert.deepEqual(ids(all), [b, a, d, c]);
  assert.deepEqual(all.matches.map(match => match.conversation.archived), [false, false, true, true]);
  // The limit is spent on the ones that are not archived first.
  const two = await s.find(["medlar"], { limit: 2 });
  assert.deepEqual(ids(two), [b, a]);
  assert.equal(two.more, true);
  // `list` keeps its order: the latest first.
  const listed = await list(s.harness, ctx);
  assert.deepEqual(listed.map(it => it.id), [d, c, b, a]);
  assert.deepEqual(listed.map(it => it.archived), [true, true, false, false]);
  await s.harness.close(ctx);
});

const messages = (s, words, more) => m.searchMessages(s.harness, words, ctx, { limit: 50, ...more });
const before = (s, words, c, id, more) => m.matchesBefore(s.harness, words, String(c.id), id, ctx, { limit: 20, ...more });

test("a_hit_counts_the_other_matching_entries", async () => {
  const s = await setup();
  const c = await s.open("one");
  for (const text of ["medlar 1", "quince", "medlar 2", "medlar 3"]) await s.user(c, text);
  await s.exchange(c, { question: "medlar?", answer: { fields: [{ value: "medlar" }] } });
  const single = await s.open("two");
  await s.user(single, "medlar");
  const r = await messages(s, ["medlar"]);
  assert.deepEqual(
    r.hits.map(h => [h.conversation.id, h.who, h.others, h.uncounted]),
    // A question and its answer are one entry, and one match.
    [[String(single.id), "user", 0, false], [String(c.id), "user", 3, false]],
  );
  assert.equal(r.partial, false);
  await s.harness.close(ctx);
});

test("the_other_matches_come_newest_first_a_page_at_a_time", async () => {
  const s = await setup();
  const c = await s.open("one");
  for (let i = 0; i < 46; i++) {
    await s.user(c, `medlar ${i}`);
    await s.reply(c, "filler");
  }
  const [hit] = (await messages(s, ["medlar"])).hits;
  assert.deepEqual([hit.excerpt, hit.others], ["medlar 45", 45]);
  const seen = [];
  let at = hit.entryId;
  const sizes = [];
  while (at !== undefined) {
    const page = await before(s, ["medlar"], c, at);
    sizes.push(page.matches.length);
    seen.push(...page.matches.map(match => match.excerpt));
    at = page.next;
  }
  assert.deepEqual(sizes, [20, 20, 5]);
  assert.deepEqual(seen, Array.from({ length: 45 }, (_, i) => `medlar ${44 - i}`));
  await s.harness.close(ctx);
});

test("a_page_of_exactly_the_last_matches_has_no_next", async () => {
  const s = await setup();
  const c = await s.open("one");
  for (let i = 0; i < 21; i++) await s.user(c, `medlar ${i}`);
  const [hit] = (await messages(s, ["medlar"])).hits;
  const page = await before(s, ["medlar"], c, hit.entryId);
  assert.deepEqual([page.matches.length, page.next], [20, undefined]);
  await s.harness.close(ctx);
});

test("past_the_budget_the_count_says_so_and_paging_goes_on", async () => {
  const s = await setup();
  const c = await s.open("one");
  const half = "x".repeat(m.SEARCH_BUDGET_CHARS / 2);
  await s.user(c, "medlar first");
  await s.user(c, half);
  await s.user(c, half);
  await s.user(c, "medlar last");
  const r = await messages(s, ["medlar"]);
  assert.deepEqual([r.hits[0].others, r.hits[0].uncounted, r.partial], [0, true, false]);
  // Each call loads no more than a budget, then says where to go on from.
  const page = await before(s, ["medlar"], c, r.hits[0].entryId);
  assert.deepEqual(page.matches, []);
  const rest = await before(s, ["medlar"], c, page.next);
  assert.deepEqual(rest.matches.map(match => match.excerpt), ["medlar first"]);
  assert.equal(rest.next, undefined);
  await s.harness.close(ctx);
});

const shape = r => r.hits.map(h => [h.conversation.id, h.excerpt, h.others, h.uncounted]);

test("a_title_match_gives_its_newest_matching_message_and_counts_the_others", async () => {
  const s = await setup();
  const c = await s.open("medlar titled");
  for (const text of ["medlar 1", "medlar 2", "quince"]) await s.user(c, text);
  // A title match with no matching message has no hit.
  await s.user(await s.open("medlar empty"), "quince");
  const gone = await s.open("medlar archived");
  await s.user(gone, "medlar old");
  await s.archive(gone);
  const r = await messages(s, ["medlar"]);
  assert.deepEqual(shape(r), [
    [String(c.id), "medlar 2", 1, false],
    [String(gone.id), "medlar old", 0, false],
  ]);
  await s.harness.close(ctx);
});

test("title_matches_take_none_of_the_places_of_message_matches", async () => {
  const s = await setup();
  const inText = await s.open("one");
  await s.user(inText, "medlar");
  await new Promise(resolve => setTimeout(resolve, 2));
  const titled = [];
  for (const title of ["medlar a", "medlar b"]) {
    const c = await s.open(title);
    await s.user(c, "medlar");
    titled.push(String(c.id));
    await new Promise(resolve => setTimeout(resolve, 2));
  }
  const r = await messages(s, ["medlar"], { limit: 1 });
  assert.deepEqual(r.hits.map(h => h.conversation.id), [titled[1], String(inText.id)]);
  assert.equal(r.partial, false);
  await s.harness.close(ctx);
});

test("counting_stops_at_its_own_budget_so_results_come_soon", async () => {
  const s = await setup();
  const big = "x".repeat(m.COUNT_BUDGET_CHARS);
  const older = await s.open("one");
  await s.user(older, "medlar first");
  await s.user(older, "medlar last");
  await new Promise(resolve => setTimeout(resolve, 2));
  const c = await s.open("two");
  await s.user(c, "medlar first");
  await s.user(c, big);
  await s.user(c, "medlar last");
  // The latest conversation takes the whole budget; the one after it has a match to go and look for.
  const r = await messages(s, ["medlar"]);
  assert.deepEqual(shape(r), [
    [String(c.id), "medlar last", 0, true],
    [String(older.id), "medlar last", 0, true],
  ]);
  assert.equal(r.partial, false);
  await s.harness.close(ctx);
});

test("a_title_match_past_the_count_budget_is_paged_from_where_it_stopped", async () => {
  const s = await setup();
  const c = await s.open("medlar titled");
  await s.user(c, "medlar old");
  await s.user(c, "x".repeat(m.COUNT_BUDGET_CHARS));
  const [hit] = (await messages(s, ["medlar"])).hits;
  assert.deepEqual([hit.excerpt, hit.others, hit.uncounted], ["", 0, true]);
  const page = await before(s, ["medlar"], c, hit.entryId);
  assert.deepEqual(page.matches.map(match => match.excerpt), ["medlar old"]);
  await s.harness.close(ctx);
});
