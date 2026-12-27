---
id: pid-xjep
status: closed
deps: []
links: [pid-n7fh]
created: 2026-12-27T14:26:59Z
type: task
priority: 3
parent: pid-brni
tags: [review, runtime-js, release-2-5]
---
# Tidy up past-conversation search and read

Small items left from pid-n7fh (runtime-js/src/builtins/past-conversations/index.ts): (1) a skill invocation or an extension-written message is shown as the user's words, including the skill body; (2) reading page N scrubs every earlier message again, one host call each; (3) after Deny the tool error reads 'Denied by the user: call /ext/past-conversations/read /harness', the platform's generic wording for a named permission, which means little to a reader; (4) results from the user's own chats are introduced as external content possibly written by other people, which is safe but odd: reword if the platform lets a tool say so (product manager, 2026-12-27). (5) a search in the current conversation finds the request again if an extension run posts a user message during the turn; (6) near the search budget, part of the last loaded turn of the current conversation can go unmatched.

## Notes

**2026-12-27T15:18:01Z**

Product, 2026-12-27: moved to 2.5.0 when 2.4.0 was closed off. Not needed for the 2.4.0 release.

**2026-12-27T19:53:39Z**

Done: skill invocations show as their name and the typed text, extension messages are left out (pidroid:conversations said()), read scrubs in batches, a named permission's denial names the card's title, the turn in progress is found from the run's first entry (LiveDoc), and every loaded entry is matched. Item (4) left as is: the platform has no way for a tool to reword the untrusted-content frame.
