// The entry kinds the error-turn check and the transcript helper treat as user-side inputs (harness-adapter.ts).
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";

const dir = fs.mkdtempSync(path.join(os.tmpdir(), "user-side-"));
const out = path.join(dir, "adapter.mjs");
await bundleNode({ agent: true, nodeExternal: true, unchecked: true, contents: 'export { USER_SIDE } from "./src/harness-adapter.ts";', out });
const { USER_SIDE } = await import(pathToFileURL(out).href);
fs.rmSync(dir, { recursive: true, force: true });

test("the scheduled entries are user-side", () => {
  for (const kind of ["pi.user", "pidroid.user-input", "pidroid.ui-action", "pidroid.ui-error", "pidroid.scheduled-input", "pidroid.scheduled-notice"]) {
    assert.ok(USER_SIDE.has(kind), kind);
  }
});
