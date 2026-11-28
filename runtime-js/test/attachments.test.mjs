// src/builtins/attachments: the user message for a submission with attachments (plan 1d Task 11): images fitted by
// pi-durable's `fitImage` through the host processor (`image_prepare`), other files as path lines; and fs-tools'
// bounded reads (`boundedEnv`).
import test from "node:test";
import assert from "node:assert/strict";
import { build } from "esbuild";
import { pathToFileURL } from "node:url";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { installFakeHost, useHost } from "./fake-host.mjs";

const dir = fs.mkdtempSync(path.join(os.tmpdir(), "attachments-"));
const out = path.join(dir, "attachments.mjs");
await build({
  stdin: {
    contents:
      'export * from "./src/builtins/attachments/index.ts";\n' +
      'export { boundedEnv } from "./src/builtins/fs-tools/index.ts";\n' +
      'export { MAX_IMAGE_BYTES } from "./src/image-processor.ts";\n',
    resolveDir: ".",
    sourcefile: "attachments-test.ts",
    loader: "ts",
  },
  outfile: out,
  format: "esm",
  bundle: true,
  platform: "neutral",
  mainFields: ["module", "main"],
  // pi-durable's tools and fit modules pull in the env (no Node built-ins at runtime here).
  external: ["node:*"],
});
installFakeHost();
const { userContent, looksLikeImage, imageTypeOf, ATTACHMENTS_SECTION, SUBMISSION_IMAGE_BYTES, boundedEnv, MAX_IMAGE_BYTES } = await import(
  pathToFileURL(out).href
);

const PNG = Uint8Array.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1]);
const PDF = new TextEncoder().encode("%PDF-1.7 not an image");

/** A fake `image_prepare` answering `reply` and recording each call's JSON. */
function fakeHost(reply) {
  const calls = [];
  useHost({
    image_prepare: async (json, bufs) => {
      calls.push({ args: JSON.parse(json), bytes: bufs[0] });
      return [JSON.stringify(reply), []];
    },
  });
  return calls;
}

/** An environment holding `files` (path -> bytes, or a number: a file that large whose bytes are never read). */
function fakeEnv(files) {
  const reads = [];
  return {
    reads,
    async fileInfo(p) {
      const f = files[p];
      if (f === undefined) return { ok: false, error: { code: "not_found", message: p } };
      return { ok: true, value: { name: p, path: p, kind: "file", size: typeof f === "number" ? f : f.length, mtimeMs: 0 } };
    },
    async readBinaryFile(p) {
      reads.push(p);
      return { ok: true, value: files[p] };
    },
    async openBinaryReader(p) {
      const f = files[p];
      return {
        ok: true,
        value: {
          read: async (o, n) => ({ ok: true, value: f.subarray(o, o + n) }),
          close: async () => {},
        },
      };
    },
  };
}

const RESIZED = {
  data: "QUJD",
  mimeType: "image/jpeg",
  resized: { from: { width: 4000, height: 3000 }, to: { width: 2000, height: 1500 } },
};

test("image_fitted_with_notes_and_path", async () => {
  const calls = fakeHost(RESIZED);
  const env = fakeEnv({ "/inbox/attachments/2/s/photo.jpg": PNG });
  const content = await userContent("what is this", ["/inbox/attachments/2/s/photo.jpg"], undefined, env, {});
  assert.equal(content.length, 2);
  // Stored as a reference to the path; `image-budget` puts the fitted image back into requests.
  assert.deepEqual(content[1], { type: "text", text: "[PiDroid image: /inbox/attachments/2/s/photo.jpg]" });
  const text = content[0].text;
  assert.match(text, /^what is this\n/);
  assert.match(text, /Resized from 4000x3000 to 2000x1500\. Multiply coordinates by 2\.00/);
  assert.match(text, /Attached image: \/inbox\/attachments\/2\/s\/photo\.jpg \(24 bytes\)$/);
  // The type is read from the bytes (fitImage), and the default limits go to the host.
  assert.equal(calls.length, 1);
  assert.equal(calls[0].args.mimeType, "image/png");
  assert.deepEqual(calls[0].args.limits, { maxWidth: 2000, maxHeight: 2000, maxBytes: 4.5 * 1024 * 1024 });
});

test("damaged_image_is_a_path_line", async () => {
  fakeHost({});
  const env = fakeEnv({ "/inbox/attachments/2/s/bad.png": PNG });
  const content = await userContent("", ["/inbox/attachments/2/s/bad.png"], undefined, env, {});
  assert.equal(content.length, 1);
  assert.equal(
    content[0].text,
    "An image (image/png) cannot be prepared for the model and was left out.\nAttached file: /inbox/attachments/2/s/bad.png (24 bytes)",
  );
});

test("file_and_unnamed_image", async () => {
  const calls = fakeHost({ data: "QUJD", mimeType: "image/png" });
  const env = fakeEnv({ "/inbox/attachments/2/s/doc.pdf": PDF, "/inbox/attachments/2/s/picture": PNG });
  const content = await userContent("look", ["/inbox/attachments/2/s/doc.pdf", "/inbox/attachments/2/s/picture"], undefined, env, {});
  assert.equal(content.length, 2, "the PNG without an extension is still an image");
  assert.equal(
    content[0].text,
    "look\nAttached file: /inbox/attachments/2/s/doc.pdf (21 bytes)\nAttached image: /inbox/attachments/2/s/picture (24 bytes)",
  );
  assert.equal(calls.length, 1);
  assert.deepEqual(env.reads, ["/inbox/attachments/2/s/picture"], "the PDF is never read whole");
});

test("too_large_image_never_read", async () => {
  const calls = fakeHost(RESIZED);
  const env = fakeEnv({ "/inbox/attachments/2/s/huge.png": MAX_IMAGE_BYTES + 1 });
  const content = await userContent("x", ["/inbox/attachments/2/s/huge.png"], undefined, env, {});
  assert.equal(content.length, 1);
  assert.match(content[0].text, /too large to prepare/);
  assert.match(content[0].text, /Attached file: \/inbox\/attachments\/2\/s\/huge\.png/);
  assert.equal(calls.length, 0);
  assert.deepEqual(env.reads, []);
});

test("refusal_reason_in_the_note", async () => {
  fakeHost({ error: "image/heic images cannot be converted on this device" });
  const env = fakeEnv({ "/inbox/attachments/2/s/p.heic": PNG });
  const content = await userContent("", ["/inbox/attachments/2/s/p.heic"], undefined, env, {});
  assert.equal(
    content[0].text,
    "An image (image/heic) cannot be prepared for the model and was left out: image/heic images cannot be converted on this device.\n" +
      "Attached file: /inbox/attachments/2/s/p.heic (24 bytes)",
  );
});

/** Each image is fitted to what is left of the submission's budget; past it, a path line with a note. */
test("submission_image_budget", async () => {
  const big = "A".repeat(3 << 20);
  const calls = fakeHost({ data: big, mimeType: "image/jpeg" });
  const files = {};
  const paths = [];
  for (let i = 0; i < 4; i++) {
    files[`/inbox/attachments/2/s/${i}.jpg`] = PNG;
    paths.push(`/inbox/attachments/2/s/${i}.jpg`);
  }
  const content = await userContent("four", paths, undefined, fakeEnv(files), {});
  // 8 MiB: two 3 MiB images, the third asked for at most the 2 MiB left (the fake ignores it),
  // the fourth not prepared at all.
  assert.equal(SUBMISSION_IMAGE_BYTES, 8 << 20);
  assert.deepEqual(
    calls.map(c => c.args.limits.maxBytes),
    [4.5 * 1024 * 1024, 4.5 * 1024 * 1024, 2 << 20],
  );
  assert.equal(content.length, 1 + 3);
  assert.match(content[0].text, /left out: this message's images already use the image budget/);
  assert.match(content[0].text, /Attached file: \/inbox\/attachments\/2\/s\/3\.jpg/);
});

test("missing_attachment_throws_invalid", async () => {
  fakeHost(RESIZED);
  await assert.rejects(userContent("x", ["/inbox/attachments/2/s/gone"], undefined, fakeEnv({}), {}), /^Error: invalid: /);
});

test("types_and_section", () => {
  assert.equal(imageTypeOf("/inbox/a/b/x.JPG"), "image/jpeg");
  assert.equal(imageTypeOf("/inbox/a/b/x.heic"), "image/heic");
  assert.equal(imageTypeOf("/inbox/a/b/x.pdf"), undefined);
  assert.equal(imageTypeOf("/inbox/a/b/.png"), undefined);
  assert.ok(looksLikeImage(PNG));
  assert.ok(!looksLikeImage(PDF));
  const ftyp = brand => Uint8Array.from([0, 0, 0, 0x18, ...new TextEncoder().encode(`ftyp${brand}`)]);
  assert.ok(looksLikeImage(ftyp("heic")) && looksLikeImage(ftyp("avif")), "HEIF/AVIF without an extension");
  assert.ok(!looksLikeImage(ftyp("isom")), "an MP4 video");
  assert.equal(
    ATTACHMENTS_SECTION,
    "Files the user attaches land in /inbox/attachments/<conversation id>/ (read-only for you); read them with the read tool.",
  );
});

test("bounded_reads", async () => {
  const seen = [];
  const env = {
    marker: 1,
    async openBinaryReader(p) {
      return { ok: true, value: { read: async (o, n) => (seen.push(n), { ok: true, value: new Uint8Array(0) }), close: async () => {} } };
    },
  };
  const bounded = boundedEnv(env);
  assert.equal(bounded.marker, 1, "everything else is the env's own");
  const reader = (await bounded.openBinaryReader("/files/x.png")).value;
  assert.ok((await reader.read(0, 64 * 1024)).ok);
  const big = await reader.read(0, MAX_IMAGE_BYTES + 1);
  assert.equal(big.ok, false);
  assert.match(big.error.message, /^LimitExceeded: /);
  assert.deepEqual(seen, [64 * 1024], "the large read never reaches the env");
});
