---
id: pid-hb5c
status: closed
deps: []
links: []
created: 2026-12-24T01:18:34Z
type: bug
priority: 1
tags: [tests, core]
---
# Fix two stale tests that fail on main: grants_set_list_revoke and settings_roundtrip

Both fail on main at 16c34400 and in full.yml run 51472868980 (part 1 of 4). PR CI did not catch them.

- core/pidroid-cli/tests/approvals_cli.rs grants_set_list_revoke: runs 'grants set --scope 1h', which the CLI refuses since 9f6f2b4f (a 1h grant comes only from an approval). The module doc in core/pidroid-cli/src/main.rs still says the scope is 1h or always.
- core/pidroid-core/tests/ui_inbox.rs:385 settings_roundtrip: expects the provider-key refusal for an unlisted 'provider-custom-x'; since #173 an unlisted provider credential is removed instead, so it answers 'No provider is named custom-x'.

## Acceptance Criteria

Both tests pass on main and match the intended behaviour

