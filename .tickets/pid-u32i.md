---
id: pid-u32i
status: open
deps: []
links: []
created: 2026-12-25T02:54:49Z
type: bug
priority: 3
tags: [core, flaky, tests]
---
# Flaky: some integration tests fail when cargo test runs them in one process

Seen 2026-12-25 with cargo test --features test-hooks --test integration over source_install, app, js_boot and more: signin_mcp_app::no_token_exposure (panic at signin_mcp_app.rs:55), and once each source_install crash_between_generation_write_and_restart_boots_the_new_generation_once, rollback_to_base_only_and_to_an_older_generation and restore_under_a_newer_apk_replays_the_generation. Each passes run on its own. cargo nextest, which runs a process per test, was not tried. Likely shared process globals.

## Acceptance Criteria

The named tests pass when run with the others, or the cause is recorded.


## Notes

**2026-12-26T14:49:46Z**

Moved out of the released 2.2.0 epic (pid-40lr) on 2026-12-26, unfinished; it has no parent until it is prioritised.

**2026-12-27T20:25:33Z**

2026-12-27 (pid-prjd): source_install::rollback_to_base_only_and_to_an_older_generation also fails run alone under cargo nextest in a cloud session, on main's sources (converter calls 3, expected 2, source_install.rs:485), so for that one it is not a shared-process effect.

**2026-12-27T21:41:15Z**

2026-12-27: also source_install::cut_off_replay_reruns, run by cargo test in one process with providers_runtime::debug_model_provider_follows_conversation, failed 3 of 3 at source_install.rs:745 ('git runs: NotFound'); it passes alone and under nextest.

**2026-12-28T16:22:34Z**

2026-12-28 (pid-hep8): source_install::overlay_adds_a_tool_to_a_builtin_end_to_end and source_install::install_installs_the_shown_commit_and_restarts_when_idle each failed once at a git command in core/pidroid-core/tests/common/mod.rs (git(), L737) and passed on rerun. The error text was not kept.
