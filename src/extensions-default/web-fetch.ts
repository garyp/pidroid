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

/** Decode a base64 body (net_fetch carries bodies as base64) to UTF-8 text. */
function decodeBody(bodyBase64: string): string {
  const binary = atob(bodyBase64);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
  return new TextDecoder().decode(bytes);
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
        "page body (UTF-8, trimmed to 32 KB) prefixed with the HTTP status, final URL, and content-type.",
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
      ): Promise<AgentToolResult<null>> {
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

        let body = decodeBody(res.bodyBase64);
        if (body.length > MAX_BYTES) {
          body = body.slice(0, MAX_BYTES) + "\n\n[Response trimmed at 32 KB]";
        }

        const contentType = headerValue(res.headers, "content-type");
        const headerLines = [`web_fetch ${res.status} ${res.statusText} — ${res.url}`];
        if (contentType) headerLines.push(`content-type: ${contentType}`);
        if (res.truncated) headerLines.push("[body truncated at the 10 MB sandbox cap]");

        return {
          content: [{ type: "text", text: `${headerLines.join("\n")}\n\n${body}` }],
          details: null,
        };
      },
    } as never);
  };
}

export default webFetchFactory;
