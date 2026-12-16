---
id: pid-jlkp
status: open
deps: []
links: [pid-n77x]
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

