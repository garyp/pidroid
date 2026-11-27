// The `web-fetch` built-in (plan 1d Task 8): HTML to text with html-to-text 10.0.1, bounded for hostile pages (F15),
// the capability it declares, and its output helpers. The fetch itself goes through Rust egress, so it is tested in
// core/pidroid-core/tests/web_fetch.rs.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";
import { parseDocument } from "htmlparser2";

const bundled = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "web-fetch-")), "web-fetch.mjs");
await build({
  stdin: {
    contents: [
      'export * from "./src/builtins/web-fetch/index.ts";',
      'export * from "./src/builtins/web-fetch/html-text.ts";',
      'export { declarationOf } from "./src/approvals.ts";',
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

test("html_to_text_cases", () => {
  const text = m.htmlToText(
    "<html><head><title>T</title><style>p { color: red }</style><script>x()</script></head>" +
      "<body><p>One</p><p>Two<br>Three</p><p>A &amp; B &#x27;C&#x27;</p><img src=x.png alt=pic></body></html>",
  );
  assert.ok(!text.includes("x()"), text);
  assert.ok(!text.includes("color"), text);
  assert.ok(!text.includes("pic") && !text.includes("x.png"), text);
  assert.match(text, /One\n\nTwo\nThree\n\nA & B 'C'/);
  assert.equal(m.htmlToText("<h1>Hi &amp; bye</h1>"), "HI & BYE");
  // No word wrapping: a long line stays one line.
  const long = "word ".repeat(100).trim();
  assert.equal(m.htmlToText(`<p>${long}</p>`), long);
});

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

test("html_cut_at_512_kib", () => {
  const page = "<p>abc</p>".repeat((600 * 1024) / 10);
  const text = m.htmlToText(page);
  assert.ok(text.endsWith(`\n\n${m.HTML_CUT}`), text.slice(-100));
  assert.equal(m.HTML_CUT, "[HTML cut at 512 KiB]");
  assert.ok(!m.htmlToText("<p>abc</p>").includes(m.HTML_CUT));
});

/** The deepest element nesting of `html` as htmlparser2 (html-to-text's parser) builds it. */
function depth(html) {
  let max = 0;
  const walk = (nodes, d) => {
    for (const n of nodes) {
      if (n.type === "tag" || n.type === "script" || n.type === "style") {
        max = Math.max(max, d + 1);
        // Iterative enough for the bounded trees here; the unbounded ones are never parsed.
        walk(n.children, d + 1);
      }
    }
  };
  walk(parseDocument(html).children, 0);
  return max;
}

/** The rewritten HTML pieces of `html` (converted by the identity). */
function rewritten(html, maxDepth = m.MAX_DEPTH) {
  return [...new m.HtmlTextPieces(html, maxDepth, h => h)].filter(p => p !== "");
}

test("hostile_nesting_bounded", () => {
  const K = 512 * 1024;
  const fill = s => s.repeat(Math.floor(K / s.length));
  const hostile = {
    div: fill("<div>x"),
    ol: fill("<ol><li>x"),
    table: fill("<table><tr><td>x"),
    // Elements htmlparser2 closes implicitly, mixed so its implied closes never fire.
    pli: fill("<p><li>"),
    // `</p>` drops the `<p>` here while htmlparser2 keeps the `<div><span>` it would have closed.
    pdivspan: fill("<p><div><span></p>"),
    selfClosing: fill("<div/>"),
    svg: fill("<svg><g/>"),
  };
  for (const [name, html] of Object.entries(hostile)) {
    const pieces = rewritten(html);
    for (const p of pieces) assert.ok(depth(p) <= m.MAX_DEPTH, `${name}: ${depth(p)}`);
    const started = performance.now();
    const text = m.htmlToText(html);
    assert.ok(performance.now() - started < 5000, name);
    if (name !== "pdivspan" && name !== "selfClosing" && name !== "svg") assert.ok(text.includes(m.NESTING_CUT), name);
  }
});

test("rewrite_keeps_ordinary_markup", () => {
  // Text `<` is escaped; comments, doctype and stray close tags go; attributes stay; raw text stays raw.
  const [piece] = rewritten(
    '<!DOCTYPE html><!-- c --><p class="a>b">1 < 2</q></p><script>if (a < b) x()</script><textarea>a<b</textarea>',
  );
  assert.equal(piece, '<p class="a>b">1 &lt; 2</p><script>if (a < b) x()</script><textarea>a<b</textarea>');
  // Past the depth cap, opens (and the raw text of a dropped script) are dropped; the text stays.
  const [deep] = rewritten("<div><div><b>x<script>y()</script></b>z</div></div>", 2);
  assert.equal(deep, "<div><div>xz</div></div>");
  // `</br>` is a line break, as htmlparser2 reads it.
  assert.equal(m.htmlToText("a</br>b"), "a\nb");
});

test("pieces_close_and_reopen", () => {
  const html = `<pre>${"line\n".repeat(10_000)}</pre>`;
  const pieces = rewritten(html);
  assert.ok(pieces.length > 1);
  for (const p of pieces) {
    assert.ok(p.startsWith("<pre>") && p.endsWith("</pre>"), p.slice(0, 20));
    assert.ok(p.length <= 2 * m.CHUNK_CHARS + 32 * 1024, String(p.length));
  }
  // Every line survives the cuts.
  assert.equal(m.htmlToText(html).split("line").length - 1, 10_000);
});

test("hostile_text_bounded", () => {
  const K = 512 * 1024;
  const fill = s => s.repeat(Math.floor(K / s.length));
  for (const html of [
    `<div title="${"a".repeat(K - 20)}">x</div>`,
    fill("&amp;"),
    fill("&#x27;"),
    fill("<"),
    "<div " + fill("a=b ") + ">",
    fill("<br>"),
    fill("<hr>"),
    "<!--" + fill("x"),
  ]) {
    const started = performance.now();
    for (const p of rewritten(html)) assert.ok(p.length <= 16 * m.CHUNK_CHARS + K, String(p.length));
    m.htmlToText(html);
    assert.ok(performance.now() - started < 5000);
  }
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

test("tool_view", () => {
  const pkg = JSON.parse(fs.readFileSync("src/builtins/web-fetch/package.json", "utf8"));
  assert.equal(pkg.name, "web-fetch");
  assert.equal(pkg.version, "1.0.0");
  const view = pkg.pidroid.toolViews.web_fetch;
  assert.equal(view.icon, "web");
  assert.equal(view.summary, "{args.url}");
  const byId = Object.fromEntries(view.components.map(c => [c.id, c]));
  assert.deepEqual(byId.root, { id: "root", component: "Column", children: ["status", "type"] });
  assert.deepEqual(byId.status.text, { path: "/details/statusText" });
  assert.deepEqual(byId.type.text, { path: "/details/contentType" });
  const tool = m.WebFetch.tools[0];
  assert.equal(tool.name, "web_fetch");
  assert.equal(tool.replay, "safe");
  assert.deepEqual(tool.outputLimits, { maxBytes: 64 * 1024 });
  assert.match(tool.description, /"Allow once" covers only that exact URL/);
});
