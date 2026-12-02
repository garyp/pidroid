// src/ui-feed.ts: shaping Durable entries and live state into the compact feed, with the caps applied before anything
// is serialized (ruling R1).
import test from "node:test";
import assert from "node:assert/strict";
import { build } from "esbuild";
import { pathToFileURL } from "node:url";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const dir = fs.mkdtempSync(path.join(os.tmpdir(), "ui-feed-"));
const out = path.join(dir, "ui-feed.mjs");
await build({
  entryPoints: ["src/ui-feed.ts"],
  outfile: out,
  format: "esm",
  bundle: true,
  platform: "neutral",
  mainFields: ["module", "main"],
});
const { shapeAgent, shapeEntries, shapeLive, isParked, MAX_UI_TEXT, MAX_TOOL_CALLS, MAX_SLOTS, MAX_UI_ID } = await import(pathToFileURL(out).href);

import { estimateMessageTokens, estimateContextTokens } from "@earendil-works/pi-ai/utils/estimate";

const KIB = 1024;

function user(id, content) {
  return { id, conversationId: "c", kind: "pi.user", model: [{ role: "user", content, timestamp: 1 }] };
}

function assistant(id, content, extra = {}) {
  return {
    id,
    conversationId: "c",
    kind: "pi.assistant",
    model: [{ role: "assistant", content, stopReason: "stop", api: "a", provider: "p", model: "m", usage: {}, timestamp: 1, ...extra }],
  };
}

function toolResult(id, content, extra = {}) {
  return {
    id,
    conversationId: "c",
    kind: "pi.tool-result",
    data: { diagnostics: [] },
    model: [{ role: "toolResult", toolCallId: "toolu_1", toolName: "write", content, isError: false, timestamp: 1, ...extra }],
  };
}

test("shapes_user_assistant_tool", () => {
  const entries = [
    user("e1", [{ type: "text", text: "write " }, { type: "text", text: "it" }]),
    assistant("e2", [
      { type: "thinking", thinking: "hmm" },
      { type: "text", text: "On it." },
      { type: "toolCall", id: "toolu_1", name: "write", arguments: { path: "/files/notes.md", content: "hi" } },
    ]),
    toolResult("e3", [{ type: "text", text: "Wrote 2 bytes" }, { type: "image", data: "AA==", mimeType: "image/png" }], {
      details: { n: 2 },
    }),
    { id: "e4", conversationId: "c", kind: "pi.system", model: [{ role: "system", content: "" }] },
    { id: "e5", conversationId: "c", kind: "app.note", data: { x: 1 } },
  ];
  assert.deepEqual(shapeEntries(entries), [
    { id: "e1", role: "user", text: "write it" },
    {
      id: "e2",
      role: "assistant",
      text: "On it.",
      toolCalls: [{ id: "toolu_1", name: "write", args: { path: "/files/notes.md", content: "hi" } }],
    },
    {
      id: "e3",
      role: "toolResult",
      callId: "toolu_1",
      name: "write",
      text: "Wrote 2 bytes[image]",
      details: { n: 2 },
      isError: false,
    },
  ]);
  assert.deepEqual(shapeEntries([user("u", "plain")]), [{ id: "u", role: "user", text: "plain" }]);
});

/** Stored image references (`image-budget`) never show: dropped from user input, `[image]` in tool results. */
test("image_references_hidden", () => {
  const userInput = {
    id: "u1",
    conversationId: "c",
    kind: "pidroid.user-input",
    data: { attachments: ["/inbox/attachments/2/s/p.jpg"] },
    model: [
      {
        role: "user",
        timestamp: 1,
        content: [
          { type: "text", text: "look\nAttached image: /inbox/attachments/2/s/p.jpg (3 bytes)" },
          { type: "text", text: "[PiDroid image: /inbox/attachments/2/s/p.jpg]" },
        ],
      },
    ],
  };
  const tool = toolResult("t1", [
    { type: "text", text: "Read image" },
    { type: "text", text: "[PiDroid image: tool:abc:0:toolu_1]" },
  ]);
  const [u, t] = shapeEntries([userInput, tool]);
  assert.equal(u.text, "look\nAttached image: /inbox/attachments/2/s/p.jpg (3 bytes)");
  assert.equal(t.text, "Read image[image]");
});

/** A surface's action and error turns (Task 16): the feed shows their entry data, never the framed message. */
test("ui_action_entry_shaped", () => {
  const turn = (id, kind, data) => ({
    id,
    conversationId: "c",
    kind,
    data,
    model: [{ role: "user", timestamp: 1, content: '<ui_action>{"a2ui":{"messages":[]}}</ui_action>' }],
  });
  assert.deepEqual(
    shapeEntries([
      turn("a1", "pidroid.ui-action", { surfaceKey: "form", name: "save", userMessage: "Saved it" }),
      turn("a2", "pidroid.ui-action", { surfaceKey: "form", name: "save" }),
      turn("a3", "pidroid.ui-action", { surfaceKey: "form", name: "save", userMessage: "" }),
      turn("e1", "pidroid.ui-error", { surfaceKey: "form", code: "VALIDATION_FAILED" }),
      turn("x1", "pidroid.ui-action", { surfaceKey: "form" }),
    ]),
    [
      { id: "a1", role: "user", text: "Saved it", origin: "action" },
      { id: "a2", role: "user", text: "Action: save", origin: "action" },
      { id: "a3", role: "user", text: "Action: save", origin: "action" },
      { id: "e1", role: "user", text: "Surface error: VALIDATION_FAILED", origin: "error" },
    ],
  );
});

test("aborted_and_error_assistant", () => {
  const [aborted, failed] = shapeEntries([
    assistant("a", [{ type: "text", text: "partial" }], { stopReason: "aborted" }),
    assistant("b", [], { stopReason: "error", errorMessage: "BudgetExceeded: today's cap" }),
  ]);
  assert.equal(aborted.error, "stopped");
  assert.equal(aborted.text, "partial");
  assert.equal(failed.error, "BudgetExceeded: today's cap");
  assert.deepEqual(failed.toolCalls, []);
});

test("shape_live_slots", () => {
  const live = {
    run: { taskId: 7, inputs: ["s1"], turns: 1 },
    generation: { attempt: 1, message: { role: "assistant", content: [{ type: "text", text: "Hel" }] }, retry: { at: 1234, error: "529" } },
    tools: [{ callId: "toolu_1", name: "write", status: "running", taskId: 42, output: "so far", details: { k: 1 } }],
    runFailure: { taskId: 3, inputs: [], reason: "model_error", detail: "overloaded" },
  };
  const shaped = shapeLive(live);
  assert.deepEqual(shaped, {
    busy: true,
    streaming: "Hel",
    retryAt: 1234,
    failure: "model_error: overloaded",
    slots: [{ callId: "toolu_1", taskId: "42", name: "write", status: "running", output: "so far", details: { k: 1 } }],
  });
  assert.equal(typeof shaped.slots[0].taskId, "string");
  assert.deepEqual(shapeLive(undefined), { busy: false, slots: [] });
  assert.deepEqual(shapeLive({ runFailure: { taskId: 1, inputs: [], reason: "aborted" } }), {
    busy: false,
    failure: "aborted",
    slots: [],
  });
});

test("stamp_lifted", () => {
  const stamp = { _pidroid: { ext: "fs-tools", ver: "1.0.0" } };
  const [entry] = shapeEntries([toolResult("e1", [{ type: "text", text: "ok" }], { details: { n: 2, ...stamp } })]);
  assert.equal(entry.ext, "fs-tools");
  assert.equal(entry.ver, "1.0.0");
  const live = shapeLive({ tools: [{ callId: "c", name: "write", status: "running", details: stamp }] });
  assert.equal(live.slots[0].ext, "fs-tools");
  assert.equal(live.slots[0].ver, "1.0.0");
  // Unstamped, or a stamp that is not two strings: no fields.
  for (const details of [{ n: 1 }, { _pidroid: { ext: 1, ver: "1.0.0" } }, undefined]) {
    const [e] = shapeEntries([toolResult("e2", "ok", { details })]);
    assert.ok(!("ext" in e) && !("ver" in e), JSON.stringify(details));
  }
});

test("stamp_survives_cut", () => {
  const details = { blob: "x".repeat(100 * KIB), _pidroid: { ext: "fs-tools", ver: "1.0.0" } };
  const [entry] = shapeEntries([toolResult("e1", "ok", { details })]);
  assert.equal(entry.details, undefined, "dropped by the cap");
  assert.ok(entry.truncatedBytes > 100 * KIB);
  assert.equal(entry.ext, "fs-tools");
  assert.equal(entry.ver, "1.0.0");
  const live = shapeLive({ tools: [{ callId: "c", name: "write", status: "running", details }] });
  assert.equal(live.slots[0].details, undefined);
  assert.deepEqual([live.slots[0].ext, live.slots[0].ver], ["fs-tools", "1.0.0"]);
});

test("caps_before_serializing", () => {
  const big = "é".repeat(KIB * KIB); // 2 MiB of UTF-8
  const [cut, dropped] = shapeEntries([
    toolResult("t1", [{ type: "text", text: big }]),
    toolResult("t2", [{ type: "text", text: "ok" }], { details: { blob: "x".repeat(100 * KIB) } }),
  ]);
  assert.equal(MAX_UI_TEXT, 256 * KIB);
  assert.equal(Buffer.byteLength(cut.text), 256 * KIB);
  assert.equal(cut.truncatedBytes, 2 * KIB * KIB - 256 * KIB);
  assert.equal(dropped.details, undefined);
  assert.equal(dropped.truncatedBytes, JSON.stringify({ blob: "x".repeat(100 * KIB) }).length);

  // A cut never splits a character: 4-byte characters around the boundary.
  const [emoji] = shapeEntries([user("u", "a" + "😀".repeat(100 * KIB))]);
  assert.equal(Buffer.byteLength(emoji.text), 256 * KIB - 3);
  assert.equal(emoji.truncatedBytes, 1 + 400 * KIB - (256 * KIB - 3));
  assert.ok(!emoji.text.endsWith("\uD83D"));

  const slots = shapeLive({ tools: [{ callId: "c", name: "read", status: "running", output: big, details: { b: "y".repeat(70 * KIB) } }] }).slots;
  assert.equal(Buffer.byteLength(slots[0].output), 256 * KIB);
  assert.equal(slots[0].details, undefined);
  assert.ok(slots[0].truncatedBytes > 2 * KIB * KIB - 256 * KIB);

  // Lone surrogates become U+FFFD, so Rust's JSON parser accepts the push.
  const [lone] = shapeEntries([user("l", "a\uD800b")]);
  assert.equal(lone.text, "a�b");
});

test("bounds_calls_slots_and_ids", () => {
  const calls = Array.from({ length: 200 }, (_, i) => ({ type: "toolCall", id: `c${i}`, name: "n".repeat(1000), arguments: {} }));
  const [a] = shapeEntries([assistant("a", calls)]);
  assert.equal(a.toolCalls.length, MAX_TOOL_CALLS);
  assert.equal(a.toolCalls[0].name.length, MAX_UI_ID);
  assert.equal(a.truncatedBytes, MAX_TOOL_CALLS * (1000 - MAX_UI_ID));
  const tools = Array.from({ length: 100 }, (_, i) => ({ callId: `c${i}`, name: "read", status: "running" }));
  assert.equal(shapeLive({ tools }).slots.length, MAX_SLOTS);
});

// F11 (plan 1d Task 10): a conversation is parked from its own `pi.live`, never from the Harness-wide wake.
test("is_parked_cases", () => {
  const run = { taskId: 7 };
  const slot = status => ({ callId: `c-${status}`, name: "write", status });
  // A gate-parked call (`sleeping`) with no generation: parked; `waiting` too.
  assert.equal(isParked({ run, tools: [slot("sleeping")] }), true);
  assert.equal(isParked({ run, tools: [slot("waiting"), slot("done")] }), true);
  // A running or pending slot can still go on.
  assert.equal(isParked({ run, tools: [slot("sleeping"), slot("running")] }), false);
  assert.equal(isParked({ run, tools: [slot("sleeping"), slot("pending")] }), false);
  // A live generation (streaming, or waiting to retry) is not a park.
  assert.equal(isParked({ run, generation: { taskId: 8 }, tools: [slot("sleeping")] }), false);
  // No run: idle, not parked.
  assert.equal(isParked({ tools: [slot("sleeping")] }), false);
  assert.equal(isParked(undefined), false);
  // A run with nothing parked (between rounds) is not parked.
  assert.equal(isParked({ run, tools: [] }), false);
  assert.equal(isParked({ run, tools: [slot("done")] }), false);
});

const describe = (provider, modelId) =>
  provider === "anthropic" && modelId === "claude-haiku-5-5" ? { name: "Claude Haiku 5.5", contextWindow: 1000000 } : undefined;
const docs = { "pi.agent": { model: { provider: "anthropic", modelId: "claude-haiku-5-5" } } };

test("agent_stats_from_docs_and_usage", () => {
  const entries = [user("e1", "hi"), assistant("e2", [{ type: "text", text: "yo" }], { usage: { totalTokens: 1234 } })];
  assert.deepEqual(shapeAgent({ docs, entries }, describe), {
    modelId: "claude-haiku-5-5",
    modelName: "Claude Haiku 5.5",
    thinkingLevel: "off",
    contextTokens: 1234,
    contextWindow: 1000000,
  });
});

const U = (total) => ({ input: total, output: 0, cacheRead: 0, cacheWrite: 0, totalTokens: total, cost: {} });
const BIG = "x".repeat(35000);
const tok = (m) => estimateMessageTokens(m);

test("agent_context_counts_messages_after_the_last_reply", () => {
  const entries = [user("e1", "hi"), assistant("e2", [{ type: "text", text: "yo" }], { usage: U(1234) })];
  const base = shapeAgent({ docs, entries }, describe).contextTokens;
  assert.equal(base, 1234);
  const big = toolResult("e3", [{ type: "text", text: BIG }]);
  const more = shapeAgent({ docs, entries: [...entries, big] }, describe).contextTokens;
  assert.equal(more, 1234 + tok(big.model[0]));
  assert.ok(more > base + 9000);
});

test("agent_context_skips_a_newest_reply_without_usage", () => {
  const a2 = assistant("e4", [{ type: "text", text: "partial ".repeat(200) }], { usage: U(0), stopReason: "aborted" });
  const entries = [user("e1", "hi"), assistant("e2", [{ type: "text", text: "yo" }], { usage: U(500) }), user("e3", "again"), a2];
  assert.equal(shapeAgent({ docs, entries }, describe).contextTokens, 500 + tok(entries[2].model[0]));
});

test("agent_context_after_compaction_counts_only_the_post_head_reply", () => {
  const summary = { id: "e5", conversationId: "c", kind: "pi.compaction", head: "e3", model: [{ role: "user", content: "summary", timestamp: 1 }] };
  const entries = [
    user("e1", "old"),
    assistant("e2", [{ type: "text", text: "old" }], { usage: U(9000) }),
    user("e3", "kept"),
    assistant("e4", [{ type: "text", text: "kept" }], { usage: U(8000) }),
    summary,
  ];
  // No reply after the head yet: estimates of the summary and the kept entries only.
  const kept = tok(summary.model[0]) + tok(entries[2].model[0]) + tok(entries[3].model[0]);
  assert.equal(shapeAgent({ docs, entries }, describe).contextTokens, kept);
  const after = [...entries, user("e6", "next"), assistant("e7", [{ type: "text", text: "ok" }], { usage: U(300) }), user("e8", "more")];
  assert.equal(shapeAgent({ docs, entries: after }, describe).contextTokens, 300 + tok(after[7].model[0]));
});

test("agent_context_matches_durable_estimate_context", () => {
  const entries = [
    user("e1", "q"),
    assistant("e2", [{ type: "toolCall", id: "t1", name: "read", arguments: { path: "a" } }], { usage: U(700), stopReason: "toolUse" }),
    toolResult("e3", [{ type: "text", text: "file contents ".repeat(50) }], { toolCallId: "t1" }),
    assistant("e4", [{ type: "text", text: "done" }], { usage: U(1500) }),
    user("e5", "and then?"),
  ];
  const messages = entries.flatMap(e => e.model);
  assert.equal(shapeAgent({ docs, entries }, describe).contextTokens, estimateContextTokens(messages).tokens);
  assert.equal(estimateContextTokens(messages).tokens, 1500 + tok(messages[4]));
});

test("agent_stats_absent_without_model", () => {
  assert.equal(shapeAgent({ docs: {}, entries: [] }, describe), undefined);
});
