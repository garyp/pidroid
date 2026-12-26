---
id: pid-61hl
status: open
deps: []
links: []
created: 2026-12-25T23:30:13Z
type: bug
priority: 3
tags: [core, security, review]
---
# Cancel a 2.1.0 pending card when an extension rewrites its input after the update

After an update from 2.1.0, a pending approval card filed by 2.1.0 has no input_digest, so Broker::bind_input (core/pidroid-core/src/broker/input.rs) takes an installed extension's rewritten tool input as unchanged and does not cancel the old card. The gate files a second card for the new request, and the stale one stays beside it. Seen with `share` in the 2.1.0 to 2.2.0 upgrade check (2026-12-25): Allow on the old card removes it and shares nothing; Allow on the new one shares the rewritten text it shows. Nothing runs that its card did not show. Needs both a rewriting extension and a card pending across the update. Deny on the old card was not tried.

## Acceptance Criteria

A pending card with no input_digest does not stay beside the card for the rewritten input.


## Notes

**2026-12-25T23:31:51Z**

For a release after 2.2.0. Listed in docs/release/known-limits.md (Extensions and skills).

**2026-12-26T08:47:45Z**

Owner, 2026-12-26: docs/release/known-limits.md now lists only major or surprising limits. The second approval card entry was removed from it; this ticket is the record.
