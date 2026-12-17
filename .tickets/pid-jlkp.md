---
id: pid-jlkp
status: closed
deps: []
links: [pid-n77x, pid-5rae, pid-hjg7, pid-la9h, pid-11ri, pid-tfxo]
created: 2026-12-16T19:43:47Z
type: feature
priority: 3
parent: pid-0bg8
tags: [ext-providers, tinfoil]
---
# Tinfoil web search tool (results and answer modes) and web_fetch

Build the tool from the pid-n77x spike (findings there). Add `web_search` and `web_fetch` tools to the tinfoil built-in, backed by a second enclave client for websearch.tinfoil.sh (repo pin tinfoilsh/confidential-websearch, EHBP transport, same key and tinfoilFetch tagging as the provider), calling the MCP server's `search` and `fetch`. Work: (1) with a real key, call search and fetch once and record the response shapes and what a direct MCP call costs (the docs give USD 0.05 only for the chat-request form); (2) add websearch.tinfoil.sh to the manifest's origins and key.origins, and decide the budget treatment (model route or not) and whether a search asks the user first (owner decision); (3) the tools, offered only while a Tinfoil key is stored, results labelled as untrusted web content, `fetch` capped and off unless the model asks; (4) tests against a loopback enclave like tinfoil.test.mjs, an emulator check, tinfoil_status reporting the second enclave. Open: a per-request web_search_options switch for Tinfoil models is a separate, cheaper feature and is not part of this ticket.

## Acceptance Criteria

A model can call web_search and web_fetch while a Tinfoil key is stored; every request is sealed to the attested websearch enclave; the cost and budget treatment is decided and documented; tests pass.


## Owner decisions (2026-12-17)

- **Approval:** every search (and every fetch) asks the user first, because it sends information to a server that is not the
  model provider, even indirectly. The tools declare their request so the existing approval path asks: `call` on the
  websearch origin's `/net` path (a `net` request is `ask` by default), with the query in the card's `args`.
- **Not a model route, no model budget:** calls to `websearch.tinfoil.sh/mcp` do not count against the model budget. Today a
  provider's `key.origins` must be a subset of its declared `origins`, and every declared origin is a model route (budget,
  no per-call cards; `core/pidroid-core/src/ext/providers.rs` `key()`, `egress/routes.rs`). So the websearch origin cannot hold the
  Tinfoil key as things are. Needed first, and generic: let a provider declare origins that its key may go to but that are
  not model routes (for example `pidroid.providers.<id>.toolOrigins`, read by the same validator; routes are built only from
  `origins`). Hops to such an origin are ordinary `/net` hops: asked, audited, no model budget.
- **A request budget for the tools** is wanted but is a separate feature (pid-5rae): the first version relies on
  approvals. There is no generic per-origin or per-tool rate limit today (`ratePerHour` exists only for device sources,
  `device/mod.rs`; `ModelBudget` in `gateway.rs` counts model routes only).
- **Toggle the tools in the provider's settings:** wanted; separate feature (pid-la9h) unless it turns out to need no new
  plumbing. Until then the extension's own on/off switch in Settings -> Extensions disables the whole extension, provider
  included, so it is not a substitute.
- **Request-flag variant** (`web_search_options` on a chat request): becomes `answer` mode below; its later subagent form is pid-11ri.

## Combined design (owner, 2026-12-17)

The owner chose one `web_search` tool with two modes (superseding the "web_search and web_fetch over MCP" split above, and
with the nested-request idea as its second mode). In both modes the parent model writes the query.

- `query` (required): the text sent; the approval card shows exactly it.
- `mode` (optional, default `results`):
  - `results`: the query goes to the websearch enclave's MCP `search` (pid-n77x findings) and the raw hits come back. Cheap,
    and the parent reads the results itself.
  - `answer`: the query goes as the prompt of a Tinfoil chat model, in a request of the tool's own with
    `web_search_options` set (provider.ts, the enclave client); the answer and its citations come back. It costs the nested
    model's tokens plus USD 0.05, saves the parent's tokens, and lets a model interpret the query and search as it sees fit.
    That request goes to the inference origin, so it is ordinary model traffic under the model budget.
- `model` (optional, `answer` mode only): the Tinfoil chat model that answers. The extension picks a default; an unknown id fails
  with the list of valid ids. The tool description names a few ids; it cannot list the live set unless tool descriptions can be
  rebuilt when the model list refreshes (not checked).
- Filters passed through in both modes: `allowed_domains`, `category`, `max_results` (the latter for `results`).
- The card shows mode, query and, for `answer`, the model. The per-call approval scopes apply (once, conversation, 1 hour,
  always); the `answer` request is declared as a `net` request on the websearch origin so the card is honest about where the
  query goes.
- `web_fetch` stays a separate tool (results style only).
- Later, `answer` mode becomes a subagent whose whole conversation runs on a Tinfoil model with the flag on
  (docs/superpowers/specs/2026-12-07-pidroid-v2-phase7-subagents-design.md). Keep the tool's schema (`query`, `mode`, `model`) free
  of anything that assumes a nested request, so that change is internal.
- Open: that extension tool code can drive a pi-ai request through the shared enclave client; whether the nested call shows up in
  Durable's usage records; whether Tinfoil accepts `web_search_options` together with function tools (the nested request has
  no function tools, so this does not block it).

## Notes

**2026-12-17T14:44:55Z**

Built 2026-12-17. Rust: provider manifest field toolOrigins (ext/providers.rs): the key may go to those origins; each is a ModelRoute with tool: true that egress authorizes by net: and does not meter; the install card names them. JS: runtime-js/src/builtins/tinfoil/websearch.ts (web_search results/answer modes, web_fetch; upstream pi-mcp McpClient over the enclave fetch), a second enclave client pinned to tinfoilsh/confidential-websearch, tinfoil_status reports both. Deviations: (a) the approval card shows the query through the declaration's agentSays line, because a net request's args are only method and url (broker/request.rs); (b) the tools are always registered and return a 'needs a Tinfoil key' error without a key, since a tool list cannot be conditional on a stored key; (c) answer mode's chat request is ordinary model traffic. Not verified without a key: see pid-tfxo (response shapes, direct MCP cost, notification reply, whether the attestation GET raises its own card). Tests: runtime-js/test/tinfoil.test.mjs (recorded websearch attestation fixture), core egress_routes tool_origin_hop_is_net_and_unmetered, ext::providers tests.

**2026-12-17T19:46:18Z**

Follow-up 2026-12-17 (owner questions): (1) web_search and tinfoil_web_fetch are now a second extension, tinfoil-web, installed only while a Tinfoil key is stored (runtime-js/src/keyed-tools.ts, installRuntimeExtension, called at boot and from setProviders); (2) the fetch tool is tinfoil_web_fetch because a built-in web_fetch already exists, and installRuntimeExtension now refuses a tool name another extension has; (3) keyless mock tests added: core tests ext_tool_origin.rs and tinfoil_web_tools.rs, runtime-js/test/tinfoil.test.mjs.

**2026-12-17T20:34:49Z**

Web tools are now deferred tools of the tinfoil extension: a prompt section names them (load with tool_search) only while the key is stored, and a call without a key declares no request and returns the needs-a-key message. This replaced installing/uninstalling a second extension by key (no runtime hooks needed; Pi Durable has no per-request tool availability).
