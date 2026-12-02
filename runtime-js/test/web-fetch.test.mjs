// The `web-fetch` built-in (plan 1d Task 8): the capability it declares and its output helpers. The fetch goes through
// Rust egress and HTML is converted in Rust (`html_text`), so both are tested in core/pidroid-core/tests/web_fetch.rs
// and src/html_text.rs.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";

const bundled = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "web-fetch-")), "web-fetch.mjs");
await build({
  stdin: {
    contents: [
      'export * from "./src/builtins/web-fetch/index.ts";',
      'export { declarationOf } from "./src/approvals.ts";',
      'export { RequestGrant } from "./src/builtins/request-grant/index.ts";',
    ].join("\n"),
    resolveDir: ".",
    sourcefile: "web-fetch-entry.ts",
    loader: "ts",
  },
  outfile: bundled,
  format: "esm",
  bundle: true,
  platform: "neutral",
  mainFields: ["module", "main"],
  logLevel: "silent",
});
const m = await import(pathToFileURL(bundled).href);

test("declares_exact_get", () => {
  const declare = m.declarationOf("web_fetch").declare;
  assert.deepEqual(declare({ url: "https://Example.com:443/a b?q=1#f" }, "/workspace"), [
    { kind: "net", origin: "https://example.com", method: "GET", url: "https://example.com/a%20b?q=1#f" },
  ]);
  assert.deepEqual(declare({ url: "http://10.0.0.1:8080/x" }, "/workspace"), [
    { kind: "net", origin: "http://10.0.0.1:8080", method: "GET", url: "http://10.0.0.1:8080/x" },
  ]);
  // Not a URL, or not http(s): nothing declared, and the tool refuses it.
  assert.deepEqual(declare({ url: "not a url" }, "/workspace"), []);
  assert.deepEqual(declare({ url: "file:///etc/passwd" }, "/workspace"), []);
});

test("body_kinds", () => {
  assert.equal(m.mimeType("Text/HTML; charset=UTF-8"), "text/html");
  assert.equal(m.mimeType(null), "");
  assert.equal(m.bodyKind("text/html"), "html");
  assert.equal(m.bodyKind("application/xhtml+xml"), "html");
  for (const t of ["text/plain", "text/csv", "application/json", "application/ld+json", "application/xml", "image/svg+xml"]) {
    assert.equal(m.bodyKind(t), "text", t);
  }
  for (const t of ["image/png", "application/pdf", "application/octet-stream", ""]) assert.equal(m.bodyKind(t), "binary", t);
  assert.equal(m.bodyLimit(undefined), 1024 * 1024);
  assert.equal(m.bodyLimit(10), 10);
  assert.equal(m.bodyLimit(0), 1);
  assert.equal(m.bodyLimit(1e12), 4 * 1024 * 1024);
});

test("text_budget_stops_storing", () => {
  const out = new m.TextBudget();
  assert.equal(out.push("HTTP 200 https://x/ (text/plain)\n"), true);
  assert.equal(out.push("é".repeat(40_000)), false);
  assert.equal(out.push("more"), false);
  const text = out.text(["[note]"]);
  assert.ok(Buffer.byteLength(text) <= m.MAX_OUTPUT_BYTES, String(Buffer.byteLength(text)));
  assert.ok(text.endsWith(`\n\n${m.OUTPUT_CUT}\n[note]`));
  assert.ok(!text.includes("more"));
  // The line cap holds too.
  const lines = new m.TextBudget();
  lines.push("x\n".repeat(5000));
  assert.ok(lines.text([]).split("\n").length <= 2000);
});

test("charset_and_errors", () => {
  assert.equal(m.charsetOf('text/html; charset="ISO-8859-1"'), "iso-8859-1");
  assert.equal(m.charsetOf("text/html;charset=UTF-8"), "utf-8");
  assert.equal(m.charsetOf("text/html"), "");
  assert.equal(m.charsetNote("iso-8859-1"), "[decoded as UTF-8; page declares iso-8859-1]");
  assert.equal(m.charsetNote("utf-8"), undefined);
  assert.equal(m.charsetNote(""), undefined);
  assert.equal(m.cutError("x".repeat(5000)).length, 1025);
  assert.equal(m.cutError("short"), "short");
});

test("tool_view", () => {
  const pkg = JSON.parse(fs.readFileSync("src/builtins/web-fetch/package.json", "utf8"));
  assert.equal(pkg.name, "web-fetch");
  assert.equal(pkg.version, "1.0.0");
  const view = pkg.pidroid.toolViews.web_fetch;
  assert.equal(view.icon, "web");
  assert.equal(view.summary, "{args.url}");
  const byId = Object.fromEntries(view.components.map(c => [c.id, c]));
  assert.deepEqual(byId.root, { id: "root", component: "Column", children: ["status", "type"] });
  assert.deepEqual(byId.status.text, { "@path": "/details/statusText" });
  assert.deepEqual(byId.type.text, { "@path": "/details/contentType" });
  const tool = m.WebFetch.tools[0];
  assert.equal(tool.name, "web_fetch");
  assert.equal(tool.replay, "safe");
  assert.deepEqual(tool.outputLimits, { maxBytes: 64 * 1024 });
  assert.match(tool.description, /they may allow that page or the whole site/);
});

test("description_asks_in_chat", () => {
  const { description } = m.WebFetch.tools[0];
  assert.match(description, /each redirect it follows needs the user's approval/);
  assert.match(description, /asked in the chat while the call waits/);
  assert.doesNotMatch(description, /request_grant/);
});

test("max_redirects_matches_egress", () => {
  // core/pidroid-core/src/egress/mod.rs `MAX_REDIRECTS`.
  assert.equal(m.MAX_REDIRECTS, 10);
});

test("request_grant_description_ahead_only", () => {
  const { description } = m.RequestGrant.tools[0];
  assert.match(description, /ahead of time/);
  assert.match(description, /do not call request_grant to retry/);
  assert.match(description, /CapabilityRequired/);
  assert.match(description, /undeclared capability, or a nested call/);
});
