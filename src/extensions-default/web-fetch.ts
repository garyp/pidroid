/**
 * web-fetch — web_fetch tool, backed by the Rust `net_fetch` command.
 *
 * The transport and enforcement both live in Rust now: an injected `netFetch`
 * capability calls the `net_fetch` Tauri command through `withApproval`, so
 * every request is gated per-origin by the same `ApprovalStore` that gates the
 * `javascript` tool's `fetch()` and filesystem writes. This extension no
 * longer shells out to curl (the bash/WASI subsystem is retired) and no longer
 * runs its own scheme check or domain allowlist — Rust owns all of that:
 *   - non-`http(s)` schemes and unparseable URLs are rejected in `net_fetch`
 *     (surface here as an error result),
 *   - the approval prompt is the per-origin platform-approval sheet
 *     (`Once` / `Session` / `Project`), keyed by WHATWG origin,
 *   - redirects are followed with a per-origin re-check.
 *
 * The tool issues a GET (its contract is a single `url` param) and returns the
 * response body (UTF-8 decoded, trimmed to 32 KB) prefixed with a short
 * metadata header — status, final URL, content-type — so the agent can see the
 * outcome, not just the body.
 *
 * API contract (verified against dist/core/extensions/types.d.ts):
 *   - pi.registerTool({ name, execute(toolCallId, params, signal, onUpdate, ctx) })
 *   - execute returns Promise<AgentToolResult<T>>: { content: [{type:"text", text}], details }
 */
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import type { AgentToolResult } from "@earendil-works/pi-agent-core";
import type { JsFetchRequest, JsFetchResponse } from "../agent/js-engine/types";

/** Body trim applied to the returned text so a large page doesn't bloat context. */
const MAX_BYTES = 32 * 1024;

interface WebFetchParams {
  url: string;
}

export interface WebFetchDeps {
  /** Issues a request through the Rust `net_fetch` command (approval-gated). */
  netFetch: (req: JsFetchRequest) => Promise<JsFetchResponse>;
}

/**
 * Structured metadata for the UI/logs. Per pi's `AgentToolResult` contract only
 * `content` reaches the model — `details` is "for logs or UI rendering" — so
 * this mirrors the agent-facing text header rather than replacing it.
 */
export interface WebFetchDetails {
  status: number;
  statusText: string;
  /** Final URL after any redirects. */
  url: string;
  contentType: string | null;
  /** The Rust 10 MB body cap was hit. */
  truncated: boolean;
  /** Raw response body size in bytes (before the 32 KB text trim). */
  bodyBytes: number;
  /** Whether the body was valid UTF-8 and returned as text. */
  isText: boolean;
  /** Whether the shown text was trimmed to the 32 KB budget. */
  bodyTrimmed: boolean;
}

interface DecodedBody {
  /** Decoded text (empty when `isText` is false). */
  text: string;
  /** The body was trimmed to the 32 KB text budget. */
  trimmed: boolean;
  /** The (possibly-trimmed) body decoded as valid UTF-8. */
  isText: boolean;
  /** Raw body size in bytes. */
  bytes: number;
}

/**
 * Decode a base64 body to UTF-8 text, trimming to MAX_BYTES *bytes* (not UTF-16
 * code units) at a UTF-8 character boundary. Returns `isText: false` when the
 * shown slice is not valid UTF-8 (binary or non-UTF-8 charset) so the caller
 * can report metadata instead of handing the agent replacement-char mojibake —
 * a text tool has no sensible way to render binary.
 */
function decodeBody(bodyBase64: string): DecodedBody {
  const binary = atob(bodyBase64);
  const raw = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) raw[i] = binary.charCodeAt(i);

  let slice = raw;
  let trimmed = false;
  if (raw.length > MAX_BYTES) {
    // Back off to a UTF-8 character boundary: a continuation byte has its top
    // two bits set to 10, so shrink the cut until the first excluded byte is a
    // lead/ASCII byte and the slice ends on a complete character. A valid UTF-8
    // character is at most 4 bytes (1 lead + up to 3 continuation), so the
    // backoff is capped at 3 steps — more continuation bytes than that means the
    // data isn't valid UTF-8, and we let the fatal decoder reject the dangling
    // sequence rather than backing off toward an empty slice (which would
    // otherwise decode as valid empty text and be mis-reported as isText:true).
    let end = MAX_BYTES;
    let steps = 0;
    while (end > 0 && steps < 3 && (raw[end]! & 0xc0) === 0x80) {
      end--;
      steps++;
    }
    slice = raw.subarray(0, end);
    trimmed = true;
  }

  try {
    const text = new TextDecoder("utf-8", { fatal: true }).decode(slice);
    return { text, trimmed, isText: true, bytes: raw.length };
  } catch {
    return { text: "", trimmed, isText: false, bytes: raw.length };
  }
}

function headerValue(headers: Array<[string, string]>, name: string): string | undefined {
  const lower = name.toLowerCase();
  return headers.find(([k]) => k.toLowerCase() === lower)?.[1];
}

export function webFetchFactory(deps: WebFetchDeps) {
  return (pi: ExtensionAPI): void => {
    pi.registerTool({
      name: "web_fetch",
      label: "Fetch Web Page",
      description:
        "Fetch the content of a URL (HTTP GET). Requires per-origin user approval. Returns the " +
        "page body (UTF-8, trimmed to 32 KB) prefixed with the HTTP status, final URL, and content-type. " +
        "Non-UTF-8/binary bodies are reported as unavailable, not returned.",
      parameters: {
        type: "object" as const,
        properties: {
          url: {
            type: "string" as const,
            description: "The URL to fetch (must be http or https)",
          },
        },
        required: ["url"],
      },
      async execute(
        _toolCallId: string,
        params: WebFetchParams,
      ): Promise<AgentToolResult<WebFetchDetails | null>> {
        const { url } = params;

        let res: JsFetchResponse;
        try {
          res = await deps.netFetch({ url, method: "GET", headers: [] });
        } catch (err) {
          // Transport failure, a bad scheme/URL rejected by Rust, or a denied
          // approval (withApproval exhausts its retry budget → throws).
          return {
            content: [{ type: "text", text: `Error fetching ${url}: ${String(err)}` }],
            details: null,
          };
        }

        const decoded = decodeBody(res.bodyBase64);
        const contentType = headerValue(res.headers, "content-type") ?? null;

        const headerLines = [`web_fetch ${res.status} ${res.statusText} — ${res.url}`];
        if (contentType) headerLines.push(`content-type: ${contentType}`);
        if (res.truncated) headerLines.push("[body truncated at the 10 MB sandbox cap]");

        const byteLabel = `${decoded.bytes} byte${decoded.bytes === 1 ? "" : "s"}`;
        const bodySection = decoded.isText
          ? decoded.text + (decoded.trimmed ? "\n\n[Response trimmed at 32 KB]" : "")
          : `[body is not UTF-8 text — ${byteLabel}` +
            (contentType ? `, content-type ${contentType}` : "") +
            "; not shown]";

        const details: WebFetchDetails = {
          status: res.status,
          statusText: res.statusText,
          url: res.url,
          contentType,
          truncated: res.truncated,
          bodyBytes: decoded.bytes,
          isText: decoded.isText,
          bodyTrimmed: decoded.trimmed,
        };

        return {
          content: [{ type: "text", text: `${headerLines.join("\n")}\n\n${bodySection}` }],
          details,
        };
      },
    } as never);
  };
}

export default webFetchFactory;
