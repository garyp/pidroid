---
id: pid-fixt
status: closed
deps: []
links: [pid-qabj, pid-jrvy, pid-eiwy]
created: 2026-12-28T10:34:21Z
type: task
priority: 2
tags: [core, android, ui, owner-observations, release-2-6]
---
# One 'waiting on you' mechanism for approvals and extension dialogs

Owner, 2026-12-28, on pid-qyw0: "Do we have multiple mechanisms in the core for prompting the user that could be combined into a single shared mechanism?" Yes: approval cards and dialogs (questions) are built twice end to end: the row in the conversation, the Inbox entry, the notification (ApprovalNotifier.kt, QuestionNotifier.kt), the badge, parking the call, waking the app, cancelling on Stop. They stay two kinds (an approval is drawn by the app from trusted data and changes grants; a dialog is drawn by an extension and answers its code), on one mechanism: one waiting item, one notifier, one Inbox section, one waker call; rename questions to dialogs in the core. A refactor the user should not notice. Source: the owner's questions on the 2.4.0 changelog (2026-12-28) and the software architect's answers, project files architecture/2.4.0-owner-questions-answers.md, section 2. Design with the architect first.

## Acceptance Criteria

One mechanism carries both kinds; the approval and question journeys pass unchanged.


## Notes

**2026-12-29T00:17:05Z**

Reviews (pid-qabj) post no notification yet. Phone notification for a waiting review is a 2.6.0 requirement (product manager), through the shared waiting item.

**2026-12-29T13:12:05Z**

2026-12-29: pid-jrvy (a question and its answer in the chat, replacing details._keepVisible; owner's feedback) builds on this mechanism's end: an answered or dismissed question leaves a transcript entry. Design: docs/superpowers/specs/2026-12-29-question-and-answer-in-the-chat.md.

**2026-12-30T02:29:35Z**

Part 4 (one Inbox list and the names, design 5.1 and 5.6) is on claude/project-thread-sykkya; plan docs/superpowers/plans/2026-12-30-one-inbox-list.md. Stays open. Still to do from design section 12: the by-hand update check from 2.5.0 before the release (leave an approval, a question and an extension proposal waiting, change the Approvals channel's sound, update; all three are notified and answerable, and the sound is kept).

**2026-12-30T06:17:47Z**

2026-12-30: pid-jrvy is done. Only the by-hand update check from 2.5.0 is left.

**2026-12-31T03:20:00Z**

By-hand update check from 2.5.0 (release build of main, both debug APKs re-signed with one throwaway key, run.cloud): passed. A waiting approval, question and extension install proposal were all there after the update, notified and answerable, and the Approvals channel's sound was kept. 2.5.0 did not notify the proposal; 2.6.0 does. Screenshots: project files release-2.6.0/fixt-check/.
