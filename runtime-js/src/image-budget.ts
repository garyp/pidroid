// Images in a conversation's history (plan 1d Task 11b): stored as references, sent within a per-request budget.
//
// **Stored as references.** Pi Durable stores a message's images inline, as base64, in its entries; entries are
// immutable and every request reads its whole active context into the QuickJS heap (`runtime.context()`,
// dist/harness/scheduler.js) before any hook runs, and compaction counts tokens (pi-ai `estimateMessageTokens` counts
// an image as 4,800 characters), not bytes. Measured (task-11b-report.md): a conversation of 8 MiB messages exhausted
// the 256 MiB heap at turn 26, and the runtime could not even restart on it. Upstream has no option to keep stored
// images out of the entries, so ours are never stored: an attachment's image block, and every tool result's image
// (an `afterTool` hook installed right after `fit-images`, so it sees fitted images), is replaced by a reference text
// block (`[PiDroid image: <key>]`, the key an attachment's VFS path or `tool:<nonce>:<n>:<call id>`), and the fitted image is
// kept in a small in-memory cache ([CACHE_BYTES]). A stored conversation then holds only text.
//
// **Sent within a budget.** A `beforeRequest` hook (pi-durable 1.6.1 `GenerationHooks.beforeRequest`: "Before every
// request attempt, including recovery; the result is used for that request only") puts the images back, newest first,
// while the request has at most `MAX_REQUEST_IMAGES` images and `MAX_REQUEST_IMAGE_BYTES` of base64; from the first
// image that does not fit, older ones become a placeholder giving the file's path. A reference missing from the cache
// (the runtime restarted) is fitted again from its file for attachments (`/inbox` is read-only, so the image is the
// same); a tool's image becomes the placeholder ("read the file again").
//
// Limits (Anthropic, platform.claude.com/docs/en/build-with-claude/vision "Request limits", read 2026-11-28): at most
// 100 images per request for models with a 200k-token context window (600 for others), 10 MB of base64 per image, a
// 128 MB request on the first-party API; above 20 images a stricter per-image dimension limit applies, which images
// fitted to the default 2000x2000 (`DEFAULT_IMAGE_LIMITS`) meet. Ours are lower: the runtime's CPU slice bounds how
// much a request can carry (`MAX_REQUEST_IMAGE_BYTES`), and one host call carries 32 MiB.
import { GenerationTask, ToolTask, defineExtension, hook } from "@earendil-works/pi-durable";
import type { ImageContent, Message, TextContent } from "@earendil-works/pi-ai";

/** Most images in one request (Anthropic's per-request count for 200k-context models). */
export const MAX_REQUEST_IMAGES = 100;
/**
 * Most base64 bytes of images in one request. Measured (task-11b-report.md): building and serializing a request in
 * QuickJS costs about 0.13 s of CPU per MiB of images on the desktop debug build, and a request with 17.6 MiB of
 * images ran past the runtime's 2 s CPU slice (13.2 MiB did not), so 8 MiB (about 1 s) leaves about 2x for slower
 * phones; it is also well under the 32 MiB one host call carries.
 */
export const MAX_REQUEST_IMAGE_BYTES = 8 << 20;
/** Most base64 bytes of fitted images kept in memory for references (two requests' worth). */
export const CACHE_BYTES = 2 * MAX_REQUEST_IMAGE_BYTES;

const REF_PREFIX = "[PiDroid image: ";

/** Below this much budget left, an attachment missing from the cache is not fitted again. */
const MIN_REFIT_BYTES = 64 << 10;

/** The stored stand-in for the image under `key`. */
export function imageRef(key: string): TextContent {
  return { type: "text", text: `${REF_PREFIX}${key}]` };
}

/** The key of a reference block, if `b` is one (the feed shows none of them). */
export function refKey(b: { type: string; text?: string }): string | undefined {
  return b.type === "text" && b.text?.startsWith(REF_PREFIX) && b.text.endsWith("]")
    ? b.text.slice(REF_PREFIX.length, -1)
    : undefined;
}

/** The placeholder for an image left out of a request. */
export function placeholder(path: string | undefined): string {
  return path === undefined
    ? "[An earlier image was left out of this request to keep it within the size limits.]"
    : `[An earlier image was left out of this request to keep it within the size limits: ${path}. Read the file to see it again.]`;
}

/**
 * An attachment reference's key: a path of the shape Rust's `check_attachments` enforces,
 * `/inbox/attachments/<conversation id>/<stamp>/<name>` (Task 0), nothing to normalize.
 */
const ATTACHMENT_KEY = /^\/inbox\/attachments\/[0-9]+\/[^/\0\\]+\/[^/\0\\]+$/;

/** Whether `key` is an attachment path the user message `m` recorded (its `Attached image: <path> (` lines). */
function attachmentKey(key: string, recorded: string): boolean {
  const segs = key.split("/");
  return (
    ATTACHMENT_KEY.test(key) &&
    segs.every(s => s !== "." && s !== "..") &&
    recorded.split("\n").some(line => line.startsWith(`Attached image: ${key} (`))
  );
}

/** A tool image's key: its call id (checked against the result it is on), a nonce, and its index. */
export function toolKey(callId: string, nonce: string, n: number): string {
  return `tool:${nonce}:${n}:${callId}`;
}

/** The call id a tool key names, if `key` is one. */
function toolKeyCall(key: string): string | undefined {
  const m = /^tool:[0-9a-z]+:\d+:(.+)$/.exec(key);
  return m?.[1];
}

/** A nonce per tool result, so equal call ids (in two conversations, or from a provider's counter) never collide. */
function nonce(): string {
  return `${Date.now().toString(36)}${Math.floor(Math.random() * 2 ** 48).toString(36)}`;
}

const cache = new Map<string, ImageContent>();
let cached = 0;

/** Keeps `image` for `key` (most recent last), dropping the oldest past [CACHE_BYTES]. */
export function remember(key: string, image: ImageContent): void {
  const old = cache.get(key);
  if (old) cached -= old.data.length;
  cache.delete(key);
  cache.set(key, image);
  cached += image.data.length;
  for (const [k, v] of cache) {
    if (cached <= CACHE_BYTES || k === key) break;
    cache.delete(k);
    cached -= v.data.length;
  }
}

/** Test-only: empties the cache (as a runtime restart does). */
export function forgetAll(): void {
  cache.clear();
  cached = 0;
}

/** Fits the attachment at `path` again within `maxBytes` of base64 (a cache miss); `undefined` when it cannot. */
export type Refit = (path: string, maxBytes: number) => Promise<ImageContent | undefined>;

/**
 * `messages` with references (and inline images) turned into images, newest first, while at most `maxImages` images
 * and `maxBytes` of base64 fit; from the first that does not, the rest become placeholders.
 */
export async function fitRequestImages(
  messages: readonly Message[],
  refit: Refit,
  maxImages = MAX_REQUEST_IMAGES,
  maxBytes = MAX_REQUEST_IMAGE_BYTES,
): Promise<Message[] | undefined> {
  // The path each tool result's call read (the `read` tool's `path` argument), by message index: the nearest earlier
  // assistant message with that call id, as call ids repeat across turns (pi-ai's openai-completions writes
  // `toolCall.id || ""`) and pi-durable keys tool tasks per assistant entry (`harness/generation.js` `createToolTask`).
  const resultPaths = new Map<number, string>();
  const callPaths = new Map<string, string | undefined>();
  messages.forEach((m, i) => {
    if (m.role === "assistant") {
      // A repeated id within one message is one call (upstream `readCalls` takes the first).
      const seen = new Set<string>();
      for (const c of m.content) {
        if (c.type !== "toolCall" || seen.has(c.id)) continue;
        seen.add(c.id);
        callPaths.set(c.id, typeof c.arguments?.path === "string" ? c.arguments.path : undefined);
      }
    } else if (m.role === "toolResult") {
      const p = callPaths.get(m.toolCallId);
      callPaths.delete(m.toolCallId);
      if (p !== undefined) resultPaths.set(i, p);
    }
  });
  let count = 0;
  let bytes = 0;
  let full = false;
  let changed = false;
  const out = [...messages];
  for (let i = out.length - 1; i >= 0; i--) {
    const m = out[i]!;
    if ((m.role !== "user" && m.role !== "toolResult") || typeof m.content === "string") continue;
    const content = m.content as readonly (TextContent | ImageContent)[];
    // A reference counts only where PiDroid writes them: a path the user message recorded (never its first block,
    // the user's own text), or a tool key naming this very tool result's call (M1, M2). Anything else is text.
    const recorded = m.role === "user" && content[0]?.type === "text" ? content[0].text : "";
    const validKey = (b: TextContent | ImageContent, j: number): string | undefined => {
      const k = refKey(b);
      if (k === undefined) return undefined;
      if (m.role === "user") return j > 0 && attachmentKey(k, recorded) ? k : undefined;
      return toolKeyCall(k) === m.toolCallId ? k : undefined;
    };
    if (!content.some((b, j) => b.type === "image" || validKey(b, j) !== undefined)) continue;
    const kept = [...content];
    for (let j = content.length - 1; j >= 0; j--) {
      const b = content[j]!;
      const key = validKey(b, j);
      if (b.type !== "image" && key === undefined) continue;
      const path = m.role === "user" ? key : resultPaths.get(i);
      let image: ImageContent | undefined = b.type === "image" ? b : undefined;
      if (key !== undefined && !full) {
        image = cache.get(key);
        if (image === undefined && m.role === "user" && count < maxImages && maxBytes - bytes >= MIN_REFIT_BYTES) {
          image = await refit(key, maxBytes - bytes);
        }
        if (image !== undefined) remember(key, image);
      }
      const fits = image !== undefined && !full && count < maxImages && bytes + image.data.length <= maxBytes;
      // A reference that cannot be put back (gone from the cache, undecodable) is skipped; anything else that does
      // not fit ends the images of this request.
      if (!fits && (image !== undefined || b.type === "image")) full = true;
      if (fits) {
        count++;
        bytes += image!.data.length;
      }
      if (fits && b.type === "image") continue;
      kept[j] = fits ? image! : { type: "text", text: placeholder(path) };
      changed = true;
    }
    out[i] = { ...m, content: kept } as Message;
  }
  return changed ? out : undefined;
}

/**
 * The `image-budget` extension: tool results' images stored as references (`afterTool`, after `fit-images`), and
 * [fitRequestImages] before every request, re-fitting attachments with `refit` for the request's conversation (the
 * hook's `api.conversationId`, pi-durable 1.8.0 `HookApi`), so they fit that conversation's model (plan 2g C10).
 */
export function createImageBudget(refit: (path: string, maxBytes: number, conversationId: string) => ReturnType<Refit>) {
  return defineExtension({
    name: "image-budget",
    hooks: [
      hook(ToolTask, {
        afterTool: (call, result) => {
          // Nested calls' results go to the program that made the call, not the model (as `fit-images`).
          if (call.parent !== undefined || !result.output?.some(b => b.type === "image")) return undefined;
          let n = 0;
          const once = nonce();
          const output = result.output.map(b => {
            if (b.type !== "image") return b;
            const key = toolKey(call.id, once, n++);
            remember(key, b);
            return imageRef(key);
          });
          return { ...result, output };
        },
      }),
      hook(GenerationTask, {
        beforeRequest: async ({ messages }, api) => {
          const fitted = await fitRequestImages(messages, (path, maxBytes) => refit(path, maxBytes, String(api.conversationId)));
          return fitted === undefined ? undefined : { messages: fitted };
        },
      }),
    ],
  });
}
