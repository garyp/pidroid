---
id: pid-hep8
status: in_progress
deps: []
links: []
created: 2026-12-28T15:35:08Z
type: feature
priority: 2
parent: pid-brni
tags: [runtime-js, release-2-5]
---
# Return structured results from the tools a script reads

Owner (2026-12-28): 'Update both conversation tools and also any other impacted tools in 2.5.0', replying to the recommendation to keep today's text in output for the model and add structuredOutput with a declared outputSchema for code-mode scripts. A tool is impacted when a script would loop over or filter its result: lists, searches, records. Survey every built-in tool. The conversation tools (pid-n7fh) scrub saved keys; the structured copy must be scrubbed the same way.

## Acceptance Criteria

conversation_search, conversation_read and every other impacted built-in tool declare an outputSchema and return matching structuredOutput; the model-facing text is unchanged


## Notes

**2026-12-28T17:54:25Z**

PR 357 did the first group: search_conversations, read_conversation, grep, find, ls, schedule_list, web_search, tinfoil_web_fetch and web_fetch. The git, github and ticket tools remain.

**2026-12-28T19:24:15Z**

The github tool is done: structuredOutput tagged by mode ('pullRequest' | 'openPullRequests', the list with truncated when GitHub has a further page). The git and ticket tools remain.

**2026-12-28T19:54:44Z**

The ticket tools are done: ticket_list is tagged by mode ('tickets' | 'cycles'), each with skipped and truncated; ticket_show is tagged by mode ('ticket' | 'tree' | 'body'). Only git remains.
