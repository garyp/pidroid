---
id: pid-3fzc
status: in_progress
deps: []
links: []
created: 2026-12-27T08:05:11Z
type: bug
priority: 3
external-ref: gh-282
tags: [core, security, release-2-5]
---
# A card filed during an extension's uninstall can recreate its named permission

broker_check resolves the extension before the card is inserted, so a gate in flight while the extension is turned off can file a card after uninstall removed its waiting cards; answering it Always would store a grant for the removed name (core/pidroid-core/src/agent.rs forget_permissions, broker/approvals.rs check_json). Very narrow window. Found in review of pid-nwc3.

