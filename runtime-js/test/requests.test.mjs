// Phase 6a Task 3: every request the runtime declares is a `{verb, path, args?}` Request (capabilities.schema.json).
// Rust checks the request and its grants (core/pidroid-core/tests/broker.rs); these tests pin the shapes the runtime sends.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";
import { pidroidModules } from "../build-plugin.mjs";

const work = fs.mkdtempSync(path.join(os.tmpdir(), "requests-"));

/** Bundles `entry` (each built-in on its own, as the other built-in tests do) and imports it. */
async function bundle(name, entry, plugins = [], platform = "neutral") {
  const outfile = path.join(work, `${name}.mjs`);
  await build({
    stdin: { contents: entry, resolveDir: ".", sourcefile: `${name}-entry.ts`, loader: "ts" },
    outfile,
    format: "esm",
    bundle: true,
    platform,
    mainFields: ["module", "main"],
    logLevel: "silent",
    plugins,
  });
  return import(pathToFileURL(outfile).href);
}

const API = 'export { declarationOf, declareCapabilities, mcpRequest, resolveTemplate } from "./src/approvals.ts";';
const m = await bundle(
  "device",
  ['import "./src/builtins/device/index.ts";', API, 'export { fillRequests } from "./src/extensions.ts";'].join("\n"),
  [pidroidModules({ roots: ["src/builtins"] })],
  "node",
);
const skills = await bundle("skills", ['import "./src/builtins/skills/index.ts";', API].join("\n"));
const extInstall = await bundle("ext-install", ['import "./src/builtins/extension-install/index.ts";', API].join("\n"), [], "node");

const VERBS = new Set(["read", "write", "call"]);

/** Exactly the keys of a schema `Request`, with a known verb and an absolute path. */
function assertRequest(r, where) {
  for (const k of Object.keys(r)) assert.ok(["verb", "path", "args"].includes(k), `${where}: key ${k}`);
  assert.ok(VERBS.has(r.verb), `${where}: verb ${r.verb}`);
  assert.equal(typeof r.path, "string", where);
  assert.ok(r.path.startsWith("/"), `${where}: path ${r.path}`);
  if (r.args !== undefined) assert.equal(typeof r.args, "object", where);
}

function declared(tool, args, cwd = "/workspace", conversationId = "1", from = m) {
  const d = from.declarationOf(tool);
  assert.ok(d, `${tool} declares`);
  const out = d.declare(args, cwd, conversationId);
  for (const r of out) assertRequest(r, tool);
  return out;
}

test("every_builtin_declares_the_request_shape", () => {
  assert.deepEqual(declared("read", { path: "notes/a.md" }), [{ verb: "read", path: "/fs/workspace/notes/a.md" }]);
  assert.deepEqual(declared("write", { path: "/files/b.txt" }), [{ verb: "write", path: "/fs/files/b.txt" }]);
  assert.deepEqual(declared("edit", { path: "c.md" }, "/files/docs"), [{ verb: "write", path: "/fs/files/docs/c.md" }]);
  for (const tool of ["grep", "find", "ls"]) {
    assert.deepEqual(declared(tool, {}), [{ verb: "read", path: "/fs/workspace" }], tool);
    assert.deepEqual(declared(tool, { path: "src" }), [{ verb: "read", path: "/fs/workspace/src" }], tool);
  }
  assert.deepEqual(declared("share", { path: "/files/a.jpg" }), [
    { verb: "call", path: "/device/share", args: { op: "share", path: "/files/a.jpg" } },
  ]);
  assert.deepEqual(declared("notify", { title: "T", text: "x" }, "/workspace", "9"), [
    { verb: "call", path: "/device/notify", args: { conversationId: "9", op: "post", text: "x", title: "T" } },
  ]);
  assert.deepEqual(declared("open_url", { url: "https://a.example/" }), [
    { verb: "call", path: "/device/open", args: { op: "open", url: "https://a.example/" } },
  ]);
  assert.deepEqual(declared("propose_skill", { name: "my-skill" }, "/workspace", "1", skills), [
    { verb: "read", path: "/fs/workspace/skill-drafts/my-skill" },
  ]);
  const [ext] = declared("propose_extension", { name: "greeter" }, "/workspace", "1", extInstall);
  assert.equal(ext.verb, "read");
  assert.ok(ext.path.startsWith("/fs/workspace/"), ext.path);
  const [edit] = declared("edit_extension", { name: "greeter" }, "/workspace", "1", extInstall);
  assert.deepEqual(edit, { verb: "write", path: ext.path });

  // An MCP tool, as the mcp-http built-in declares each server tool.
  m.declareCapabilities("docs_echo", args => [m.mcpRequest("docs", "echo", args)]);
  assert.deepEqual(declared("docs_echo", { q: "x" }), [{ verb: "call", path: "/mcp/docs/echo", args: { q: "x" } }]);
});

test("fill_requests_resolves_path_file_and_url_templates", () => {
  // `file`: resolved against the call's cwd, as the upstream tools resolve a path.
  assert.deepEqual(m.fillRequests([{ verb: "read", file: "{args.p}" }], { p: "a.md" }, "/files/docs"), [
    { verb: "read", path: "/fs/files/docs/a.md" },
  ]);
  // `url`: GET by default, a given method kept (uppercased).
  assert.deepEqual(m.fillRequests([{ verb: "read", url: "{args.u}" }], { u: "https://a.example/x" }, "/workspace"), [
    { verb: "read", path: "/net/https/example.a/x", args: { method: "GET", url: "https://a.example/x" } },
  ]);
  assert.deepEqual(
    m.fillRequests([{ verb: "call", url: "https://a.example/api", method: "post" }], {}, "/workspace"),
    [{ verb: "call", path: "/net/https/example.a/api", args: { method: "POST", url: "https://a.example/api" } }],
  );
  // `path`: a whole-value placeholder, in the path and in device args.
  assert.deepEqual(m.fillRequests([{ verb: "call", path: "{args.tool}" }], { tool: "/mcp/docs/echo" }, "/workspace"), [
    { verb: "call", path: "/mcp/docs/echo" },
  ]);
  assert.deepEqual(
    m.fillRequests([{ verb: "call", path: "/device/share", args: { op: "share", text: "{args.t}" } }], { t: "hi" }, "/w"),
    [{ verb: "call", path: "/device/share", args: { op: "share", text: "hi" } }],
  );
  // Neither or two targets: nothing.
  assert.deepEqual(m.fillRequests([{ verb: "read" }], {}, "/workspace"), []);
  assert.deepEqual(m.fillRequests([{ verb: "read", path: "/fs/files", url: "https://a.example/" }], {}, "/workspace"), []);
  assert.deepEqual(m.fillRequests([{ verb: "delete", path: "/fs/files" }], {}, "/workspace"), []);
});

test("request_grant_resolves_its_template", () => {
  const declare = m.declarationOf("request_grant").declare;
  assert.deepEqual(declare({ capability: { verb: "read", url: "https://a.example/" }, reason: "r" }, "/workspace"), [
    { verb: "read", path: "/net/https/example.a/", args: { method: "GET", url: "https://a.example/" } },
  ]);
  assert.deepEqual(declare({ capability: { verb: "write", file: "notes" }, reason: "r" }, "/files"), [
    { verb: "write", path: "/fs/files/notes" },
  ]);
  assert.deepEqual(declare({ capability: { verb: "call", path: "/mcp/docs/echo" }, reason: "r" }, "/workspace"), [
    { verb: "call", path: "/mcp/docs/echo" },
  ]);
  // Not a template: passed on as given, for Rust to refuse.
  assert.deepEqual(declare({ capability: "nope", reason: "r" }, "/workspace"), ["nope"]);
  assert.equal(m.declarationOf("request_grant").agentSays({ reason: "why" }), "why");
});
