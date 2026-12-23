# Keys in Backups Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** An export can include the user's credentials, and a restore adds them.

**Architecture:** `export.rs` writes and reads one extra member, `keys/secrets.json`; `SecretStore` produces and
merges its entries. The cipher reaches export from the agent and restore from the host bridge.

**Tech Stack:** Rust (`age`, `tar`), Kotlin, Pigeon, Flutter.

**Spec:** `docs/superpowers/specs/2026-12-23-backup-keys-design.md`

## Global Constraints

- `FORMAT` is 4; a restore accepts 3 and 4 (a format 3 archive with `keys/` is refused).
- No key value in logs, errors, summaries, the audit log or any UI.
- An entry under a name the device has is never replaced.
- Comments describe the code as it is. Ticket: pid-f44e.

## Review Focus

- A secrets file the device cannot open: export with keys and restore with keys fail with a plain error, nothing
  changed (Tasks 1, 2).
- A crafted archive: oversize member, duplicate names, invalid binding, an entry under `keys/` other than the
  member (Task 2).
- A fresh install with no `keys/` directory restores keys (Task 2).
- A restored sign-in refreshes and does not read "Sign in again" (Task 1).
- The checkbox is off again for the next export; an export resumed after process death asks again (Task 3).

---

### Task 1: Export the entries

**Files:** `core/pidroid-core/src/secrets/mod.rs`, `export.rs`, `agent.rs`; test `tests/export.rs`.

**Produces:** `SecretStore::exportable(&self) -> Result<Zeroizing<Vec<u8>>, SecretError>` (the member's bytes);
`export_locked(dir, out, pass, keys: Option<&[u8]>)`; `Agent::export(out, pass, include_keys: bool)`.

- [ ] Failing tests: without the box no `keys/` member; with it, API keys are there, a refreshable sign-in carries
  its refresh token and not its access token, one without a refresh token keeps its access token; the secrets file
  being unreadable fails the export and leaves no archive; no value in the summary or audit.
- [ ] Implement; `export_dir` (CLI) passes `None`.
- [ ] A restored-shape sign-in is renewed by the refresher (test beside the existing refresh tests).
- [ ] Commit.

### Task 2: Restore them

**Files:** `export.rs`, `secrets/mod.rs`, `jni/mod.rs`, `ui/api` types as needed,
`ui/android/app/src/main/java/app/pidroid/core/Native.kt`, `restore/RestoreActivity.kt`; test `tests/export.rs`.

**Produces:** `RestoreSummary::keys: Vec<String>` (names, sorted); `restore(root, archive, pass, confirm,
cipher: Option<Arc<dyn SecretCipher>>)` (an archive with keys and no cipher is refused);
`SecretStore::merged(live: &Path, entries, cipher, out: &Path)`.

- [ ] Failing tests: keys restored and open on a fresh directory; an existing name keeps its value; format 3
  restores; every crafted case in Review Focus fails with the data directory unchanged; inspect lists names only.
- [ ] Implement per the spec's "Restore order". `Native.restore` takes the `HostBridge`.
- [ ] Restore screen text: `Keys added (keys already on this device are kept):` and the names, or `Keys in this
  backup: none`; Kotlin unit test.
- [ ] Commit.

### Task 3: The checkbox

**Files:** `ui/pigeons/host.dart` (generated code follows), `HostChannel.kt`, `Backup.kt`, `Native.kt`,
`jni/mod.rs`, `ui/lib/host.dart`, `ui/lib/settings/backup_page.dart`, the fake host; test
`ui/test/backup_page_test.dart`, `docs/testing/user-journeys.md`, `ui/integration_test/app_test.dart`.

**Produces:** `exportTo(String uri, String passphrase, bool includeKeys)`.

- [ ] Failing widget tests: off by default; ticked passes `true`; the warning line shows.
- [ ] Implement: `CheckboxListTile` "Include API keys and sign-ins" with "Anyone who opens the backup can use them."
- [ ] Extend the `export_restore` journey: export with keys, and after the restore the key still works.
- [ ] `flutter test`, analyze, format **after the last edit**; commit.

### Task 4: Device check and review

- [ ] Run `export_restore` and what it depends on; `failed=0`; emulator deleted.
- [ ] One final review; fix; close pid-f44e; open the PR.
