---
id: pid-11ri
status: open
deps: [pid-jlkp, pid-h374]
links: [pid-jlkp, pid-h374, pid-5dqn, pid-mnef]
created: 2026-12-17T12:35:41Z
type: feature
priority: 4
parent: pid-0bg8
tags: [ext-providers, tinfoil]
---
# Tinfoil web search as a subagent (replaces answer mode's nested request)

Follow-up to pid-jlkp, for when sub-agents exist (Phase 13, pid-h374; agent roles, pid-5dqn; design:
docs/superpowers/specs/2026-12-07-pidroid-v2-phase7-subagents-design.md).

pid-jlkp ships `web_search` with two modes. In `answer` mode the tool makes its own chat request to a Tinfoil model with
`web_search_options` set, using the parent model's query as the prompt, and returns the answer and citations. With sub-agents,
that mode should instead start a subagent whose whole conversation runs on a Tinfoil model with the web search request flag on,
and return the subagent's final answer. The tool's schema (`query`, `mode`, `model`, filters) and the approval card stay as they
are, so this is an internal change.

What it gains over the nested request:
- The search runs as a real conversation: a visible transcript, usage records and the model budget like any other, and room for
  several turns (follow-up searches, fetches, tool use) rather than one request.
- The request flag becomes a property of the subagent's conversation (a role or conversation setting), so no special case in the
  provider wrapper or the tool.
- The subagent can be given its own instructions and limits, and fits the role and ceiling rules sub-agents already have.

To settle when sub-agents land: how a conversation or role sets the request flag for a provider (pi-ai's options carry no custom
field, so a model variant, a role setting read by the provider wrapper, or `onPayload`); how the approval card for the parent's
`web_search` call relates to the subagent's own model requests (the subagent runs after approval and its requests are
`call /model/<provider>`); whether the subagent can use the Tinfoil MCP tools too.

Not planned: the per-conversation "Web search" switch, and the flag derived from the transcript. Both were considered and set
aside in favour of pid-jlkp's design (see its "Combined design").
