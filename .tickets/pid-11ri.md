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
# Tinfoil web search as a chat-request option, with the user's consent

From the pid-n77x spike. Tinfoil runs a whole search loop server-side when a chat request carries web_search_options (USD 0.05 per request that searched). It can be added by the provider wrapper (provider.ts through(): pi-ai's onPayload hook edits the body). Owner question 2026-12-17: why not approve it when the agent adds the flag? Answer: approvals bind concrete call parameters before a tool runs (spec 7.3 Approvals), and here there is no tool call to gate; the model request is sealed to the enclave (egress cannot read the body) and the queries are made inside the enclave, so PiDroid never sees them and no card could show them. What is possible is a coarse consent: either the user turns on a per-conversation Web search switch (a user decision, shown in the composer), or the agent calls a small tool that asks 'Allow Tinfoil to search the web for this conversation? Queries are not shown' and sets a conversation flag that the wrapper reads. Both need a per-conversation setting and a way to pass it to the wrapper (pi-ai's options carry no custom field; a model variant or a runtime-side lookup by conversation). Decide which, if either, after the tool version (pid-jlkp) ships; it is cheaper but blind and Tinfoil-models-only.

## Acceptance Criteria

A decision on the consent model, and a build ticket if it goes ahead.

