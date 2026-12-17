---
id: pid-jlkp
status: open
deps: []
links: [pid-n77x, pid-5rae, pid-hjg7, pid-la9h, pid-11ri]
created: 2026-12-16T19:43:47Z
type: feature
priority: 3
parent: pid-0bg8
tags: [ext-providers, tinfoil]
---
# Tinfoil web search tools (web_search, web_fetch) over the attested MCP server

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
- **Toggle the tools in the provider's settings:** wanted; separate feature (pid-11ri) unless it turns out to need no new
  plumbing. Until then the extension's own on/off switch in Settings -> Extensions disables the whole extension, provider
  included, so it is not a substitute.
- **Request-flag variant** (`web_search_options` on a chat request): separate feature (pid-11ri).
