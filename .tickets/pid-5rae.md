---
id: pid-5rae
status: open
deps: []
links: [pid-jlkp]
created: 2026-12-17T12:35:41Z
type: feature
priority: 3
tags: [budget, egress]
---
# Request budget for tool origins (generic, beside the model budget)

Owner request 2026-12-17, from the Tinfoil web search spike (pid-n77x, pid-jlkp): a daily request (and byte) cap for tool traffic that is not a model route, such as websearch.tinfoil.sh, with little provider-specific code and little new plumbing. Today only model routes are metered (egress/mod.rs, gateway.rs ModelBudget); there is no generic per-origin or per-tool limit (ratePerHour is device-source only). Candidate: meter hops to origins a provider declares as tool origins (see pid-jlkp) under a second counter with the same Inbox warning and cap notices and a line on Settings -> Budgets; or generalize the device sources' rolling-hour window (device/mod.rs) to /net and /mcp paths. Compare both against the existing code first and pick the smaller.

## Acceptance Criteria

Hops to a declared tool origin are capped by a user-settable limit that is shown in Settings and refused with an Inbox notice at the cap; nothing in the code names Tinfoil.

