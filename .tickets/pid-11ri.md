---
id: pid-11ri
status: open
deps: []
links: [pid-jlkp]
created: 2026-12-17T12:35:41Z
type: feature
priority: 4
parent: pid-0bg8
tags: [ext-providers, tinfoil]
---
# Tinfoil web search as a subagent or chat-request option (after the tool, pid-jlkp)

From the pid-n77x spike. Tinfoil runs a whole search loop server-side when a chat request carries web_search_options (USD 0.05 per request that searched). It can be added by the provider wrapper (provider.ts through(): pi-ai's onPayload hook edits the body). Owner question 2026-12-17: why not approve it when the agent adds the flag? Answer: approvals bind concrete call parameters before a tool runs (spec 7.3 Approvals), and here there is no tool call to gate; the model request is sealed to the enclave (egress cannot read the body) and the queries are made inside the enclave, so PiDroid never sees them and no card could show them. What is possible is a coarse consent: either the user turns on a per-conversation Web search switch (a user decision, shown in the composer), or the agent calls a small tool that asks 'Allow Tinfoil to search the web for this conversation? Queries are not shown' and sets a conversation flag that the wrapper reads. Both need a per-conversation setting and a way to pass it to the wrapper (pi-ai's options carry no custom field; a model variant or a runtime-side lookup by conversation). Decide which, if either, after the tool version (pid-jlkp) ships; it is cheaper but blind and Tinfoil-models-only.

## Acceptance Criteria

A decision on the consent model, and a build ticket if it goes ahead.


## Owner proposal and assessment (2026-12-17)

Owner proposal: a `web_search` tool the model calls when it wants to search; the tool shows a per-call approval card (the usual
scopes apply: once, this conversation, 1 hour, always); on approval its result tells the model the search is approved, and the
next model request carries the request flag, so the model searches while answering. This supersedes the "coarse consent"
options above and works:

- The flag is derived from the transcript, so no per-conversation setting is needed: the provider wrapper (provider.ts
  `through()`, pi-ai `onPayload`) adds `web_search_options` only when the last transcript message is a successful `web_search` tool
  result. It lasts for that one request, survives a restart (Durable replays the transcript), and an injected agent cannot forge
  a tool result.
- The card shows the arguments the model gave (its stated topic), not the queries the enclave makes; nothing checks that they
  match. The MCP tools (pid-jlkp) approve the real query, so build them first.
- The tool must declare a request in the existing grammar. The honest one is `call` on the `/net` path of
  `websearch.tinfoil.sh`, since that is where the data conceptually goes; egress never sees such a hop, so enforcement is the
  wrapper's transcript rule, not egress.
- One approval covers a whole server-side loop (several searches and fetches, one USD 0.05 fee; the loop's limit is not
  documented). Put the fee in the tool description or arguments.
- Open: how to offer the tool only while a Tinfoil model is active (a non-Tinfoil model would be told "approved" and not
  search); whether Tinfoil accepts `web_search_options` together with function tools in one request, and how it behaves across
  several tool rounds (needs a real key).

## Alternative: the tool makes its own request (owner question 2026-12-17)

The tool cannot add the flag to the main model's next request (the agent loop builds that after the tool returns), but after
approval its `execute()` could send its own chat request to a Tinfoil model with `web_search_options`, using the tool's `query`
argument as the prompt, and return the answer and citations as the tool result.

- Gains: the card shows exactly the prompt that is sent; any main model can use it (Anthropic, say), which removes the
  model-switching problem; no transcript rule or `onPayload` edit; the request goes to Tinfoil's inference origin, so it is model
  traffic and the model budget already covers it.
- Costs: the main model sees a summary written by another model, not raw results (the MCP tools in pid-jlkp return those); a
  second model's tokens plus the USD 0.05 fee; a Tinfoil model has to be chosen (a default, probably a setting); the nested model
  sees only the query, not the conversation; unknown whether the nested call shows up in Durable's usage records.
- Unverified: that extension tool code can drive a pi-ai request through the shared enclave client (it is in the same extension
  as the provider, so it should).
- Suggested place: an optional second tool after the MCP tools.

## Decision (owner, 2026-12-17)

The owner prefers the nested-request alternative, folded into one `web_search` tool with `results` and `answer` modes: see pid-jlkp,
"Combined design". What stays here is the later step: once subagents exist (the Phase 7 design), `answer` mode can be a
subagent running on a Tinfoil model with the request flag on for its whole conversation. The transcript-derived flag and the
per-conversation switch above are not planned.
