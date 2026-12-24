---
id: pid-40lr
status: open
deps: []
links: []
created: 2026-12-24T15:46:38Z
type: epic
priority: 1
tags: [daily-reliability]
---
# Daily reliability and small fixes (2.2.0)

The release after 2.1.0: reliability fixes and small, well-specified improvements. The owner asked (2026-12-24) for work that is mostly straightforward and needs little design back and forth, checked against the open P1 and owner-observations tickets.

Release gate: the P1 children. The P2 children go in if they are done by then. Children carry the tag daily-reliability.

For every child: shown working on a run.cloud emulator, data written by 2.1.0 still opens (a new or changed stored format follows AGENTS.md, "Data compatibility"), and a line in the changelog entry when the release is cut.

## What can run in parallel

Each line is one lane; lanes are independent of each other. Within a lane, go left to right. An arrow is a dependency recorded in the tickets; a comma means no dependency, but the same files, so one agent takes them in turn.

- Proposals: pid-prqv -> pid-m6u3 -> pid-cq8t, pid-w41x. pid-gykd is independent and can start at once.
- Composer: pid-wweb -> pid-pviu (one design, one owner).
- Git and approvals: pid-yh90 -> pid-kdt0. pid-qwqr has no dependency, but it and pid-yh90 both edit runtime-js/src/builtins/git/index.ts, so rebase often.
- Files: pid-fuhk, pid-omu6.
- Small UI: pid-tshl, pid-mx7t, pid-78vj.

pid-wweb, pid-pviu, pid-mx7t and pid-78vj all edit ui/lib/shell.dart: keep those edits small and rebase often. PR #178 is merged, so nothing waits on it.

## Deferred

Compact tool calls (pid-7zpp), conversation list (pid-0ec5), body search (pid-xc34), past conversations for the agent (pid-n7fh), skills from git (pid-vl6x), renderers (pid-qyiv), shallow clone on the phone (pid-b99w), message timestamps (pid-0okq) and install card diff colours (pid-hhpk; owner, 2026-12-24: not in 2.2.0).

## Acceptance Criteria

Every P1 child is closed and meets the conditions above.

