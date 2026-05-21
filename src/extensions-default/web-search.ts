/**
 * web-search — web_search tool backed by a configurable provider.
 *
 * Supported providers: "exa" | "tavily" | "brave" (default: "exa").
 *
 * API key strategy: Option 4 — `apiKey` is accepted as a tool parameter.
 * No credential API exists on ExtensionAPI in Phase 10. When apiKey is absent,
 * a helpful error message is returned so the agent can inform the user.
 * A future phase can add `pi.getCredential(key)` when the extension API gains
 * that capability.
 *
 * Results are formatted as a numbered markdown list: title, URL, optional snippet.
 *
 * API contract (verified against dist/core/extensions/types.d.ts and web-fetch.ts):
 *   - pi.registerTool({ name, label, description, parameters, execute(toolCallId, params, signal, onUpdate, ctx) })
 *   - pi.exec(command, args, opts?) → Promise<ExecResult { stdout, stderr, code, killed }>
 *   - execute returns Promise<AgentToolResult<T>>: { content: [{type:"text", text}], details }
 */
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import type { AgentToolResult } from "@earendil-works/pi-agent-core";

type SearchProvider = "exa" | "tavily" | "brave";

interface WebSearchParams {
  query: string;
  provider?: SearchProvider;
  apiKey?: string;
}

interface SearchResult {
  title: string;
  url: string;
  snippet?: string;
}

/**
 * Build curl argv for the given provider. Returns [command, args[]] so the
 * caller can pass them as separate arguments to pi.exec — no shell interpolation.
 */
function buildCurlArgs(
  provider: SearchProvider,
  query: string,
  apiKey: string,
): [string, string[]] {
  switch (provider) {
    case "exa": {
      const body = JSON.stringify({ query, numResults: 5, contents: { text: { maxCharacters: 500 } } });
      return [
        "curl",
        [
          "-s", "-X", "POST",
          "-H", "Content-Type: application/json",
          "-H", `x-api-key: ${apiKey}`,
          "-d", body,
          "https://api.exa.ai/search",
        ],
      ];
    }
    case "tavily": {
      const body = JSON.stringify({ api_key: apiKey, query, search_depth: "basic", max_results: 5 });
      return [
        "curl",
        [
          "-s", "-X", "POST",
          "-H", "Content-Type: application/json",
          "-d", body,
          "https://api.tavily.com/search",
        ],
      ];
    }
    case "brave": {
      const url = `https://api.search.brave.com/res/v1/web/search?q=${encodeURIComponent(query)}&count=5`;
      return [
        "curl",
        [
          "-s",
          "-H", "Accept: application/json",
          "-H", `X-Subscription-Token: ${apiKey}`,
          url,
        ],
      ];
    }
  }
}

function parseResults(provider: SearchProvider, raw: string): SearchResult[] {
  try {
    const json = JSON.parse(raw) as Record<string, unknown>;
    if (provider === "exa") {
      const items = (json["results"] ?? []) as Array<{ title?: string; url?: string; text?: string }>;
      return items.map((r) => ({ title: r.title ?? "", url: r.url ?? "", snippet: r.text }));
    }
    if (provider === "tavily") {
      const items = (json["results"] ?? []) as Array<{ title?: string; url?: string; content?: string }>;
      return items.map((r) => ({ title: r.title ?? "", url: r.url ?? "", snippet: r.content }));
    }
    if (provider === "brave") {
      const web = (
        json["web"] as { results?: Array<{ title?: string; url?: string; description?: string }> } | undefined
      )?.results ?? [];
      return web.map((r) => ({ title: r.title ?? "", url: r.url ?? "", snippet: r.description }));
    }
  } catch {
    // Intentional: return empty on malformed JSON; caller surfaces "No results found."
  }
  return [];
}

function formatResults(results: SearchResult[]): string {
  if (results.length === 0) return "No results found.";
  return results
    .map(
      (r, i) =>
        `${i + 1}. **${r.title}**\n   ${r.url}${r.snippet ? `\n   ${r.snippet}` : ""}`,
    )
    .join("\n\n");
}

export function webSearchFactory(pi: ExtensionAPI): void {
  pi.registerTool({
    name: "web_search",
    label: "Web Search",
    description: [
      "Search the web using Exa, Tavily, or Brave.",
      "Parameters:",
      "  query    — the search query (required)",
      "  provider — search provider: exa (default), tavily, or brave",
      "  apiKey   — provider API key (required; no credential storage in Phase 10)",
      "If apiKey is not provided, the tool returns an error with setup instructions.",
    ].join("\n"),
    parameters: {
      type: "object" as const,
      properties: {
        query: {
          type: "string" as const,
          description: "The search query",
        },
        provider: {
          type: "string" as const,
          enum: ["exa", "tavily", "brave"],
          description: 'Search provider: "exa" (default), "tavily", or "brave"',
        },
        apiKey: {
          type: "string" as const,
          description: [
            "API key for the search provider.",
            "Exa: from https://exa.ai — set EXA_API_KEY.",
            "Tavily: from https://tavily.com — set TAVILY_API_KEY.",
            "Brave: from https://brave.com/search/api — set BRAVE_API_KEY.",
          ].join(" "),
        },
      },
      required: ["query"],
    },
    async execute(
      _toolCallId: string,
      params: WebSearchParams,
      _signal: AbortSignal | undefined,
      _onUpdate: unknown,
      _ctx: unknown,
    ): Promise<AgentToolResult<null>> {
      const { query, provider = "exa", apiKey } = params;

      if (!apiKey) {
        const envVar =
          provider === "exa" ? "EXA_API_KEY" : provider === "tavily" ? "TAVILY_API_KEY" : "BRAVE_API_KEY";
        return {
          content: [
            {
              type: "text",
              text: `web_search: apiKey parameter is required. Obtain a ${provider} API key (env ${envVar}) and pass it as the apiKey argument.`,
            },
          ],
          details: null,
        };
      }

      const [cmd, args] = buildCurlArgs(provider, query, apiKey);

      let stdout: string;
      try {
        const result = await pi.exec(cmd, args);
        if (result.code !== 0 && result.stdout.length === 0) {
          return {
            content: [
              {
                type: "text",
                text: `Error: curl exited with code ${result.code}. ${result.stderr}`.trim(),
              },
            ],
            details: null,
          };
        }
        stdout = result.stdout;
      } catch (err) {
        return {
          content: [{ type: "text", text: `Error: web_search failed: ${String(err)}` }],
          details: null,
        };
      }

      const results = parseResults(provider, stdout);
      const text = formatResults(results);
      return {
        content: [{ type: "text", text }],
        details: null,
      };
    },
  } as never);
}

export default webSearchFactory;
