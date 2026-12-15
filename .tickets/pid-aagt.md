---
id: pid-aagt
status: closed
deps: []
links: []
created: 2026-12-15T03:04:36Z
type: bug
priority: 1
tags: [core, android, tests]
---
# Let restore bring back installed extensions before the first boot

Restoring a backup that holds an installed extension fails in a fresh process with 'corrupt archive: extension "fetch-page" "1.0.0": name: "fetch-page" is the name of a built-in or reserved extension'. core/pidroid-core/src/export.rs (restore inspect, around L1030) calls ext::store::check_row, which calls manifest::parse_manifest, which calls ext::is_reserved_name (core/pidroid-core/src/ext/mod.rs). That treats every name as reserved while the build's derived registry is empty, which it always is in the restore process (no agent boot yet). Seen in the Phase 7b sharded UI run (2026-12-15): export_restore ran on the shard after a journey had installed fetch-page, and the restore screen refused the file (DRIVE-FAIL: the restore screen did not accept the passphrase). It predates 7b (Phase 7 made built-in names derived from the build). Fix options: compute the base build's derived facts without a boot for the check, or check only name validity at restore and leave the reserved check to load time (store.rs check_row on read runs after the boot has set the registry).

## Acceptance Criteria

A backup with an installed extension restores on a fresh install; a test covers it


## Notes

**2026-12-15T12:56:18Z**

export_restore passed on the emulator after extension_fetch_card installed fetch-page (2026-12-15); tests/restore_before_boot.rs covers it.
