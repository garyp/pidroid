// The `ask-user` built-in's question surface. The app's own renderer is the strict check of it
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
await bundleNode({ contents: 'export { surface } from "./src/builtins/ask-user/index.ts";', out });
const { surface } = await import(pathToFileURL(out).href);

test("question_surface_matches_the_app_fixture", () => {
  const fixture = JSON.parse(fs.readFileSync("../ui/test/fixtures/surfaces/ask-user.json", "utf8"));
  assert.deepEqual(JSON.parse(JSON.stringify(surface("Which colour?", ["red", "green"]))), fixture);
});
