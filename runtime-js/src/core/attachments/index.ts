// The `attachments` core module (plan 1d Tasks 11, 11b): the files the user attaches in the composer, which Rust has moved
// into `/inbox/attachments/<conversation id>/<stamp>/<name>` (F2, F3; per conversation and in backups, plan 2a Task 0)
// and named in the submission. (Share-in from other apps is deferred to after v1.)
//
// `userContent` builds the user message as pi-durable's `test/examples/47-fit-images.ts` does: each image is fitted to
// the model's limits before submit with `fitImage(bytes, mime, imageLimits(model), processor)` (pi-durable README
// "Tools"; `dist/images/fit.d.ts`), which reads the real type from the bytes and decodes every image, so a damaged
// one never reaches the transcript; its notes (a resize, a conversion) go to the model. Any other file, and an image
// that cannot be prepared, becomes a path line the model can `read`. The content is
// `[{type: "text", text: [text, ...notes, ...pathLines].join("\n")}, ...imageRefs]`: each fitted image is stored as a
// reference to its path and put back into requests by `image-budget` (Task 11b).
//
// Ours (upstream has no attachment helper beyond `fitImage`): which paths are images (by extension, else by the
// first bytes, so an image with no extension is still shown), the path lines, the size cap, which keeps anything over
// one host call's bytes (`MAX_IMAGE_BYTES`) out of the QuickJS heap, and the submission's image budget
// (`SUBMISSION_IMAGE_BYTES`): each image is fitted to what is left of it (`fitImage`'s `limits` is a plain parameter),
// so one message never makes a request too large; an image past it becomes a path line with a note.
import { defineExtension, section } from "@earendil-works/pi-durable";
import type { UserInput } from "@earendil-works/pi-durable";
import type { Api, ImageContent, Model, TextContent } from "@earendil-works/pi-ai";
import type { Context } from "@earendil-works/chord/context";
import type { ExecutionEnv } from "@earendil-works/pi-durable/env";
import { fitImage } from "@earendil-works/pi-durable/images/fit";
import { imageLimits } from "@earendil-works/pi-durable/tools";
import { MAX_IMAGE_BYTES, hostImageProcessor } from "../../image-processor.ts";
import { MAX_REQUEST_IMAGE_BYTES, imageRef, remember } from "../../image-budget.ts";

/** The section's text (rendered as `<attachments>…</attachments>`). */
export const ATTACHMENTS_SECTION =
  "Files the user attaches land in /inbox/attachments/<conversation id>/ (read-only for you); read them with the read tool.";

/** The entry kind of a user input with attachments; `data.attachments` lists their paths. */
export const USER_INPUT_KIND = "pidroid.user-input";

/** Most attachments per submission (Rust checks it too). */
export const MAX_ATTACHMENTS = 8;

/** Most base64 bytes of images in one submission: one request's image budget (`image-budget.ts`), so a message's
 * images all reach its first request. */
export const SUBMISSION_IMAGE_BYTES = MAX_REQUEST_IMAGE_BYTES;

/** Below this much budget left, an image is not prepared at all (it could not fit in a useful size). */
const MIN_IMAGE_BYTES = 64 << 10;

/** Image types by file extension (HEIF and AVIF convert on Android, where the platform decodes them; the desktop refuses them). */
const IMAGE_TYPES: Record<string, string> = {
  png: "image/png",
  jpg: "image/jpeg",
  jpeg: "image/jpeg",
  gif: "image/gif",
  webp: "image/webp",
  bmp: "image/bmp",
  heic: "image/heic",
  heif: "image/heif",
  avif: "image/avif",
};

/** `path`'s image type by its extension, if any. */
export function imageTypeOf(path: string): string | undefined {
  const name = path.slice(path.lastIndexOf("/") + 1);
  const dot = name.lastIndexOf(".");
  return dot > 0 ? IMAGE_TYPES[name.slice(dot + 1).toLowerCase()] : undefined;
}

/** The `ftyp` major brands of HEIF and AVIF images (pidroid-convert-wire `heif_type`). */
const HEIF_BRANDS = new Set(["heic", "heix", "heim", "heis", "hevc", "hevx", "mif1", "msf1", "avif", "avis"]);

function startsWith(b: Uint8Array, at: number, sig: readonly number[] | string): boolean {
  const bytes = typeof sig === "string" ? [...sig].map(c => c.charCodeAt(0)) : sig;
  return b.length >= at + bytes.length && bytes.every((x, i) => b[at + i] === x);
}

/** Whether `header` (a file's first bytes) starts like a PNG, JPEG, GIF, WebP, BMP, or a HEIF/AVIF `ftyp` box. */
export function looksLikeImage(header: Uint8Array): boolean {
  const brand = String.fromCharCode(...header.subarray(8, 12));
  return (
    (startsWith(header, 4, "ftyp") && HEIF_BRANDS.has(brand)) ||
    startsWith(header, 0, [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]) ||
    startsWith(header, 0, [0xff, 0xd8, 0xff]) ||
    startsWith(header, 0, "GIF87a") ||
    startsWith(header, 0, "GIF89a") ||
    (startsWith(header, 0, "RIFF") && startsWith(header, 8, "WEBP")) ||
    startsWith(header, 0, "BM")
  );
}

/** The first `n` bytes of `path`. */
async function head(env: ExecutionEnv, path: string, n: number, context: Context): Promise<Uint8Array> {
  const opened = await env.openBinaryReader(path, undefined, context);
  if (!opened.ok) return new Uint8Array();
  try {
    const got = await opened.value.read(0, n, context);
    return got.ok ? got.value : new Uint8Array();
  } finally {
    await opened.value.close(context);
  }
}

/** A path's message: bounded, so a long path cannot carry much. */
function shown(path: string): string {
  return path.length > 300 ? `${path.slice(0, 300)}…` : path;
}

/**
 * The user message for `text` with the files at `paths` (VFS paths Rust checked), for `model`, read through `env`.
 * A file that cannot be read throws `invalid: …` (nothing is submitted).
 */
export async function userContent(
  text: string,
  paths: readonly string[],
  model: Model<Api> | undefined,
  env: ExecutionEnv,
  context: Context,
): Promise<UserInput> {
  const limits = imageLimits(model);
  let budget = SUBMISSION_IMAGE_BYTES;
  const notes: string[] = [];
  const lines: string[] = [];
  const images: TextContent[] = [];
  for (const path of paths) {
    const info = await env.fileInfo(path, context);
    if (!info.ok || info.value.kind !== "file") throw new Error(`invalid: attachment ${shown(path)} cannot be read`);
    const size = info.value.size;
    const declared = imageTypeOf(path);
    const image = declared !== undefined || (size > 0 && looksLikeImage(await head(env, path, 32, context)));
    const mime = declared ?? "application/octet-stream";
    if (image && size <= MAX_IMAGE_BYTES && budget >= MIN_IMAGE_BYTES) {
      const bytes = await env.readBinaryFile(path, context);
      if (!bytes.ok) throw new Error(`invalid: attachment ${shown(path)} cannot be read`);
      const fitted = await fitImage(bytes.value, mime, { ...limits, maxBytes: Math.min(limits.maxBytes, budget) }, hostImageProcessor);
      if (fitted.kind === "fitted") {
        budget -= fitted.image.data.length;
        // Stored as a reference; `image-budget` puts the image back into each request (Task 11b).
        remember(path, fitted.image);
        images.push(imageRef(path));
        notes.push(...fitted.notes);
        lines.push(`Attached image: ${path} (${size} bytes)`);
        continue;
      }
      notes.push(fitted.note);
    } else if (image && size > MAX_IMAGE_BYTES) {
      notes.push(`An image (${mime}) of ${size} bytes is too large to prepare for the model and was left out.`);
    } else if (image) {
      notes.push(`An image (${mime}) was left out: this message's images already use the image budget; read the file to see it.`);
    }
    lines.push(`Attached file: ${path} (${size} bytes)`);
  }
  const joined = [...(text === "" ? [] : [text]), ...notes, ...lines].join("\n");
  return [{ type: "text", text: joined }, ...images];
}

/**
 * The attachment at `path` fitted again for `model` within `maxBytes` of base64 (an `image-budget` reference missing
 * from its cache); `undefined` when it is not a readable image under `/inbox` or cannot be prepared.
 */
export async function refitAttachment(
  path: string,
  maxBytes: number,
  model: Model<Api> | undefined,
  env: ExecutionEnv,
  context: Context,
): Promise<ImageContent | undefined> {
  if (!path.startsWith("/inbox/")) return undefined;
  const info = await env.fileInfo(path, context);
  if (!info.ok || info.value.kind !== "file" || info.value.size > MAX_IMAGE_BYTES) return undefined;
  const bytes = await env.readBinaryFile(path, context);
  if (!bytes.ok) return undefined;
  const limits = imageLimits(model);
  const fitted = await fitImage(
    bytes.value,
    imageTypeOf(path) ?? "application/octet-stream",
    { ...limits, maxBytes: Math.min(limits.maxBytes, maxBytes) },
    hostImageProcessor,
  );
  return fitted.kind === "fitted" ? fitted.image : undefined;
}

export const Attachments = defineExtension({
  name: "attachments",
  sections: [section("attachments", () => ATTACHMENTS_SECTION)],
});
