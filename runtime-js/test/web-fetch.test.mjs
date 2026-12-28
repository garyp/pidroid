// The `web-fetch` built-in (plan 1d Task 8; plan 2c Task 5): the capability its manifest declares, its imports and its
// output helpers. The fetch goes through Rust egress and HTML is converted in Rust (`html_text`), so both are tested in
// core/pidroid-core/tests/web_fetch.rs (and ext_web_fetch_copy.rs, its installed copy) and src/html_text.rs.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode, checkPublicImports } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";
import { checkStructured } from "./structured.mjs";

installFakeHost();

const bundled = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "web-fetch-")), "web-fetch.mjs");
await bundleNode({
  contents: [
    'export * from "./src/builtins/web-fetch/index.ts";',
    'export { declarationOf } from "./src/approvals.ts";',
    'export { installBuiltin } from "./src/core/install.ts";',
    'export { RequestGrant } from "./src/core/request-grant/index.ts";',
  ].join("\n"),
  out: bundled,
});
const m = await import(pathToFileURL(bundled).href);
const pkg = JSON.parse(fs.readFileSync("src/builtins/web-fetch/package.json", "utf8"));

// The declaration comes from the manifest, as an installed extension's does (`fillRequests`), not from code.
test("declares_exact_get", () => {
  assert.deepEqual(pkg.pidroid.capabilities, { web_fetch: [{ verb: "read", url: "{args.url}" }] });
  assert.equal(m.declarationOf("web_fetch"), undefined, "nothing declares it in code");
  m.installBuiltin({ install: () => {} }, "web-fetch", pkg, m.WebFetch);
  const declare = m.declarationOf("web_fetch").declare;
  assert.deepEqual(declare({ url: "https://Example.com:443/a b?q=1#f" }, "/workspace"), [
    {
      verb: "read",
      path: "/net/https/com.example/a%20b",
      args: { method: "GET", url: "https://example.com/a%20b?q=1#f" },
    },
  ]);
  assert.deepEqual(declare({ url: "http://10.0.0.1:8080/x" }, "/workspace"), [
    { verb: "read", path: "/net/http:8080/10.0.0.1/x", args: { method: "GET", url: "http://10.0.0.1:8080/x" } },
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

test("text_budget_never_splits_a_surrogate_pair", () => {
  // Fill to one byte-pair short of the budget, so only the first half of the next character would fit.
  const full = new m.TextBudget();
  full.push("x".repeat(100_000));
  const room = full.stored().length;
  const out = new m.TextBudget();
  out.push("x".repeat(room - 2));
  assert.equal(out.push("\u{1f600}"), false);
  assert.equal(out.stored(), "x".repeat(room - 2));
});

test("text_budget_leaves_room_for_the_untrusted_frame", () => {
  // The `approvals` hook puts the untrusted frame (one paragraph and a blank line, under 256 bytes) before the output,
  // and Durable bounds the two joined: every closing note must survive that (Task 8, B45).
  const frame = `${"f".repeat(250)}\n\n`;
  const notes = [m.charsetNote("x".repeat(64)), "[body cut at 4194304 bytes]"];
  const lines = new m.TextBudget();
  lines.push("x\n".repeat(5000));
  const byLines = frame + lines.text(notes);
  assert.ok(byLines.split("\n").length <= 2000, String(byLines.split("\n").length));
  assert.ok(byLines.endsWith(notes.join("\n")));
  const bytes = new m.TextBudget();
  bytes.push("y".repeat(100_000));
  const byBytes = frame + bytes.text(notes);
  assert.ok(Buffer.byteLength(byBytes) <= m.MAX_OUTPUT_BYTES, String(Buffer.byteLength(byBytes)));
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
  assert.match(tool.description, /they may allow that page, the whole site, or the site and its subdomains\./);
});

test("description_asks_in_chat", () => {
  const { description } = m.WebFetch.tools[0];
  assert.match(description, /each redirect it follows needs the user's approval/);
  assert.match(description, /asked in the chat while the call waits/);
  assert.doesNotMatch(description, /request_grant/);
});

// Plan 2c Task 5: `web-fetch` imports only the import map, as an installed extension must; the build fails otherwise.
test("web_fetch_imports_only_public", async () => {
  await checkPublicImports("src/builtins/web-fetch");
  const source = fs.readFileSync("src/builtins/web-fetch/index.ts", "utf8");
  const specs = [...source.matchAll(/^import (?:type )?.* from "([^"]+)";$/gm)].map(x => x[1]);
  assert.deepEqual(specs.filter(s => s.startsWith("pidroid:")), ["pidroid:html"]);
  for (const internal of ["gateCall", "bindCall", "ApprovalSignal", "declareCapabilities", "hostCall", "pidroidContext", '"manual"', "checkpoint"]) {
    assert.ok(!source.includes(internal), `no approval, host or redirect code: ${internal}`);
  }
  // A copy that reaches into the bundle's internals fails the check, naming the import.
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "web-fetch-copy-"));
  fs.writeFileSync(path.join(dir, "index.ts"), 'import { gateCall } from "../../approvals.ts";\nimport { x } from "./lib.ts";\nexport const g = [gateCall, x];\n');
  fs.writeFileSync(path.join(dir, "lib.ts"), 'import { hostCall } from "some-package";\nexport const x = hostCall;\n');
  await assert.rejects(checkPublicImports(dir), e => {
    assert.match(e.message, /index\.ts imports \.\.\/\.\.\/approvals\.ts/);
    assert.match(e.message, /lib\.ts imports some-package/);
    return true;
  });
});

test("request_grant_description_ahead_only", () => {
  const { description } = m.RequestGrant.tools[0];
  assert.match(description, /ahead of time/);
  // Plan 2c (Tasks 4–6, owner answers 4 and 8): tool calls, nested ones and signal-carrying requests included,
  // ask on the card; request_grant is only for hooks and background tasks, as extensions.md says.
  assert.match(description, /hooks and background tasks/);
  assert.match(description, /CapabilityRequired/);
  assert.match(description, /their nested calls, and the requests they make with the call's signal/);
  assert.match(description, /Do not call request_grant for a tool call or to retry one/);
  assert.doesNotMatch(description, /nested call\), you may ask/);
});

/** `web_fetch` of a response of `type` holding `body`: its text, and its value checked as a script's. */
async function fetched(type, body, args = {}, status = 200, url = "https://a.example/p") {
  const tool = m.WebFetch.tools[0];
  const real = globalThis.fetch;
  globalThis.fetch = async () => {
    const res = new Response(body, { status, headers: { "content-type": type } });
    Object.defineProperty(res, "url", { value: url });
    return res;
  };
  try {
    const r = await tool.execute({ url, ...args }, {}, {});
    return { text: r.output[0].text, value: r.isError ? undefined : checkStructured(tool, r.structuredOutput) };
  } finally {
    globalThis.fetch = real;
  }
}

test("a_script_gets_the_response_and_its_body", async () => {
  const base = { status: 200, url: "https://a.example/p", contentType: "text/plain" };
  const ok = await fetched("text/plain; charset=latin1", "hello");
  assert.equal(ok.text, "HTTP 200 https://a.example/p (text/plain)\nhello\n\n[decoded as UTF-8; page declares latin1]");
  assert.deepEqual(ok.value, { ...base, bytes: 5, body: "hello", cut: false });
  assert.deepEqual((await fetched("text/plain", "no", {}, 404)).value, { ...base, status: 404, bytes: 2, body: "no", cut: false });
  // Cut at `maxBytes`, and at the output budget.
  assert.deepEqual((await fetched("text/plain", "hello", { maxBytes: 3 })).value, { ...base, bytes: 3, body: "hel", cut: true });
  const long = await fetched("text/plain", "x".repeat(100_000));
  assert.equal(long.value.cut, true);
  assert.ok(long.text.startsWith(`HTTP 200 https://a.example/p (text/plain)\n${long.value.body}\n\n[output cut`));
  assert.deepEqual((await fetched("image/png", "png!")).value, { ...base, contentType: "image/png", bytes: 4, cut: false });
  useHost({ html_text: async () => [JSON.stringify({ text: "Title", cut: true }), []] });
  const html = await fetched("text/html", "<h1>Title</h1>");
  assert.deepEqual(html.value, { ...base, contentType: "text/html", bytes: 14, body: "Title", cut: true });
});

test("a_final_url_past_the_output_budget_leaves_an_empty_body_marked_cut", async () => {
  const url = `https://a.example/${"p".repeat(100_000)}`;
  const { text, value } = await fetched("text/plain", "hello", {}, 200, url);
  assert.ok(!text.includes("hello"));
  assert.ok(text.endsWith(`\n\n[output cut at ${m.MAX_OUTPUT_BYTES / 1024} KB]`));
  assert.ok(Buffer.byteLength(text) <= m.MAX_OUTPUT_BYTES);
  assert.deepEqual(value, { status: 200, url, contentType: "text/plain", bytes: 5, body: "", cut: true });
});
