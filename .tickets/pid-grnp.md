---
id: pid-grnp
status: open
deps: [pid-aubq]
links: []
created: 2026-12-31T16:50:55Z
type: task
priority: 3
parent: pid-sov5
tags: [phase-10, security, owner-observations, core]
---
# Trusted side: file and fetch services, when a slice first needs them

docs/superpowers/specs/2026-12-28-trusted-side-design.md sections 5 and 11; section 'Carried findings' of docs/superpowers/plans/2026-12-31-trusted-side-split.md. Not built in steps 1 and 2, since no permission event needs them. Build each with the first slice that does (the review slice is expected to need files). Carries paper review finding 10: requests of the trusted side use the strict address rule sign-in uses (egress/auth_http.rs), which also checks addresses written as numbers, and none may reach the local sockets PiDroid reserves; and finding 12: an address or a file path named by the untrusted side is fetched or read 'for this call' under the ordinary permission check, which is the default way to call the service, files only inside the VFS and never through a link; MCP sign-in stays the named exception.

## Acceptance Criteria

Tests for each: a numeric private address is refused, a reserved socket is refused, and a path or address the call may not use is refused.

