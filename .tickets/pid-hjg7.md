---
id: pid-hjg7
status: open
deps: []
links: [pid-jlkp]
created: 2026-12-17T12:35:41Z
type: feature
priority: 3
tags: [budget, providers]
---
# Monetary budget per provider

Owner request 2026-12-17: set a budget in money on a provider, not only requests and bytes. The model budget (gateway.rs ModelBudget, spec 7.5) counts requests and bytes on model routes and says it is not a limit in money; Durable's pi.usage records tokens and cost for display only. pi-ai gives per-token prices on each Model (cost.input, output, cacheRead, cacheWrite, USD per million tokens), so spend can be computed from the usage of each response; Tinfoil also lists a per-request price (pricing.requestPrice, e.g. USD 0.05 for web search) that pi-ai's cost has no field for. Questions to settle: where spend is counted (usage records in the runtime are untrusted; Rust cannot read sealed EHBP bodies, so the enforcement point and what it trusts needs design); per provider or global; how a cap refuses a request and what the Inbox says (BudgetWarning and BudgetCap notices exist); fees outside tokens (requestPrice, tool fees); providers with no price data. Search the Budgets settings page and spec 7.5 first.

## Acceptance Criteria

A design (and then a build ticket) for a per-provider money cap, with the enforcement point and its trust assumptions stated.

