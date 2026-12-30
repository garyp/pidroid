# Diff comparison guard (pid-dnwu)

A comparison that gets the app killed for memory must not be tried again by itself. Design agreed with the software
architect; upstream has nothing for this (it is PiDroid's own spool, `core/pidroid-core/src/review/diff.rs`).

## Design

- `write_file` (the one path every file comparison takes): when the memory estimate of the pair is over 32 MiB, create
  the empty marker `<data>/diff-guard/<digest of FORMAT, path, old, new>` before comparing and remove it after (also
  on a panic or error). No fsync: a killed process keeps what it wrote.
- A marker that already exists: no comparison; the file's entry is like the too-large one (counted in `unreadable`)
  with a row of kind `closed`. The spool index keeps the marker's name.
- Bridge `retry_diff(of, digest)`: removes the markers the spool names and the spool, and brings the card that holds
  counts up to date (extension review: rebuilt; skill proposal: compared again). The screen reloads.
- A waiting card that does not say what its spool holds (rows, unreadable files, preview, and for an extension which
  skills are shown in full) is brought up to date when the diff is opened (extension review, skill proposal).
- A skill's review in Settings reads the count again when its diff screen closes.
- UI: the chunk holding a `closed` row has "Try again" under it (a skipped file is alone in its chunk).
- The folder is cleared when the base of PiDroid's JavaScript is unpacked anew (`jsbuild/source.rs`,
  `install_base_from`), which is what a new app build does; a first install and the repair of a damaged base do not.
  It is outside `cache/diffs`, not in the export's
  allow-list, and Android backup is off.
- Limits audit: rows for the diff constants. pid-1m5w: note.

## Steps (test first)

1. `review/diff.rs`: marker made and removed; marker present skips; small pairs unguarded; retry forgets.
2. `jsbuild/source.rs`: a fresh unpack clears the folder.
3. `tests/ext_propose.rs`: skipped file updates the card; `retry_diff` brings it back.
4. Flutter: `diff_screen_test.dart`: "Try again" calls the gateway and reloads.
5. Docs, ticket note.
