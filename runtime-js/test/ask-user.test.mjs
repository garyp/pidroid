// The `ask-user` built-in's question surface and results. The app's own renderer is the strict check of it
// (ui/test/question_surface_test.dart), over a fixture that this test holds equal to what the built-in sends.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost } from "./fake-host.mjs";

installFakeHost();
const out = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-ask-")), "ask.mjs");
await bundleNode({ contents: 'export { surface, AskUser } from "./src/builtins/ask-user/index.ts";', out });
const { surface, AskUser } = await import(pathToFileURL(out).href);

test("question_surface_matches_the_app_fixture", () => {
  const fixture = JSON.parse(fs.readFileSync("../ui/test/fixtures/surfaces/ask-user.json", "utf8"));
  assert.deepEqual(JSON.parse(JSON.stringify(surface("Which colour?", ["red", "green"]))), fixture);
});

/** `ask_user`'s result for a question whose dialog was answered as `stored` says. */
async function answered(stored) {
  const api = { taskId: "7", readSignal: async () => ({ kind: "value", value: stored }) };
  return AskUser.tools[0].execute({ question: "Which colour?", options: ["red", "green"] }, api, {});
}

test("the_row_s_line_starts_with_what_the_user_said", async () => {
  const chosen = await answered({ cancelled: false, value: { name: "choose", context: { index: 1 } } });
  assert.deepEqual(chosen.details, { said: "green · " });
  const dismissed = await answered({ cancelled: true });
  assert.deepEqual(dismissed.details, { said: "Dismissed · " });
});
