// src/image-budget.ts (plan 1d Task 11b): a request's images within a budget; the oldest are replaced by placeholders
// that give the file's path.
import test from "node:test";
import assert from "node:assert/strict";
import { build } from "esbuild";
import { pathToFileURL } from "node:url";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const dir = fs.mkdtempSync(path.join(os.tmpdir(), "image-budget-"));
const out = path.join(dir, "image-budget.mjs");
await build({
  entryPoints: ["src/image-budget.ts"],
  outfile: out,
  format: "esm",
  bundle: true,
  platform: "neutral",
  mainFields: ["module", "main"],
  external: ["node:*"],
});
const { fitRequestImages, placeholder, MAX_REQUEST_IMAGES, MAX_REQUEST_IMAGE_BYTES } = await import(pathToFileURL(out).href);

const image = n => ({ type: "image", data: "A".repeat(n), mimeType: "image/jpeg" });
const user = (paths, size) => ({
  role: "user",
  timestamp: 0,
  content: [
    { type: "text", text: ["look", ...paths.map(p => `Attached image: ${p} (123 bytes)`)].join("\n") },
    ...paths.map(() => image(size)),
  ],
});

test("limits_follow_anthropic_and_the_host_call", () => {
  assert.equal(MAX_REQUEST_IMAGES, 100);
  assert.ok(MAX_REQUEST_IMAGE_BYTES < 32 << 20);
});

test("within_budget_unchanged", () => {
  assert.equal(fitRequestImages([user(["/inbox/attachments/s/a.jpg"], 10)], 10, 100), undefined);
  assert.equal(fitRequestImages([{ role: "user", content: "plain", timestamp: 0 }]), undefined);
});

test("oldest_images_become_path_placeholders", () => {
  const messages = [
    user(["/inbox/attachments/1/a.jpg", "/inbox/attachments/1/b.jpg"], 40),
    { role: "assistant", content: [{ type: "toolCall", id: "t1", name: "read", arguments: { path: "/files/shot.png" } }] },
    { role: "toolResult", toolCallId: "t1", toolName: "read", isError: false, content: [{ type: "text", text: "Read image" }, image(40)], timestamp: 0 },
    user(["/inbox/attachments/2/c.jpg"], 40),
  ];
  // 100 bytes: the newest two images stay (c, the tool's), a and b go.
  const fitted = fitRequestImages(messages, 10, 100);
  assert.ok(fitted);
  assert.deepEqual(fitted[3], messages[3]);
  assert.deepEqual(fitted[2], messages[2]);
  assert.deepEqual(fitted[0].content.slice(1), [
    { type: "text", text: placeholder("/inbox/attachments/1/a.jpg") },
    { type: "text", text: placeholder("/inbox/attachments/1/b.jpg") },
  ]);
  assert.equal(fitted[0].content[0], messages[0].content[0], "the user's text stays");
  // By count: one image only; the tool result's image gives the path its call read.
  const one = fitRequestImages(messages, 1, 1 << 20);
  assert.deepEqual(one[2].content[1], { type: "text", text: placeholder("/files/shot.png") });
  assert.match(placeholder("/files/shot.png"), /\/files\/shot\.png\. Read the file to see it again\.\]$/);
  // The input is not changed.
  assert.equal(messages[0].content[1].type, "image");
});

/** Many large images over a long conversation: every request stays within the budget. */
test("many_large_images_keep_requests_bounded", () => {
  const messages = [];
  for (let i = 0; i < 40; i++) {
    messages.push(user([`/inbox/attachments/${i}/p.jpg`], 4 << 20));
    // 4 MiB each: two fit the 8 MiB budget.
    messages.push({ role: "assistant", content: [{ type: "text", text: "ok" }] });
    const fitted = fitRequestImages(messages) ?? messages;
    const images = fitted.flatMap(m => (typeof m.content === "string" ? [] : m.content)).filter(b => b.type === "image");
    assert.ok(images.length <= MAX_REQUEST_IMAGES);
    assert.ok(images.reduce((n, b) => n + b.data.length, 0) <= MAX_REQUEST_IMAGE_BYTES, `turn ${i}`);
    assert.equal(images.length, Math.min(i + 1, 2), `turn ${i}: the newest images stay`);
  }
});
