# Diffs of any length, step 1 (extension reviews) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development. Steps use checkboxes.

**Goal:** An extension review card shows a short preview, and a full screen shows the whole diff, however long.

**Architecture:** A kernel module writes the diff to a spool file as rows in chunks. Three trusted-UI calls page it.
The card stores only a preview, counts and a digest.

**Tech Stack:** Rust (`similar`, `sha2`), flutter_rust_bridge, Flutter.

**Spec:** `docs/superpowers/specs/2026-12-29-diffs-of-any-length.md`

## Global Constraints

- TDD. Focused tests only while working; `scripts/pr-checks.sh` on the final commit.
- No new dependency. No host function, `pidroid:*` export, manifest key or permission.
- Every constant's comment names the resource it protects and the measurement behind its number.
- Never put a `freezed` type on the bridge. Comments describe the code as it is.
- Run `rustfmt` directly on modules `cargo fmt` skips (`docs/agent-memory/rustfmt-hidden-modules.md`).
- `source_diff` / `diff_detail` and their caps stay for the other kinds (steps 2 and 3 of the spec).

## Review Focus

- A file that is one line of several MB: split into rows, every byte there, the screen scrolls.
- A removed run and its added run at a chunk's edge: stay in one chunk when together they fit.
- The review is replaced while the screen is open: the next chunk is refused and the screen says so.
- The spool is deleted or half written (the app died): it is rebuilt, never shown short.
- Storage is full: a plain message, the card still answers.

### Task 1: The diff module

**Files:** Create `core/pidroid-core/src/review/diff.rs`; modify `review/mod.rs` (`pub(crate) mod diff;`). Tests in the module.

**Interfaces (produces):**

```rust
pub(crate) type Files = std::collections::BTreeMap<String, Vec<u8>>;
pub(crate) struct Row { pub kind: &'static str, pub text: String } // header | hunk | added | removed | context
pub(crate) struct FileEntry { pub shown: String, pub change: &'static str, pub added: u64, pub removed: u64,
                              pub binary: bool, pub first_chunk: u64 }
pub(crate) struct Summary { pub digest: String, pub chunks: u64, pub rows: u64, pub unreadable: u64 }
pub(crate) struct Spool { /* opaque */ }
impl Spool {
    /// Opens the spool of these two sides under `dir`, making it first when it is missing or not whole.
    pub fn open(dir: &Path, old: &Files, new: &Files, memory: u64) -> std::io::Result<Spool>;
    pub fn summary(&self) -> &Summary;
    pub fn files(&self, from: u64) -> Vec<FileEntry>;          // at most FILE_PAGE
    pub fn chunk(&self, n: u64) -> std::io::Result<Vec<Row>>;  // past the end: empty
    /// The first `rows` rows.
    pub fn preview(&self, rows: usize) -> std::io::Result<Vec<Row>>;
}
pub(crate) fn clear(dir: &Path);   // removes every spool
```

`digest` is SHA-256 over `FORMAT`, then each path and both sides, each length-prefixed. The spool is named
`<digest>`; it is written to a temporary name and renamed when whole. `memory` is the bytes available; a pair is
compared only when `(old + new) * MEMORY_FACTOR <= memory`, else its one row says both sizes and `unreadable` counts
it. Row kinds are told where the diff is made, not guessed from the first character. Text goes through
`ext::proposal::clean`. Binary-file rows read as `diff_detail`'s do. A line over `MAX_ROW_CHARS` becomes several
rows of the same kind, the continuation rows with no `+`/`-` prefix. A chunk has at most `CHUNK_ROWS` rows and
`CHUNK_BYTES` bytes and ends before a change run that would not fit but fits a chunk of its own.

Starting constants: `MAX_ROW_CHARS = 2_000`, `CHUNK_ROWS = 200`, `CHUNK_BYTES = 64 << 10`, `FILE_PAGE = 200`;
`MEMORY_FACTOR` is measured in this task (peak resident memory comparing generated files of 1, 4 and 16 MiB, worst
ratio rounded up).

- [ ] Write failing tests: `every_line_of_a_long_diff_is_in_some_chunk` (10,000 changed lines; concatenated chunks
      hold each), `a_long_line_is_split_and_loses_nothing` (1 MB line), `a_change_run_that_fits_is_not_cut`,
      `a_header_like_source_line_is_removed_not_header` (source line `-- a/x`), `a_pair_over_memory_is_unreadable`
      (`memory = 10`), `another_format_or_side_gives_another_digest`, `a_half_written_spool_is_made_again`
      (truncate it, reopen), `clear_removes_spools`.
- [ ] See them fail, implement, see them pass (`cargo test -p pidroid-core --lib review::diff`).
- [ ] Measure `MEMORY_FACTOR`, write it and the measurement into the comment. Commit.

### Task 2: Calls and the card (Rust and bridge)

**Files:** `ui/api/types.rs`, `ui/api/mod.rs`, `ui/review.rs`, `ui/app.rs`, `ext/proposal.rs` (`ProposalCard`),
`ext/review.rs`, `datadir.rs` (`diff_cache_dir()` = `cache/diffs`), generated bridge files,
`core/pidroid-core/tests/` (the file holding the extension review tests).

**Interfaces (consumes Task 1, produces):** `UiDiffOf { kind: String, id: String, commit: Option<String> }`,
`UiDiffSummary { digest, chunks: i64, rows: i64, unreadable: i64 }`,
`UiDiffFile { shown, change, added: i64, removed: i64, binary: bool, first_chunk: i64 }`,
`diff_summary(of)`, `diff_files(of, digest, from: i64)`, `diff_chunk(of, digest, chunk: i64) -> Vec<UiDiffLine>`.
`UiReview` loses `diff`, `diff_truncated`; gains `preview: Vec<UiDiffLine>`, `diff_rows: i64`,
`diff_digest: String`, `diff_unreadable: i64`. Only `kind == "review"` is served in step 1; others are `invalid`.

The preview is `PREVIEW_ROWS = 40` rows, which is `collapsedDiffLines` in Dart (check and match its value). The card
JSON stores it with the counts, so publishing the Inbox compares nothing. The review's spool is removed when the
review ends; all spools are removed at start. A digest that no longer matches is `AppError::Invalid` with "This
change was replaced. Go back to the card." A storage error is "Not enough storage to show this diff."

- [ ] Failing integration tests: a proposal of 5,000 lines has 40 preview rows and `diff_rows >= 5000`; chunks
      together hold the last line; a stale digest is refused for `diff_files` and `diff_chunk`; a dismissed review
      leaves no spool; a stored card with the old fields is rebuilt.
- [ ] Implement, regenerate the bridge with the pinned flutter_rust_bridge codegen, pass, commit.

### Task 3: The card and the full screen (Flutter)

**Files:** `ui/lib/trusted/review_card.dart`, create `ui/lib/trusted/diff_screen.dart`, `ui/lib/gateway/gateway.dart`,
`rust_gateway.dart`, `ui/test/fake_gateway.dart`, create `ui/test/diff_screen_test.dart`, the review card's tests
and golden.

**Interfaces:** `DiffScreen(of: UiDiffOf, title: String, host: ...)`; `DiffText` takes chunks' lines unchanged.

The card draws `preview`; when `diff_rows > preview.length` a button reads `Show all (<diff_rows> lines)` and opens
`DiffScreen`. The second tap and "Install without seeing…" apply only when `diff_unreadable > 0`, and the line under
the diff reads `<n> files are too large to compare on this phone` (`1 file is…`). `DiffScreen` is a
`ListView.builder` of chunks, each a `DiffText`, fetched when built, inside one `SelectionArea`, left to right. With
more than one file a list at the top jumps to a file's first chunk. No approve button. A refused fetch shows the
message in place.

- [ ] Failing widget tests: card shows preview and button; screen fetches only near chunks and reaches the last
      line; replaced message; unreadable shows the second tap, none otherwise; a selection across two chunks copies
      with a newline between them; the file list jumps.
- [ ] Implement, pass, update the golden, commit.
- [ ] Time building one chunk and laying out one `MAX_ROW_CHARS` row on an emulator; adjust the constants and their
      comments.

### Task 4: Review, checks, emulator, acceptance

- [ ] Code review by a fresh agent; fix what it finds.
- [ ] `scripts/pr-checks.sh`; emulator run with a 10,000-line extension proposal, light and dark.
- [ ] Screenshots to the product manager. PR with "New surface" heading for the architect. Merge.
