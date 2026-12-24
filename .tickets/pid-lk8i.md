---
id: pid-lk8i
status: closed
deps: [pid-pviu]
links: [pid-pviu]
created: 2026-12-24T15:50:08Z
type: feature
priority: 2
parent: pid-40lr
tags: [ui, core, ux, daily-reliability]
---
# Keep composer drafts across restarts

Split from pid-pviu (2026-12-24): per-conversation drafts first, restart survival after. A product preference, not a design problem, but it adds core and schema work.

The Rust core stores drafts (not Dart, not SharedPreferences): text, staged attachments, chosen skill and prompt template per conversation. Backups do not include them. A draft attachment whose file is missing is dropped. Share one policy.db version bump and one migration from 2.1.0 with pid-m6u3 and pid-cq8t.

Start now (product, 2026-12-24). It needs two open pull requests: 185 (ui/lib/composer_drafts.dart) and 188 (the SINCE_2_1_0 step in core/pidroid-core/src/policy/schema.rs). Work on a branch that holds both; they conflict only in two agent-memory files. Add the draft tables to SINCE_2_1_0 and bump the version to 15. Open the pull request for merging after both. Do pid-ogbf in the same work. Text typed before any conversation exists is kept too. A sent or cleared draft does not come back after a restart.

## Acceptance Criteria

After the app is killed and reopened, each conversation shows the draft it had; a missing attachment file is dropped without an error that blocks the draft; a backup holds no drafts.


## Notes

**2026-12-24T17:51:32Z**

policy.db 14 adds proposal tables in the SINCE_2_1_0 step (PR 188). Architecture review (2026-12-24): a later schema change before 2.2.0 bumps the version while still extending that one step, so dev databases get the clear Clear storage error.

**2026-12-24T23:42:22Z**

Product dropped "text typed before any conversation exists is kept too" for 2.2.0 (2026-12-24): it only affects a new install before its first send.
