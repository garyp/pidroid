# Selective Restore Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The restore screen lets the user tick which parts of a backup replace the device's data.

**Architecture:** The archive is unpacked and validated as today. Directories of unticked parts are left out of the
swap; `policy/`, `config/` and a half-ticked `vfs/files` are composed in staging from both sides. The one existing
swap, commit and rollback path stays.

**Tech Stack:** Rust (rusqlite `ATTACH`), Kotlin, Pigeon, Flutter.

**Spec:** `docs/superpowers/specs/2026-12-23-selective-restore-design.md` (ticket pid-zjx0).

## Global Constraints

- All or nothing: a failure or crash leaves the device as it was.
- A ticked part replaces the device's; an unticked part is left as it is; all are ticked by default.
- The export format does not change; format 3 and 4 archives restore.
- Everything in the archive is validated as today, ticked or not.
- Part ids, in this order: `conversations`, `files`, `extensions`, `skills`, `settings`, `permissions`, `keys`.
- `pidroid-cli` restores everything.
- No new third-party libraries. Comments describe the code as it is (AGENTS.md).

One refinement of the spec's approach A: a directory whose part is unticked is not copied into staging, it is left
out of the swap. Same result, one crash-safety path, far less copying.

## Review Focus

- A crash at any move of a partial restore leaves every file as before (Task 2).
- A fresh install with parts unticked: there is nothing to keep, and the restore still succeeds (Task 2).
- `vfs/files/skills` on the device is a symlink or a plain file: never followed; the restore fails and changes nothing
  (Task 2).
- A restored default model naming a provider that was not restored: the app starts and picks a usable model (Task 2).
- Rotating the restore screen keeps the ticks (Task 4).

---

### Task 1: Parts, and composing `policy.db`

**Files:**
- Create: `core/pidroid-core/src/export/compose.rs`
- Modify: `core/pidroid-core/src/export.rs` (`mod compose;`, re-export `Part`, `Parts`; `stage`'s row filtering)
- Test: unit tests in `compose.rs`; `core/pidroid-core/tests/export.rs`

**Interfaces — Produces:**
```rust
pub enum Part { Conversations, Files, Extensions, Skills, Settings, Permissions, Keys } // Copy, Ord
impl Part { pub const ALL: [Part; 7]; pub fn as_str(self) -> &'static str; pub fn parse(s: &str) -> Option<Part>; }
pub type Parts = std::collections::BTreeSet<Part>;
/// Writes `staged` (the filtered archive's policy.db) as the restore leaves it, taking rows from `device`
/// (a snapshot of the live one) as `parts` says.
pub(super) fn policy_db(staged: &Path, device: &Path, parts: &Parts) -> Result<(), ExportError>;
```

Where each table's rows come from ("side of X" = archive if X is ticked, else device):

| Table | Rows |
|---|---|
| `audit`, `notices`, `reports` | side of Conversations (the base file, so the append-only log is never edited) |
| `approvals` | side of Conversations; with Conversations unticked and Extensions ticked, also delete unanswered or undelivered ones whose `task_id` is in `ext_runs` |
| `ext_runs` | device's, only when both Conversations and Extensions are unticked; else empty |
| `grants` with `scope = 'always'` | side of Permissions |
| other `grants` | device's when Conversations is unticked; else none |
| `extensions`, `ext_proposals` | side of Extensions |
| `settings` | side of Settings; the `install_id` row is always the device's |
| `budget_usage` | always the device's |

Copy `grants` without `id`. When Conversations is unticked the base is the device's file, so the result is moved over
`staged`.

- [ ] **Step 1: Tests** in `compose.rs`: build two `policy.db`s with `PolicyStore::open` and one marked row per table
  and per grant scope in each; `each_table_follows_its_part` checks the table above for: all ticked, none but
  `permissions`, none but `conversations`, none but `extensions`, none but `settings`.
- [ ] **Step 2: Tests** in `tests/export.rs`: `settings_restore_from_the_backup` (source has `agent.default` and
  `budget.limits`; a full restore brings both, and keeps the destination's `install_id`);
  `bad_settings_are_refused` (an unparsable `budget.limits` value gives `ExportError::Corrupt`, device unchanged).
- [ ] **Step 3: Run, expect failure:**
  `cargo nextest run --manifest-path core/Cargo.toml -p pidroid-core --features test-hooks -E 'test(/compose|settings_restore|bad_settings/)'`
- [ ] **Step 4: Implement.** `policy_db` with `ATTACH` and `INSERT … SELECT` in one transaction. In `stage`, replace
  the two `DELETE`s: delete every `settings` row except `agent.default` and `budget.limits`, parse those two with the
  types `models.rs` and `gateway.rs` read them with (else `Corrupt`), and delete all `budget_usage`.
- [ ] **Step 5: Run, expect pass. Commit** `core: compose policy.db from a backup and the device by part`.

### Task 2: Restore the ticked parts

**Files:**
- Modify: `export.rs`, `export/compose.rs`, `datadir.rs` (rollback), `skills.rs` (merge), `policy` audit kind,
  `jni/mod.rs` (compile only: pass all parts)
- Test: `core/pidroid-core/tests/export.rs`

**Interfaces — Produces:**
```rust
pub fn restore_with_keys(root: &Path, archive: &Path, passphrase: &str, confirm: RestoreConfirm,
    parts: &Parts, open_cipher: OpenCipher) -> Result<RestoreSummary, ExportError>;
// restore() keeps its signature and restores every part.
ExportError::NothingSelected
ExportError::Keep { part: Part, what: String } // the device's data for an unticked part cannot be read
// skills.rs
pub(crate) fn merge_records(user: Option<&[u8]>, ext: Option<&[u8]>) -> Result<Option<Vec<u8>>, SkillsError>;
// AuditKind::Restore gains `#[serde(default)] parts: Vec<String>`
```

Swap rules:

| Directory | Swapped when |
|---|---|
| `db`, `vfs/inbox` | Conversations |
| `vfs/extensions`, `js/overlay`, `js/git` | Extensions |
| `vfs/workspace` | Files |
| `vfs/files` | Files. With Skills unticked, the device's `skills/` is first copied into staging |
| `vfs/files/skills` alone | Skills without Files; kept aside as `.replaced/vfs/skills`, never under `.replaced/vfs/files`, which rollback would mistake for the whole tree |
| `policy`, `config` | always (composed) |

- Only with Conversations ticked: write the Durable stamp and restored marker, and remove `backups/`.
- Only with Extensions ticked: empty `ext-staging`.
- Without Keys, the archive's keys are ignored and the cipher is not opened.
- `config/`: `instructions.md`, `mcp.json`, `providers.json` from the side of Settings; `skills.json` from
  `merge_records` with `user/…` entries from the side of Skills and `ext/…` entries from the side of Extensions.
- The device's `policy.db` is opened with `PolicyStore::open` (which migrates it) and snapshotted with `snapshot_db`.
- Copies keep symlinks as symlinks and never follow one.
- `Keep` message: `PiDroid could not read this device's <part>, so nothing was changed.`

- [ ] **Step 1: Tests** (`tests/export.rs`, helper `restore_only(dest, archive, &[Part])`; source and destination
  each have a distinct conversation, attachment, file, user skill, extension, instructions, grant and limit):
  - `each_part_alone` — for each `Part` but Keys: that part is the backup's, every other equals the destination's
    before (compare with `snapshot`, plus the policy rows).
  - `all_but_skills_keeps_the_device_skills`, `nothing_ticked_changes_nothing` (`NothingSelected`).
  - `skill_approvals_follow_their_side`.
  - `conversations_drop_scoped_grants`.
  - `keys_unticked_adds_none` (the cipher closure panics if called).
  - `interrupted_partial_restore_rolls_back` — for `{Skills}` and `{Files, Settings}`, at every move `1..` until the
    restore completes: after `DataDir::open` the tree equals the one before.
  - `partial_restore_onto_a_fresh_directory`.
  - `linked_skills_directory_is_not_followed` — `Keep { part: Skills, .. }`, nothing changed, the link's target intact.
  - `restored_default_without_its_provider` — Settings only, default naming a model of an extension that is not
    restored: `Agent::start` succeeds and a turn uses an available model.
  - `restore_audit_names_the_parts`.
- [ ] **Step 2: Run, expect failure** (`-E 'binary(integration) & test(/^export::/)'`).
- [ ] **Step 3: Implement.** `debug_restore_interrupted` takes `parts` too.
- [ ] **Step 4: Run, expect pass**, also `test(/^backup::/)` and clippy.
- [ ] **Step 5: Commit** `core: restore only the chosen parts of a backup`.

### Task 3: What the backup holds, over JNI

**Files:**
- Modify: `export.rs` (`RestoreSummary`), `jni/mod.rs`, `core/Native.kt`, `restore/RestoreActivity.kt` (the call)
- Test: `tests/export.rs`

**Interfaces — Produces:**
```rust
// RestoreSummary gains:
pub conversations: bool,            // the archive has db/harness.db
pub skills: Vec<String>,            // user skill directory names, sorted
pub overlay: bool,                  // the archive has changes to PiDroid
pub instructions: bool,
pub providers: u32,
pub mcp_servers: u32,
pub default_model: Option<String>,
pub limits: Option<BudgetLimits>,
// `files` counts vfs/files and vfs/inbox entries outside vfs/files/skills
```
`restore_json` adds `"conversations","skills","overlay","instructions","providers","mcpServers","defaultModel",
"limits":{"dailyRequests","dailyBytes"}|null`. `Native.restore(host, dataDir, archive, passphrase, digest, parts)`,
`parts`: a JSON array of part ids; an unknown id is an error.

- [ ] **Step 1: Test** `inspect_reports_each_part` with the Task 2 source. Run, expect failure.
- [ ] **Step 2: Implement.** Run, expect pass. Build `:app:buildRustDebug` so the JNI code compiles.
- [ ] **Step 3: Commit** `core: describe a backup part by part`.

### Task 4: Checkboxes on the restore screen

**Files:**
- Modify: `ui/pigeons/host.dart` (regenerate), `restore/RestoreActivity.kt`, `ui/lib/restore/restore_screen.dart`
- Test: `ui/test/restore_screen_test.dart`, `android/app/src/test/java/app/pidroid/restore/RestoreSummaryTest.kt`

**Interfaces — Produces:**
```dart
class RestorePart { String id; String title; String detail; bool ticked; }
// RestoreView gains `List<RestorePart> parts` (empty until checked)
// RestoreHostApi gains `void setPart(String id, bool ticked);`
```
```kotlin
internal data class BackupContents(/* Task 3's fields, plus grant sentences, extensions, keys */)
internal fun partLines(c: BackupContents): List<PartLine>   // PartLine(id, title, detail)
```
The ticks live in `RestoreState.Checked` in the ViewModel, so a recreate keeps them. `canReplace` is false with none
ticked. Titles: Conversations, Files, Extensions, Skills, Settings, Permissions, Keys. A part with nothing says
`none in this backup`; Keys has no line when the backup has none. Settings' detail includes the limits
(`daily limit <n> requests`, `<n> bytes`), and the default model. Permissions lists the sentences, Extensions the
versions with on/off and `your changes to PiDroid`. Intro: `Ticked parts replace what is on this device. Unticked
parts stay as they are.` Button: `Replace ticked parts`.

- [ ] **Step 1: Tests.** Kotlin: `linesForEveryPart`, `emptyPartsSayNone`, `noKeysNoKeyLine`, `limitsAreShown`
  (replacing the `keyLines` test). Flutter: ticking calls `setPart('files', false)`; boxes and button are off while
  busy; the button is `Replace ticked parts` inside `TrustedFrame`; the screen rebuilt from `current()` shows the
  same ticks.
- [ ] **Step 2: Run, expect failure** (`flutter test test/restore_screen_test.dart`, `:app:testDebugUnitTest`).
- [ ] **Step 3: Implement**; `dart format`, `flutter analyze`.
- [ ] **Step 4: Run, expect pass. Commit** `ui: tick the parts of a backup to restore`.

### Task 5: Device check, docs, PR

**Files:** `ui/integration_test/app_test.dart` (`export_restore`), `scripts/emulator-selftest.sh` (button label),
`docs/testing/user-journeys.md` (J18), `export.rs` and `datadir.rs` module docs, `ui/android/README.md`

- [ ] **Step 1:** `export_restore` writes a file after the export, unticks Files in the restore drive (extend the
  script's `focus` to match a label's start if needed), and the continuation asserts the file is still there and the
  instructions are the backup's.
- [ ] **Step 2:** Update the docs.
- [ ] **Step 3:** Full Flutter tests, the focused Rust tests, Android unit tests, and the emulator run
  `UI_ONLY=set_key_boots,export_restore` with `failed=0`.
- [ ] **Step 4:** One fresh whole-branch review; fix findings. Close pid-zjx0, open the PR.
