---
name: Feature-gated tests
description: Default runs skip feature-gated tests; a new host fn or a stored-schema bump breaks pinned fixtures
last-checked: 2026-12-19
---

Some tests are behind Cargo features, and a default `cargo nextest` run skips them. When you change a shared
struct, grep for every test that builds or checks it, e.g. `cold_build_of_the_real_base_then_hit`, which a field
change broke while the default run passed.

Two pinned fixtures that only test.sh's `--features pidroid-core/test-hooks` workspace pass checks (found 2026-12-19,
after several tasks' focused runs passed):

- A new host function: add its name, in sorted place, to `core/pidroid-core/tests/fixtures/host_table.txt`
  (`approvals.rs` `no_host_fn_answers_approvals`, `ext_propose.rs` `no_runtime_path_installs`).
- A schema version bump of any stored format (`policy.db`, `surfaces.db`, ...): re-capture the never-tagged
  `datadir-2.0.0` fixture with `PIDROID_FIXTURE_OVERWRITE=1 scripts/capture-datadir-fixture.sh`, with test.sh's
  `CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_STRIP=symbols` so it reuses that build. Otherwise
  `backup.rs` (`format_versions_pinned`, `release_fixture_opens`, ...) refuses the old version.
