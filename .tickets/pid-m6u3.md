---
id: pid-m6u3
status: closed
deps: [pid-prqv]
links: [pid-prqv, pid-fj19]
created: 2026-12-19T00:00:00Z
type: bug
priority: 1
parent: pid-40lr
tags: [git-source, core, owner-observations, daily-reliability]
---
# Persist pending proposals across restarts instead of holding them in memory

Owner decision: everything in PiDroid should be durable and recoverable if the app goes to sleep or is killed by the system. Pending proposals are currently held in memory only, so they vanish on a restart.

Evidence:
- core/pidroid-core/src/jsbuild/proposal.rs documents SourceProposals as "One at a time, in memory only (a restart clears it); a new proposal replaces the old one, whose card goes and whose answer is then refused."
- The same pattern should be checked for extension proposals (core/pidroid-core/src/ext/proposal.rs) and skill proposals.
- A user can sleep the phone, Android can kill the app, or a source-code proposal can be lost while its candidate build is still being evaluated. On return there is no card and no record that a proposal existed; the agent must regenerate it.
- The proposal is already pinned by a digest and contains the built candidate and the exact commit. Persisting that record is compatible with the security model: do not re-read the working copy on recovery, restore the pinned proposal/card and the approved-waiting-install state.

What to persist:
- The staged proposal (description, pinned commit/digest, base generation/commit, candidate report/build).
- The published source card shown in the Inbox, if any.
- An approved proposal waiting for the agent to become idle.
- Equivalent state for extension and skill proposals, or a shared proposal-store abstraction if they differ.

## Acceptance Criteria

After a process death, a pending source proposal is still in the Inbox and can be answered; an approved proposal still installs when the agent next becomes idle; no duplicate proposal is required. Tests cover recovery at each state (staged/evaluating, card pending, approved waiting to install).

## Notes

**2026-12-24T15:46:39Z**

Design guidance (architecture review, 2026-12-24): keep pending proposals in Rust's policy.db, following the ext_proposals table, never harness.db. Persist the pinned commit, digest, base generation, card, build report and state (evaluating, waiting, approved); keep large build output in files and verify its digest on load; never re-read the working copy. On boot, re-run an unfinished evaluation from the pinned commit; if the base changed, drop the proposal and file a notice. Backups: a restore never brings proposals in from the archive (export.rs deletes ext_proposals when staging), and a selective restore that leaves Extensions alone keeps the device's own pending ones (export/compose.rs). Keep both behaviours, handle any new table in the same two places, and never restore an approval waiting to install or a source proposal. Schema: share one policy.db version bump and one migration from 2.1.0 with pid-cq8t and the draft-persistence ticket (pid-lk8i). Startup order: reconcile (pid-gykd) runs before proposals are recovered. Share only the lifecycle (stage, publish, answer, recover), not a generic framework. Scope: source, extension and skill proposals survive; skill proposals were kept in memory on purpose (plan 2d F20), which this changes. Extension proposals are already stored (ext_proposals), so check their recovery rather than rebuild it.
