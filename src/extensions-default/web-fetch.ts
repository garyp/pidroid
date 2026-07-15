/**
 * web-fetch — web_fetch tool with per-domain confirmation.
 *
 * Per-session in-memory domain allowlist. On first access to any domain:
 * prompts via ctx.ui.select with three choices:
 *   - "Allow once": proceed without persisting to allowlist
 *   - "Allow for session": add domain to allowlist; skip prompts for remainder of session
 *   - "Deny": return error result
 *
 * Executes via pi.exec("curl", ["-s", "-L", "--max-time", "15", url]).
 * (Note: with the bash/WASI subsystem retired, pi.exec no longer has a shell
 * backend behind it — the underlying execution path is out of scope here and
 * tracked separately.)
 *
 * Security:
 *   - URL scheme validated (https/http only); non-http schemes rejected before exec
 *   - url passed as a separate argv element to pi.exec — no shell concatenation
 *   - Output trimmed to 32 KB to limit context bloat
 *
 * API contract (verified against dist/core/extensions/types.d.ts):
 *   - pi.registerTool({ name, execute(toolCallId, params, signal, onUpdate, ctx) })
 *   - pi.exec(command, args, opts?) → Promise<ExecResult { stdout, stderr, code, killed }>
 *   - ctx.ui.select(title, options) → Promise<string | undefined>
 *   - execute returns Promise<AgentToolResult<T>>: { content: [{type:"text", text}], details }
 */
import type { ExtensionAPI, ExtensionContext } from "@earendil-works/pi-coding-agent";
import type { AgentToolResult } from "@earendil-works/pi-agent-core";

const MAX_BYTES = 32 * 1024;

const SELECT_ALLOW_ONCE = "Allow once";
const SELECT_ALLOW_SESSION = "Allow for session";
const SELECT_DENY = "Deny";

interface WebFetchParams {
  url: string;
}

export function webFetchFactory(pi: ExtensionAPI): void {
  // In-memory per-session domain allowlist. Persists across calls within a
  // single worker lifecycle; resets when the worker (extension) reloads.
  const sessionAllowlist = new Set<string>();

  pi.registerTool({
    name: "web_fetch",
    label: "Fetch Web Page",
    description: "Fetch the content of a URL. Requires user approval for unfamiliar domains.",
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
      _signal: AbortSignal | undefined,
      _onUpdate: unknown,
      ctx: ExtensionContext,
    ): Promise<AgentToolResult<null>> {
      const { url } = params;

      // Validate URL scheme before any domain extraction or exec.
      let parsed: URL;
      try {
        parsed = new URL(url);
      } catch {
        return {
          content: [{ type: "text", text: "Invalid URL: could not parse the provided URL." }],
          details: null,
        };
      }
      if (parsed.protocol !== "https:" && parsed.protocol !== "http:") {
        return {
          content: [
            {
              type: "text",
              text: `Refused: only http/https URLs are allowed (got ${parsed.protocol}).`,
            },
          ],
          details: null,
        };
      }

      const domain = parsed.hostname;

      if (!sessionAllowlist.has(domain)) {
        const choice = await ctx.ui.select(
          `Allow web fetch from ${domain}?`,
          [SELECT_ALLOW_ONCE, SELECT_ALLOW_SESSION, SELECT_DENY],
        );
        // Treat undefined (dialog dismissed) the same as Deny.
        if (!choice || choice === SELECT_DENY) {
          return {
            content: [
              {
                type: "text",
                text: `Error: User denied web fetch for ${domain}.`,
              },
            ],
            details: null,
          };
        }
        if (choice === SELECT_ALLOW_SESSION) {
          sessionAllowlist.add(domain);
        }
        // SELECT_ALLOW_ONCE — proceed without persisting to allowlist
      }

      let stdout: string;
      try {
        const result = await pi.exec("curl", ["-s", "-L", "--max-time", "15", url]);
        stdout = result.stdout;
        if (result.code !== 0 && stdout.length === 0) {
          return {
            content: [
              {
                type: "text",
                text: `Error fetching ${url}: curl exited with code ${result.code}. ${result.stderr}`.trim(),
              },
            ],
            details: null,
          };
        }
      } catch (err) {
        return {
          content: [{ type: "text", text: `Error fetching ${url}: ${String(err)}` }],
          details: null,
        };
      }

      let text = stdout;
      if (text.length > MAX_BYTES) {
        text = text.slice(0, MAX_BYTES) + "\n\n[Response trimmed at 32 KB]";
      }

      return {
        content: [{ type: "text", text }],
        details: null,
      };
    },
  } as never);
}

export default webFetchFactory;
