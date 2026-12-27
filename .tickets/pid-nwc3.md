---
id: pid-nwc3
status: in_progress
deps: [pid-jcr9]
links: []
created: 2026-12-27T02:27:06Z
type: feature
priority: 1
tags: [core, runtime-js, security, release-2-4]
---
# Let an extension name its own permission

Today each built-in with a special permission has its own arguments and grant kinds in the Rust broker: push (git force push and remote delete), pages and opens_pages (Tinfoil), covers, and the grant kinds marked, pages and opens, each with card and Settings wording in Rust (broker/request.rs, broker/card.rs, ui/inbox.rs, ext/manifest.rs; runtime-js/src/approvals.ts builds the requests, so git, github and tinfoil import a runtime-internal module and count as core). Replace these with one general mechanism: an extension declares a named permission of its own, with the text the card and Settings show for it, and the broker stores and checks it without knowing what it means. Source: the architect's analysis of the git push check in the core (2026-12-27), made after the owner said: "We should be able to handle all permissions from within the extension. If not, figure out the core functionality that is missing to allow extensions to handle this themselves rather than polluting the PiDroid core with extension-specific code." Owner decision 35 applies.

Data: one migration from the formats 2.3.0 writes, so saved permissions survive (AGENTS.md, Data compatibility). The Rust push check is removed (pid-2qwm; owner, 2026-12-27). Schedule's permission root is related; decide in the design whether scheduling is a core primitive.

## Acceptance Criteria

git, github and tinfoil import nothing from runtime-js/src/approvals.ts, core/pidroid-core/src/broker has no git or Tinfoil wording, and permissions saved by 2.3.0 still apply after the update.


## Notes

**2026-12-27T02:38:50Z**

Architect (2026-12-27): after pid-jcr9, then convert git, github and tinfoil. The migration maps 2.3.0's stored marked, pages and opens grants to the new form in one schema step and keeps mode, scope and expiry. A waiting card or an unused Once answer is asked again. It needs a datadir-2.3.0 fixture with one grant of each kind. Starts after pid-2qwm has landed.

**2026-12-27T08:05:11Z**

Built on claude/project-thread-480moc-nwc3; PR checks passed; reviewed; force-push card, lasting note and Settings checked on a run.cloud emulator (Tinfoil cards by tests only). Waiting on product acceptance. 2.4.0 release note: notifications for extension permissions offer only Deny; a waiting card or unused Once answer from 2.3.0 is asked again.

**2026-12-27T08:29:51Z**

Product review accepted (2026-12-27). Architect has no objection to the narrower deny. For the PR's own-choice notes and the 2.4.0 release notes: a lasting Deny on a force push (and any named permission) blocks only that permission at that address, no longer every other request to the host; uninstalling an extension also removes its named denies; a card names a method other than POST on its first line.
