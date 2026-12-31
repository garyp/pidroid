---
id: pid-94ud
status: in_progress
deps: []
links: [pid-jrvy]
created: 2026-12-29T21:37:47Z
type: bug
priority: 1
tags: [release-2-7, runtime-js, core, security, design]
---
# A tool can append a plain user entry to the transcript

Found by the independent review of the question-and-answer design (docs/superpowers/references/2026-12-29-question-and-answer-independent-review.md, change 5). Every tool has api.commit(tx => ...) and tx has appendEntry (Pi Durable dist/harness/tool.js), so a tool can append a pi.user entry that shows, is searched and is exported as the user's own words. It is older than that design and not made worse by it; the new question-and-answer entry kind is guarded by accepting it only when byTaskId is absent. All JavaScript is untrusted and shares one realm (owner decision 13), so a check stops ordinary code, not a determined extension. Decide with the architect: the same byTaskId check for pi.user entries in the feed, said, search and export, or marking such entries as written by a tool; check upstream for a way to restrict entry kinds a tool may append first.

## Acceptance Criteria

A user entry appended by a tool is not shown, searched or exported as the user's words, or the decision not to guard it is recorded with its reason.


## Notes

**2026-12-30T04:22:46Z**

2026-12-30: the pid-jrvy review found a second write path: a tool can append an entry through the conversation's submit call, and Pi Durable puts no task stamp on it, so the byTaskId guard does not cover it. This ticket now covers both kinds (a plain user message and the question-and-answer entry) and both paths. Architect's ruling: pid-jrvy ships with the cheap guard and its design says what it does not cover; the real fix is one mechanism here: Rust tags what it delivered as the user's with a key only Rust holds, and checks the tag where entries reach the app, search and export. It needs a design, including how the key travels with a Conversations backup. Product ruling: raised to P1 for 2.7.0, since it concerns what the transcript says the user said, and listed in docs/release/known-limits.md for 2.6.0 in one line; remove that line when this is fixed.

**2026-12-30T04:23:10Z**

2026-12-30, correction: no new line in the known limits. The existing entry 'Install only extensions you trust' already says a hostile extension can 'write in the chat as if it were you', which covers this; the line added in PR 443 was a duplicate and is removed. When this ticket is fixed, take those words out of that entry.

**2026-12-30T04:37:27Z**

The submit path is `(await api.conversation(api.conversationId, ctx)).submit({type:"write", entry}, ctx)` (spec docs/superpowers/specs/2026-12-29-question-and-answer-in-the-chat.md section 7). runtime-js/test/ext-run.test.mjs pins today's behaviour (known_gap_pid_94ud_an_exchange_a_tool_submits_is_accepted); a fix flips it.
