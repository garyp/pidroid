---
id: pid-94ud
status: open
deps: []
links: [pid-jrvy]
created: 2026-12-29T21:37:47Z
type: bug
priority: 2
tags: [release-2-7, runtime-js, core, security]
---
# A tool can append a plain user entry to the transcript

Found by the independent review of the question-and-answer design (docs/superpowers/references/2026-12-29-question-and-answer-independent-review.md, change 5). Every tool has api.commit(tx => ...) and tx has appendEntry (Pi Durable dist/harness/tool.js), so a tool can append a pi.user entry that shows, is searched and is exported as the user's own words. It is older than that design and not made worse by it; the new question-and-answer entry kind is guarded by accepting it only when byTaskId is absent. All JavaScript is untrusted and shares one realm (owner decision 13), so a check stops ordinary code, not a determined extension. Decide with the architect: the same byTaskId check for pi.user entries in the feed, said, search and export, or marking such entries as written by a tool; check upstream for a way to restrict entry kinds a tool may append first.

## Acceptance Criteria

A user entry appended by a tool is not shown, searched or exported as the user's words, or the decision not to guard it is recorded with its reason.

