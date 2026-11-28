// The image budget of one model request (plan 1d Task 11b): a `beforeRequest` hook (pi-durable 1.6.1
// `dist/harness/types.d.ts` `GenerationHooks.beforeRequest`: "Before every request attempt, including recovery; the
// result is used for that request only"; `dist/harness/generation.js` runs it on the context's messages before
// streaming) that replaces the oldest image blocks with a text placeholder giving the file's path, once the request's
// images pass `MAX_REQUEST_IMAGES` or `MAX_REQUEST_IMAGE_BYTES` of base64. Without it, images accumulating in a
// conversation's history would make every later request fail: past the runtime's CPU slice while it is built, or over
// one host call's 32 MiB (Rust egress refuses it as LimitExceeded, which is not retryable). The transcript keeps every image;
// only the request leaves the old ones out.
//
// Limits (Anthropic, platform.claude.com/docs/en/build-with-claude/vision "Request limits", read 2026-11-28): at most
// 100 images per request for models with a 200k-token context window (600 for others), 10 MB of base64 per image, a
// 128 MB request on the first-party API; above 20 images a stricter per-image dimension limit applies, which images
// fitted to the default 2000x2000 (`DEFAULT_IMAGE_LIMITS`) meet. Ours are lower: the runtime's CPU slice bounds how
// much a request can carry (`MAX_REQUEST_IMAGE_BYTES`), and one host call carries 32 MiB.
//
// Upstream has no such budget (pi-durable fits each image, `createFitImagesExtension`, but not a request's total), so
// this hook is ours; it uses the upstream hook point rather than changing stored entries.
import { GenerationTask, defineExtension, hook } from "@earendil-works/pi-durable";
import type { Message } from "@earendil-works/pi-ai";

/** Most images in one request (Anthropic's per-request count for 200k-context models). */
export const MAX_REQUEST_IMAGES = 100;
/**
 * Most base64 bytes of images in one request. Measured (task-11b-report.md): building and serializing a request in
 * QuickJS costs about 0.13 s of CPU per MiB of images on the desktop debug build, and a request with 17.6 MiB of
 * images ran past the runtime's 2 s CPU slice (13.2 MiB did not), so 8 MiB (about 1 s) leaves about 2x for slower
 * phones; it is also well under the 32 MiB one host call carries.
 */
export const MAX_REQUEST_IMAGE_BYTES = 8 << 20;

type Block = { type: string; text?: string; data?: string; mimeType?: string };

/** The placeholder for an image left out of a request. */
export function placeholder(path: string | undefined): string {
  return path === undefined
    ? "[An earlier image was left out of this request to keep it within the size limits.]"
    : `[An earlier image was left out of this request to keep it within the size limits: ${path}. Read the file to see it again.]`;
}

/** The paths of a user message's images, in order: its `Attached image: <path> (<n> bytes)` lines. */
function attachedPaths(content: readonly Block[]): string[] {
  const text = content.find(b => b.type === "text")?.text ?? "";
  return [...text.matchAll(/^Attached image: (.*) \(\d+ bytes\)$/gm)].map(m => m[1]!);
}

/**
 * `messages` with the oldest images replaced by placeholders, so at most `maxImages` images and `maxBytes` of base64
 * stay (newest first); `undefined` when nothing changes.
 */
export function fitRequestImages(
  messages: readonly Message[],
  maxImages = MAX_REQUEST_IMAGES,
  maxBytes = MAX_REQUEST_IMAGE_BYTES,
): Message[] | undefined {
  // The path a tool call read, by call id (the `read` tool's `path` argument).
  const callPaths = new Map<string, string>();
  for (const m of messages) {
    if (m.role !== "assistant") continue;
    for (const c of m.content) {
      if (c.type === "toolCall" && typeof c.arguments?.path === "string") callPaths.set(c.id, c.arguments.path);
    }
  }
  let count = 0;
  let bytes = 0;
  let changed = false;
  const out = [...messages];
  for (let i = out.length - 1; i >= 0; i--) {
    const m = out[i]!;
    if ((m.role !== "user" && m.role !== "toolResult") || typeof m.content === "string") continue;
    const content = m.content as readonly Block[];
    if (!content.some(b => b.type === "image")) continue;
    const paths = m.role === "user" ? attachedPaths(content) : [];
    const imageIndex = new Map<number, number>();
    content.forEach((b, j) => b.type === "image" && imageIndex.set(j, imageIndex.size));
    const kept: Block[] = [...content];
    let left = false;
    for (let j = content.length - 1; j >= 0; j--) {
      const b = content[j]!;
      if (b.type !== "image") continue;
      const size = b.data?.length ?? 0;
      if (count < maxImages && bytes + size <= maxBytes) {
        count++;
        bytes += size;
        continue;
      }
      const path = m.role === "user" ? paths[imageIndex.get(j)!] : callPaths.get(m.toolCallId);
      kept[j] = { type: "text", text: placeholder(path) };
      left = true;
    }
    if (left) {
      out[i] = { ...m, content: kept } as Message;
      changed = true;
    }
  }
  return changed ? out : undefined;
}

/** The `image-budget` extension: [fitRequestImages] before every request. */
export const ImageBudget = defineExtension({
  name: "image-budget",
  hooks: [
    hook(GenerationTask, {
      beforeRequest: ({ messages }) => {
        const fitted = fitRequestImages(messages);
        return fitted === undefined ? undefined : { messages: fitted };
      },
    }),
  ],
});
