// src/image-budget.ts (plan 1d Task 11b): images stored as references and put back into each request within a
// budget, newest first; from the first that does not fit, the rest become placeholders giving the file's path.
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
const { fitRequestImages, imageRef, remember, forgetAll, placeholder, MAX_REQUEST_IMAGES, MAX_REQUEST_IMAGE_BYTES, CACHE_BYTES } =
  await import(pathToFileURL(out).href);

const image = n => ({ type: "image", data: "A".repeat(n), mimeType: "image/jpeg" });
const user = (paths) => ({
  role: "user",
  timestamp: 0,
  content: [{ type: "text", text: "look" }, ...paths.map(p => imageRef(p))],
});
const noRefit = async () => undefined;
const imagesOf = messages =>
  messages.flatMap(m => (typeof m.content === "string" ? [] : m.content)).filter(b => b.type === "image");

test("limits_follow_anthropic_and_the_host_call", () => {
  assert.equal(MAX_REQUEST_IMAGES, 100);
  assert.ok(MAX_REQUEST_IMAGE_BYTES < 32 << 20);
  assert.equal(imageRef("/inbox/a/b.jpg").text, "[PiDroid image: /inbox/a/b.jpg]");
});

test("nothing_to_do_unchanged", async () => {
  assert.equal(await fitRequestImages([{ role: "user", content: "plain", timestamp: 0 }], noRefit), undefined);
  // An inline image within the budget stays as it is.
  const inline = [{ role: "user", timestamp: 0, content: [{ type: "text", text: "x" }, image(10)] }];
  assert.equal(await fitRequestImages(inline, noRefit, 10, 100), undefined);
});

test("references_put_back_newest_first", async () => {
  forgetAll();
  remember("/inbox/attachments/1/a.jpg", image(40));
  remember("/inbox/attachments/1/b.jpg", image(40));
  remember("tool:t1:0", image(40));
  remember("/inbox/attachments/2/c.jpg", image(40));
  const messages = [
    user(["/inbox/attachments/1/a.jpg", "/inbox/attachments/1/b.jpg"]),
    { role: "assistant", content: [{ type: "toolCall", id: "t1", name: "read", arguments: { path: "/files/shot.png" } }] },
    { role: "toolResult", toolCallId: "t1", toolName: "read", isError: false, timestamp: 0, content: [{ type: "text", text: "Read image" }, imageRef("tool:t1:0")] },
    user(["/inbox/attachments/2/c.jpg"]),
  ];
  // 100 bytes: c and the tool's image (newest) fit; b does not, so a and b become placeholders.
  const fitted = await fitRequestImages(messages, noRefit, 10, 100);
  assert.deepEqual(fitted[3].content[1], image(40));
  assert.deepEqual(fitted[2].content[1], image(40));
  assert.deepEqual(fitted[0].content.slice(1), [
    { type: "text", text: placeholder("/inbox/attachments/1/a.jpg") },
    { type: "text", text: placeholder("/inbox/attachments/1/b.jpg") },
  ]);
  assert.equal(fitted[0].content[0].text, "look", "the user's text stays");
  // By count: one image; the tool result's image becomes the placeholder naming the path its call read.
  const one = await fitRequestImages(messages, noRefit, 1, 1 << 20);
  assert.deepEqual(one[2].content[1], { type: "text", text: placeholder("/files/shot.png") });
  // The stored messages are not changed.
  assert.equal(messages[3].content[1].text, "[PiDroid image: /inbox/attachments/2/c.jpg]");
});

test("cache_miss_refits_attachments_not_tool_images", async () => {
  forgetAll();
  const asked = [];
  const refit = async (p, max) => (asked.push([p, max]), image(30));
  const messages = [
    { role: "assistant", content: [{ type: "toolCall", id: "t9", name: "read", arguments: { path: "/files/x.png" } }] },
    { role: "toolResult", toolCallId: "t9", toolName: "read", isError: false, timestamp: 0, content: [imageRef("tool:t9:0")] },
    user(["/inbox/attachments/3/d.jpg"]),
  ];
  const fitted = await fitRequestImages(messages, refit, 10, 1 << 20);
  assert.deepEqual(asked, [["/inbox/attachments/3/d.jpg", 1 << 20]]);
  assert.deepEqual(fitted[2].content[1], image(30));
  assert.deepEqual(fitted[1].content[0], { type: "text", text: placeholder("/files/x.png") });
});

test("cache_is_bounded", async () => {
  forgetAll();
  for (let i = 0; i < 10; i++) remember(`tool:k${i}:0`, image(CACHE_BYTES / 4));
  // Four fit: the six oldest are gone (a tool image missing from the cache becomes a placeholder).
  const kept = [];
  for (let i = 0; i < 10; i++) {
    const m = [{ role: "toolResult", toolCallId: `k${i}`, toolName: "x", isError: false, timestamp: 0, content: [imageRef(`tool:k${i}:0`)] }];
    const f = await fitRequestImages(m, noRefit, 10, CACHE_BYTES);
    if (f[0].content[0].type === "image") kept.push(i);
  }
  assert.deepEqual(kept, [6, 7, 8, 9]);
});

/** Many large images over a long conversation: every request stays within the budget, the newest images first. */
test("many_large_images_keep_requests_bounded", async () => {
  forgetAll();
  const messages = [];
  for (let i = 0; i < 40; i++) {
    const p = `/inbox/attachments/${i}/p.jpg`;
    remember(p, image(4 << 20));
    messages.push(user([p]));
    messages.push({ role: "assistant", content: [{ type: "text", text: "ok" }] });
    const images = imagesOf((await fitRequestImages(messages, noRefit)) ?? messages);
    assert.ok(images.reduce((n, b) => n + b.data.length, 0) <= MAX_REQUEST_IMAGE_BYTES, `turn ${i}`);
    // 4 MiB each: two fit the 8 MiB budget.
    assert.equal(images.length, Math.min(i + 1, 2), `turn ${i}`);
  }
});
