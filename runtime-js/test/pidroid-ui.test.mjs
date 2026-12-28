// `pidroid:ui`: `setSlot` and `updateSlot` name their extension to the Rust host functions; the handlers of an
// extension's object are kept by extension.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode, PIDROID_MODULES } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";

async function loadUi() {
  const out = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-ui-")), "out.mjs");
  await bundleNode({
    contents:
      'export { bind, actionHandlerOf, clearExtensionUi, setExtensionUi } from "./src/pidroid/ui.ts";\nexport { pidroidMock } from "./src/ext-test.ts";\n',
    out,
  });
  return import(pathToFileURL(out).href);
}

test("ui_module_exports", () => {
  assert.deepEqual(PIDROID_MODULES.ui, ["ext", "ask", "setSlot", "updateSlot", "onAction", "registerCommand"]);
});

test("setSlot_sends_ui_slot_set", async () => {
  installFakeHost();
  const calls = [];
  useHost({ ui_slot_set: async json => (calls.push(JSON.parse(json)), [JSON.stringify(null), []]) });
  const { bind } = await loadUi();
  const ui = bind("acme");
  assert.equal(ui.ext, "acme");
  const surface = { components: [{ id: "root", component: "Text", text: "hi" }], data: { a: 1 } };
  await ui.setSlot("status", "k", surface, { conversationId: "7", order: 3 });
  await ui.setSlot("belowComposer", "k", undefined);
  assert.deepEqual(calls, [
    { ext: "acme", slot: "status", key: "k", conversationId: "7", surface, order: 3 },
    { ext: "acme", slot: "belowComposer", key: "k" },
  ]);
});

test("updateSlot_sends_path_and_value", async () => {
  installFakeHost();
  const calls = [];
  useHost({ ui_slot_update: async json => (calls.push(JSON.parse(json)), [JSON.stringify(null), []]) });
  const { bind } = await loadUi();
  await bind("acme").updateSlot("statusLine", "k", "/n", 5, { conversationId: "2" });
  assert.deepEqual(calls, [{ ext: "acme", slot: "statusLine", key: "k", conversationId: "2", path: "/n", value: 5 }]);
  await assert.rejects(bind("acme").updateSlot("statusLine", "k", "/n", undefined), /undefined/);
});

test("ui_mock_has_the_real_keys", async () => {
  installFakeHost();
  const { pidroidMock } = await loadUi();
  const ui = pidroidMock("ui", "x");
  assert.deepEqual(Object.keys(ui), ["ext", "ask", "setSlot", "updateSlot", "onAction", "registerCommand"]);
  await ui.setSlot("status", "k", undefined);
  assert.equal(ui.setSlot.mock.calls.length, 1);
});

test("handlers_are_kept_per_extension", async () => {
  installFakeHost();
  const { actionHandlerOf, clearExtensionUi, setExtensionUi } = await loadUi();
  const first = async () => {};
  const second = async () => {};
  setExtensionUi("acme", { onAction: first });
  setExtensionUi("other", { onAction: second });
  assert.equal(actionHandlerOf("acme"), first);
  assert.equal(actionHandlerOf("other"), second);
  // A later version replaces the extension's handler.
  setExtensionUi("acme", { onAction: second });
  assert.equal(actionHandlerOf("acme"), second);
  clearExtensionUi("acme");
  assert.equal(actionHandlerOf("acme"), undefined);
  assert.equal(actionHandlerOf("other"), second);
  clearExtensionUi("other");
});

test("the_removed_calls_throw_naming_their_field", async () => {
  installFakeHost();
  const { bind, pidroidMock } = await loadUi();
  for (const ui of [bind("acme"), pidroidMock("ui", "acme")]) {
    assert.throws(() => ui.onAction(async () => {}), /old-style extension: .*`onAction`/);
    assert.throws(() => ui.registerCommand("x", {}), /old-style extension: .*`commands`/);
  }
});

test("render_ui_catalogs_exclude_pidroid_app", async () => {
  const src = fs.readFileSync(new URL("../src/builtins/a2ui/catalog.ts", import.meta.url), "utf8");
  assert.ok(!src.includes("pidroid-app"));
});

test("a_failed_command_report_is_sent_again", async t => {
  installFakeHost();
  const reports = [];
  useHost({
    ui_commands: async json => {
      reports.push(JSON.parse(json).commands.map(c => c.name));
      if (reports.length === 1) throw new Error("busy");
      return ["{}", []];
    },
  });
  const { setExtensionUi } = await loadUi();
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const warn = console.warn;
  console.warn = () => {};
  t.after(() => (console.warn = warn));
  setExtensionUi("acme", { commands: { review: { description: "Review", handler: async () => {} } } });
  const settled = () => new Promise(resolve => setImmediate(resolve));
  await settled();
  assert.deepEqual(reports, [["review"]]);
  t.mock.timers.tick(1_000);
  await settled();
  assert.deepEqual(reports, [["review"], ["review"]]);
});
