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
    contents:
      'export { default as statusLine } from "./src/builtins/status-line/index.ts";\n' +
      'export { default as pkg } from "./src/builtins/status-line/package.json";\n' +
      'export { declareBuiltinSlots, installBuiltin } from "./src/builtins/install.ts";\n' +
      'export { createRegistry } from "@earendil-works/pi-durable";\n',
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

/** Installs the built-in as `boot` does, then declares the built-ins' surfaces; the host calls made. */
async function boot() {
  installFakeHost();
  const calls = [];
  useHost({ ui_slots_declare: async json => (calls.push(JSON.parse(json)), [JSON.stringify(null), []]) });
  const m = await load();
  m.installBuiltin(m.createRegistry(), "status-line", m.pkg, m.statusLine);
  await m.declareBuiltinSlots();
  return { ...m, calls };
}

test("status_line_declares_its_segment", async () => {
  const { statusLine, calls } = await boot();
  assert.equal(statusLine.extension.name, "status-line");
  assert.equal(calls.length, 1);
  const [call] = calls;
  assert.equal(call.ext, "status-line");
  assert.deepEqual(call.remove, []);
  assert.equal(call.slots.length, 1);
  const [slot] = call.slots;
  assert.equal(slot.slot, "status");
  assert.equal(slot.key, "model");
  assert.equal(slot.surface.catalogId, undefined, "the default catalog, pidroid-app");
  const components = JSON.stringify(slot.surface.components);
  assert.ok(components.includes("openModelPicker"));
  for (const field of ["providerLabel", "folderPrefix", "modelLabel", "statsSuffix", "statusSpoken"]) {
    assert.ok(components.includes(`/app/conversation/${field}`), field);
  }
  assert.ok(slot.surface.components.some(c => c.id === "root"));
});

test("segment_binds_only_app_data", async () => {
  const { calls } = await boot();
  const { surface } = calls[0].slots[0];
  const paths = pathsIn(surface.components);
  assert.ok(paths.length > 0);
  for (const p of paths) assert.ok(p.startsWith("/app/"), p);
  // The surface's own data model is empty: nothing changes per token, so no `updateSlot` is ever needed.
  assert.ok(surface.data === undefined || Object.keys(surface.data).length === 0);
  assert.equal(calls.length, 1);
});
