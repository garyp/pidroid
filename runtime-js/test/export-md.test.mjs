// src/export-md.ts: a conversation's raw Durable entries as one Markdown file (plan 2f Task 4; spec "Markdown export").
import test from "node:test";
import assert from "node:assert/strict";
import { build } from "esbuild";
import { pathToFileURL } from "node:url";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const dir = fs.mkdtempSync(path.join(os.tmpdir(), "export-md-"));
const out = path.join(dir, "export-md.mjs");
await build({
  entryPoints: ["src/export-md.ts"],
  outfile: out,
  format: "esm",
  bundle: true,
  platform: "neutral",
  mainFields: ["module", "main"],
});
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
  const empty = await exportPages({ ...META, title: "  " }, pager([]).page);
  assert.equal(empty, "# Conversation\n\nExported from PiDroid on 2026-12-05 09:30. Model: claude-test.\n");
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
