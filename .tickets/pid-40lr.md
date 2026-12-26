---
id: pid-40lr
status: closed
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
- Composer: pid-wweb -> pid-pviu (one design, one owner) -> pid-lk8i (drafts across restarts), pid-ogbf (keep the text of a refused command).
- Git and approvals: pid-yh90 -> pid-kdt0. pid-qwqr has no dependency, but it and pid-yh90 both edit runtime-js/src/builtins/git/index.ts, so rebase often.
- Files: pid-fuhk, pid-omu6.
- Small UI: pid-tshl, pid-mx7t, pid-78vj.
- Added on 2026-12-24, each on its own: pid-prs1 (start with a full disk), pid-hmlh (say when an extension's run is refused), pid-cogk (keys in bug reports).

PR #178 is merged, so nothing waits on it.

Expected collisions across lanes (keep edits small and rebase often):

- ui/lib/shell.dart: pid-wweb, pid-pviu, pid-mx7t, pid-78vj.
- ui/lib/conversation/conversation_page.dart: pid-tshl, pid-cq8t.
- Rust UI API and generated bridge (regenerate, never hand-merge): pid-wweb, pid-pviu, pid-lk8i, pid-m6u3, pid-cq8t, pid-w41x, possibly pid-gykd.
- Startup, install and notices code: pid-m6u3, pid-gykd (reconcile runs before proposals are recovered).
- Git tool index.ts: pid-yh90, pid-qwqr.
- File tools and approvals.ts: pid-fuhk, pid-omu6.

policy.db: pid-m6u3, pid-cq8t and pid-lk8i share one schema version bump and one migration from 2.1.0.

## Deferred

Compact tool calls (pid-7zpp), conversation list (pid-0ec5), body search (pid-xc34), past conversations for the agent (pid-n7fh), skills from git (pid-vl6x), renderers (pid-qyiv), shallow clone on the phone (pid-b99w), message timestamps (pid-0okq) and install card diff colours (pid-hhpk; owner, 2026-12-24: not in 2.2.0).

## Acceptance Criteria

Every P1 child is closed and meets the conditions above.


## Notes

**2026-12-24T17:40:29Z**

2.2.0 release notes (PR 187, pid-fuhk, pid-omu6): (1) Permission for a folder alone no longer lets anything delete, move or rename it with its contents: PiDroid asks for the contents too. An empty shared folder needs recursive to be deleted. (2) PiDroid now has delete_file and move_file tools. An installed extension with a tool of either name is turned off at the next start, with a notice saying to rename the tool and install it again; its files stay.

**2026-12-24T21:20:32Z**

2.2.0 release notes (PR 187), continued: folder write permissions given before 2.2.0 now also cover deleting and moving files under that folder, with no card. In /workspace the agent can delete without asking, as it already writes there without asking.

**2026-12-25T14:00:00Z**

2.2.0 release notes (pid-tv97): "An extension can no longer replace how another extension's or a built-in tool runs. It can still change the tool's description and input before you approve. A change made after you approve is refused."

**2026-12-26T07:56:00Z**

Owner, 2026-12-26, on the checks with the PiDroid dev app before 2.2.0: "I want to do as little as absolutely needed ... In this instance I'm ok skipping those checks and just validating the release build later." pid-cqll is closed unchecked; pid-tfxo stays open and pid-2vpx is priority 2, neither gating 2.2.0. For future features, a quick check against the real server stays the rule (CLAUDE.md, "Testing cadence").

**2026-12-26T08:50:54Z**

2026-12-26: pid-1xts (draft release step trial) no longer gates 2.2.0; it is priority 2 and stays open.

**2026-12-26T14:49:46Z**

2.2.0 released on 2026-12-26, tag v2.2.0 (188fcb44cfb7f59b548b5246dd23abcc368f55be). Unfinished and moved out of this epic (no parent): pid-1xts, pid-2vpx, pid-tfxo, pid-7lb3, pid-ef0m, pid-fj19, pid-ftvn, pid-ipil, pid-u32i, pid-unzz. pid-cqll was closed unchecked (see the note above).
