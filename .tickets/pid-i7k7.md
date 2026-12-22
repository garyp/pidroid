---
id: pid-i7k7
status: open
deps: []
links: []
created: 2026-12-22T16:45:42Z
type: task
priority: 3
tags: [runtime-js, upstream]
---
# Adopt new pi 1.11 capabilities where they help

Not adopted in the 1.11.0 upgrade: ToolNamespace.pending and Extension.namespaces (could replace part of mcp-http's waiting); ToolRegistration.subject (what each nested call acted on); Conversation.abort() returns withdrawn queued inputs (Stop could restore them to the composer); onRunEnd hook, HookApi.agent, recordUsage; discoveryCatalog for subagents; FileSystem.openFileSearch (file completion); pi-mcp fetch option for sign-in.

