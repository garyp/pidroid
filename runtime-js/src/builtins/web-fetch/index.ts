// The `web-fetch` built-in (plan 1d Task 8): `web_fetch` GETs one URL through the global `fetch`, which is Rust's
// egress (grants, the SSRF filter, every redirect hop checked there), and returns the response as
// text: `HTTP <status> <final url> (<content type>)`, then the body. HTML is converted to text outside the runtime and
// the core (host call `html_text`, core/pidroid-core/src/html_text.rs: html2text in a process Rust kills after a
// deadline; Task 8b); `text/*`, JSON and XML go as-is; any other type is only counted.
//
// Why our own: pi-durable 1.6.1 ships no fetch tool (`dist/tools/index.d.ts`: read, write, edit, bash, powershell), nor
// does pi-coding-agent 1.6.1 (`dist/core/tools/`) or pi-ai (upstream-pi.md §1, "web-fetch"). The tool follows their
// shapes: `defineTool` with `replay: "safe"` and `outputLimits` (pi-durable README "Tools"), and upstream
// pi-coding-agent's `pushLine` rule for output ("keep counting but stop storing", `dist/core/tools/grep.js`), so memory
// stays bounded however large the page.
//
// Every bound is on untrusted input (F15; the lessons of Task 7): the body is read in host-call chunks (each a new CPU
// slice) and kept only up to `maxBytes`; the whole HTML body read goes to Rust, which returns at most the output budget
// (or a short error when the page is too complex to convert in time); a text body decodes only what fits the budget. No
// page content is parsed in JS.
//
// The call names its tool call in `fetch` by its `Context` (`pidroidContext`, ruling O9): the shim looks up the call's
// lease token, so an `Allow once` lease on this call covers the fetch. That lease is for the exact URL (1a Ruling B3): a
// redirect, even to another path on the same origin, is a new URL. So Rust follows no redirect here (`redirect:
// "manual"`): it returns the 3xx with a checked, absolute `Location`, and each hop is gated like the first URL
// (`gateCall`, the `beforeTool` gate's broker pass) and may park on its own card. The park is Durable's tool park
// (pi-durable 1.7.0 README "Tools that park"; `ToolPark` in `dist/harness/types.d.ts`): `{ kind: "sleep", signals,
// checkpoint }`, on the same `ApprovalSignal` the gate parks on, with the hop and the redirect count as the checkpoint.
// Once woken, `execute()` runs again from the checkpoint and Rust decides again. A hop Rust pinned to a device on the
// local network asks on a local-network card (core egress module docs). Rust still authorizes and SSRF-filters every
// hop's `fetch_open`, whatever this loop gated.
import { defineExtension, defineTool } from "@earendil-works/pi-durable";
import type { JsonValue } from "@earendil-works/chord/json";
import type { Context } from "@earendil-works/chord/context";
import { num, obj, opt, str } from "@earendil-works/pi-schema";
import { ApprovalSignal, bindCall, declareWebFetch, gateCall } from "../../approvals.ts";
import { hostCall } from "../../host.ts";

/** Most redirects one call follows, as Rust's egress (`MAX_REDIRECTS`). */
export const MAX_REDIRECTS = 10;
/** The statuses whose `Location` is a redirect hop (Rust's egress, `fetch`). */
const REDIRECT_STATUSES = new Set([301, 302, 303, 307, 308]);

/** Where the hop loop is: the URL to fetch next, and how many redirects led there. */
type Hop = { url: string; redirects: number };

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

/** Error texts are cut to this many characters. */
const MAX_ERROR_CHARS = 1024;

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

type Body = { data: Uint8Array; bytes: number; truncated: boolean };

/**
 * Reads the body's first `limit` bytes, keeping only the first `keep` of them in one buffer (each chunk is copied
 * once, into it; the rest is only counted). `bytes` read, `truncated` when the body had more than `limit`.
 */
async function readBody(res: Response, limit: number, keep: number): Promise<Body> {
  const buf = new Uint8Array(Math.min(keep, limit));
  let stored = 0;
  let bytes = 0;
  let truncated = false;
  if (res.body !== null) {
    const reader = res.body.getReader();
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      const take = Math.min(value.length, limit - bytes);
      const store = Math.min(take, buf.length - stored);
      if (store > 0) {
        buf.set(store === value.length ? value : value.subarray(0, store), stored);
        stored += store;
      }
      bytes += take;
      if (take < value.length || bytes >= limit) {
        // At the limit: whether more follows is only known by reading on.
        truncated = take < value.length || !(await reader.read()).done;
        await reader.cancel().catch(() => {});
        break;
      }
    }
  }
  return { data: buf.subarray(0, stored), bytes, truncated };
}

/** `text` cut to `MAX_ERROR_CHARS`. */
export function cutError(text: string): string {
  return text.length <= MAX_ERROR_CHARS ? text : `${text.slice(0, MAX_ERROR_CHARS)}…`;
}

/** An error result with `text` (cut), which the model can act on (another URL, or an answer for the user). */
function failed(text: string) {
  return { output: [{ type: "text" as const, text: cutError(text) }], isError: true };
}

/** The `charset` parameter of a `Content-Type` value, lowercased and unquoted ("" when absent). */
export function charsetOf(contentType: string | null): string {
  for (const part of (contentType ?? "").split(";").slice(1)) {
    const [k, v] = part.split("=", 2).map(x => x.trim());
    if (k.toLowerCase() === "charset" && v !== undefined) return v.replace(/^"|"$/g, "").toLowerCase().slice(0, 64);
  }
  return "";
}

/** The note for a body decoded as UTF-8 although its type declares `charset`, if any. */
export function charsetNote(charset: string): string | undefined {
  if (charset === "" || charset === "utf-8" || charset === "utf8") return undefined;
  return `[decoded as UTF-8; page declares ${charset}]`;
}

/** The message of a refused or failed fetch, as Rust gave it (`CapabilityRequired: net:…`, `SsrfBlocked: …`). */
function errorText(e: unknown): string {
  if (e instanceof Error) return e.message;
  return String(e);
}

/** The call's details: the response's status, final URL, type and body size. */
function detailsOf(res: Response, contentType: string, body: Body) {
  return {
    status: res.status,
    // The tool view shows it (P12).
    statusText: String(res.status),
    url: res.url,
    contentType,
    bytes: body.bytes,
    truncated: body.truncated,
  };
}

const parameters = obj({
  url: str({ description: "The http or https URL to fetch" }),
  maxBytes: opt(
    num({
      description: `Most bytes of the response body to read (default ${DEFAULT_BODY_BYTES}, at most ${MAX_BODY_BYTES})`,
    }),
  ),
});

const webFetch = defineTool<typeof parameters, JsonValue, Hop>({
  name: "web_fetch",
  description:
    "Fetch a web page or other URL with HTTP GET and return its status line and body as text. " +
    "HTML is converted to plain text; text, JSON and XML are returned as-is; " +
    `other types are not shown. Output is truncated to ${MAX_OUTPUT_BYTES / 1024}KB. ` +
    "Each page and each redirect it follows needs the user's approval, which is asked in the chat while the call " +
    "waits; they may allow that page or the whole site. A page the user denies fails with CapabilityDenied.",
  parameters,
  replay: "safe",
  outputLimits: { maxBytes: MAX_OUTPUT_BYTES },
  execute: async (args, api, context: Context) => {
    const url = URL.canParse(args.url) ? new URL(args.url) : undefined;
    if (url === undefined) return failed(`Invalid URL: ${args.url}`);
    if (url.protocol !== "https:" && url.protocol !== "http:") {
      return failed(`Only http and https URLs can be fetched: ${args.url}`);
    }
    const limit = bodyLimit(args.maxBytes);
    // Durable's nested call ids are `<callId>/<key>`: a nested call never parks on a card (Rust says `required`).
    const nested = api.callId.includes("/");
    let hop: Hop = api.checkpoint ?? { url: url.href, redirects: 0 };
    let res: Response;
    for (;;) {
      // Hop 0 of a fresh call was gated by `beforeTool` already: the same lease again, no new card.
      const requests = declareWebFetch({ url: hop.url });
      if (requests.length === 0) return failed(`Only http and https URLs can be fetched: ${hop.url}`);
      const gate = await gateCall(String(api.taskId), "web_fetch", requests, undefined, nested);
      if (gate.kind === "ask") {
        return { kind: "sleep", signals: [ApprovalSignal.key(gate.approvalId)], checkpoint: hop };
      }
      if (gate.kind === "refused") return failed(gate.text);
      bindCall(context, gate.lease);
      try {
        // `pidroidContext`: the egress shim passes the call's lease token to Rust as `fetch_open`'s `call`, so this
        // call's leases count. `manual`: Rust returns a redirect instead of following it.
        const init = { method: "GET", redirect: "manual", signal: context.abortSignal, pidroidContext: context };
        res = await fetch(hop.url, init as RequestInit);
      } catch (e) {
        if (context.abortSignal?.aborted) throw e;
        return failed(errorText(e));
      }
      const location = REDIRECT_STATUSES.has(res.status) ? res.headers.get("location") : null;
      if (location === null) break;
      // Nothing stays open while the next hop is gated (or parked).
      await res.body?.cancel().catch(() => {});
      if (hop.redirects === MAX_REDIRECTS) return failed(`more than ${MAX_REDIRECTS} redirects`);
      hop = { url: location, redirects: hop.redirects + 1 };
    }
    const header = res.headers.get("content-type");
    const mime = mimeType(header);
    const contentType = mime === "" ? "application/octet-stream" : mime;
    const kind = bodyKind(mime);
    let body: Body;
    try {
      // Only what can be shown is kept: the HTML Rust converts (all of it), the text that fits the output budget.
      body = await readBody(res, limit, kind === "html" ? limit : kind === "text" ? MAX_OUTPUT_BYTES : 0);
    } catch (e) {
      if (context.abortSignal?.aborted) throw e;
      return failed(errorText(e));
    }
    const out = new TextBudget();
    out.push(`HTTP ${res.status} ${res.url} (${contentType})\n`);
    const notes: string[] = [];
    const charset = kind === "binary" ? undefined : charsetNote(charsetOf(header));
    if (charset !== undefined) notes.push(charset);
    if (kind === "binary") {
      out.push(`[${body.bytes} bytes of ${contentType} not shown]`);
    } else {
      if (kind === "text") {
        // Only the first `MAX_OUTPUT_BYTES` bytes can fit the output budget, so only they are decoded.
        out.push(new TextDecoder().decode(body.data.subarray(0, MAX_OUTPUT_BYTES), { stream: true }));
      } else {
        // Rust converts in a separate process and returns no more than the budget can hold, or why it could not.
        const converted = await hostCall<{ text: string; cut: boolean } | { error: string }>("html_text", {
          html: body.data,
          maxBytes: MAX_OUTPUT_BYTES,
        });
        if ("error" in converted) {
          // The page is not shown: an error result the model can act on (another URL, or a smaller `maxBytes`).
          out.push(converted.error);
          return { output: [{ type: "text", text: out.text(notes) }], details: detailsOf(res, contentType, body), isError: true };
        }
        out.push(converted.text);
        if (converted.cut) out.cut = true;
      }
    }
    if (body.truncated) notes.push(`[body cut at ${limit} bytes]`);
    return { output: [{ type: "text", text: out.text(notes) }], details: detailsOf(res, contentType, body) };
  },
});

export const WebFetch = defineExtension({ name: "web-fetch", tools: [webFetch] });
