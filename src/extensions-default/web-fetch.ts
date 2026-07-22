/**
 * web-fetch — web_fetch tool, backed by the Rust streaming net_fetch commands.
 *
 * The transport and enforcement both live in Rust now: `pi.fetch` (the
 * host-mediated buffered fetch exposed by wrapPiForExtension when the
 * `network` capability is granted — net-host-api's `fetchBuffered` under the
 * hood) drains the `net_fetch_open`/`net_fetch_read`/`net_fetch_abort`
 * streaming path through `withApproval`, so every request is gated per-origin
 * by the same `ApprovalStore` that gates the `javascript` tool's `fetch()` and
 * filesystem writes. This extension declares the `network` capability (see
 * worker.ts's built-in list) to get `pi.fetch` at all — dogfooding the same
 * capability gate a user-authored extension would go through. This extension
 * no longer shells out to curl (the bash/WASI subsystem is retired) and no
 * longer runs its own scheme check or domain allowlist — Rust owns all of
 * that:
 *   - non-`http(s)` schemes and unparseable URLs are rejected in net_fetch_open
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
import type { JsFetchRequestMeta, JsFetchResult } from "../agent/js-engine/types";

/**
 * Max characters of body text returned so a large page doesn't bloat context.
 * A character (context/token) budget, not a wire-byte budget — the raw IPC
 * size the model never sees is irrelevant; the decoded string length is.
 */
const MAX_CHARS = 32 * 1024;

interface WebFetchParams {
  url: string;
}

// pi.fetch is only present on the ExtensionAPI passed in when the `network`
// capability is granted (wrapPiForExtension). Narrow ExtensionAPI's plain
// (no-`fetch`) type with the field this extension actually needs; declaring
// the `network` capability in worker.ts's built-in list is what makes it
// exist at runtime.
type ExtensionAPIWithFetch = ExtensionAPI & {
  fetch: (req: JsFetchRequestMeta) => Promise<JsFetchResult>;
};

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
  /** The 10 MB fetchBuffered drain cap (WEB_FETCH_BUFFER_CAP_BYTES) was hit. */
  truncated: boolean;
  /** Raw response body size in bytes (before the 32K-character text trim). */
  bodyBytes: number;
  /** Whether the body was valid UTF-8 and returned as text. */
  isText: boolean;
  /** Whether the shown text was trimmed to the 32K-character budget. */
  bodyTrimmed: boolean;
}

interface DecodedBody {
  /** Decoded text (empty when `isText` is false). */
  text: string;
  /** The text was trimmed to the MAX_CHARS budget. */
  trimmed: boolean;
  /** The body decoded as valid UTF-8. */
  isText: boolean;
  /** Raw body size in bytes. */
  bytes: number;
}

/**
 * Decode the raw response body to UTF-8 text and trim to MAX_CHARS characters.
 * Returns `isText: false` when the body is not valid UTF-8 (binary or a
 * non-UTF-8 charset) so the caller reports metadata instead of handing the
 * agent replacement-char mojibake — a text tool has no sensible way to render
 * binary.
 */
function decodeBody(raw: Uint8Array): DecodedBody {
  let text: string;
  try {
    // fatal → reject genuinely non-UTF-8 (binary) data. stream: true → a final
    // multibyte sequence left dangling by the 10 MB fetchBuffered drain cap is
    // retained rather than erroring; we never flush, so the partial trailing
    // char is simply dropped instead of failing the whole (valid) body.
    text = new TextDecoder("utf-8", { fatal: true }).decode(raw, { stream: true });
  } catch {
    return { text: "", trimmed: false, isText: false, bytes: raw.length };
  }

  let trimmed = false;
  if (text.length > MAX_CHARS) {
    text = text.slice(0, MAX_CHARS);
    // Don't leave a lone high surrogate if the cut fell between a surrogate pair.
    if (/[\ud800-\udbff]$/.test(text)) text = text.slice(0, -1);
    trimmed = true;
  }
  return { text, trimmed, isText: true, bytes: raw.length };
}

function headerValue(headers: Array<[string, string]>, name: string): string | undefined {
  const lower = name.toLowerCase();
  return headers.find(([k]) => k.toLowerCase() === lower)?.[1];
}

export function webFetchFactory() {
  return (pi: ExtensionAPI): void => {
    pi.registerTool({
      name: "web_fetch",
      label: "Fetch Web Page",
      description:
        "Fetch the content of a URL (HTTP GET). Requires per-origin user approval. Returns the " +
        "page body (UTF-8, trimmed to 32K characters) prefixed with the HTTP status, final URL, and content-type. " +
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

        let res: JsFetchResult;
        try {
          res = await (pi as ExtensionAPIWithFetch).fetch({ url, method: "GET", headers: [], hasBody: false });
        } catch (err) {
          // Transport failure, a bad scheme/URL rejected by Rust, or a denied
          // approval (withApproval exhausts its retry budget → throws).
          return {
            content: [{ type: "text", text: `Error fetching ${url}: ${String(err)}` }],
            details: null,
          };
        }

        const { meta } = res;
        const decoded = decodeBody(res.body);
        const contentType = headerValue(meta.headers, "content-type") ?? null;

        const headerLines = [`web_fetch ${meta.status} ${meta.statusText} — ${meta.url}`];
        if (contentType) headerLines.push(`content-type: ${contentType}`);
        if (meta.truncated) headerLines.push("[body truncated at the 10 MB sandbox cap]");

        const byteLabel = `${decoded.bytes} byte${decoded.bytes === 1 ? "" : "s"}`;
        const bodySection = decoded.isText
          ? decoded.text + (decoded.trimmed ? "\n\n[Response trimmed at 32K characters]" : "")
          : `[body is not UTF-8 text — ${byteLabel}` +
            (contentType ? `, content-type ${contentType}` : "") +
            "; not shown]";

        const details: WebFetchDetails = {
          status: meta.status,
          statusText: meta.statusText,
          url: meta.url,
          contentType,
          truncated: meta.truncated,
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
