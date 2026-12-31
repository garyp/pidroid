// How much of a `git` result each caller gets: the model reads it under Pi Durable's default output limit, with the
// untrusted frame before it; a script gets it as `result`.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { boundOutput } from "@earendil-works/chord/output";
import { commitAll, git, repository } from "./packs.mjs";
import { fresh, m, run } from "./git-harness.mjs";

// Pi Durable's own figures, which the package does not export.
const { DEFAULT_MAX_BYTES, DEFAULT_MAX_LINES } = await import("../node_modules/@earendil-works/pi-durable/dist/truncate.js");

const bytes = text => Buffer.byteLength(text);

/** A call by the model, whose text is checked to reach it whole behind the frame. */
async function asModel(op, dir, args) {
  const r = await run(op, dir, args, { caller: "model" });
  assert.ok(bytes(r.text) <= 48 << 10, `${bytes(r.text)} bytes`);
  const bounded = boundOutput(m.UNTRUSTED_FRAME("git") + r.text, { maxBytes: DEFAULT_MAX_BYTES, maxLines: DEFAULT_MAX_LINES, retain: "head" });
  assert.equal(bounded.droppedBytes, 0);
  assert.ok(!r.text.includes("\ufffd"), "no character is cut in two");
  return r;
}

/** A repository whose last commit has `name` with `content`. */
function committed(name, content) {
  const dir = repository(fresh());
  fs.writeFileSync(path.join(dir, name), content);
  return { dir, oid: commitAll(dir) };
}

test("the_model_reads_the_start_of_a_blob_over_its_limit", async () => {
  const content = "a line of the file\n".repeat(3200);
  const { dir, oid } = committed("long.txt", content);
  const r = await asModel("readBlob", dir, { oid, filepath: "long.txt" });
  assert.match(r.text, /^\[truncated: the result is \d+ bytes \(the file is 60800\); only the first \d+ bytes of the result are shown\. [^\]]*`grep`\.\] \{"oid":"[0-9a-f]{40}","blob":\{"text":"a line of the file\\n/);
  const shown = Number(/first (\d+) bytes/.exec(r.text)[1]);
  assert.ok(shown > 47 << 10, `${shown}`);
});

test("a_character_at_the_cut_is_left_out_whole", async () => {
  // One of the two starts puts a character across the cut.
  for (const start of ["", "a"]) {
    const { dir, oid } = committed("wide.txt", start + "é".repeat(40_000));
    await asModel("readBlob", dir, { oid, filepath: "wide.txt" });
    const error = await asModel(start + "é".repeat(40_000), dir);
    assert.ok(error.isError);
  }
});

test("a_script_gets_a_blob_over_the_models_limit_whole", async () => {
  const content = "x".repeat(60_000);
  const { dir, oid } = committed("long.txt", content);
  const r = await run("readBlob", dir, { oid, filepath: "long.txt" }, { caller: "tools" });
  assert.equal(r.value.blob.text, content);
  assert.equal(r.truncated, false);
  assert.equal(r.note, undefined);
});

test("a_script_is_told_why_it_gets_no_result", async () => {
  const { dir, oid } = committed("huge.txt", "x".repeat(300_000));
  const r = await run("readBlob", dir, { oid, filepath: "huge.txt" }, { caller: "tools" });
  assert.equal(r.truncated, true);
  assert.match(r.note, /^`result` is absent: the file is 300000 bytes, and `result` holds at most 262144\. .*`grep`\.$/);
});

test("the_model_reads_both_notes_of_a_long_log", async () => {
  const dir = repository(fresh());
  const commits = Array.from({ length: 1100 }, (_, i) => `commit refs/heads/main\ncommitter T <t@e> ${1000 + i} +0000\ndata 1\nm\n`).join("");
  git(dir, ["fast-import", "--quiet"], commits);
  const r = await asModel("log", dir);
  assert.match(r.text, /^Only the newest 1,000 commits are shown\. Pass `depth` for more\. \[truncated: the result is \d+ bytes; [^\]]*Pass a smaller `depth`, or `filepath`\.\] \[\{"oid":/);
});

test("the_models_pages_skip_nothing", async () => {
  const dir = repository(fresh());
  const names = Array.from({ length: 3000 }, (_, i) => `a-file-with-quite-a-long-name-${i}`);
  for (const name of names) fs.writeFileSync(path.join(dir, name), "");
  git(dir, ["add", "-A"]);
  for (const op of ["statusMatrix", "listFiles"]) {
    const seen = [];
    let pages = 0;
    for (let after; ; pages++) {
      const r = await asModel(op, dir, after === undefined ? {} : { after });
      assert.equal(r.isError, false, r.text);
      assert.ok(!r.text.includes("[truncated:"), r.text.slice(0, 200));
      const entries = JSON.parse(r.text.slice(r.text.indexOf("[")));
      seen.push(...entries.map(e => (op === "statusMatrix" ? e[0] : e)));
      after = seen.at(-1);
      if (!r.truncated) break;
      assert.ok(r.text.includes(`Pass \`after\`: ${JSON.stringify(after)} for the next.`));
    }
    assert.ok(pages > 1, op);
    assert.deepEqual(seen, [...names].sort(), op);
  }
});

test("the_model_reads_both_ends_of_a_long_error", async () => {
  const dir = repository(fresh());
  const r = await asModel("x".repeat(100_000), dir);
  assert.ok(r.isError);
  assert.ok(r.text.startsWith('"xxxx'), r.text.slice(0, 50));
  assert.match(r.text, /x\n\[truncated: the message is \d+ bytes; its middle is left out\.\]\nx/);
  assert.ok(r.text.endsWith("https://isomorphic-git.org/docs/en/alphabetic."), r.text.slice(-100));
  const script = await run("x".repeat(100_000), dir, {}, { caller: "tools" });
  assert.ok(bytes(script.text) > 100_000);
});

test("a_file_that_fits_is_not_given_as_the_size_of_what_was_cut", async () => {
  // Under the model's limit as a file, over it as JSON.
  const { dir, oid } = committed("source.txt", "a\n".repeat(24_000));
  const r = await asModel("readBlob", dir, { oid, filepath: "source.txt" });
  const total = Number(/^\[truncated: the result is (\d+) bytes \(the file is 48000\);/.exec(r.text)?.[1]);
  assert.ok(total > 48 << 10, r.text.slice(0, 200));
  const binary = committed("data.bin", Buffer.alloc(200_000, 0xff));
  const script = await run("readBlob", binary.dir, { oid: binary.oid, filepath: "data.bin" }, { caller: "tools" });
  assert.match(script.note, /^`result` is absent: the result is \d{6} bytes \(the file is 200000\), and `result` holds at most 262144\./);
});

test("a_long_list_of_tags_says_which_command_narrows_it", async () => {
  const dir = repository(fresh());
  fs.writeFileSync(path.join(dir, "a"), "a");
  const oid = commitAll(dir);
  git(dir, ["update-ref", "--stdin"], Array.from({ length: 4000 }, (_, i) => `create refs/tags/release-${i}-of-many ${oid}\n`).join(""));
  const r = await asModel("listTags", dir);
  assert.match(r.text, /Call listRefs with a longer `filepath`/);
});
