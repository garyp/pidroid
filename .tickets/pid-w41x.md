---
id: pid-w41x
status: in_progress
deps: [pid-m6u3]
links: []
created: 2026-12-20T10:00:34Z
type: feature
priority: 2
parent: pid-40lr
tags: [ui, ux, core, owner-observations, daily-reliability]
---
# Show timestamps on Inbox entries

Owner request (2026-12-19): "the inbox should show timestamps for its entries".

Today: the Inbox lists approvals, extension, skill and source proposals, and notices (ui/lib/inbox/inbox_page.dart), but none of the cards shows when its entry arrived. Only approvals are sorted by their time (createdMs). Some of the data already exists: UiApproval.createdMs and UiNotice.atMs are there, while UiExtensionProposal, UiSkillProposal and UiSourceProposal carry no time at all, so those need one recorded with the proposal (Rust stages them in core/pidroid-core/src/ext/proposal.rs, core/pidroid-core/src/skills.rs and the jsbuild proposal code). The relativeTime helper used by the conversation list is in ui/lib/conversation/conversation_list_page.dart.

Wanted: each Inbox entry shows when it arrived, consistently across the different card types: a relative age ("5 min", "3 h") that stays current while the Inbox is open, with the exact local date and time available on demand; older entries show an absolute date. Formatting follows the phone's locale and time zone.

Open questions: whether a notice's time is when it was created or last updated; whether the ordering changes; and how entries from before the feature show (no time rather than a guessed one).

Acceptance: an approval, an extension or skill or source proposal, and a notice each show an arrival time; the ages update without reopening the Inbox; formatting follows the locale and time zone; an entry without a recorded time shows none.

## Notes

**2026-12-24T15:46:39Z**

Product decisions (2026-12-24): a notice shows the time it was created; ordering is unchanged; an entry with no recorded time shows none. Depends on pid-m6u3 for where proposal times are stored.
