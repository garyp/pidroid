---
id: pid-prqv
status: open
deps: []
links: [pid-m6u3]
created: 2026-12-19T00:00:00Z
type: bug
priority: 1
tags: [git-source, ui, owner-observations]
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
