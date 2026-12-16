---
name: Android refuses hard links
description: link(2) fails EACCES for app files on Android; use hard_link with a rename_no_replace fallback
last-checked: 2026-12-16
---

- Android's SELinux policy refuses `link(2)` on the app's own files (`EACCES`, `PermissionDenied`). Desktop tests pass,
  so the failure shows only on a device or emulator.
- For a create-only write (temp file, then a name that must not be replaced), hard link and fall back to
  `crate::ext::snapshot::rename_no_replace` (`renameat2(RENAME_NOREPLACE)`) on `PermissionDenied`, as
  `templates.rs` `write_new_template` and `jsbuild/repo.rs` `link_new` do.
- To see the core's own log lines from an emulator run, pass `KEEP_LOGCAT=<file>` to `scripts/emulator-selftest.sh`
  and grep the file for `pidroid_core::`.
