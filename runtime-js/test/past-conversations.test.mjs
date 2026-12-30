// The `past-conversations` extension over a real Harness: what it lists, searches and reads, and what it leaves out.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";
import { checkStructured } from "./structured.mjs";

installFakeHost();
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "past-conversations-"));
const out = path.join(tmp, "m.mjs");
await bundleNode({
  contents: [
    'export { PastConversations, PAGE_CHARS, MAX_MATCHES } from "./src/builtins/past-conversations/index.ts";',
    'export { conversationCreated, touch, setMeta } from "./src/core/conversation-meta/index.ts";',
    'export { bind } from "./src/pidroid/conversations.ts";',
    'export { default as pkg } from "./src/builtins/past-conversations/package.json";',
    'export { Approvals } from "./src/core/approvals/index.ts";',
    'export { ApprovalResults } from "./src/core/approvals/results.ts";',
    'export { installBuiltin } from "./src/core/install.ts";',
    'export * as module from "./src/builtins/past-conversations/index.ts";',
    'export { createImageBudget } from "./src/image-budget.ts";',
    'export { Harness, MemoryStorage, createRegistry, defineExtension, defineTool } from "@earendil-works/pi-durable";',
    'export { obj, str, unknown } from "@earendil-works/pi-schema";',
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
      const { text, cut } = JSON.parse(json);
      let clean = text.replaceAll("sk-SECRET-VALUE", "[redacted]");
      if (cut) clean = clean.replace(/sk-SEC[A-Za-z-]*…$/, "[redacted]…");
      return [JSON.stringify({ text: clean }), []];
    },
  });
  const faux = m.fauxProvider({ provider: "faux", models: [{ id: "m", contextWindow: 1_000_000_000 }] });
  const models = m.createModels();
  models.setProvider(faux.provider);
  const registry = m.createRegistry();
  registry.install(m.ApprovalResults);
  // Calls a tool as a script does (`executeTool`), and keeps what it gets.
  let nestedResult;
  registry.install(
    m.defineExtension({
      name: "probe",
      tools: [
        m.defineTool({
          name: "probe",
          description: "call a tool from a tool",
          parameters: m.obj({ tool: m.str(), args: m.unknown() }),
          replay: "safe",
          execute: async (a, api, c) => {
            nestedResult = await api.executeTool(a.tool, a.args, c);
            return { output: [{ type: "text", text: "done" }] };
          },
        }),
      ],
    }),
  );
  m.installBuiltin(registry, "approvals", { version: "1.0.0" }, m.Approvals);
  m.installBuiltin(registry, "past-conversations", m.pkg, m.module.default);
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
  /** As `call`, searching `query`, with `text` steered into the turn before the search runs. */
  async function steerAndSearch(conversation, text, query) {
    let result;
    faux.setResponses([
      async () => {
        await conversation.submit({ type: "input", content: text, whenBusy: "steer" }, ctx);
        return m.fauxAssistantMessage([m.fauxToolCall("search_conversations", { query: "zzz" }, { id: "c0" })], { stopReason: "toolUse" });
      },
      m.fauxAssistantMessage([m.fauxToolCall("search_conversations", { query }, { id: "c1" })], { stopReason: "toolUse" }),
      context => {
        result = context.messages.findLast(msg => msg.role === "toolResult");
        return m.fauxAssistantMessage("ok");
      },
    ]);
    const done = await (await conversation.submit({ type: "input", content: `search ${query}` }, ctx)).wait(ctx);
    assert.equal(done.status, "done", JSON.stringify(done));
    return { text: result.content.map(c => c.text).join("") };
  }
  /** What a script's `tools.<tool>(args)` from `conversation` gets: the checked value, or the error. */
  async function nested(conversation, tool, args) {
    await call(conversation, "probe", { tool, args });
    if (nestedResult.isError) return { isError: true, diagnostics: nestedResult.diagnostics };
    const defined = m.module.PastConversations.tools.find(t => t.name === tool);
    return { value: checkStructured(defined, nestedResult.structuredOutput) };
  }
  const fail = () => faux.setResponses([m.fauxAssistantMessage("", { stopReason: "error", errorMessage: "no" })]);
  return { harness, open, say, call, nested, steerAndSearch, fail, asked };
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

test("a_search_match_names_the_entry_that_holds_it", async () => {
  const s = await setup();
  const old = await s.open();
  await s.say(old, "Plan the garden", "Plant the rhubarb.");
  await s.say(old, "and the rhubarb soil?", "Rich.");
  const conversations = m.bind("test");
  const found = async pick =>
    (await conversations.search(s.harness, ["rhubarb"], ctx, { limit: 5, pick })).matches[0].said.entryId;
  const page = await s.harness.commit(tx => tx.scanEntries({ conversationId: old.id, order: "ascending" }, 20), ctx);
  const holding = page.items.filter(e => conversations.said(e).some(said => said.text.includes("rhubarb")));
  assert.equal(holding.length, 2);
  assert.equal(await found("first"), holding[0].id);
  assert.equal(await found("latest"), holding[1].id);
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

test("a_question_and_its_answer_are_found_and_read", async () => {
  const s = await setup();
  const old = await s.open();
  await s.say(old, "Paint the shed", "Fine.");
  const data = { asker: "Assistant", question: "Which colour?", atMs: 5, answer: { fields: [], button: "verdigris" } };
  await s.harness.commit(tx => tx.appendEntry(old.id, { kind: "pidroid.exchange", data }), ctx);
  const now = await s.open();
  for (const query of ["which colour", "verdigris"]) {
    const r = await s.call(now, "search_conversations", { query });
    assert.ok(r.text.includes(`id ${old.id}`), r.text);
  }
  const { text } = await s.call(now, "read_conversation", { id: String(old.id) });
  assert.ok(text.includes("Assistant: Which colour?") && text.includes("User: verdigris"), text);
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
  assert.equal(`${search[0].verb} ${search[0].path}`, "read /ext/past-conversations/search");
  assert.deepEqual(search[0].args.card.rows[0], ["phrase", "rhubarb"]);
  assert.match(search[0].args.card.covers, /every past conversation/);
  assert.equal(search[0].args.card.wider, undefined);
  assert.equal(`${read[0].verb} ${read[0].path}`, `read /ext/past-conversations/conversations/${old.id}`);
  assert.deepEqual(read[0].args.card.rows[0], ["conversation", "Plan the garden"]);
  assert.equal(read[0].args.card.listed, "Read the conversation \u201cPlan the garden\u201d");
  assert.deepEqual(read[0].args.card.wider, {
    path: "/ext/past-conversations/conversations",
    name: "all past conversations",
    covers: "Reading every past conversation, not just this one. What is read is sent to the model.",
    listed: "Read all past conversations",
  });
  for (const r of [search[0], read[0]]) assert.match(JSON.stringify(r.args.card.rows), /model/);
  await s.harness.close(ctx);
});

test("a_long_title_is_clipped_to_fit_the_line_settings_lists", async () => {
  const s = await setup();
  const old = await s.open();
  await s.say(old, "\u{1F331}".repeat(300), "noted");
  await s.call(await s.open(), "read_conversation", { id: String(old.id) });
  const [read] = s.asked.map(a => a.requests).filter(r => r.length > 0);
  const { listed, rows } = read[0].args.card;
  assert.ok([...listed].length <= 200, listed);
  assert.match(listed, /^Read the conversation \u201c.*\u2026\u201d$/u);
  assert.ok([...rows[0][1]].length > 0);
  await s.harness.close(ctx);
});

test("a_denied_call_returns_nothing_from_the_history", async () => {
  const s = await setup({ verdict: { verdict: "deny", reason: "answer", capability: "read /ext/past-conversations/search" } });
  await s.say(await s.open(), "Plan the garden", "rhubarb");
  const r = await s.call(await s.open(), "search_conversations", { query: "rhubarb" });
  assert.equal(r.isError, true);
  assert.ok(!r.text.includes("garden") && r.text.includes("CapabilityDenied: Denied by the user: Search past conversations"), r.text);
  await s.harness.close(ctx);
});

test("a_phrase_the_card_could_not_show_is_refused", async () => {
  const s = await setup();
  const r = await s.call(await s.open(), "search_conversations", { query: "a\u202eb" });
  assert.equal(r.isError, true);
  assert.deepEqual(s.asked[0].requests, []);
  await s.harness.close(ctx);
});

test("a_skill_invocation_shows_its_name_and_what_was_typed_not_the_skill", async () => {
  const s = await setup();
  const old = await s.open();
  const block = '<skill name="garden" location="/resources/skills/garden/SKILL.md">\nReferences are relative to /x.\n\nBODY rhubarb\n</skill>';
  const entry = { kind: "pidroid.user-input", data: { attachments: [], skill: { name: "garden" } } };
  await (await old.submit({ type: "input", content: `${block}\n\nplant quince`, entry }, ctx)).wait(ctx);
  await s.harness.commit(tx => m.touch(tx, String(old.id), "plant quince"), ctx);
  const now = await s.open();
  const read = await s.call(now, "read_conversation", { id: String(old.id) });
  assert.ok(read.text.includes("User: [skill garden] plant quince"), read.text);
  assert.ok(!read.text.includes("BODY"), read.text);
  assert.match((await s.call(now, "search_conversations", { query: "rhubarb" })).text, /No past conversation/);
  await s.harness.close(ctx);
});

test("a_message_an_extension_wrote_is_not_shown_as_the_users", async () => {
  const s = await setup();
  const old = await s.open();
  await s.say(old, "Plan the garden", "fine");
  const entry = { kind: "pi.user", data: { origin: "extension", ext: "acme" } };
  await (await old.submit({ type: "input", content: "robot medlar", entry }, ctx)).wait(ctx);
  const now = await s.open();
  assert.ok(!(await s.call(now, "read_conversation", { id: String(old.id) })).text.includes("medlar"));
  assert.match((await s.call(now, "search_conversations", { query: "medlar" })).text, /No past conversation/);
  await s.harness.close(ctx);
});

test("a_message_steered_into_the_turn_in_progress_does_not_make_the_request_searchable", async () => {
  const s = await setup();
  const now = await s.open();
  await s.say(now, "the quince is ripe", "yes");
  // The request holds the phrase; a message steered in after it must not make it count as an earlier turn.
  const r = await s.steerAndSearch(now, "steered in", "loquat");
  assert.match(r.text, /No past conversation/, r.text);
  await s.harness.close(ctx);
});

test("a_search_near_its_budget_matches_every_entry_it_loaded", async () => {
  const s = await setup();
  const now = await s.open();
  const usage = { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, totalTokens: 0, cost: { total: 0 } };
  const write = async (kind, message) => {
    const entry = { kind, model: [{ timestamp: 1, ...message }] };
    await (await now.submit({ type: "write", entry }, ctx)).wait(ctx);
  };
  const reply = text => write("pi.assistant", { role: "assistant", content: [{ type: "text", text }], stopReason: "stop", usage });
  await write("pi.user", { role: "user", content: "a long turn" });
  await reply("x".repeat(m.module.SEARCH_BUDGET_CHARS - 3000));
  // The entry that spends the last of the budget.
  await reply(`medlar ${"y".repeat(10_000)}`);
  const r = await s.call(now, "search_conversations", { query: "medlar" });
  assert.match(r.text, /Assistant: medlar/, r.text.slice(0, 500));
  await s.harness.close(ctx);
});

test("a_search_still_finds_what_was_said_in_a_turn_that_failed", async () => {
  const s = await setup();
  const now = await s.open();
  await s.say(now, "Plan the garden", "fine");
  // The model fails: the turn ends with no finished answer.
  s.fail();
  await (await now.submit({ type: "input", content: "the medlar is ripe" }, ctx)).wait(ctx);
  const r = await s.call(now, "search_conversations", { query: "medlar" });
  assert.ok(r.text.includes("User: the medlar is ripe"), r.text);
  await s.harness.close(ctx);
});

test("read_keeps_order_and_scrubs_across_more_than_one_batch", async () => {
  const s = await setup();
  const old = await s.open();
  await s.say(old, `first ${"a".repeat(150_000)}`, `second ${"b".repeat(150_000)}`);
  await s.say(old, "third \0 sk-SECRET-VALUE", "fourth");
  const now = await s.open();
  let text = "";
  for (let page = 1; !text.includes("[end of the conversation]"); page++) {
    text += (await s.call(now, "read_conversation", { id: String(old.id), page })).text;
  }
  const order = [...text.matchAll(/(User|Assistant): (first|second|third|fourth)/g)].map(x => `${x[1]} ${x[2]}`);
  assert.deepEqual(order, ["User first", "Assistant second", "User third", "Assistant fourth"]);
  assert.ok(text.includes("third \ufffd [redacted]") && !text.includes("SECRET"));
  await s.harness.close(ctx);
});

const iso = /^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z$/;

test("a_script_gets_search_matches_as_objects_scrubbed_as_the_text_is", async () => {
  const s = await setup();
  const old = await s.open();
  await s.say(old, `${"a".repeat(47)} sk-SECRET-VALUE`, "the key sk-SECRET-VALUE is for the mango service");
  const titled = await s.open();
  await s.say(titled, "mango notes", "nothing");
  const { value } = await s.nested(await s.open(), "search_conversations", { query: "mango" });
  assert.equal(value.truncated, false);
  assert.equal(value.unsearched, false);
  assert.deepEqual(value.conversations.map(c => c.id), [String(titled.id), String(old.id)]);
  for (const c of value.conversations) assert.match(c.updated, iso);
  assert.deepEqual(value.conversations[0].title, "mango notes");
  assert.equal(value.conversations[0].match, undefined, "only the title matched");
  assert.equal(value.conversations[1].match.who, "assistant");
  assert.match(value.conversations[1].match.excerpt, /\[redacted\] is for the mango/);
  assert.doesNotMatch(JSON.stringify(value), /sk-SEC/);
  const none = await s.nested(await s.open(), "search_conversations", { query: "durian" });
  assert.deepEqual(none.value, { conversations: [], truncated: false, unsearched: false });
  await s.harness.close(ctx);
});

test("a_script_is_told_that_matches_past_the_cap_were_left_out", async () => {
  const s = await setup();
  for (let i = 0; i < m.module.MAX_MATCHES + 1; i++) await s.say(await s.open(), `trip number ${i}`, "kumquat");
  const { value } = await s.nested(await s.open(), "search_conversations", { query: "kumquat" });
  assert.equal(value.conversations.length, m.module.MAX_MATCHES);
  assert.equal(value.truncated, true);
  await s.harness.close(ctx);
});

test("a_script_gets_a_page_as_messages_with_the_flags_of_a_split_one", async () => {
  const s = await setup();
  const size = m.module.PAGE_CHARS;
  const old = await s.open();
  // An emoji straddles the first page's end, so the split moves back one character.
  const long = `${"x".repeat(size - "User: Q\n\nAssistant: ".length - 1)}\u{1F600}${"y".repeat(100)}`;
  await s.say(old, "Q", long);
  await s.say(old, "sk-SECRET-VALUE next", "the end");
  const now = await s.open();
  const one = (await s.nested(now, "read_conversation", { id: String(old.id) })).value;
  assert.deepEqual([one.id, one.title, one.page, one.more], [String(old.id), "Q", 1, true]);
  assert.match(one.updated, iso);
  assert.deepEqual(one.messages, [
    { who: "user", text: "Q" },
    { who: "assistant", text: "x".repeat(size - "User: Q\n\nAssistant: ".length - 1), continues: true },
  ]);
  const two = (await s.nested(now, "read_conversation", { id: String(old.id), page: 2 })).value;
  assert.equal(two.more, false);
  assert.deepEqual(two.messages, [
    { who: "assistant", text: `\u{1F600}${"y".repeat(100)}`, startsBefore: true },
    { who: "user", text: "[redacted] next" },
    { who: "assistant", text: "the end" },
  ]);
  const past = (await s.nested(now, "read_conversation", { id: String(old.id), page: 3 })).value;
  assert.deepEqual([past.messages, past.more], [[], false]);
  await s.harness.close(ctx);
});

test("a_script_is_told_that_a_long_message_was_cut", async () => {
  const s = await setup();
  const old = await s.open();
  await s.say(old, "z".repeat(240 * 1024 + 5), "ok");
  const now = await s.open();
  const all = [];
  let page = 1;
  for (let more = true; more; page++) {
    const { value } = await s.nested(now, "read_conversation", { id: String(old.id), page });
    all.push(...value.messages);
    more = value.more;
  }
  const mine = all.filter(message => message.who === "user");
  assert.ok(mine.length > 1 && mine.every(message => message.cut === true));
  assert.equal(mine.map(message => message.text).join(""), "z".repeat(240 * 1024));
  assert.equal(all.at(-1).cut, undefined);
  await s.harness.close(ctx);
});

test("a_scripts_refused_read_is_an_error_with_no_value", async () => {
  const s = await setup();
  const r = await s.nested(await s.open(), "read_conversation", { id: "999" });
  assert.equal(r.isError, true);
  await s.harness.close(ctx);
});

test("archived_conversations_are_found_last_read_and_said_to_be_archived", async () => {
  const s = await setup();
  const kept = await s.open();
  await s.say(kept, "garden one", "rhubarb");
  await new Promise(resolve => setTimeout(resolve, 2));
  const gone = await s.open();
  await s.say(gone, "garden two", "rhubarb");
  await s.harness.commit(tx => m.setMeta(tx, String(gone.id), { archived: true }), ctx);
  const now = await s.open();
  const found = await s.call(now, "search_conversations", { query: "rhubarb" });
  assert.match(found.text, new RegExp(`id ${gone.id} \\(\\d{4}-\\d\\d-\\d\\d, archived\\): garden two`));
  assert.match(found.text, new RegExp(`id ${kept.id} \\(\\d{4}-\\d\\d-\\d\\d\\): garden one`));
  assert.ok(found.text.indexOf("garden one") < found.text.indexOf("garden two"), found.text);
  const values = (await s.nested(now, "search_conversations", { query: "rhubarb" })).value.conversations;
  assert.deepEqual(values.map(c => [c.id, c.archived]), [[String(kept.id), false], [String(gone.id), true]]);
  const read = await s.call(now, "read_conversation", { id: String(gone.id) });
  assert.match(read.text, /^Conversation \d+ \(\d{4}-\d\d-\d\d, archived\): garden two/m);
  assert.equal((await s.nested(now, "read_conversation", { id: String(gone.id) })).value.archived, true);
  assert.equal((await s.nested(now, "read_conversation", { id: String(kept.id) })).value.archived, false);
  await s.harness.close(ctx);
});
