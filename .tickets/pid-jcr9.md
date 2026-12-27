---
id: pid-jcr9
status: closed
deps: [pid-2jly, pid-2qwm]
links: [pid-a2ta]
created: 2026-12-25T10:12:46Z
type: task
priority: 1
tags: [runtime-js, design, release-2-4]
---
# Let an extension declare requests computed from a call's arguments

The Tinfoil built-in declares its calls' requests with runtime internals (declareCapabilities, netRequest, readsPages in runtime-js/src/approvals.ts), which manifest request templates cannot express: a URL from its settings, a request that depends on the mode, a normalized page list. By owner decision 35 it is therefore core. Making it stand alone needs a public dynamic-declaration API, including who may mark a request always_ask and name pages. Source: docs/superpowers/plans/2026-12-25-tinfoil-fetch-approval.md, open decision 4.

## Acceptance Criteria

A design says whether to add the API; if so, the Tinfoil built-in can declare its requests with it.


## Notes

**2026-12-27T02:27:06Z**

2026-12-27: raised to P1 for the release after 2.3.0 (epic pid-tg2e). It is the prerequisite for letting git, github and tinfoil ask for permission through public extension APIs. Source: the architect's analysis of the git push check in the core (2026-12-27), made after the owner said: "We should be able to handle all permissions from within the extension. If not, figure out the core functionality that is missing to allow extensions to handle this themselves rather than polluting the PiDroid core with extension-specific code." Owner decision 35 applies. Design it together with pid-jlvo (extensions as registered objects), so existing extensions are refactored once.

**2026-12-27T02:38:50Z**

Architect (2026-12-27): shape it so it does not wait for pid-jlvo: the extension exports its declarations as a plain value, with no top-level call. That moves into pid-jlvo's object unchanged, so the built-ins are converted once. Nothing here needs the owner first.

**2026-12-27T04:03:34Z**

Design: docs/superpowers/specs/2026-12-27-extension-permissions-design.md (architect approved, 2026-12-27). Built: the permissions export and pidroid.declares; github converted. git and tinfoil need marked and named requests, so pid-nwc3 converts them.

**2026-12-27T04:10:00Z**

2.4.0 release note: `permissions` is now an export name PiDroid reads from an extension's entry module; an installed extension that exports something else under it is turned off after the update. An installed extension's says is not shown (it would appear under "The agent says"): pid-nwc3 gives it a place under "the tool says".

**2026-12-27T04:51:45Z**

Checked on the branch: npm test 806/806, pr-checks rustfmt, rust and flutter, and 248/248 ext, git, github, tinfoil and approval integration tests. Reviewed by a fresh subagent. PR to follow pid-2qwm's (#282).
