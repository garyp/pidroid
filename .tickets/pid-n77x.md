---
id: pid-n77x
status: closed
deps: []
links: [pid-jlkp]
created: 2026-12-16T10:40:10Z
type: task
priority: 3
parent: pid-0bg8
tags: [ext-providers, tinfoil, spike]
---
# Spike: Tinfoil private web search as a tool

Can the 'websearch' entry (type tool, endpoints /v1/chat/completions and /v1/responses, USD 0.05 per request) be exposed to the agent as a search tool? Owner request 2026-12-16. Tinfoil lists it in /v1/models (recorded in runtime-js/test/fixtures/tinfoil/models.json); the Tinfoil provider (runtime-js/src/builtins/tinfoil/provider.ts) lists only chat models today. Requests must go through the enclave client (enclave.ts) so the body is sealed to the attested enclave, and egress allows only Tinfoil's inference origin. Check pi-ai and Pi Durable for an existing type or pattern first, and say in the findings what upstream offers. Questions: how a search request and its results are shaped; whether it is a tool a chat model calls or a model PiDroid calls itself; cost and budget (policy/budget.rs) handling; how it would be offered (built-in tool, extension tool, or code-mode API).

## Acceptance Criteria

A written feasibility finding (what the API does, how to expose it, cost, risks) and a follow-up ticket to build it, or a reason not to.


## Findings (2026-12-16)

Sources: docs.tinfoil.sh/guides/web-search.md and /guides/mcp-websearch.md; Tinfoil's `/v1/models` entry `websearch`
(runtime-js/test/fixtures/tinfoil/models.json); pi-ai 1.8.0 (README, `dist/types.d.ts`, `dist/api/openai-completions.js`);
`tinfoil` 2.1.0 (the latest on npm).

**What upstream offers.** pi-ai has no web-search concept: no tool type, no model type, and its OpenAI chat parser ignores
`annotations`. It does let a provider edit the request body (`onPayload`, called with the payload and the model). Pi
Durable gives an extension tools (`defineExtension({ tools })`), as `tinfoil_status` already does.

**What the API is.** The `websearch` entry of `/v1/models` (type `tool`, USD 0.05 per request, `tool_calling: false`) is not a
model that is called. Tinfoil's docs describe two ways in, both backed by one enclave service (Exa search, ZDR, plus
Context.dev page fetch):

1. *Built into a chat request.* Add `web_search_options: {}` to `/v1/chat/completions` (or a `{type:"web_search"}` tool to
   `/v1/responses`). The enclave runs the whole search loop and the answer comes back as a normal completion, with
   citations as inline markdown links and `url_citation` annotations. The agent never sees a tool call. The fee is
   USD 0.05 once per request that actually searched, on top of tokens (`X-Tinfoil-Usage-Metrics` reports it). Options:
   `search_context_size`, `filters.allowed_domains`, `category`, dates, `user_location.approximate.country`.
2. *The MCP server directly.* `POST https://websearch.tinfoil.sh/mcp` (MCP Streamable HTTP, bearer = the Tinfoil key)
   exposes two tools: `search` (query up to about 400 chars, `max_results` 1-30, `content_mode`, domain and date filters,
   `category`) and `fetch` (up to 20 URLs per call, 50,000 characters per page by default). Results are structured JSON:
   `{title, url, content, published_date, author, injection_check}` plus a `pii_masked` / `redacted_query` report and a
   prompt-injection summary. PII masking of the query and prompt-injection screening of results and pages run by default
   (`X-Tinfoil-Tool-PII-Check` and sibling headers override them).

**Verified here (2026-12-16, with the host allowed for this session).** PiDroid's own enclave stack (`tinfoil` 2.1.0, the EHBP
transport that `enclave.ts` uses) verifies `websearch.tinfoil.sh` against the repo pin `tinfoilsh/confidential-websearch`
(`eitherPin`, `configRepo` = that repo) and seals a request to `/mcp`; the enclave answered a dummy key with 401. The
node default (TLS-pinning) transport failed only because it bypasses the proxy; the app uses EHBP.

**Not verified.** No Tinfoil key was available, so no real `search` or `fetch` call, no response shape beyond the docs, and no
price for a direct MCP call (the docs state USD 0.05 only for the chat-request form; they call the privacy-filter requests
"billable" and say nothing else about MCP billing).

**Answers to the ticket's questions.**
- *A tool the chat model calls, or a model PiDroid calls itself?* Both exist, and they are different features. Option 1 is a
  request flag: only Tinfoil chat models, invisible to PiDroid's tool loop, grants and activity log (the query is never seen
  outside the sealed request). Option 2 is a normal tool: any model the user picks can call it, each call is a PiDroid tool
  call with its arguments and result in the transcript, and the existing approval and policy machinery can see it.
- *Cost and budget.* The model budget counts requests and bytes on model routes, not dollars
  (extension-providers design, "Models, lifecycle and the budget"), so it cannot cap spend on the USD 0.05 fee. Whether calls to
  `websearch.tinfoil.sh` count against the model budget depends on whether that origin becomes a model route of the
  provider; to be decided in the build ticket.
- *How to offer it.* As an extension tool of the `tinfoil` built-in (`web_search`, `web_fetch`), through a second enclave
  client for `websearch.tinfoil.sh` that shares the key and `tinfoilFetch` tagging. Not as a built-in tool, not as a code-mode
  API (it can be called from code mode once it is a tool, as any tool can), and not as a generic MCP server entry: the MCP
  client path would reach the host over plain TLS without verifying the enclave, which is the property the user picks Tinfoil
  for.

**Risks.**
- Search results and fetched pages are untrusted text that reaches the agent. Tinfoil's classifier drops obvious injections,
  but it is not a guarantee; the tool must label results as untrusted data and `fetch` should stay off unless asked for.
- The query itself is the leak: PII masking is best effort and covers queries, not the URLs given to `fetch`.
- `websearch.tinfoil.sh` is a second origin for the provider (manifest `origins` and `key.origins`); the install card and
  egress rules must show it. Spec line 38 says declared origins get no per-request `net:` cards, so whether a search should
  ask the user first is a policy decision for the owner.
- Without a key the tool cannot work; it should appear only when a Tinfoil key is stored.
- Citations: with option 2 the tool result carries URLs and titles, so the model can cite them; nothing is lost to pi-ai
  ignoring `annotations`.

**Recommendation.** Build option 2 (tool through the attested MCP server). Option 1 is cheaper to build (one `onPayload`
edit and a toggle) but only works with Tinfoil models, hides the search from the tool loop, and cannot be limited or
reviewed per call. If a quick "search" switch for Tinfoil models is wanted later, add it as a separate ticket; it would
need a per-conversation setting, since pi-ai's options carry no custom field.

## Notes

**2026-12-16T19:43:54Z**

Spike done 2026-12-16: recommendation is option 2 (tool over the attested MCP server); build ticket pid-jlkp.
