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


## Notes

**2026-12-23T17:13:35Z**

2026-12-23: owner skipped pending namespaces: mcp-http's wait has to stay, since a script's api() cannot list a connecting server's tools, so adopting it simplifies nothing.

**2026-12-24T14:47:36Z**

2026-12-24: reviewed with the owner, who deferred the other leftovers. No current use found: onRunEnd (no run-end feature), recordUsage (no spend outside entries and tool results), discoveryCatalog (no subagent tool yet; belongs with the sub-agents design), pi-mcp fetch option (sign-in runs in Rust).
