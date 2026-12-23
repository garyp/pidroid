# Delete Extensions Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Settings → Extensions deletes an extension or one of its versions.

**Architecture:** `ExtensionStore` removes the rows, then the files. `Agent` wraps it under the activation lock,
turning the extension off first when the active version goes. The trusted UI calls it through a new API.

**Tech Stack:** Rust, flutter_rust_bridge, Flutter (`material_ui`).

**Spec:** `docs/superpowers/specs/2026-12-23-delete-extensions-design.md`

## Global Constraints

- No stored format changes.
- Trusted UI only (spec §7: install and enable are core-only, and so is delete); audited.
- Comments describe the code as it is; no ticket or plan labels. Ticket: pid-uwg2.

## Review Focus

- A version is deleted, then the same version number is installed again: it installs and loads afresh (Task 1).
- The list changes while the confirm dialog is open (that version is already gone): an error line, no crash (Task 2).
- An active extension with a provider or skills is deleted: both leave at once (Task 1).
- A crash between removing the rows and the files: the next start sweeps the files (existing test
  `stale_tmp_and_orphans_swept_at_start`).
- Cancel in the dialog deletes nothing (Task 2).

---

### Task 1: Delete in the core

**Files:**
- Modify: `core/pidroid-core/src/ext/store.rs`, `core/pidroid-core/src/skills.rs`, `core/pidroid-core/src/agent.rs`,
  `core/pidroid-core/src/policy/audit.rs`, `core/pidroid-core/src/ui/app.rs`, `core/pidroid-core/src/ui/api/mod.rs`
- Generated: `core/pidroid-core/src/frb_generated.rs`, `ui/lib/src/rust/**`
- Test: `core/pidroid-core/tests/ext_store.rs`, `core/pidroid-core/tests/ext_skills.rs`,
  `core/pidroid-core/tests/ext_loader.rs`

**Interfaces:**
- Produces:
  - `ExtensionStore::delete(&self, name: &str, version: Option<&str>) -> Result<(), ExtError>` (`None`: every version;
    `ExtError::NotFound` when nothing matches)
  - `Skills::forget_extension(&self, extension: &str) -> Result<(), SkillsError>`
  - `Agent::delete_extension(&self, name: &str, version: Option<&str>) -> Result<(), AgentError>`
  - `AuditKind::ExtensionDeleted { name: String, version: Option<String> }`
  - `App::delete_extension(name: String, version: Option<String>)` and the frb `delete_extension`

- [ ] **Step 1: Failing store tests** in `ext_store.rs`, with two installed greeter versions:
  - `delete_removes_one_version`: after `delete("greeter", Some("1.0.0"))`, `versions()` holds only the other, the
    deleted directory under `vfs/extensions/greeter/` is gone, and the audit has `ExtensionDeleted`.
  - `delete_removes_every_version`: `delete("greeter", None)` leaves no version and no `vfs/extensions/greeter`.
  - `deleting_the_last_version_removes_the_name`: same end state by deleting each version.
  - `delete_of_nothing_is_not_found`: unknown name, unknown version → `ExtError::NotFound`.
  - `a_deleted_version_installs_again`: delete, stage and install the same version: it succeeds and verifies.
- [ ] **Step 2:** Run them; expected: they do not compile.
- [ ] **Step 3:** Implement `delete`: under the write lock, delete the rows in one transaction, then remove the
  directories and the JS cache, then `changed()` and audit. A failed removal is left to the sweep.
- [ ] **Step 4: Failing agent tests** in `ext_loader.rs` / `ext_skills.rs`:
  - `deleting_the_active_version_turns_the_extension_off`: its tool is gone, the other version stays off.
  - `deleting_an_extension_drops_its_skills_and_reviews`: the skills leave the index, and a reinstall lists them as
    needing review.
- [ ] **Step 5:** Implement `Agent::delete_extension`: the deactivate body moves into a helper that runs under the
  held `activation` lock; delete the active version or the whole name only after it. Deleting the last version
  counts as deleting the name (forget skills). Clear the deleted pairs from `turned_off`. Then `reapply_providers`
  and `skills_changed`, as `deactivate` does.
- [ ] **Step 6:** Add `App::delete_extension` (errors through `activation_error`) and the api function; regenerate
  bindings (`flutter_rust_bridge_codegen generate` in `ui/`).
- [ ] **Step 7:** Run the new tests (pass), `rustfmt` on the edited files, clippy on `pidroid-core`. Commit.

### Task 2: The icons and the confirmation

**Files:**
- Modify: `ui/lib/gateway/gateway.dart`, `ui/lib/gateway/rust_gateway.dart`, `ui/lib/settings/extensions_page.dart`,
  `ui/test/fake_gateway.dart`, `docs/testing/user-journeys.md`, `ui/integration_test/app_test.dart`
- Test: `ui/test/extensions_page_test.dart`

**Interfaces:**
- Consumes: frb `deleteExtension(name:, version:)`.
- Produces: `Gateway.deleteExtension(String name, String? version)`.

- [ ] **Step 1: Failing widget tests** (icons are `IconButton`s with tooltips `Delete <name>` and
  `Delete version <v>`):
  - `one_version_has_no_version_icon`: only `Delete greeter`.
  - `each_of_two_versions_has_an_icon`.
  - `delete_confirms_first`: tap → dialog; `Cancel` → no `deleteExtension` call; `Delete` → call
    `deleteExtension(greeter, 1.0.0)` / `deleteExtension(greeter, null)`.
  - `deleting_the_active_version_says_it_turns_off`: the dialog reads `It will be turned off.`
  - `refused_delete_shows_the_error`.
- [ ] **Step 2:** Run; expected: fail.
- [ ] **Step 3:** Implement. Dialog titles: `Delete greeter?` / `Delete greeter 1.0.0?`; body: `Every version is
  removed.` / `This version is removed.`, plus `It will be turned off.` when the active version goes.
- [ ] **Step 4:** `flutter test`, `flutter analyze`, `dart format`; all pass.
- [ ] **Step 5:** Add a delete to an extension journey (document and `app_test.dart`). Commit.

### Task 3: Device check

- [ ] Run that journey and what it depends on (`docs/agent-memory/journey-subsets.md`). Expected: `failed=0`;
  emulator deleted; generated `docs/perf/*-cards.md` removed. Close pid-uwg2 and open the PR.
