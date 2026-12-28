---
id: pid-omnu
status: closed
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


## Notes

**2026-12-28T23:24:06Z**

Done: the three export permissions, ask for them in pidroid.declares and default-export definePiDroidExtension objects; runtime-js/test/builtin-permissions.test.mjs pins requests and traits. tickets stays out of publicBuiltins (yaml import, see pid-0q79).
