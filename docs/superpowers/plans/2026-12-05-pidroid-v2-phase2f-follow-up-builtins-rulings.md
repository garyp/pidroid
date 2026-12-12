# PiDroid v2 Phase 2f (Follow-up built-ins, 2026-12-05/06): Rulings

Plan: `2026-12-05-pidroid-v2-phase2f-follow-up-builtins.md`. Commits c2dfcd2..56b2ab5 plus the Task 10 records. Nine
tasks with reviews (Task 4 took two fix rounds, Tasks 6 and 7 one each), a final whole-branch review (With fixes) and
one fix wave (all six findings addressed, scoped re-review clean). Task 10 at 56b2ab5: `scripts/test.sh` all steps passed (core 187 + 1297, Flutter 346, Android);
emulator `ui` 44/44 and `all` 44/44.

The spec and plan were written and adopted without owner review (CLAUDE.md autonomy). The spec's Decisions 1–9 and
controller calls C0–C5, and the plan's Decisions, stand as written except where a ruling below overrides them.

## Controller rulings (each with its cost if wrong)

1. **Emulator runs only at Task 3 (milestone), Task 8 (end of UI work) and Task 10**; Tasks 5's in-task run was
   skipped, so J35 first ran at Task 8 (it passed first time). Cost: a J35 defect would have surfaced one task later.
2. **The final review and its fix wave ran before Task 10**, so one full run covers both. Cost: none.
3. **The template argument hint is the text field's `hintText`**, outside `AgentContentFrame` (as the plan says); Rust
   cleans it and caps it at 200 characters. Cost: one untrusted line shown as the field's placeholder.
4. **Task 8: Import moved from the app bar to a header row at the top of the Skills list**, with the caption
   `A skill (.zip, .skill) or a Pi package (.tgz, .zip)` beside it (it did not fit the app bar). Cost: on a long list
   Import scrolls out of view.
5. **Spec wording `Unavailable` → `NotRunning`** for an export without a runtime (the code followed the plan's brief and
   the existing `prompt_templates` convention). Cost: none.
6. **Fix-wave scope:** the Important (template refusals echoed runtime text as if Rust wrote it), hostile-glob
   resolution time (≈77 s → ≈2 s in a debug build), format characters in export file names, an empty document left by
   a refused save, export errors showing runtime text, and one missing test assertion. The rest stay (below). Cost: a
   later cleanup pass.
7. **Task 10: the controller finished the run itself** (its agent could not wait on its own background runs); the
   first emulator `ui` run stopped on the known J9 picker flake and was re-run once (44/44). Cost: none.

## Beyond the plan (reviewed)

- **No-replace writes are kernel-enforced:** skill folders via `renameat2(RENAME_NOREPLACE)` (stronger than Decision
  2's check-then-rename; a check-then-rename fallback remains only where the flag is unsupported, with its race
  documented); prompts via a `.tmp` temporary, `link(2)`, then a strict no-replace rename, else fail. Verified on the
  API 36 emulator by J36.
- **Archive DoS bounds beyond the plan:** paths over 1024 bytes or 32 segments are counted but not resolved; a zip's
  declared entry count is read from its EOCD/zip64 records before the zip crate parses the directory; each entry is
  copied into at most one (outermost) skill root; resolution memoizes directories per resolver.
- **`card_unsafe` now also covers Unicode Cf, Zl and Zp characters** (used by export file names and everything else
  that cleans with it).
- **Export failures** show the message only for Rust-worded codes (`invalid`, `not_running`, `limit`,
  `model_unavailable`); others show the send-failure fixed text.
- `Resolved.notes` is `Vec<Note { entry, text }>`; 2d's per-entry archive rules moved into a shared `EntryReader`;
  `parse_manifest` now also checks `pi.prompts`.

## For the owner (copy and product decisions)

- **Export failure text** is `Couldn't send that; try again.` (reused from send). Suggested: `Couldn't export that;
  try again.`
- **Re-importing a package you already have** says `This package has no skills or prompts PiDroid can import.` and
  hides the `You already have…` reasons (spec C2 + Copy table). Suggested: show the review with its Skipped list and
  Import disabled.
- **Texts not in the Copy table:** `Inside another skill: <outer root>`, `Not a prompt name: <name>`, `<path> appears
  twice`, and the zip crate's own size-lie text. A single-skill zip that declares over 4096 entries now gets the
  package refusal text.
- **Template sheet on a non-`not_running` error** shows `No prompts yet` (needs its own copy).
- **Markdown export edge cases:** narrow, aborted-reply cases (a list-item fence opened on a later line, a non-1
  ordered marker after a paragraph) can still turn the rest of the file into a code block; `\<pre>` shows inside a
  blockquoted code block. Fixing all of them needs a real CommonMark parser (markdown-it) as a runtime-js dependency.
- **Pin the Skills page Import row** above the list (ruling 4).

## Parked (small, or accepted risk)

- Tar long-name/PAX reads are bounded only by the 64 MiB content counter (tar 0.4.46 offers no limit).
- Items whose own path exceeds the resolution bound are omitted without a Skipped line (pathological).
- A crash mid-import can leave hidden `.pidroid-new-*` temporaries (invisible to both discoveries; disk only).
- `create_at` can report Failed when `sync_parent` fails after a successful rename (the skill then needs review).
- The 2 MiB review-text cap counts raw bytes; cleaned text can be up to about 3×.
- A Markdown save is dropped if the process dies while the picker is up (Decision 8); re-export clears staging under
  a late share reader (spec rule).
- Back navigation is not blocked mid-import (same as 2d; the import still completes).
- Deferred test gaps: no double-tap test on the review screen's Import; no Rust test of the export `limit` mapping or
  8 MiB re-check; VFS tests hard-code the standing-watch count; J34 does not assert the hint.
- Cosmetic: regex compiled twice in the template format; `rustfmt` churn in `skills.rs`/`snapshot.rs`; imported
  prompts are mode 0600; zip device entries are read as regular files; staging `None` reports `Invalid`; the
  agent-docs README header still credits 1.6.1 for the older docs.
