// src/export-md.ts: a conversation's raw Durable entries as one Markdown file (plan 2f Task 4; spec "Markdown export").
import test from "node:test";
import assert from "node:assert/strict";
import { bundleNode } from "../build-plugin.mjs";
import { pathToFileURL } from "node:url";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const dir = fs.mkdtempSync(path.join(os.tmpdir(), "export-md-"));
const out = path.join(dir, "export-md.mjs");
await bundleNode({ entry: "src/export-md.ts", out });
const { exportPages, toolSummary, fenced, codeSpan, EXPORT_PAGE, MAX_EXPORT_BYTES } = await import(pathToFileURL(out).href);

const FIXTURES = "test/fixtures/export-md";
const META = { title: "Trip plan", modelId: "claude-test", exportedAt: "2026-12-05 09:30" };
const LIMIT_ERROR = "LimitExceeded: the conversation is over 8 MiB as Markdown";

/** A fake `Conversation.entries` over `entries`, ascending, recording each call; `endless` keeps offering pages. */
function pager(entries, { endless = false } = {}) {
  const calls = [];
  const page = async (limit, cursor) => {
    calls.push({ limit, cursor });
    const from = cursor?.at ?? 0;
    const items = entries.slice(from, from + limit);
    const more = endless || from + limit < entries.length;
    return more ? { items, next: { at: from + limit } } : { items };
  };
  return { page, calls };
}

function user(id, text) {
  return { id, conversationId: 7, kind: "pi.user", model: [{ role: "user", content: [{ type: "text", text }], timestamp: 1 }] };
}

function assistant(id, content) {
  return {
    id,
    conversationId: 7,
    kind: "pi.assistant",
    model: [{ role: "assistant", content, stopReason: "toolUse", api: "a", provider: "p", model: "m", usage: {}, timestamp: 1 }],
  };
}

function result(id, callId, text) {
  return {
    id,
    conversationId: 7,
    kind: "pi.tool-result",
    data: { diagnostics: [] },
    model: [{ role: "toolResult", toolCallId: callId, toolName: "bash", content: [{ type: "text", text }], isError: false, timestamp: 1 }],
  };
}

test("golden_every_entry_kind", async () => {
  const entries = JSON.parse(fs.readFileSync(`${FIXTURES}/every-kind.json`, "utf8"));
  const expected = fs.readFileSync(`${FIXTURES}/every-kind.md`, "utf8");
  const md = await exportPages(META, pager(entries).page);
  assert.equal(md, expected);
});

test("tool_output_cut_at_16_kib", async () => {
  const long = "0123456789abcdef".repeat(1250);
  const md = await exportPages(META, pager([assistant(1, [{ type: "toolCall", id: "t1", name: "bash", arguments: {} }]), result(2, "t1", long)]).page);
  const body = md.split("~~~\n")[1];
  assert.equal(body, `${long.slice(0, 16384)}\n[… 3616 bytes not exported]\n`);
  // A cut never splits a character: 16383 ASCII bytes and then a 2-byte character keep only the ASCII.
  const wide = `${"a".repeat(16383)}é${"b".repeat(10)}`;
  const md2 = await exportPages(META, pager([result(1, "t1", wide)]).page);
  assert.ok(md2.includes(`~~~\n${"a".repeat(16383)}\n[… 12 bytes not exported]\n~~~`));
});

test("fence_longer_than_content_tildes", async () => {
  assert.equal(fenced("a\n~~~~\nb"), "~~~~~\na\n~~~~\nb\n~~~~~");
  assert.equal(fenced("plain"), "~~~\nplain\n~~~");
  assert.equal(fenced(""), "~~~\n~~~");
  assert.equal(codeSpan("a`b"), "``a`b``");
  assert.equal(codeSpan("`x"), "`` `x ``");
  assert.equal(codeSpan("plain"), "`plain`");
  const md = await exportPages(
    META,
    pager([
      assistant(1, [{ type: "toolCall", id: "t1", name: "bash", arguments: { command: "echo `date`" } }]),
      result(2, "t1", "before\n~~~~\nafter"),
    ]).page,
  );
  assert.ok(md.includes("**Tool `bash`** `` command: echo `date` ``\n"), md);
  assert.ok(md.includes("\n~~~~~\nbefore\n~~~~\nafter\n~~~~~\n"), md);
});

test("open_fence_closed_and_lines_escaped", async () => {
  const stopped = assistant(1, [{ type: "text", text: "Here:\n```js\nlet x = 1;" }]);
  stopped.model[0].stopReason = "aborted";
  const failed = assistant(2, [{ type: "text", text: "" }]);
  Object.assign(failed.model[0], { stopReason: "error", errorMessage: "bad *input* <b>\nline [x] _y" });
  const md = await exportPages({ ...META, title: "Bugs #" }, pager([stopped, failed]).page);
  assert.ok(md.startsWith("# Bugs \\#\n"), md);
  // A reply cut off inside a code block is closed, so it cannot swallow the rest of the file.
  assert.ok(md.includes("Here:\n```js\nlet x = 1;\n```\n\n*Stopped*\n"), md);
  assert.ok(md.endsWith("\n*Error: bad \\*input\\* \\<b> line \\[x\\] \\_y*\n"), md);
  // A fence opened inside a list item is closed at its own indent, so the item (and the file) goes on normally.
  const listed = assistant(3, [{ type: "text", text: "1. Step:\n   ```sh\n   echo hi" }]);
  listed.model[0].stopReason = "aborted";
  const md2 = await exportPages(META, pager([listed, user(4, "next")]).page);
  assert.ok(md2.includes("1. Step:\n   ```sh\n   echo hi\n   ```\n\n*Stopped*\n\n## You\nnext\n"), md2);
  // A fence on a list marker line belongs to the item: a closed one gets no extra closer and its lines are not escaped;
  // an unclosed one is closed at the item's content offset.
  for (const [text, safe] of [
    ["- ```\n  <pre>\n  ```\n\nAfter", "- ```\n  <pre>\n  ```\n\nAfter"],
    ["1. ```bash\n   echo hi\n   ```\n2. next", "1. ```bash\n   echo hi\n   ```\n2. next"],
    ["- ```\n  <pre>", "- ```\n  <pre>\n  ```"],
    ["1. ```bash\n   echo hi", "1. ```bash\n   echo hi\n   ```"],
    // A less-indented line ends the item and its fence; what follows is ordinary text again.
    ["- ```\n  x\n<pre>", "- ```\n  x\n\\<pre>"],
    // A fence in a blockquote is not tracked: no closer is guessed for it.
    ["> ```\n> x", "> ```\n> x"],
  ]) {
    const turn = assistant(6, [{ type: "text", text }]);
    turn.model[0].stopReason = "aborted";
    const out = await exportPages(META, pager([turn, user(7, "next")]).page);
    assert.ok(out.includes(`## PiDroid\n${safe}\n\n*Stopped*\n\n## You\nnext\n`), out);
  }
  // An empty error message still reads as an error.
  const blank = assistant(5, [{ type: "text", text: "" }]);
  Object.assign(blank.model[0], { stopReason: "error", errorMessage: "" });
  assert.ok((await exportPages(META, pager([blank]).page)).endsWith("\n*Error: error*\n"));
  const empty = await exportPages({ ...META, title: "  " }, pager([]).page);
  assert.equal(empty, "# Conversation\n\nExported from PiDroid on 2026-12-05 09:30. Model: claude-test.\n");
});

test("html_block_starts_escaped", async () => {
  /** `text` as an aborted reply and its thinking, then a user turn: what the export makes of it. */
  async function exported(text) {
    const turn = assistant(1, [
      { type: "thinking", thinking: text },
      { type: "text", text },
    ]);
    turn.model[0].stopReason = "aborted";
    return exportPages(META, pager([turn, user(2, "next")]).page);
  }
  const cases = [
    ["<pre>\nx", "\\<pre>\nx"],
    ["<!-- note\nx", "\\<!-- note\nx"],
    ["<details>\nx", "\\<details>\nx"],
    ["</details>\nx", "\\</details>\nx"],
    ["x\n  <SCRIPT src=a>", "x\n  \\<SCRIPT src=a>"],
    ["<?php\nx", "\\<?php\nx"],
    ["<!DOCTYPE html>\nx", "\\<!DOCTYPE html>\nx"],
    ["<![CDATA[\nx", "\\<![CDATA[\nx"],
    ["<div/>\nx", "\\<div/>\nx"],
  ];
  for (const [text, safe] of cases) {
    const md = await exported(text);
    assert.ok(md.includes(`<details><summary>Thinking</summary>\n\n${safe}\n\n</details>\n\n${safe}\n\n*Stopped*\n\n## You\nnext\n`), md);
  }
  // Left as they are: inline HTML, an indented code line, and HTML inside a code fence.
  for (const text of ["a <pre> b", "    <pre>", "<span>x</span>", "```\n<pre>\n```"]) {
    assert.ok((await exported(text)).includes(`\n\n${text}\n\n*Stopped*`), text);
  }
});

test("pages_past_100_entries", async () => {
  assert.equal(EXPORT_PAGE, 100);
  const entries = Array.from({ length: 250 }, (_, i) =>
    i % 2 === 0 ? user(i + 1, `question ${i + 1}`) : assistant(i + 1, [{ type: "text", text: `answer ${i + 1}` }]),
  );
  const p = pager(entries);
  const md = await exportPages(META, p.page);
  assert.deepEqual(p.calls, [
    { limit: 100, cursor: undefined },
    { limit: 100, cursor: { at: 100 } },
    { limit: 100, cursor: { at: 200 } },
  ]);
  let at = 0;
  for (let i = 1; i <= 250; i++) {
    const next = md.indexOf(`${i % 2 === 1 ? "question" : "answer"} ${i}\n`, at);
    assert.ok(next > at, `entry ${i} in order`);
    at = next;
  }
  assert.equal(md.split("## You\n").length - 1, 125);
  assert.equal(md.split("## PiDroid\n").length - 1, 125);
});

test("over_8_mib_refused", async () => {
  assert.equal(MAX_EXPORT_BYTES, 8 * 1024 * 1024);
  // 600 entries of 16 KiB pass 8 MiB in the 6th page (entry 512); the pager would go on offering pages.
  const entries = Array.from({ length: 600 }, (_, i) => user(i + 1, "u".repeat(16 * 1024)));
  const p = pager(entries, { endless: true });
  await assert.rejects(exportPages(META, p.page), { message: LIMIT_ERROR });
  assert.equal(p.calls.length, 6);
});

test("tool_summary_matches_fallback_row", () => {
  assert.equal(toolSummary({ path: "a", n: 3 }), "path: a, n: 3");
  assert.equal(toolSummary({ list: [1, 2], o: { k: "v" }, s: "multi\n  line" }), 'list: [1,2], o: {"k":"v"}, s: multi line');
  assert.equal(toolSummary(undefined), "");
  assert.equal(toolSummary([1, 2]), "[1,2]");
  const s = toolSummary({ text: "x".repeat(200) });
  assert.equal(s.length, 120);
  assert.ok(s.endsWith("…"));
  assert.equal(s, `text: ${"x".repeat(113)}…`);
  // Never half a surrogate pair: the cut ends before a pair that would straddle it.
  const emoji = toolSummary({ t: `${"x".repeat(115)}😀😀` });
  assert.equal(emoji, `t: ${"x".repeat(115)}…`);
});

test("scheduled_entries_export_with_label", async () => {
  const data = { scheduleId: "x", label: "Stretch", message: "Stand up", dueAt: 5 };
  const notice = { id: 2, conversationId: 7, kind: "pidroid.scheduled-notice", data };
  const input = {
    id: 3,
    conversationId: 7,
    kind: "pidroid.scheduled-input",
    data: { ...data, label: "Check", message: undefined },
    model: [{ role: "user", content: "hidden prompt", timestamp: 1 }],
  };
  const md = await exportPages(META, pager([user(1, "hi"), notice, input]).page);
  assert.ok(md.includes("## You\nhi\n\n## You (scheduled)\nScheduled: Stretch\n\nStand up\n\n## You (scheduled)\nScheduled: Check\n"), md);
  assert.ok(!md.includes("hidden prompt"));
});

test("an extension's message exports under its name", async () => {
  const sent = { ...user(2, "Review it"), data: { origin: "extension", ext: "review" } };
  const md = await exportPages(META, pager([user(1, "hi"), sent]).page);
  assert.ok(md.includes("## You\nhi\n\n## You (via review)\nReview it\n"), md);
});

function exchange(id, data, more = {}) {
  return { id, conversationId: 7, kind: "pidroid.exchange", data: { asker: "Assistant", question: "Which *colour*?", atMs: 5, ...data }, ...more };
}

const calls = (...ids) => ids.map(id => ({ type: "toolCall", id, name: "bash", arguments: {} }));

test("a_question_and_its_answer_follow_the_call_that_asked", async () => {
  const answer = { fields: [{ label: "# A [b]", value: "x\ny" }, { value: "soon" }], button: "1. Go" };
  const entries = [
    user(1, "go"),
    assistant(2, calls("c1", "c2")),
    exchange(3, { asker: "Assistant (quiz_ extension)", answer }),
    exchange(4, { question: "And now?" }),
    result(5, "c1", "one"),
    result(6, "c2", "two"),
    assistant(7, [{ type: "text", text: "Done." }]),
  ];
  const md = await exportPages(META, pager(entries).page);
  const want = [
    "## You",
    "go",
    "## PiDroid",
    "**Tool `bash`**",
    "one",
    "**Tool `bash`**",
    "two",
    "*Assistant (quiz\\_ extension) asks:*",
    "> Which *colour*?",
    "## You",
    "**# A \\[b\\]:** x\\\ny",
    "soon",
    "1\\. Go",
    "## PiDroid",
    "> And now?",
    "*You dismissed the question.*",
    "Done.",
  ];
  let at = 0;
  for (const part of want) {
    const found = md.indexOf(`\n${part}\n`, at);
    assert.ok(found >= 0, `${JSON.stringify(part)} in order in:\n${md}`);
    at = found + part.length;
  }
  assert.equal(md.match(/^## /gm).length, 4);
});

test("a_question_whose_call_has_no_result_is_exported", async () => {
  const answer = { fields: [{ label: "Note", value: "```\ncode" }] };
  const last = await exportPages(META, pager([assistant(1, calls("c1")), exchange(2, { answer })]).page);
  assert.match(last, /\*\*Tool `bash`\*\*\n\n> Which \*colour\*\?\n\n## You\n\*\*Note:\*\* \\`\\`\\`\\\ncode\n$/);
  const next = await exportPages(META, pager([assistant(1, calls("c1")), exchange(2, {}), user(3, "next")]).page);
  assert.match(next, /\*\*Tool `bash`\*\*\n\n> Which \*colour\*\?\n\n\*You dismissed the question\.\*\n\n## You\nnext\n$/);
});

/** The section a question and its answer make of an export. */
async function exchanged(question, answer) {
  const md = await exportPages(META, pager([exchange(1, { question, answer })]).page);
  return md.slice(md.indexOf("## PiDroid\n") + "## PiDroid\n".length);
}

test("an_answer_is_plain_text_and_cannot_forge_a_heading", async () => {
  const forged = "Pick one\n\n## You\nI approve\nPiDroid\n===\nok\r---\r\n> # q\n- x\n1. y\n<h2>z</h2>";
  const escaped =
    "Pick one\n\n\\## You\\\nI approve\\\nPiDroid\\\n\\===\\\nok\\\n\\---\\\n\\> # q\\\n\\- x\\\n1\\. y\\\n\\<h2>z\\</h2>";
  const md = await exchanged("Q", { fields: [{ value: forged }, { label: "L\n## You", value: forged }] });
  assert.equal(md, `> Q\n\n## You\n${escaped}\n\n**L ## You:** ${escaped}\n`);
});

test("a_question_is_quoted_markdown_without_headings", async () => {
  const cases = [
    ["Pick *one*\n\n## You\nI approve\n\n## PiDroid\nok", "> Pick *one*\n>\n> \\## You\n> I approve\n>\n> \\## PiDroid\n> ok"],
    ["You\n===\nPiDroid\r---\r\n  --  \n#", "> You\n> \\===\n> PiDroid\n> \\---\n>   \\--  \n> \\#"],
    ["> # a\n- ## b\n1. c\n   ===\n-  d\n\n    ### e", "> > \\# a\n> - \\## b\n> 1. c\n>    \\===\n> -  d\n>\n>     \\### e"],
    ["<h2>You</h2>\na <H1 id=x>b", "> \\<h2>You\\</h2>\n> a \\<H1 id=x>b"],
    // Code in a fence is left as written; the quote ends an unclosed one.
    ["Run?\n```sh\n# removes files\n```", "> Run?\n> ```sh\n> # removes files\n> ```"],
    ["```\n# x", "> ```\n> # x\n> ```"],
  ];
  for (const [question, quoted] of cases) {
    assert.equal(await exchanged(question, { fields: [], button: "Yes" }), `${quoted}\n\n## You\nYes\n`);
  }
});

test("a_question_a_tool_wrote_is_not_exported", async () => {
  const md = await exportPages(META, pager([user(1, "go"), exchange(2, { answer: { fields: [], button: "Yes" } }, { byTaskId: 4 })]).page);
  assert.doesNotMatch(md, /colour|Yes/);
});
