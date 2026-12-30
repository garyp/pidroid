// src/ui-feed.ts: shaping Durable entries and live state into the compact feed, with the caps applied before anything
// is serialized (ruling R1).
import test from "node:test";
import assert from "node:assert/strict";
import { bundleNode } from "../build-plugin.mjs";
import { pathToFileURL } from "node:url";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const dir = fs.mkdtempSync(path.join(os.tmpdir(), "ui-feed-"));
const out = path.join(dir, "ui-feed.mjs");
await bundleNode({ entry: "src/ui-feed.ts", out });
const { shapeAgent, shapeEntries, shapeLive, isParked, MAX_UI_TEXT, MAX_TOOL_CALLS, MAX_SLOTS, MAX_UI_ID, MAX_NESTED_TASKS, MAX_SLOT_CALLS } = await import(
  pathToFileURL(out).href
);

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
    { id: "e1", role: "user", text: "write it", atMs: 1 },
    {
      id: "e2",
      role: "assistant",
      atMs: 1,
      text: "On it.",
      thinking: "hmm",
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
  assert.deepEqual(shapeEntries([user("u", "plain")]), [{ id: "u", role: "user", text: "plain", atMs: 1 }]);
});

// A result marked `_keepVisible` stays content even when its details are too large for the feed.
test("keep_visible_survives_dropped_details", () => {
  const [big] = shapeEntries([
    {
      id: "r",
      conversationId: "c",
      kind: "pi.tool-result",
      model: [
        {
          role: "toolResult",
          toolCallId: "t",
          toolName: "write",
          content: [],
          details: { _keepVisible: true, blob: "x".repeat(70 * 1024) },
          isError: false,
          timestamp: 1,
        },
      ],
    },
  ]);
  assert.deepEqual(big.details, { _keepVisible: true });
  assert.ok(big.truncatedBytes > 0);
});

// A running call marked `_keepVisible` keeps the mark when its details are too large for the feed.
test("keep_visible_survives_a_live_slot", () => {
  const out = shapeLive({
    tools: [{ callId: "t", name: "write", status: "running", details: { _keepVisible: true, blob: "x".repeat(70 * 1024) } }],
  });
  assert.deepEqual(out.slots[0].details, { _keepVisible: true });
  assert.ok(out.slots[0].truncatedBytes > 0);
});

// A codemode result's fallback, its call count and drawn surfaces, carries the mark too.
test("keep_visible_survives_a_codemode_fallback", () => {
  for (const renders of [undefined, [{ surfaceId: "s" }]]) {
    const [big] = shapeEntries([
      {
        id: "r",
        conversationId: "c",
        kind: "pi.tool-result",
        model: [
          {
            role: "toolResult",
            toolCallId: "t",
            toolName: "codemode",
            content: [],
            details: {
              _keepVisible: true,
              calls: [{ name: "write", status: "done", args: "x".repeat(70 * 1024) }],
              ...(renders && { renders }),
            },
            isError: false,
            timestamp: 1,
          },
        ],
      },
    ]);
    assert.equal(typeof big.details.callSummary, "string");
    assert.deepEqual(big.details.renders, renders);
    assert.equal(big.details._keepVisible, true);
  }
});

const exchange = (data, more = {}) => ({
  id: "x",
  conversationId: "c",
  kind: "pidroid.exchange",
  data: { asker: "Assistant", question: "Which colour?", atMs: 5, ...data },
  ...more,
});

test("a_question_and_its_answer_are_one_entry", () => {
  const answer = { fields: [{ label: "Shade", value: "dark" }, { value: "matt" }], button: "Send" };
  const own = { id: "x", role: "exchange", question: "Which colour?", atMs: 5 };
  assert.deepEqual(shapeEntries([exchange({ answer })]), [{ ...own, answer }]);
  // A dismissal has no answer, and whoever is more than the assistant is named.
  const asker = "Assistant (quiz extension)";
  assert.deepEqual(shapeEntries([exchange({ asker })]), [{ ...own, asker }]);
  // A tool's own append is not the user's answer.
  assert.deepEqual(shapeEntries([exchange({ answer }, { byTaskId: 4 })]), []);
});

test("a_long_question_and_answer_are_cut_and_counted", () => {
  const long = "x".repeat(MAX_UI_TEXT + 10);
  const [cut] = shapeEntries([
    exchange({ question: long, answer: { fields: [{ label: long, value: long }], button: long } }),
  ]);
  for (const text of [cut.question, cut.answer.fields[0].label, cut.answer.fields[0].value, cut.answer.button]) {
    assert.equal(text.length, MAX_UI_TEXT);
  }
  assert.equal(cut.truncatedBytes, 40);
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

/** An extension run's row: the run's task id and what ran; the model does not see it (no `model`). */
test("ext_run_entry_shapes_to_row", () => {
  const row = (id, data) => ({ id, conversationId: "c", kind: "pidroid.ext-run", data });
  assert.deepEqual(
    shapeEntries([
      row("r1", { taskId: "7", ext: "acme", command: "review", args: "the diff" }),
      row("r2", { taskId: "8", ext: "acme", action: "go" }),
      row("r3", { taskId: "9", ext: "acme" }),
      row("r4", { ext: "acme", command: "review", args: "" }),
      row("r5", null),
    ]),
    [
      { id: "r1", role: "run", taskId: "7", ext: "acme", command: "review", args: "the diff" },
      { id: "r2", role: "run", taskId: "8", ext: "acme", action: "go" },
    ],
  );
  const [long] = shapeEntries([row("r6", { taskId: "7", ext: "acme", command: "review", args: "x".repeat(MAX_UI_TEXT + 5) })]);
  assert.equal(long.args.length, MAX_UI_TEXT);
  assert.equal(long.truncatedBytes, 5);
});

/** How a run ended: the run's task id and the outcome; the model does not see it. */
test("ext_run_end_entry_shapes_to_run_end", () => {
  const end = (id, data) => ({ id, conversationId: "c", kind: "pidroid.ext-run-end", data });
  assert.deepEqual(
    shapeEntries([
      end("e1", { taskId: "7", outcome: "failed" }),
      end("e2", { taskId: "8", outcome: "stopped" }),
      end("e3", { taskId: "9", outcome: "completed" }),
      end("e4", { outcome: "failed" }),
      end("e5", null),
    ]),
    [
      { id: "e1", role: "runEnd", taskId: "7", outcome: "failed" },
      { id: "e2", role: "runEnd", taskId: "8", outcome: "stopped" },
    ],
  );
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
      { id: "a1", role: "user", text: "Saved it", origin: "action", atMs: 1 },
      { id: "a2", role: "user", text: "Action: save", origin: "action", atMs: 1 },
      { id: "a3", role: "user", text: "Action: save", origin: "action", atMs: 1 },
      { id: "e1", role: "user", text: "Surface error: VALIDATION_FAILED", origin: "error", atMs: 1 },
    ],
  );
});

/** A schedule's entries: the feed shows `Scheduled: <label>` and the message from the entry data. */
test("scheduled_input_is_shaped_from_its_data", () => {
  const input = {
    id: "s1",
    conversationId: "c",
    kind: "pidroid.scheduled-input",
    data: { scheduleId: "x", label: "Water plants", message: "Time to water", dueAt: 5 },
    model: [{ role: "user", timestamp: 1, content: "SECRET agent prompt: do the thing" }],
  };
  const bare = { ...input, id: "s2", data: { scheduleId: "x", label: "Backup", dueAt: 5 } };
  assert.deepEqual(shapeEntries([input, bare]), [
    { id: "s1", role: "user", text: "Scheduled: Water plants\n\nTime to water", origin: "scheduled", atMs: 1 },
    { id: "s2", role: "user", text: "Scheduled: Backup", origin: "scheduled", atMs: 1 },
  ]);
});

test("scheduled_notice_without_model_is_shaped", () => {
  const notice = {
    id: "n1",
    conversationId: "c",
    kind: "pidroid.scheduled-notice",
    data: { scheduleId: "x", label: "Stretch", message: "Stand up", dueAt: 5 },
  };
  const malformed = { ...notice, id: "n2", data: { scheduleId: "x" } };
  assert.deepEqual(shapeEntries([notice, malformed]), [
    { id: "n1", role: "user", text: "Scheduled: Stretch\n\nStand up", origin: "scheduled", reminder: true },
  ]);
});

test("a waiting line goes once a later entry of its schedule follows", () => {
  const entry = (id, kind, data) => ({ id, conversationId: "c", kind, data: { label: "Brief", dueAt: 5, ...data } });
  const waiting = (id, scheduleId) =>
    entry(id, "pidroid.scheduled-notice", { scheduleId, message: "Waiting for a connection to run this.", waiting: true });
  const ids = entries => shapeEntries(entries).map(e => e.id);
  assert.deepEqual(ids([waiting("1", "a"), waiting("2", "b")]), ["1", "2"]);
  assert.deepEqual(ids([waiting("1", "a"), waiting("2", "b"), entry("3", "pidroid.scheduled-input", { scheduleId: "a" })]), ["2", "3"]);
  assert.deepEqual(ids([waiting("1", "a"), entry("2", "pidroid.scheduled-notice", { scheduleId: "a" })]), ["2"]);
});

test("a late scheduled entry says so in its feed text", () => {
  const notice = {
    id: "n1",
    conversationId: "c",
    kind: "pidroid.scheduled-notice",
    data: { scheduleId: "x", label: "Stretch", message: "Stand up", dueAt: 5, lateMs: 600_000 },
  };
  const input = { ...notice, id: "i1", kind: "pidroid.scheduled-input", data: { scheduleId: "x", label: "Backup", dueAt: 5, lateMs: 1 } };
  assert.deepEqual(shapeEntries([notice, input]), [
    { id: "n1", role: "user", text: "Scheduled: Stretch (late)\n\nStand up", origin: "scheduled", reminder: true },
    { id: "i1", role: "user", text: "Scheduled: Backup (late)", origin: "scheduled" },
  ]);
});

test("an extension's message names the extension", () => {
  const data = { origin: "extension", ext: "review" };
  const model = [{ role: "user", content: "Look at it", timestamp: 1 }];
  const sent = { id: "u1", conversationId: "c", kind: "pi.user", data, model };
  const written = { ...sent, id: "u2", kind: "pidroid.user-input", data: { attachments: [], ...data } };
  const typed = { ...sent, id: "u3", data: undefined };
  assert.deepEqual(shapeEntries([sent, written, typed]), [
    { id: "u1", role: "user", text: "Look at it", origin: "extension", ext: "review", atMs: 1 },
    { id: "u2", role: "user", text: "Look at it", origin: "extension", ext: "review", atMs: 1 },
    { id: "u3", role: "user", text: "Look at it", atMs: 1 },
  ]);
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

/**
 * Thinking as pi-coding-agent 1.8.0 shows it (`assistant-message.js` L119–141): the trimmed, non-empty thinking blocks
 * joined with a blank line; a redacted block (pi-ai `anthropic-messages.js` L633–641, `redacted: true`) only sets
 * `thinkingRedacted`. The text is cut like any text field and made well-formed.
 */
test("assistant_thinking_shaped", () => {
  const [both, redactedOnly, none, empty] = shapeEntries([
    assistant("a", [
      { type: "thinking", thinking: "  Plan: greet.\n", thinkingSignature: "s1" },
      { type: "thinking", thinking: "[Reasoning redacted]", thinkingSignature: "opaque", redacted: true },
      { type: "text", text: "Hello " },
      { type: "thinking", thinking: "   " },
      { type: "thinking", thinking: "Then sign off." },
      { type: "text", text: "there." },
    ]),
    assistant("b", [{ type: "thinking", thinking: "[Reasoning redacted]", redacted: true }, { type: "text", text: "Hi." }]),
    assistant("c", [{ type: "text", text: "Hi." }]),
    assistant("d", [{ type: "thinking", thinking: " \n " }, { type: "text", text: "Hi." }]),
  ]);
  assert.equal(both.text, "Hello there.");
  assert.equal(both.thinking, "Plan: greet.\n\nThen sign off.");
  assert.equal(both.thinkingRedacted, true);
  assert.equal(both.truncatedBytes, undefined);
  assert.deepEqual(redactedOnly, { id: "b", role: "assistant", text: "Hi.", thinkingRedacted: true, toolCalls: [], atMs: 1 });
  assert.deepEqual(none, { id: "c", role: "assistant", text: "Hi.", toolCalls: [], atMs: 1 });
  assert.deepEqual(empty, { id: "d", role: "assistant", text: "Hi.", toolCalls: [], atMs: 1 });

  // Over MAX_UI_TEXT: cut at a character boundary and counted; lone surrogates become U+FFFD (P13).
  const big = "é".repeat(KIB * KIB); // 2 MiB of UTF-8
  const [cut] = shapeEntries([assistant("e", [{ type: "thinking", thinking: big }, { type: "text", text: "ok" }])]);
  assert.equal(Buffer.byteLength(cut.thinking), MAX_UI_TEXT);
  assert.equal(cut.truncatedBytes, 2 * KIB * KIB - MAX_UI_TEXT);
  assert.equal(cut.text, "ok");
  const [lone] = shapeEntries([assistant("f", [{ type: "thinking", thinking: "a\uD800b\uDC00c‮" }])]);
  assert.equal(lone.thinking, "a�b�c‮");
});

/** The streaming partial's thinking, joined as an entry's; a redacted block adds nothing while streaming. */
test("live_thinking_shaped", () => {
  const live = (content) => ({ run: { taskId: 1, inputs: [], turns: 1 }, generation: { attempt: 1, message: { role: "assistant", content } } });
  assert.deepEqual(shapeLive(live([{ type: "thinking", thinking: "Plan: " }])), {
    busy: true,
    streaming: "",
    thinking: "Plan:",
    slots: [],
  });
  assert.deepEqual(
    shapeLive(live([{ type: "thinking", thinking: "Plan: greet." }, { type: "thinking", thinking: "x", redacted: true }, { type: "text", text: "Hel" }])),
    { busy: true, streaming: "Hel", thinking: "Plan: greet.", slots: [] },
  );
  assert.deepEqual(shapeLive(live([{ type: "thinking", thinking: "" }])), { busy: true, streaming: "", slots: [] });
  const big = shapeLive(live([{ type: "thinking", thinking: "x".repeat(MAX_UI_TEXT + 10) + "\uD800" }]));
  assert.equal(big.thinking.length, MAX_UI_TEXT);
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
    slots: [{ callId: "toolu_1", taskId: "42", name: "write", status: "running", output: "so far", details: { k: 1 }, nestedTaskIds: [] }],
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

// App-test item 2: the feed lifts the stamp into `ext`/`ver` and drops it from `details` (PiDroid internals).
test("result_details_drop_stamp", () => {
  const stamp = { _pidroid: { ext: "web-fetch", ver: "1.0.0" } };
  const facts = { status: 200, contentType: "text/html", bytes: 10 };
  const [entry] = shapeEntries([toolResult("e1", "ok", { toolName: "web_fetch", details: { ...facts, ...stamp } })]);
  assert.deepEqual(entry.details, facts);
  assert.deepEqual([entry.ext, entry.ver], ["web-fetch", "1.0.0"]);
  // Details that are only the stamp leave nothing.
  const [bare] = shapeEntries([toolResult("e2", "ok", { toolName: "web_fetch", details: stamp })]);
  assert.ok(!("details" in bare));
  assert.deepEqual([bare.ext, bare.ver], ["web-fetch", "1.0.0"]);
  // Slots too.
  const [slot] = shapeLive({ tools: [{ callId: "c", name: "web_fetch", status: "running", details: { ...facts, ...stamp } }] }).slots;
  assert.deepEqual(slot.details, facts);
  assert.deepEqual([slot.ext, slot.ver], ["web-fetch", "1.0.0"]);
  const [bareSlot] = shapeLive({ tools: [{ callId: "c", name: "web_fetch", status: "running", details: stamp }] }).slots;
  assert.ok(!("details" in bareSlot));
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
  assert.equal(a.truncatedBytes, undefined);
  assert.equal(a.toolCalls[0].truncatedBytes, 1000 - MAX_UI_ID);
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

// Plan 2c Task 6 (preflight F6): a `running` tool slot counts as parked when it waits only on the user: it is
// blocked (a host call waits on a card, Rust's `waitingChanged` set), or it has at least one live nested descendant
// (pi-durable `LiveState.nestedTools`, related by `parentTaskId`) and every one of them waits.
const run = { taskId: 7 };
const top = (status, taskId = 10) => ({ callId: "toolu_1", name: "codemode", status, taskId });
const nested = (taskId, parentTaskId, status) => ({
  callId: `toolu_1/c${taskId}`,
  name: "web_fetch",
  status,
  taskId,
  parentTaskId,
  parentCallId: "toolu_1",
  arguments: {},
});

test("isParked_running_slot_with_sleeping_nested", () => {
  const blocked = new Set();
  // A script's nested call parked at its gate: the script awaits it.
  assert.equal(isParked({ run, tools: [top("running")], nestedTools: [nested(11, 10, "sleeping")] }, blocked), true);
  // Fan-out: every live nested call parked (`waiting` too); finished ones do not count.
  const fan = [nested(11, 10, "sleeping"), nested(12, 10, "waiting"), nested(13, 10, "done")];
  assert.equal(isParked({ run, tools: [top("running")], nestedTools: fan }, blocked), true);
  // A nested call that runs only while its own nested call parks waits too (descendants, by `parentTaskId`).
  const deep = [nested(11, 10, "running"), nested(12, 11, "sleeping")];
  assert.equal(isParked({ run, tools: [top("running")], nestedTools: deep }, blocked), true);
  // A parked nested call whose own nested calls wait too (a `waiting` park on a blocked fetch) waits.
  const parkedOnBlocked = [nested(11, 10, "waiting"), nested(12, 11, "running")];
  assert.equal(isParked({ run, tools: [top("running")], nestedTools: parkedOnBlocked }, new Set(["12"])), true);
  assert.equal(isParked({ run, tools: [top("waiting")], nestedTools: [nested(11, 10, "sleeping")] }, blocked), true);
  // A nested call blocked on a card (a redirect hop asked inside its fetch) waits too.
  assert.equal(isParked({ run, tools: [top("running")], nestedTools: [nested(11, 10, "running")] }, new Set(["11"])), true);
});

test("isParked_running_slot_blocked_on_card", () => {
  // A fetch whose redirect hop waits on a card: the slot runs, its task is in Rust's set (string ids).
  assert.equal(isParked({ run, tools: [top("running")] }, new Set(["10"])), true);
  // Another task's card does not park this slot.
  assert.equal(isParked({ run, tools: [top("running")] }, new Set(["99"])), false);
  // With another slot pending, the round can still go on.
  assert.equal(isParked({ run, tools: [top("running"), { callId: "toolu_2", name: "read", status: "pending" }] }, new Set(["10"])), false);
  // Still not a park while a generation is live.
  assert.equal(isParked({ run, generation: { attempt: 1 }, tools: [top("running")] }, new Set(["10"])), false);
});

test("isParked_false_while_a_nested_call_runs", () => {
  const blocked = new Set();
  // One nested call parked, another running: the script's work goes on.
  const mixed = [nested(11, 10, "sleeping"), nested(12, 10, "running")];
  assert.equal(isParked({ run, tools: [top("running")], nestedTools: mixed }, blocked), false);
  // A nested call not started yet.
  assert.equal(isParked({ run, tools: [top("running")], nestedTools: [nested(11, 10, "pending")] }, blocked), false);
  // A running nested call whose own child runs.
  const deep = [nested(11, 10, "running"), nested(12, 11, "running")];
  assert.equal(isParked({ run, tools: [top("running")], nestedTools: deep }, blocked), false);
  // A slot blocked on a card while one of its nested calls runs does not wait only on the user.
  assert.equal(isParked({ run, tools: [top("running")], nestedTools: [nested(11, 10, "running")] }, new Set(["10"])), false);
  // Review I1: a parked nested call (`waiting` on children it started with `wait: false`, pi-durable README
  // "Parallel children") whose own nested call still runs does not wait only on the user.
  const parkedOnRunning = [nested(11, 10, "waiting"), nested(12, 11, "running")];
  assert.equal(isParked({ run, tools: [top("running")], nestedTools: parkedOnRunning }, blocked), false);
  // The same for a top-level `waiting` slot with a running nested call.
  assert.equal(isParked({ run, tools: [top("waiting")], nestedTools: [nested(11, 10, "running")] }, blocked), false);
  // Another slot's parked nested call does not park this one.
  const two = [top("running", 10), { ...top("running", 20), callId: "toolu_2" }];
  assert.equal(isParked({ run, tools: two, nestedTools: [nested(11, 10, "sleeping")] }, blocked), false);
});

test("isParked_false_for_running_slot_without_nested", () => {
  // No nested call and no card: a running fetch or a spinning script is working (F6: never vacuously parked).
  assert.equal(isParked({ run, tools: [top("running")] }, new Set()), false);
  assert.equal(isParked({ run, tools: [top("running")], nestedTools: [] }, new Set()), false);
  // Only finished nested calls.
  assert.equal(isParked({ run, tools: [top("running")], nestedTools: [nested(11, 10, "done")] }, new Set()), false);
  // The set omitted: no slot is blocked.
  assert.equal(isParked({ run, tools: [top("running")] }), false);
});

// Plan 2c Task 8: each slot lists its unfinished nested descendants' task ids (the overlay attaches their cards to the
// slot's row), in task order.
test("nested_task_ids_list_unfinished_descendants", () => {
  const nestedTools = [
    nested(11, 10, "running"),
    nested(12, 10, "done"),
    nested(13, 11, "sleeping"),
    nested(14, 20, "running"),
    nested(15, 13, "waiting"),
  ];
  const two = [top("running", 10), { ...top("running", 20), callId: "toolu_2" }, { callId: "toolu_3", name: "read", status: "pending" }];
  const slots = shapeLive({ run, tools: two, nestedTools }).slots;
  assert.deepEqual(slots[0].nestedTaskIds, ["11", "13", "15"]);
  assert.deepEqual(slots[1].nestedTaskIds, ["14"]);
  assert.deepEqual(slots[2].nestedTaskIds, [], "a slot with no task has none");
  // Bounded like the slots.
  const many = Array.from({ length: 200 }, (_, i) => nested(100 + i, 10, "running"));
  assert.equal(shapeLive({ run, tools: [top("running")], nestedTools: many }).slots[0].nestedTaskIds.length, MAX_NESTED_TASKS);
});

// Plan 2c Task 8: upstream's codemode writes its `details.calls` only with its result (pi-durable 1.8.0
// `codemode.d.ts` `CodemodeToolDetails`), so a running codemode slot gets them from its nested calls, shaped as
// upstream's rows (`args` compact JSON cut to 200 characters, `codemode.js` L49–50, L53–56), and a `callSummary`.
test("codemode_slot_details_synthesized_from_nested", () => {
  const long = "x".repeat(300);
  const nestedTools = [
    { ...nested(11, 10, "done"), name: "read", arguments: { path: "/files/a" }, summary: { isError: false } },
    { ...nested(12, 10, "done"), name: "write", arguments: { path: "/files/b" }, summary: { isError: true, error: "no \uD83D" } },
    { ...nested(13, 10, "sleeping"), arguments: { url: long } },
    // A descendant of a nested call is not one of the script's calls.
    nested(14, 13, "running"),
  ];
  const [slot] = shapeLive({ run, tools: [top("running")], nestedTools }).slots;
  const args = JSON.stringify({ url: long });
  assert.deepEqual(slot.details, {
    calls: [
      { name: "read", args: '{"path":"/files/a"}', status: "ok", taskId: "11" },
      { name: "write", args: '{"path":"/files/b"}', status: "error", taskId: "12", error: "no \uFFFD" },
      { name: "web_fetch", args: slot.details.calls[2].args, argsCut: true, status: "sleeping", taskId: "13" },
    ],
    callSummary: "3 tool calls, 1 failed",
  });
  // Long values are cut inside the object, which stays JSON.
  assert.ok(slot.details.calls[2].args.length <= 200);
  assert.match(JSON.parse(slot.details.calls[2].args).url, /^x+\.\.\.x+$/);
  assert.notEqual(args, slot.details.calls[2].args);
  const [one] = shapeLive({ run, tools: [top("running")], nestedTools: [nested(11, 10, "running")] }).slots;
  assert.equal(one.details.callSummary, "1 tool call");
  const [none] = shapeLive({ run, tools: [top("running")] }).slots;
  assert.deepEqual(none.details, { calls: [], callSummary: "0 tool calls" });
  // Details the slot reported itself are kept (without the stamp); other tools get nothing synthesized.
  const own = { calls: [], _pidroid: { ext: "codemode", ver: "1.0.0" } };
  assert.deepEqual(shapeLive({ run, tools: [{ ...top("running"), details: own }], nestedTools }).slots[0].details, { calls: [] });
  const fetch = shapeLive({ run, tools: [{ ...top("running"), name: "web_fetch" }], nestedTools }).slots[0];
  assert.equal(fetch.details, undefined);
});

test("codemode_slot_carries_what_a_running_call_reports", () => {
  const details = { progress: "Receiving objects 45%", loaded: 45, _pidroid: { ext: "git" }, long: "x".repeat(200), list: [1], lone: "\uD83D" };
  const nestedTools = [{ ...nested(11, 10, "running"), details }, { ...nested(12, 10, "done"), details }, { ...nested(13, 10, "running"), details: [1] }];
  const { calls } = shapeLive({ run, tools: [top("running")], nestedTools }).slots[0].details;
  assert.deepEqual(calls.map(c => c.details), [{ progress: "Receiving objects 45%", loaded: 45, lone: "\uFFFD" }, undefined, undefined]);
});

// Task 8 review Minor 1: a cut at 197 units that would end on the high half of an emoji backs off one unit, so the
// details hold no lone surrogate (which `Cut.json` would drop with the whole details).
test("codemode_args_cut_keeps_surrogate_pairs", () => {
  // At each offset, a cut through the run of emoji could split a pair.
  for (const pad of [0, 1, 2, 3]) {
    const url = "x".repeat(pad) + "😀".repeat(150);
    const [slot] = shapeLive({ run, tools: [top("running")], nestedTools: [{ ...nested(11, 10, "running"), arguments: { url } }] }).slots;
    assert.ok(slot.details, "details kept");
    const cut = JSON.parse(slot.details.calls[0].args).url;
    assert.ok(cut.isWellFormed(), cut);
  }
  // A lone surrogate in a short argument does not cost the slot its details.
  const [odd] = shapeLive({ run, tools: [top("running")], nestedTools: [{ ...nested(11, 10, "running"), arguments: { q: "a\uD83D" } }] }).slots;
  assert.equal(JSON.parse(odd.details.calls[0].args).q, "a\uFFFD");
  // A done result whose upstream rows were cut mid-pair keeps its details: lone surrogates become U+FFFD.
  const stamp = { _pidroid: { ext: "codemode", ver: "1.0.0" } };
  const calls = [{ id: 1, name: "web_fetch", args: `${'{"url":"' + "x".repeat(188)}\uD83D...`, status: "ok", error: "bad \uDE00" }];
  const [done] = shapeEntries([toolResult("e1", "ok", { toolName: "codemode", details: { calls, ...stamp } })]);
  assert.ok(done.details, "details kept");
  assert.equal(done.details.calls[0].args, `${'{"url":"' + "x".repeat(188)}�...`);
  assert.equal(done.details.calls[0].error, "bad �");
  assert.equal(done.details.callSummary, "1 tool call");
});

// Task 8 review Minor 3: a codemode result whose details are over the cap keeps its call count.
test("codemode_result_over_cap_keeps_summary", () => {
  const stamp = { _pidroid: { ext: "codemode", ver: "1.0.0" } };
  const calls = Array.from({ length: 400 }, (_, i) => ({ id: i, name: "read", args: "a".repeat(200), status: "ok" }));
  const [done] = shapeEntries([toolResult("e1", "ok", { toolName: "codemode", details: { calls, ...stamp } })]);
  assert.equal(done.details.callSummary, "400 tool calls");
  assert.ok(Buffer.byteLength(JSON.stringify(done.details)) <= 64 * KIB);
  assert.equal(done.details.calls.length + done.details._omittedCalls, 400);
  // The newest are kept, each with its place among all the calls.
  assert.equal(done.details.calls.at(-1).id, 399);
  assert.deepEqual(done.details.calls.map(c => c.at), done.details.calls.map(c => c.id));
  assert.ok(done.truncatedBytes > 0);
  assert.deepEqual([done.ext, done.ver], ["codemode", "1.0.0"]);
});

test("codemode_result_over_cap_keeps_failed_and_cancelled_calls", () => {
  const stamp = { _pidroid: { ext: "codemode", ver: "1.0.0" } };
  const odd = { 3: "error", 5: "cancelled" };
  const calls = Array.from({ length: 1000 }, (_, i) => ({ id: i, name: "read", args: "a".repeat(200), status: odd[i] ?? "ok" }));
  const [done] = shapeEntries([toolResult("e1", "ok", { toolName: "codemode", details: { calls, ...stamp } })]);
  const ids = done.details.calls.map(c => c.id);
  assert.deepEqual(ids.slice(0, 2), [3, 5]);
  assert.equal(ids.at(-1), 999);
  assert.deepEqual(ids, [...ids].sort((a, b) => a - b), "in call order");
  assert.equal(done.details.callSummary, "1000 tool calls, 1 failed");
});

// A running script lists at most `MAX_SLOT_CALLS`: its unfinished and failed calls first, then the newest.
test("codemode_slot_keeps_unfinished_and_failed_calls_past_the_cap", () => {
  const nestedTools = Array.from({ length: 200 }, (_, i) => ({
    ...nested(100 + i, 10, i === 150 ? "sleeping" : i === 2 ? "running" : "done"),
    ...(i === 7 ? { summary: { isError: true, error: "no" } } : {}),
  }));
  const [slot] = shapeLive({ run, tools: [top("running")], nestedTools }).slots;
  const places = slot.details.calls.map(c => c.at);
  assert.equal(places.length, MAX_SLOT_CALLS);
  assert.deepEqual(places.slice(0, 3), [2, 7, 138]);
  assert.ok(places.includes(150));
  assert.equal(places.at(-1), 199);
  assert.equal(slot.details._omittedCalls, 200 - MAX_SLOT_CALLS);
  assert.equal(slot.details.callSummary, "200 tool calls, 1 failed");
});

// A call parked on an approval is kept ahead of running ones: its card needs its row.
test("codemode_slot_keeps_parked_calls_ahead_of_running_ones", () => {
  for (const status of ["sleeping", "waiting"]) {
    const nestedTools = Array.from({ length: 100 }, (_, i) => nested(100 + i, 10, i === 0 ? status : "running"));
    const [slot] = shapeLive({ run, tools: [top("running")], nestedTools }).slots;
    assert.equal(slot.details.calls[0].at, 0, status);
    assert.equal(slot.details.calls.length, MAX_SLOT_CALLS);
  }
});

// Each live push fits the rows again, so only those that can be kept are serialized.
test("codemode_slot_measures_only_the_rows_it_can_keep", t => {
  const nestedTools = Array.from({ length: 500 }, (_, i) => nested(100 + i, 10, "done"));
  const stringify = JSON.stringify;
  let measured = 0;
  t.mock.method(JSON, "stringify", (v, ...rest) => {
    if (v?.taskId !== undefined) measured++;
    return stringify(v, ...rest);
  });
  const [slot] = shapeLive({ run, tools: [top("running")], nestedTools }).slots;
  assert.equal(slot.details._omittedCalls, 500 - MAX_SLOT_CALLS);
  assert.ok(measured <= MAX_SLOT_CALLS, `${measured}`);
});

// Long non-ASCII error previews: the rows are cut to what fits, so the running slot keeps its details.
test("codemode_slot_over_cap_in_bytes_keeps_rows", () => {
  const error = "\u4e16".repeat(500);
  const nestedTools = Array.from({ length: MAX_SLOT_CALLS }, (_, i) => ({
    ...nested(100 + i, 10, i === 63 ? "running" : "done"),
    ...(i === 63 ? {} : { summary: { isError: true, error } }),
  }));
  const [slot] = shapeLive({ run, tools: [top("running")], nestedTools }).slots;
  assert.ok(slot.details, "details kept");
  assert.ok(Buffer.byteLength(JSON.stringify(slot.details)) <= 64 * KIB);
  assert.equal(slot.details.calls.at(-1).status, "running");
  assert.equal(slot.details.calls.length + slot.details._omittedCalls, MAX_SLOT_CALLS);
});

test("codemode_live_write_with_long_content_keeps_json", () => {
  const args = { path: "/files/notes/today.md", content: "line\n\"quoted\"\n".repeat(5000) };
  const write = { ...nested(11, 10, "running"), name: "write", arguments: args };
  const [slot] = shapeLive({ run, tools: [top("running")], nestedTools: [write] }).slots;
  const [row] = slot.details.calls;
  assert.ok(row.args.length <= 200, `${row.args.length}`);
  assert.equal(JSON.parse(row.args).path, args.path);
  assert.ok(JSON.parse(row.args).content.startsWith("line\n"));
  assert.equal(row.argsCut, true);
  // Arguments that no shorter values can fit are cut as text, as upstream cuts them.
  const many = Object.fromEntries(Array.from({ length: 60 }, (_, i) => [`key${i}`, i]));
  const [big] = shapeLive({ run, tools: [top("running")], nestedTools: [{ ...write, arguments: many }] }).slots;
  assert.equal(big.details.calls[0].args, `${JSON.stringify(many).slice(0, 197)}...`);
  // Short arguments are as they are.
  const [small] = shapeLive({ run, tools: [top("running")], nestedTools: [{ ...write, arguments: { path: "a" } }] }).slots;
  assert.deepEqual([small.details.calls[0].args, small.details.calls[0].argsCut], ['{"path":"a"}', undefined]);
});

test("codemode_result_gets_call_summary", () => {
  const calls = [
    { id: 1, name: "read", args: "{}", status: "ok" },
    { id: 2, name: "write", args: "{}", status: "error" },
  ];
  const stamp = { _pidroid: { ext: "codemode", ver: "1.0.0" } };
  const result = (details, toolName = "codemode") => toolResult("e1", "ok", { toolName, details });
  const [done] = shapeEntries([result({ calls, ...stamp })]);
  assert.deepEqual(done.details, { calls, callSummary: "2 tool calls, 1 failed" });
  assert.equal(shapeEntries([result({ calls: [calls[0]], ...stamp })])[0].details.callSummary, "1 tool call");
  // Another tool's result, or details without a calls list, are left as they are, less the stamp.
  assert.deepEqual(shapeEntries([result({ calls, ...stamp }, "write")])[0].details, { calls });
  assert.equal(shapeEntries([result(stamp)])[0].details, undefined);
});

const describe = (provider, modelId) =>
  provider === "anthropic" && modelId === "claude-haiku-5-5" ? { name: "Claude Haiku 5.5", contextWindow: 1000000, images: true } : undefined;
const docs = { "pi.agent": { model: { provider: "anthropic", modelId: "claude-haiku-5-5" } } };

test("agent_stats_from_docs_and_usage", () => {
  const entries = [user("e1", "hi"), assistant("e2", [{ type: "text", text: "yo" }], { usage: { totalTokens: 1234 } })];
  assert.deepEqual(shapeAgent({ docs, entries }, describe), {
    provider: "anthropic",
    modelId: "claude-haiku-5-5",
    modelName: "Claude Haiku 5.5",
    thinkingLevel: "off",
    contextTokens: 1234,
    contextWindow: 1000000,
    images: true,
  });
});

test("agent_says_whether_the_model_takes_images", () => {
  const textOnly = () => ({ name: "M", contextWindow: 1, images: false });
  assert.equal(shapeAgent({ docs, entries: [] }, textOnly).images, false);
  // A model the catalog does not know: unknown, not "no".
  assert.equal("images" in shapeAgent({ docs, entries: [] }, () => undefined), false);
});

test("agent_reports_the_stored_folder", () => {
  const withCwd = { "pi.agent": { ...docs["pi.agent"], cwd: "/files/repos/x" } };
  assert.equal(shapeAgent({ docs: withCwd, entries: [] }, describe).folder, "/files/repos/x");
  assert.equal("folder" in shapeAgent({ docs, entries: [] }, describe), false);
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

/** Plan 2f Task 2: a turn from a prompt template shows the expansion as its text and the template's name. */
test("user_entry_carries_template", () => {
  const input = (id, data, text) => ({
    id,
    conversationId: "c",
    kind: "pidroid.user-input",
    data,
    model: [{ role: "user", timestamp: 1, content: [{ type: "text", text }] }],
  });
  const block = '<skill name="notes" location="/files/skills/notes/SKILL.md">\nReferences are relative to /files/skills/notes.\n\nBODY\n</skill>';
  const [t, both, odd] = shapeEntries([
    input("1", { attachments: [], template: { name: "t" } }, "Do x then y"),
    input("2", { attachments: [], skill: { name: "notes" }, template: { name: "t" } }, `${block}\n\nDo x then y`),
    input("3", { attachments: [], template: { name: "n".repeat(MAX_UI_ID + 10) } }, "z"),
  ]);
  assert.deepEqual(t, { id: "1", role: "user", text: "Do x then y", template: "t", atMs: 1 });
  assert.deepEqual(both, { id: "2", role: "user", text: "Do x then y", skill: "notes", template: "t", atMs: 1 });
  assert.equal(odd.template.length, MAX_UI_ID);
  // A template name that is not a string is not shown.
  const [bad] = shapeEntries([input("4", { attachments: [], template: { name: 7 } }, "z")]);
  assert.deepEqual(bad, { id: "4", role: "user", text: "z", atMs: 1 });
});

// A script's `tools.render_ui` surfaces ride in its result's `details.renders`: when the call rows push the details over
// the cap, the row keeps its summary and the renders (what the chat shows), not the summary alone.
test("codemode_renders_survive_the_details_cap", () => {
  const calls = Array.from({ length: 2000 }, (_, i) => ({ id: i, name: "web_fetch", args: "x".repeat(150), status: "ok" }));
  const renders = [{ messages: [{ version: "1.0", deleteSurface: { surfaceId: "s" } }], surfaceIds: ["s"], updatedIds: [] }];
  const entry = {
    id: 7,
    conversationId: "c",
    kind: "pi.tool-result",
    model: [{ role: "toolResult", toolCallId: "t", toolName: "codemode", content: [{ type: "text", text: "ok" }], isError: false, details: { calls, renders }, timestamp: 1 }],
  };
  const [shaped] = shapeEntries([entry]);
  assert.equal(shaped.details.callSummary, "2000 tool calls");
  assert.deepEqual(shaped.details.renders, renders);
  assert.equal(shaped.details.calls.length + shaped.details._omittedCalls, 2000);
});

// Surfaces too large for the feed are left out on their own: the call rows, with the failed ones, still list.
test("codemode_renders_over_the_cap_keep_the_call_rows", () => {
  const calls = [{ id: 0, name: "web_fetch", args: "{}", status: "error", error: "no" }];
  const renders = [{ surfaceId: "s", blob: "x".repeat(70 * KIB) }];
  const [shaped] = shapeEntries([toolResult("e1", "ok", { toolName: "codemode", details: { calls, renders } })]);
  assert.deepEqual(shaped.details.calls, calls);
  assert.equal(shaped.details.renders, undefined);
  assert.equal(shaped.details.callSummary, "1 tool call, 1 failed");
  assert.ok(shaped.truncatedBytes >= 70 * KIB);
});

// A call that declared a `subject` (pi-durable `ToolRegistration.subject`) lists it as a line beside its arguments.
test("codemode_rows_carry_the_subject", () => {
  const stamp = { _pidroid: { ext: "codemode", ver: "1.0.0" } };
  const calls = [
    { id: 1, name: "git", args: '{"op":"commit","dir":"/files/r","args":{}}', status: "ok", subject: { op: "commit", dir: "/files/r" } },
    { id: 2, name: "x", args: "{}", status: "ok", subject: { n: 2, long: "y".repeat(300) } },
    { id: 3, name: "read", args: '{"path":"/a"}', status: "error", subject: {} },
    { id: 4, name: "x", args: "{}", status: "ok", subject: { query: "a\n\n# b  `c`" } },
    // The cut in the middle would split an emoji.
    { id: 5, name: "x", args: "{}", status: "ok", subject: { q: "z".repeat(97) + "😀".repeat(100) } },
  ];
  const [done] = shapeEntries([toolResult("e1", "ok", { toolName: "codemode", details: { calls, ...stamp } })]);
  const [git, long, empty, lines, emoji] = done.details.calls;
  assert.deepEqual(git, { id: 1, name: "git", args: calls[0].args, status: "ok", subject: "commit /files/r" });
  // A long one is cut in the middle, keeping the end of a path.
  assert.equal(long.subject, `2 ${"y".repeat(96)}...${"y".repeat(99)}`);
  assert.equal(long.subject.length, 200);
  assert.deepEqual(empty, { id: 3, name: "read", args: '{"path":"/a"}', status: "error" });
  assert.equal(lines.subject, "a # b `c`");
  assert.ok(emoji.subject.isWellFormed(), emoji.subject);
});


test("atMs_is_when_the_prompt_was_sent_and_when_the_reply_ended", () => {
  const [sent, reply, untimed] = shapeEntries([
    { ...user("u", "hi"), model: [{ role: "user", content: "hi", timestamp: 1000 }] },
    assistant("a", [{ type: "text", text: "yo" }], { timestamp: 2000, durationMs: 500.4 }),
    { ...user("o", "old"), model: [{ role: "user", content: "old" }] },
  ]);
  assert.equal(sent.atMs, 1000);
  assert.equal(reply.atMs, 2500);
  assert.equal("atMs" in untimed, false);
});
