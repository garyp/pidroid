# Review diffs of any length (pid-vzsn)

2026-12-29. For the software architect before building.

## 1. Problem

Every line is shown whole, but a diff still stops at 3,000 lines and 256 KiB (`ext/proposal.rs` `MAX_DIFF_LINES`,
`MAX_DIFF_BYTES`). The caps stand in for two costs: a card lays out its whole diff in one `Text`, and the whole diff
travels inside the card each time the Inbox is sent. Neither number has a measurement, and owner decision 40 asks for
the diff to page instead.

Goal: any change the app accepts can be read in full, from the Inbox, the conversation and Settings, offline.

## 2. Commitments that apply

- **Limits come from the environment (OD-40).** Page; name the resource and measurement of what is left.
- **The Rust core is the boundary (OD-13); the user is trusted (OD-36).** Rust makes the diff from the bytes it would
  apply. The runtime can neither read nor write what the screen reads. Nothing blocks approval.
- **Show what the situation needs (OD-37).** The card shows the start; the whole diff is one tap away.
- **Offline (OD-34), stays lean (OD-35).** No new dependency; one self-contained Rust module.

## 3. Nearest existing mechanisms

- `diff_detail` / `source_diff` returns one capped string. It becomes the producer of rows inside the new module.
- `js_file_diff` (PR 414, not merged) returns one file's capped lines. It is the same need; this replaces it with the
  paged call. Its history screen is a consumer.
- `DiffText` draws a list of lines. It stays, and draws one chunk.
- The Inbox watch pushes whole cards. It cannot page, which is why the diff leaves the card.

## 4. Design

### 4.1 Rust: `core/pidroid-core/src/review/diff.rs`

Input: two file maps (old, new), read lazily per file. Output: a diff written to a spool file in the app's cache
directory, with an index:

- per file: path, shown path, added/changed/deleted/binary, lines added and removed, first chunk;
- per chunk: offset and row count in the spool.

A **row** is what `DiffText` draws: `(kind, text)`, cleaned by `card_unsafe` as today. A line longer than
`MAX_ROW_CHARS` is split into several rows, so no line is cut and no single layout is unbounded. A **chunk** holds at
most `CHUNK_ROWS` rows and `CHUNK_BYTES` bytes, and ends between change runs where one fits, so a removed run and its
added run are drawn together and word highlighting works. A run longer than a chunk has line colour only.

The spool is made on first use and named by a format number and the digest of its two sides, so a build that changes
the row format or the cleaning makes its own. It is a cache: rebuilt when missing, deleted when its review ends, and
all spools are removed when the app starts, which covers the diffs that have no review (a version in Settings, a skill
import). It is not in the VFS, so no JavaScript can reach it.

The module is part of the kernel: it reads files and decides nothing. Its interface is the two sides in, and a
summary, file pages and chunks out. The `card_unsafe` cleaning happens inside it. A write that fails for lack of storage
shows "Not enough storage to show this diff" and loses nothing.

Files are compared one at a time. Comparing holds both sides in memory, so a pair is compared only if what it is
estimated to need, a figure per line and per byte measured in step 1, fits a quarter of the device's total memory. A
share of the total, not of what is free, so that a spool made again has the same rows. One that does not fit gets a row
saying so
with both sizes, and counts as **unreadable**. No clock bounds a comparison, so the rows depend on nothing but what
the digest names: a pair whose middle, between the common first and last lines, has more than `MAX_COMPARED_LINES`
lines is not compared, and its diff is that middle removed and then added, with the context: coarser, not shorter.

### 4.2 UI API (trusted UI only, no host function)

```rust
struct UiDiffOf {
    // `review`, `skill_proposal`, `source_proposal`, `skill_import` or `js_version`
    kind: String,
    // The review, proposal, import or version. Every extension review and later reviewed-change kind is `review`.
    id: String,
    // For `js_version`: one change, or the whole version when absent.
    commit: Option<String>,
    // For `js_version`: the one file both sides are restricted to.
    path: Option<String>,
}

async fn diff_summary(of) -> UiDiffSummary   // digest, chunk count, row count, unreadable
async fn diff_files(of, digest, from) -> Vec<UiDiffFile>   // a page of files, each with its first chunk
async fn diff_chunk(of, digest, chunk) -> Vec<UiDiffLine>
```

A struct rather than an enum with payloads, which the bridge would turn into a `freezed` class (the app does not use
`freezed`). Rust resolves `of` to the two sides itself; the UI never passes paths or content. `diff_files` and
`diff_chunk` with a digest that no longer matches are refused, and the screen says the change was replaced, so a file
list and its chunks never come from two versions.

### 4.3 Cards

`diff: String` and `diff_truncated` leave `UiReview`, `UiSkillProposal` and `UiSourceProposal`. Each gets:

- `preview`: the first rows, at most `collapsedDiffLines` rows' worth of one chunk;
- `diff_rows` and `diff_digest`;
- `diff_unreadable`: files that cannot be shown.

These and `preview` are made once, when the card is prepared, and stored with it. Sending the Inbox never compares
files: it holds the Inbox lock.

So a waiting card costs the same however large its change is. `unifiedDiffLines` in Dart goes: all three send
`UiDiffLine`.

The warning and second tap ("Install without seeing…") remain only when `diff_unreadable > 0`.

### 4.4 The diff screen

"Show all (N lines)" opens a full screen: a lazy list, one `DiffText` per chunk, fetched as it comes near and dropped
when far. A file list at the top jumps to a file (shown when there is more than one). It has no approve button, so the
card stays the one place to answer. Selection within the built chunks copies with line breaks; a test covers a
selection across two chunks.

### 4.5 Constants, each measured in step 1

| Constant | Protects | Measurement |
|---|---|---|
| `MAX_ROW_CHARS` | frame time | layout time of one row on the x86 emulator |
| `CHUNK_ROWS`, `CHUNK_BYTES` | frame time, size of one bridge message | time to build one chunk, highlighting included |
| memory per line and per byte | the app's memory | peak memory of comparing files of 1, 4 and 16 MiB |

`MAX_DIFF_LINES`, `MAX_DIFF_BYTES` and `maxDiffEmphasisTokens` (per chunk, the latter has nothing left to guard)
are removed. `maxEmphasisTokens` stays.

`MAX_DIFF_BYTES` is also `MAX_REVIEW_TEXT_BYTES` for skill text on the review card. That constant keeps its value;
it is the snapshot amendment's to remove.

## 5. New surface

- UI API: `diff_summary`, `diff_files`, `diff_chunk`, `UiDiffOf`, `UiDiffSummary`, `UiDiffFile`; the changed card
  fields; `js_file_diff` removed.
- A cache directory of spool files. No migration: it is rebuilt from data already stored.
- No `pidroid:*` export, manifest key, host function or permission.

A skill proposal's stored JSON record holds `diff_from_current` and `diff_truncated`. They are left unread: the diff is
made from the stored snapshot, so a proposal waiting from the last release reads unchanged.

## 6. Order

1. The module, its measurements, the three calls, and extension reviews with the diff screen.
2. Own-code proposal cards and the history screen (after PR 414).
3. Skill proposals and the Skills review page, unless pid-c5au has folded them into reviews by then.

## 7. Not in this work

Snapshot size limits (the reviewed-change design's 2026-12-29 amendment), search within a diff, side-by-side view.
