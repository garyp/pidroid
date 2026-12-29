---
name: Feature-gated tests
description: Default runs skip feature-gated tests; a new host fn breaks a pinned fixture; a schema bump needs a 2.0.0 migration
last-checked: 2026-12-29
---

Some tests are behind Cargo features, and a default `cargo nextest` run skips them. When you change a shared
struct, grep for every test that builds or checks it, e.g. `cold_build_of_the_real_base_then_hit`, which a field
change broke while the default run passed.

Pinned fixtures that only a `--features pidroid-core/test-hooks` run checks, so a focused run without it passes (found
2026-12-19):

- A new host function: add its name, in sorted place, to `core/pidroid-core/tests/fixtures/host_table.txt`
  (`approvals.rs` `no_host_fn_answers_approvals`, `ext_propose.rs` `no_runtime_path_installs`), and add it to
  `core/pidroid-core/tests/host_functions.txt` (`interface_pin.rs`; a removed name stays there and is listed in
  `RETIRED_HOST_FUNCTIONS`).
- A new host function must also refuse junk arguments, even when it takes none (`device_online` parses a
  `deny_unknown_fields` empty struct): `adversarial_boundary::decoders_never_panic` calls every one with hostile
  text. The quick tier runs it, with the other pinned-list tests (`core/.config/nextest.toml`, `profile.quick`).
- A schema version bump of any stored format (`policy.db`, `surfaces.db`, ...): 2.0.0 is released, so the bump
  needs a migration from 2.0.0's version (AGENTS.md, "Data compatibility"). For `policy.db` and `surfaces.db`, add the
  change to `SINCE_2_0_0` and to the migration in their open; never edit `SCHEMA` (2.0.0's, frozen). Never re-capture
  a release fixture (`datadir-<version>`): it is what that release wrote, and `backup.rs`
  (`format_versions_pinned`, the `release_*opens*` and `export_archive_*_restores` tests) opens it to prove the
  migration. Phase 8 re-captured it after a bump instead
  (2026-12-19), which hid a missing migration until the next rebase (pid-t28a).

The two really-full-disk tests in `source_install.rs` are `#[ignore]`, so neither CI nor `test.sh` runs them. After a
change to what a full disk does: `mount -t tmpfs -o size=300m tmpfs /tmp/full`, then run the integration tests with
`PIDROID_FULL_FS_DIR=/tmp/full` and the arguments `source_install::a_really --ignored --test-threads=1`.
