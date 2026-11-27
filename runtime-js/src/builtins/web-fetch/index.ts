// The `web-fetch` built-in (plan 1d Task 8): `web_fetch` GETs one URL through the global `fetch`, which is Rust's
// egress (grants, the SSRF filter, redirects followed in Rust and re-checked on every hop), and returns the response as
// text: `HTTP <status> <final url> (<content type>)`, then the body. HTML goes through html-to-text (`html-text.ts`);
// `text/*`, JSON and XML go as-is; any other type is only counted.
//
// Why our own: pi-durable 1.6.1 ships no fetch tool (`dist/tools/index.d.ts`: read, write, edit, bash, powershell), nor
// does pi-coding-agent 1.6.1 (`dist/core/tools/`) or pi-ai (upstream-pi.md §1, "web-fetch"). The tool follows their
// shapes: `defineTool` with `replay: "safe"` and `outputLimits` (pi-durable README "Tools"), and upstream
// pi-coding-agent's `pushLine` rule for output ("keep counting but stop storing", `dist/core/tools/grep.js`), so memory
// stays bounded however large the page.
//
// Every bound is on untrusted input (F15; the lessons of Task 7): the body is read in host-call chunks (each a new CPU
// slice) and kept only up to `maxBytes`; HTML is converted in pieces of about `CHUNK_CHARS`, with a timer turn between
// pieces so each piece has a CPU slice of its own, and conversion stops once the output budget is full.
//
// The call names its tool call in `fetch` (`pidroidCall`, ruling O9), so an `Allow once` lease on this call covers the
// fetch. That lease is for the exact URL (1a Ruling B3): a redirect, even to another path on the same origin, is a new
// URL that needs its own grant, and Rust refuses it `CapabilityRequired` (no silent follow, no second card).
import { defineExtension, defineTool } from "@earendil-works/pi-durable";
import type { Context } from "@earendil-works/chord/context";
import { num, obj, opt, str } from "@earendil-works/pi-schema";
import { callOf } from "../../approvals.ts";
import { htmlTextPieces } from "./html-text.ts";

/** `maxBytes` when the call gives none, and the most it may ask for. */
export const DEFAULT_BODY_BYTES = 1024 * 1024;
export const MAX_BODY_BYTES = 4 * 1024 * 1024;
/** The tool's `outputLimits.maxBytes`. */
export const MAX_OUTPUT_BYTES = 64 * 1024;
/** pi-durable 1.6.1 `truncate.js` `DEFAULT_MAX_LINES`: Durable's line cap, which `outputLimits` keeps. */
const MAX_OUTPUT_LINES = 2000;
/** Room kept below both caps for the closing notes, so Durable's truncation never drops them. */
const NOTE_BYTES = 512;
const NOTE_LINES = 4;

/** Types whose body is text shown as-is (besides `text/*`). */
const TEXT_TYPES = new Set(["application/json", "application/xml", "application/javascript", "application/ecmascript"]);
const HTML_TYPES = new Set(["text/html", "application/xhtml+xml"]);

/** The note after output cut at the output budget. */
export const OUTPUT_CUT = `[output cut at ${MAX_OUTPUT_BYTES / 1024} KB]`;

/** The type and subtype of a `Content-Type` value, lowercased and cut to 255 characters ("" when absent). */
export function mimeType(contentType: string | null): string {
  return (contentType ?? "").split(";")[0].trim().toLowerCase().slice(0, 255);
}

/** How a body of type `mime` is shown. */
export function bodyKind(mime: string): "html" | "text" | "binary" {
  if (HTML_TYPES.has(mime)) return "html";
  const text = mime.startsWith("text/") || TEXT_TYPES.has(mime) || mime.endsWith("+json") || mime.endsWith("+xml");
  if (text) return "text";
  return "binary";
}

/** `maxBytes` as the call may have it: a whole number from 1 to `MAX_BODY_BYTES`, `DEFAULT_BODY_BYTES` when absent. */
export function bodyLimit(maxBytes: number | undefined): number {
  if (maxBytes === undefined || !Number.isFinite(maxBytes)) return DEFAULT_BODY_BYTES;
  return Math.min(MAX_BODY_BYTES, Math.max(1, Math.floor(maxBytes)));
}

/**
 * Output text within the budget Durable keeps (`MAX_OUTPUT_BYTES`, `MAX_OUTPUT_LINES`), less room for the closing
 * notes. As upstream's `pushLine`: once past the budget, nothing more is stored.
 */
export class TextBudget {
  private readonly parts: string[] = [];
  private bytes = 0;
  private lines = 0;
  /** Text was dropped past the budget. */
  cut = false;

  /** Adds `text`, as much of it as fits; returns whether there is room for more. */
  push(text: string): boolean {
    if (this.cut) return false;
    const maxBytes = MAX_OUTPUT_BYTES - NOTE_BYTES;
    const maxLines = MAX_OUTPUT_LINES - NOTE_LINES;
    let end = 0;
    for (let i = 0; i < text.length; i++) {
      const c = text.charCodeAt(i);
      // UTF-8 bytes; each half of a surrogate pair counts 2 of its 4.
      const n = c < 0x80 ? 1 : c < 0x800 ? 2 : c >= 0xd800 && c <= 0xdfff ? 2 : 3;
      if (this.bytes + n > maxBytes || (c === 10 && this.lines + 1 >= maxLines)) {
        this.cut = true;
        break;
      }
      this.bytes += n;
      if (c === 10) this.lines++;
      end = i + 1;
    }
    this.parts.push(end === text.length ? text : text.slice(0, end));
    return !this.cut;
  }

  /** The text, with `notes` after it (the budget note when text was dropped). */
  text(notes: string[]): string {
    const all = [...(this.cut ? [OUTPUT_CUT] : []), ...notes];
    const body = this.parts.join("");
    return all.length === 0 ? body : `${body}\n\n${all.join("\n")}`;
  }
}

/** Lets a timer turn pass: the next JS runs in a new CPU slice. */
function nextSlice(): Promise<void> {
  return new Promise(resolve => setTimeout(resolve, 0));
}

type Body = { data: Uint8Array; bytes: number; truncated: boolean };

/** The body's first `limit` bytes (kept only with `keep`); `bytes` read, `truncated` when the body had more. */
async function readBody(res: Response, limit: number, keep: boolean): Promise<Body> {
  const chunks: Uint8Array[] = [];
  let bytes = 0;
  let truncated = false;
  if (res.body !== null) {
    const reader = res.body.getReader();
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      const take = Math.min(value.length, limit - bytes);
      if (keep && take > 0) chunks.push(take === value.length ? value : value.subarray(0, take));
      bytes += take;
      if (take < value.length || bytes >= limit) {
        // Past the limit: whether more follows is only known by reading on, so stop and say it may be cut.
        truncated = take < value.length || !(await reader.read()).done;
        await reader.cancel().catch(() => {});
        break;
      }
    }
  }
  const data = new Uint8Array(keep ? bytes : 0);
  let at = 0;
  for (const c of chunks) {
    data.set(c, at);
    at += c.length;
  }
  return { data, bytes, truncated };
}

/** An error result with `text`, which the model can act on (`request_grant` after `CapabilityRequired`). */
function failed(text: string) {
  return { output: [{ type: "text" as const, text }], isError: true };
}

/** The message of a refused or failed fetch, as Rust gave it (`CapabilityRequired: net:…`, `SsrfBlocked: …`). */
function errorText(e: unknown): string {
  if (e instanceof Error) return e.message;
  return String(e);
}

const parameters = obj({
  url: str({ description: "The http or https URL to fetch" }),
  maxBytes: opt(
    num({
      description: `Most bytes of the response body to read (default ${DEFAULT_BODY_BYTES}, at most ${MAX_BODY_BYTES})`,
    }),
  ),
});

const webFetch = defineTool({
  name: "web_fetch",
  description:
    "Fetch a web page or other URL with HTTP GET and return its status line and body as text. " +
    "HTML is converted to plain text (only its first 512 KiB); text, JSON and XML are returned as-is; " +
    `other types are not shown. Output is truncated to ${MAX_OUTPUT_BYTES / 1024}KB. ` +
    "Each URL needs the user's approval for its origin. \"Allow once\" covers only that exact URL, so a redirect " +
    "(even to another path on the same origin) fails with CapabilityRequired: then fetch the new URL, " +
    "or ask for the origin with request_grant.",
  parameters,
  replay: "safe",
  outputLimits: { maxBytes: MAX_OUTPUT_BYTES },
  execute: async (args, _api, context: Context) => {
    const url = URL.canParse(args.url) ? new URL(args.url) : undefined;
    if (url === undefined) return failed(`Invalid URL: ${args.url}`);
    if (url.protocol !== "https:" && url.protocol !== "http:") {
      return failed(`Only http and https URLs can be fetched: ${args.url}`);
    }
    const limit = bodyLimit(args.maxBytes);
    let res: Response;
    try {
      // `pidroidCall`: the egress shim passes it to Rust as `fetch_open`'s `call`, so this call's leases count.
      const init = { method: "GET", signal: context.abortSignal, pidroidCall: callOf(context) };
      res = await fetch(url.href, init as RequestInit);
    } catch (e) {
      if (context.abortSignal?.aborted) throw e;
      return failed(errorText(e));
    }
    const mime = mimeType(res.headers.get("content-type"));
    const contentType = mime === "" ? "application/octet-stream" : mime;
    const kind = bodyKind(mime);
    let body: Body;
    try {
      body = await readBody(res, limit, kind !== "binary");
    } catch (e) {
      if (context.abortSignal?.aborted) throw e;
      return failed(errorText(e));
    }
    const out = new TextBudget();
    out.push(`HTTP ${res.status} ${res.url} (${contentType})\n`);
    const notes: string[] = [];
    if (kind === "binary") {
      out.push(`[${body.bytes} bytes of ${contentType} not shown]`);
    } else {
      const decoder = new TextDecoder();
      if (kind === "text") {
        // Only the first `MAX_OUTPUT_BYTES` bytes can fit the output budget, so only they are decoded.
        out.push(decoder.decode(body.data.subarray(0, MAX_OUTPUT_BYTES), { stream: true }));
      } else {
        const pieces = htmlTextPieces(decoder.decode(body.data));
        let first = true;
        for (let piece = pieces.next(); !piece.done; piece = pieces.next()) {
          if (piece.value !== "" && !out.push(first ? piece.value : `\n${piece.value}`)) break;
          if (piece.value !== "") first = false;
          await nextSlice();
        }
        notes.push(...pieces.notes());
      }
    }
    if (body.truncated) notes.push(`[body cut at ${limit} bytes]`);
    const details = {
      status: res.status,
      // The tool view shows it (P12).
      statusText: String(res.status),
      url: res.url,
      contentType,
      bytes: body.bytes,
      truncated: body.truncated,
    };
    return { output: [{ type: "text", text: out.text(notes) }], details };
  },
});

export const WebFetch = defineExtension({ name: "web-fetch", tools: [webFetch] });
