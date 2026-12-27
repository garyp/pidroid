# Turn a set-aside version back on: plan

**Goal:** Settings can try a set-aside version of PiDroid's own code again (pid-prjd).

**Architecture:** A self-contained `jsbuild/retry.rs` beside `install.rs`, reusing `switch_runtime`,
`reconcile::reconcile` and `reconcile::persist`. The trusted UI calls it; `agent.rs` only supplies the checker.

**Spec:** `docs/superpowers/specs/2026-12-27-turn-a-set-aside-version-back-on-design.md`

## Constraints

- No stored format changes. No new host function: only the trusted UI reaches this.
- UI text says "version", never "generation".
- Do not merge before 2.4.0 is tagged.

## Review focus

- A retry that fails must leave the running version and `active` as they were.
- A retry that fails retryably must leave the row set aside with its earlier reason.
- A version set aside by the watchdog must not be set aside again by its stale boot count.
- A replaced version written by an earlier release must be recognised.
- A second tap, or a retry while an install runs, waits on the same lock.

## Task 1: what reconciliation's reasons mean, and unparking

Files: `jsbuild/reconcile.rs`, `jsbuild/generations.rs`, `jsbuild/watchdog.rs`.

Produces:
- `pub enum Replaced { CarriedInto(u64), PartOfPiDroid, CarriedOutsideCode }` and
  `pub fn replaced_by(reason: &str) -> Option<Replaced>` in `reconcile.rs`, beside the functions that write the three
  texts, which keep their wording.
- `GenerationStore::unpark(id) -> io::Result<()>` (absent marker is fine; unknown id is `NotFound`).
- `BootWatchdog::forget(generation)`: drops the count when it is that generation's.

Tests: `replaced_by` reads each written text back and returns `None` for a watchdog, a "did not start" and an update
failure reason; `unpark` then `activate` succeeds; `forget` then two more starts are needed to fall back.

## Task 2: `retry.rs`

Files: create `jsbuild/retry.rs`; `jsbuild/install.rs` (`InstallHost`, `set_generation`), `jsbuild/reconcile.rs`
(extract `fits(meta, overlay, manifest)`, `persist` visible to the module's sibling).

Produces:
- `InstallHost::checker(&self) -> (Arc<dyn Evaluate>, DiskSpace)`.
- `pub async fn try_again(env: &InstallEnv, id: u64) -> Result<(), InstallError>`.
- `pub fn try_again_offline(root: &Path, id: u64) -> Result<(), InstallError>`.
- `InstallError::Replaced`, `InstallError::CheckFailed(String)`, `InstallError::CheckDeferred`.
- `set_generation` sends a version that does not fit the base through the same replay.

Behaviour:
1. Unknown id: `Gone`. Replaced: `Replaced`. Nothing changes.
2. Fits: forget the count, unpark, `activate`, `switch_runtime`. A retryable failure parks it again with the earlier
   reason; a code failure parks it with the new one (as `switch_runtime` does).
3. Does not fit: run `reconcile`. `Applied` → `persist`, clear the notice record, switch to the new version if one was
   written. `Conflict`/`Failed` → park with the reason, `CheckFailed`. `Deferred`, or `Failed` with storage low →
   nothing changes, `CheckDeferred`.
4. Offline: forget, unpark, activate.

Tests (in `retry.rs`, with the fake host and evaluator used by `install.rs` and `reconcile.rs`): one per numbered
case above, asserting the active id, the parked text and the restarts seen.

## Task 3: the UI API

Files: `ui/api/types.rs`, `ui/api/mod.rs`, `ui/app.rs`, `agent.rs` (wiring), generated bindings, `ui/lib/gateway/*`.

Produces: `UiJsGeneration.replaced: Option<UiReplaced>`; `retry_js_generation(id: i64)`; Dart
`Gateway.retryJsGeneration(int id)`.

Tests: `tests/` UI API test: a set-aside version listed, retried, shown active.

## Task 4: the Settings page

Files: `ui/lib/settings/source_page.dart` and its widget test.

- A set-aside row (not replaced) opens a dialog: title "Try this version again?", the reason, "PiDroid restarts its
  own code on this version. If it does not start, the current one comes back.", **Try again** / **Cancel**.
- While it runs the row reads "Trying again…" and taps do nothing.
- A replaced row is disabled and reads "Carried forward into version N", "All of its changes are now part of
  PiDroid", or "Its changes were carried over; none of them is to PiDroid's own code".
- A version set aside reads "Set aside: <reason>" (not "cannot be turned on").

## Task 5: storage errors do not set a good version aside

Files: `agent.rs` (`rebuild`, `restart_onto_active`), its own commit and test. A restart that fails with an `Io`,
`Policy`, `Surface` or `StorageFull` error, or with storage reported failed (`diag`), is retryable.

## Task 6: docs

Remove the "cannot be turned on again" clause from `docs/release/known-limits.md`.
