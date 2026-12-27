---
id: pid-xjep
status: open
deps: []
links: [pid-n7fh]
created: 2026-12-27T14:26:59Z
type: task
priority: 3
tags: [review, runtime-js]
---
# Tidy up past-conversation search and read

Small items left from pid-n7fh (runtime-js/src/builtins/past-conversations/index.ts): (1) a skill invocation or an extension-written message is shown as the user's words, including the skill body; (2) reading page N scrubs every earlier message again, one host call each; (3) after Deny the tool error reads 'Denied by the user: call /ext/past-conversations/read /harness', the platform's generic wording for a named permission, which means little to a reader.

