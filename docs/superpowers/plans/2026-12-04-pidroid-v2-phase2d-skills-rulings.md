# PiDroid v2 Phase 2d (Skills): Rulings

Plan: `2026-12-04-pidroid-v2-phase2d-skills.md`. Commits 32bb047..9280384. Nine tasks, each with a task review and
fix loop; a final whole-phase review (Ready) and one fix wave (FR1–FR3, re-review Ready). `scripts/test.sh` passed on
the final code; emulator `ui` 39/39 and `all` 44/44 at Task 9.

## Owner decisions (binding)

1. `edit_extension` is added to the plan.
2. Binary files: add proper binary-file support later (codemode with standard JS `fetch`/`fs`), not base64 patches.
3. Test-speed side batch: items 1, 2, 3, 5, 6, shrinking (item 4), the suggested merges, cargo-nextest, a full
   redundancy audit and its changes as a second batch, and automatic cleanup of stale test executables in `test.sh`.

## Controller rulings (each with its cost if wrong)

1. **Binary into draft:** binary files reach a draft only via `edit_extension` or a user-imported standalone skill
   (planner option a); no copy tool in 2d. Cost: an agent-authored extension can't add a new binary asset in 2d.
2. **Preflight (F1–F28):** adopted as written; F24 resolved by dropping `forget_version`. Cost: a re-scope caught at
   review.
3. **Task 1:** the empty built-in `skills` extension stub is accepted (Task 3 fills it). Cost: none.
4. **Dependency:** `yaml 2.9.1` (plan) over upstream's 2.9.0; identical error text. Cost: none.
5. **Task 3 name competition:** only On skills (built-in, or reviewed and enabled) compete for a name; an unreviewed
   skill never hides a reviewed one (diverges from upstream). Cost: an unreviewed duplicate shows Needs review instead
   of "Name taken".
6. **Task 3 in-scan ABA:** `skills_check` returns `skillMd`, the SKILL.md bytes Rust hashed; JS parses only those.
   Cost: one more field on a host call.
7. **Task 4:** the explicit-invocation body comes from Rust's hashed reviewed text, checked at admission. Cost: none.
8. **Per-task dispatch rulings:** F2 (`replace_at`), F5 (keys), F9, F11, F15, F16, F17 (update rule), F20 (max 8
   in-memory proposals, dropped on restart), F21, F22, F25. Cost: a re-scope caught at review.
9. **Task 7 card "binary":** means not UTF-8; UTF-8 files of any extension are shown as text and reviewed. Cost: a long
   UTF-8 script can push a skill past `MAX_DIFF` (then Needs review).
10. **Task 7 M1:** `edit_extension`'s unique temp folder joined its fix round. Cost: none.
11. **Task 7 cut-skill line:** "Too long to show here; review these in Settings → Skills after installing:" with
    framed names; Copy table updated. Cost: a copy-table edit.
12. **Task 8:** the "SKILL.md must be UTF-8" clause joined its round; the commit-trailer minor was rejected (the
    session footer is binding). Cost: none.
13. **Proposals on restart:** dropped without an Inbox notice; the interrupted tool result tells the agent. Cost: the
    user may not learn a pending proposal vanished.
14. **Final fix wave:** FR1 (`debug_skip_resources_sync` defaults false; only `tests/common` skips), FR2 (a skill is new
    only when the previous version had no files under its root), FR3 (review-screen file paths framed). Other minors
    stay. Cost: those minors persist.

## Open for the owner

- **Binary into draft** (ruling 1): confirm option a until binary-file support lands.
- **`attachments_pick_and_send` flake:** the plan.txt picker tap occasionally misses on the emulator.
- **Pixel checklist item 37** and the README item 34 re-measure (carried over).
- **J9 flakiness** on the API 36 emulator image (carried over).

## Can stay (final review minors)

- Rust's frontmatter reader and JS `yaml` can disagree on exotic YAML descriptions.
- The restore refusal for another skills.json version says "delete the data directory" (same as `policy.db`; fix
  both together).
- Skill proposals vanish silently on restart (ruling 13); a one-line doc note would help.
- Plan Security bullet at L240 still lists "a restore brings files" (F3 made restored skills keep their state).
- No startup sweep for `replace_at` `.pidroid-{new,old}-*` leftovers.
- The no-hooks `test.sh` pass runs `--lib` only.

## Test-speed side batch

Merged 2e065a9 and 3cf03a9: cargo-nextest with a serial "timing" group and `threads-required` for tight tests,
test-hooks fsync skip, injectable timeouts, shared `tests/common`, shrunk and merged tests, emulator driver tuning,
redundancy cuts (two over-cuts restored), and a Node cleanup of stale test executables. `test.sh` 16m13s (1131 Rust
tests). Lesson: parallel checkouts sharing `core/target` embed each other's build-script output; give each its own
`CARGO_TARGET_DIR`, and touch `build.rs` after removing a worktree.
