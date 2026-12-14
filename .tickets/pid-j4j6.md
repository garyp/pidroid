---
id: pid-j4j6
status: open
deps: []
links: []
created: 2026-12-14T03:15:51Z
type: feature
priority: 2
tags: [core, upstream]
---
# Delete conversation

Waits for upstream Pi Durable deletion: earendil-works/pi#11026 and PR #12562 (Harness.deleteConversations). Adopt it when released, with secure delete on; delete the conversation's attachments, pins and surfaces too; deleting the open conversation switches to another one first (v1 fix/bug-triage 8ea77ff). docs/superpowers/decisions/post-v1-backlog.md.

