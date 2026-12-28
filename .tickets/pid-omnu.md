---
id: pid-omnu
status: in_progress
deps: [pid-w3eh, pid-fics]
links: [pid-2kg8]
created: 2026-12-27T19:45:38Z
type: task
priority: 2
parent: pid-brni
tags: [runtime-js, release-2-5]
---
# Move tickets, device and calendar to the permissions export

These three built-ins compute their permission requests through runtime internals; use the official permissions export (pid-jcr9) instead. Source: Architect's survey: docs/superpowers/specs/2026-12-27-builtins-extensions-and-core-survey.md, section 5. Order (architect): the pid-jlvo design, then its build (pid-w3eh), then this.

## Acceptance Criteria

The three built-ins import no runtime internals for permissions; cards and saved permissions are unchanged.

