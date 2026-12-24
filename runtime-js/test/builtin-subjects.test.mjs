// What each built-in says a call of it acted on (pi-durable `ToolRegistration.subject`), which a script's list of
// calls shows in place of the arguments. Tools without one show their arguments.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";

installFakeHost();
useHost({});
const bundled = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "subjects-")), "subjects.mjs");
await bundleNode({
  contents: [
    'export { FsSearch } from "./src/builtins/fs-search/index.ts";',
    'export { FsTools } from "./src/builtins/fs-tools/index.ts";',
    'export { Git } from "./src/builtins/git/index.ts";',
    'export { WebFetch } from "./src/builtins/web-fetch/index.ts";',
    'export { webSearchTools } from "./src/builtins/tinfoil/websearch.ts";',
  ].join("\n"),
  out: bundled,
});
const m = await import(pathToFileURL(bundled).href);
const { webSearchTools, ...extensions } = m;
const tools = [...Object.values(extensions).flatMap(e => e.tools), ...webSearchTools({ keyStored: () => false })];
const subject = (name, args) => tools.find(t => t.name === name).subject(args);

test("builtin_tools_say_what_they_act_on", () => {
  assert.deepEqual(subject("read", { path: "/files/a", limit: 5 }), { path: "/files/a" });
  assert.deepEqual(subject("write", { path: "/files/a", content: "x" }), { path: "/files/a" });
  assert.deepEqual(subject("delete_file", { path: "/files/a", recursive: true }), { path: "/files/a" });
  assert.deepEqual(subject("move_file", { from: "/files/a", to: "/files/b" }), { from: "/files/a", to: "/files/b" });
  assert.deepEqual(subject("grep", { pattern: "TODO", path: "src", context: 2 }), { pattern: "TODO", path: "src" });
  assert.deepEqual(subject("find", { pattern: "*.ts" }), { pattern: "*.ts", path: "." });
  assert.deepEqual(subject("ls", { path: "/files" }), { path: "/files" });
  assert.deepEqual(subject("git", { op: "commit", dir: "/files/r", args: { message: "m" } }), { op: "commit", dir: "/files/r" });
  assert.deepEqual(subject("web_fetch", { url: "https://example.com/a", maxBytes: 10 }), { url: "https://example.com/a" });
  assert.deepEqual(subject("web_search", { query: "salmon", mode: "answer" }), { query: "salmon" });
  assert.deepEqual(subject("tinfoil_web_fetch", { urls: ["https://a.example", "https://b.example"] }), {
    urls: "https://a.example https://b.example",
  });
});
