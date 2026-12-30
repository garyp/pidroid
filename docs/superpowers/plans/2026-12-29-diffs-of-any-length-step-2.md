# Diffs of any length, step 2: the version-history diff

Ticket pid-vzsn. Design: `docs/superpowers/specs/2026-12-29-diffs-of-any-length.md`. The history screen's one-file
diff moves from the capped `js_file_diff` to the paged diff. Own-code proposal cards and skill cards are not part of
this.

1. `UiDiffOf` gets `path: Option<String>`. Kind `js_version`: `id` is the version, `commit` as `js_file_diff` took it,
   `path` the one file, which both sides are restricted to.
2. `jsbuild/history.rs`: `file_diff` becomes `diff_sides`, returning the note of a change of kind and the two file
   maps; the same refusals. The spool shows the note as its first row, and binary and too-large files as it does for
   reviews.
3. `ui/review.rs`: `diff_spool` resolves `js_version` without a running agent. The app remembers the last version
   diff's digest, so a chunk is read from its spool without reading the source again; a spool that is gone is made
   again.
4. Flutter: the list of `DiffScreen` becomes `DiffList`, which asks for the digest when it has none. The file page
   keeps its path and its switch and shows a `DiffList` below, without the two file header rows.
5. Remove `js_file_diff`, `UiJsFileDiff` and `history::FileDiff`.

No new dependency. New surface: `UiDiffOf.path` and its kind `js_version` (trusted UI only).

Tests first: `history.rs` (spooled rows, long lines, binary, mode), `tests/source_install.rs` (the three calls),
`ui/test/settings/version_page_test.dart`.
