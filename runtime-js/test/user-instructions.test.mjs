// The `user-instructions` built-in (plan 1d Task 6): its section re-reads the instructions through the read-only
// `user_instructions_get` host function on every render, cuts them at 32 KiB and renders nothing on a host error.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";
import { installFakeHost, useHost } from "./fake-host.mjs";

const bundled = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "user-instructions-")), "ui.mjs");
await build({
  entryPoints: ["src/builtins/user-instructions/index.ts"],
  outfile: bundled,
  format: "esm",
  bundle: true,
  platform: "neutral",
  mainFields: ["module", "main"],
  logLevel: "silent",
});
installFakeHost();
const { UserInstructions, LEAD, cutUtf8, instructionsSection } = await import(pathToFileURL(bundled).href);

/** Installs a `user_instructions_get` host function answering with `reply` (a value, or a thrown error). */
function host(reply) {
  const calls = [];
  useHost({
    user_instructions_get: async json => {
      calls.push(JSON.parse(json));
      if (reply instanceof Error) throw reply;
      return [JSON.stringify(reply), []];
    },
  });
  return calls;
}

const render = () => UserInstructions.sections[0].render({}, undefined);

test("one tagged section, user_instructions", () => {
  assert.equal(UserInstructions.name, "user-instructions");
  assert.deepEqual(UserInstructions.sections.map(s => [s.key, s.tag]), [["user_instructions", undefined]]);
  assert.equal(UserInstructions.tools, undefined, "no tools: nothing writes the instructions");
});

test("re-read on every render", async () => {
  const calls = host({ text: "Answer in French." });
  assert.equal(await render(), `${LEAD}Answer in French.`);
  host({ text: "Answer in German." });
  assert.equal(await render(), `${LEAD}Answer in German.`);
  assert.deepEqual(calls, [{}]);
});

test("empty text or a host error renders nothing", async () => {
  host({ text: "" });
  assert.equal(await render(), undefined);
  host(new Error("BadHandle: the instructions are unreadable"));
  assert.equal(await render(), undefined);
  host({ text: 5 });
  assert.equal(await render(), undefined);
});

test("cut at 32 KiB of UTF-8 on a character boundary", () => {
  assert.deepEqual(cutUtf8("abc", 3), { text: "abc", cut: false });
  assert.deepEqual(cutUtf8("a€", 3), { text: "a", cut: true });
  assert.deepEqual(cutUtf8("a😀b", 5), { text: "a😀", cut: true });
  assert.deepEqual(cutUtf8("é".repeat(3), 6), { text: "ééé", cut: false });
  const max = 32 * 1024;
  assert.equal(instructionsSection("a".repeat(max)), LEAD + "a".repeat(max));
  assert.equal(instructionsSection("a".repeat(max + 1)), `${LEAD}${"a".repeat(max)}\n[cut at 32 KiB]`);
});
