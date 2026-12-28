---
id: pid-2kg8
status: open
deps: []
links: [pid-omnu]
created: 2026-12-28T22:39:16Z
type: task
priority: 2
tags: [core, runtime-js]
---
# Make fs-tools and fs-search standalone extensions

Owner decision 35: neither built-in stands alone yet, though both pass the built-in import check. (1) The core declares their permissions by tool name (runtime-js/src/approvals.ts: declareCapabilities for read, write, edit, delete, move, grep, find, ls), not from the extension. (2) move relies on VfsExecutionEnv.moveFile, which is not part of an official API (runtime-js/src/builtins/fs-tools/index.ts). (3) delete and move need an official way to declare the contents-of-a-folder request the core builds for them (contentsRequest and taken in approvals.ts). Related: pid-omnu moves tickets, device and calendar to the permissions export. Source: pid-fics plan, docs/superpowers/plans/2026-12-28-extension-apis.md.

## Acceptance Criteria

fs-tools and fs-search declare their own permissions and use only Pi Durable and pidroid:* APIs; the core names none of their tools; cards and saved permissions are unchanged

