---
id: pid-ht9l
status: closed
deps: []
links: [pid-w425]
created: 2026-12-26T14:40:49Z
type: chore
priority: 2
tags: [tooling, tests, core]
---
# Run the source-scanning guard tests in the quick tier

The PR checks' quick tier (core/.config/nextest.toml, profile quick) skips every pidroid-core integration test, including cheap ones that only scan the source, such as tests/provider_neutral.rs and tests/crate_rules.rs. PR 210 left provider_neutral failing on main, found only by a later full run and fixed in PR 225. With pre-merge testing lean, such failures now wait for the release. Add the guard tests that need no built core state or long run to the quick tier (check mcp_oauth_rules.rs and other scanners too).

## Acceptance Criteria

The quick tier runs the source-scanning guard tests, and it takes no noticeably longer.

