// The `device` built-in (plan 1d Task 9): what its tools declare. The host calls, their validation and the cards are
// tested in core/pidroid-core/tests/device.rs; the declared arguments must be exactly what the tools send.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";
import { pidroidModules } from "../build-plugin.mjs";

const bundled = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "device-")), "device.mjs");
await build({
  stdin: {
    contents: [
      'export * from "./src/builtins/device/index.ts";',
      'export { declarationOf } from "./src/approvals.ts";',
    ].join("\n"),
    resolveDir: ".",
    sourcefile: "device-entry.ts",
    loader: "ts",
  },
  outfile: bundled,
  format: "esm",
  bundle: true,
  platform: "neutral",
  mainFields: ["module", "main"],
  logLevel: "silent",
  plugins: [pidroidModules({ roots: ["src/builtins"] })],
});
const m = await import(pathToFileURL(bundled).href);

test("share_declares_its_host_args", () => {
  const declare = m.declarationOf("share").declare;
  assert.deepEqual(declare({ path: "notes/a.txt" }, "/files", "1"), [
    { verb: "call", path: "/device/share", args: { op: "share", path: "/files/notes/a.txt" } },
  ]);
  assert.deepEqual(declare({ text: "hi", title: "T" }, "/workspace", "1"), [
    { verb: "call", path: "/device/share", args: { op: "share", text: "hi", title: "T" } },
  ]);
  // Both, or neither: nothing declared, and the tool refuses the call.
  assert.deepEqual(declare({ path: "/files/a", text: "x" }, "/workspace", "1"), []);
  assert.deepEqual(declare({ path: "/files/a", title: "x" }, "/workspace", "1"), []);
  assert.deepEqual(declare({}, "/workspace", "1"), []);
  assert.deepEqual(m.shareArgs({ path: "/files/a" }, "/workspace"), { path: "/files/a" });
});

test("notify_declares_its_conversation", () => {
  const declare = m.declarationOf("notify").declare;
  assert.deepEqual(declare({ title: "Done", text: "x" }, "/workspace", "7"), [
    { verb: "call", path: "/device/notify", args: { conversationId: "7", op: "post", text: "x", title: "Done" } },
  ]);
});

test("open_url_declares_its_url", () => {
  const declare = m.declarationOf("open_url").declare;
  for (const url of ["https://a.example/x", "mailto:a@b", "intent://x#Intent;end"]) {
    assert.deepEqual(declare({ url }, "/workspace", "1"), [{ verb: "call", path: "/device/open", args: { op: "open", url } }]);
  }
  assert.deepEqual(declare({}, "/workspace", "1"), []);
});
