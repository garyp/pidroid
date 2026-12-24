---
id: pid-prqv
status: closed
deps: []
links: [pid-m6u3]
created: 2026-12-19T00:00:00Z
type: bug
priority: 1
parent: pid-40lr
tags: [git-source, ui, owner-observations, daily-reliability]
---
# Source-change card never appears in the Inbox after propose_source_change succeeds

Owner observation: propose_source_change returned success twice for the same commit, but the Inbox showed no source card either time.

Details:
- Commit: 65df5a1a77b3ec59313af88d15ad2237acf21c13
- Proposal reported: 4 changed files, digest 407d550281e3
- The tool result said the user reviews it before install, and PiDroid's own report said the proposed change would be shown. The Inbox had nothing to approve, so the change could not be installed.
- Re-proposing did not help.

Where to look:
- core/pidroid-core/src/jsbuild/proposal.rs: SourceProposals::publish/card, and the Inbox's source field.
- core/pidroid-core/src/ui/api: UiInbox.source / UiSourceProposal.
- ui/lib/inbox/inbox_page.dart: the SourceCard list entry.
- ui/lib/trusted/source_card.dart.
- The in-memory lifetime is tracked separately as pid-m6u3; this ticket is about the card not appearing at all while the proposal is live.

Open question: whether the card was never published, was published and then lost before the Inbox read it, or the Inbox did not refresh. A test should distinguish these.

## Acceptance Criteria

After propose_source_change succeeds, a source card appears in the Inbox without reopening the app, shows the proposed commit and build/smoke result, and remains until answered. A regression test covers the full propose -> Inbox card -> answer path.

## Notes

**2026-12-24T15:46:39Z**

Reproduce with a failing test before fixing. The live path looks wired (publish bumps a change counter the Inbox watches); an unconfirmed guess is that the agent owns the store, so closing the agent or losing the process drops the card silently. Persisting proposals (pid-m6u3) could hide a second bug.

**2026-12-24T17:49:10Z**

Cause: the pending source change was held only in memory, and the app closes the agent while it only waits for the user with no UI attached, so the card was lost. Reproduced by tests in core/pidroid-core/tests/source_card.rs; fixed by pid-m6u3's persistence.
