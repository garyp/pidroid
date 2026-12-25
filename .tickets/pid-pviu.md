---
id: pid-pviu
status: closed
deps: [pid-wweb]
links: [pid-wweb, pid-lk8i]
created: 2026-12-18T15:11:31Z
type: bug
priority: 1
parent: pid-40lr
tags: [ui, ux, owner-observations, daily-reliability]
---
# Composer drafts are global: text follows the user between conversations

Owner report (2026-12-18), found alongside pid-wweb: "the composer is global as well. If I start writing a message in one conversation and then switch to another conversation, my text comes with me. It shouldn't work that way. The draft should be per conversation, so when I switch to another conversation, the composer should be empty or show any drafted text I had from before in that conversation. And when I go back to the conversation I came from, it should show the text I left that I was in the middle of writing."

Repro: type in A without sending, open B; B's composer shows A's text. Edit it and return to A; A shows B's edited text, and A's original is gone.

Pointer: the shell owns one ComposerState for the whole app (ui/lib/composer.dart, ui/lib/shell.dart), so text, chosen skill and prompt template follow the user between conversations. Staged attachments are already dropped when the conversation changes (shell.dart _showing) rather than remembered.

Wanted: a draft per conversation — text, staged attachments, chosen skill and prompt template — restored when the user returns. Sending clears only that conversation's draft, and a failed send restores into the same conversation. Open questions: what the composer under Home and Inbox shows, and whether drafts persist across restarts or only for the session.

Acceptance: typing in A and switching to B shows B's own draft (empty if none); returning to A shows exactly what was left there; sending in A clears only A; nothing leaks between conversations, including through Home and Inbox.


## Notes

**2026-12-24T15:46:39Z**

Product decisions (2026-12-24): drafts are kept for the session; surviving a restart is a separate ticket, so this fix needs no stored format. Under Home and Inbox the composer shows the last shown conversation's draft. Design guidance: a ui/lib/composer_drafts.dart mapping conversation id to text, attachments, skill and template, replacing _parked, _requesting and _showing in the shell; a failed send restores into the draft it came from.

**2026-12-24T17:17:28Z**

Done: ui/lib/composer_drafts.dart keeps one draft per conversation for the session. Checked on a run.cloud emulator with pid-wweb.
