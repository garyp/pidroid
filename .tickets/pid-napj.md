---
id: pid-napj
status: closed
deps: []
links: []
created: 2026-12-27T11:01:14Z
type: chore
priority: 1
tags: [owner, tooling, docs, release-2-4]
---
# Decide whether a PR waits for CI after its local checks pass

2.3.0 retrospective. Threads ran scripts/pr-checks.sh on the final commit and then, in most cases, also waited for the same checks in GitHub Actions before merging. A PR run that includes the Rust job took about 25 to 37 minutes on 2026-12-26 (for example the ci.yml runs started 16:06, 17:05, 19:17 and 22:01 UTC). Separately, one reviewed and checked PR (#265) was held because the session's permission check refused the merge until it was shown the owner's messages: the repository's instructions do not say who may merge.

Proposed rule: a thread merges its own PR once code review (and product and architecture acceptance where they apply) is done and pr-checks.sh passed on the final commit; CI runs as a backstop and a failure on main is fixed at once. PRs from outside contributors or bots still need CI. The alternative is to make CI the only gate and drop the local run; the repository is public, where GitHub's standard runners are free, so this costs waiting time rather than money.

Owner question: which gate, and may threads merge their own PRs on it?

## Acceptance Criteria

AGENTS.md, 'Testing cadence', says what must pass before a merge, whether to wait for CI, and who merges.


## Notes

**2026-12-27T11:02:23Z**

Product ranking, 2026-12-27 (2.3.0 retrospective): in 2.4.0. P1. It needs the owner's answer; until then the coordinator merges, as the project instructions allow, after local checks pass.

**2026-12-27T11:11:43Z**

Owner, 2026-12-27: "Yeah that's fine. If local checks equivalent to what's in CI have already run then the thread can merge." Recorded in AGENTS.md, 'Testing cadence'.
