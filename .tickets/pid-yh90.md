---
id: pid-yh90
status: in_progress
deps: [pid-ba05]
links: [pid-ba05]
created: 2026-12-14T21:21:23Z
type: feature
priority: 1
parent: pid-40lr
tags: [core, runtime-js, security, daily-reliability]
---
# Add an always-ask approval request that standing grants never cover

Some actions should ask every time, even when a broader standing grant would cover them. The first user is the git tool's force push and remote branch delete (push with force or delete set). The owner wants these gated behind an approval (owner, 2026-12-14: "We could maybe gate forced pushes specifically behind a approval, since they are a bit of a destructive action").

Today the git tool (runtime-js/src/builtins/git/index.ts) declares an extra net `call` request on `<remote url>/force-push` for these pushes. Rust net requests take only {method, url} args (core/pidroid-core/src/broker/request.rs, net_checked), so there is no way to mark a request as one a grant must not cover. Any grant on the origin, including the one an ordinary push needs, prefix-covers `/force-push`, so a user who approved github.com once is not asked again for force pushes.

Add a marker on a declared request (or a verb or path convention) that the Rust broker never satisfies from a standing or prefix grant, so it always shows a card. Then use it in the git tool and make its description match. Source: Phase 7b Task 4 review (2026-12-14) and the owner's answer the same day.

## Acceptance Criteria

A force push or remote delete through the git tool shows an approval card every call, even with a standing grant on the origin; a Rust test pins that standing grants never cover the marked request.


## Notes

**2026-12-24T15:50:08Z**

The always-ask marker is set by JavaScript, so it gates the agent's git tool, not extension code.
