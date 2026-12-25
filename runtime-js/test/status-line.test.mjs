// The `status-line` built-in: the model segment it puts in the status slot at boot.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";

async function load() {
  const out = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-status-line-")), "out.mjs");
  await bundleNode({
    agent: true,
    nodeExternal: true,
    unchecked: true,
    contents: 'export { StatusLine, setStatusSegment } from "./src/builtins/status-line/index.ts";\n',
    out,
  });
  return import(pathToFileURL(out).href);
}

/** Every `@path` in `value`, at any depth. */
function pathsIn(value, found = []) {
  if (Array.isArray(value)) for (const v of value) pathsIn(v, found);
  else if (value !== null && typeof value === "object") {
    for (const [k, v] of Object.entries(value)) {
      if (k === "@path") found.push(v);
      else pathsIn(v, found);
    }
  }
  return found;
}

test("status_line_sets_model_segment_at_boot", async () => {
  installFakeHost();
  const calls = [];
  useHost({ ui_slot_set: async json => (calls.push(JSON.parse(json)), [JSON.stringify(null), []]) });
  const { StatusLine, setStatusSegment } = await load();
  assert.equal(StatusLine.name, "status-line");
  await setStatusSegment();
  assert.equal(calls.length, 1);
  const [call] = calls;
  assert.equal(call.ext, "status-line");
  assert.equal(call.slot, "status");
  assert.equal(call.key, "model");
  assert.equal(call.conversationId, undefined, "global scope");
  assert.equal(call.surface.catalogId, undefined, "the default catalog, pidroid-app");
  const components = JSON.stringify(call.surface.components);
  assert.ok(components.includes("openModelPicker"));
  for (const field of ["providerLabel", "folderPrefix", "modelLabel", "statsSuffix", "statusSpoken"]) {
    assert.ok(components.includes(`/app/conversation/${field}`), field);
  }
  assert.ok(call.surface.components.some(c => c.id === "root"));
});

test("segment_binds_only_app_data", async () => {
  installFakeHost();
  const calls = [];
  useHost({ ui_slot_set: async json => (calls.push(JSON.parse(json)), [JSON.stringify(null), []]) });
  const { setStatusSegment } = await load();
  await setStatusSegment();
  const { surface } = calls[0];
  const paths = pathsIn(surface.components);
  assert.ok(paths.length > 0);
  for (const p of paths) assert.ok(p.startsWith("/app/"), p);
  // The surface's own data model is empty: nothing changes per token, so no `updateSlot` is ever needed.
  assert.ok(surface.data === undefined || Object.keys(surface.data).length === 0);
  assert.equal(calls.length, 1);
});
