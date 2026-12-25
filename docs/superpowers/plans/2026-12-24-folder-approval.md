# One approval for a folder (pid-kdt0)

## Problem

A tool that writes a tree declares `write /fs<dir>`, exact. An `Allow once` lease on it covers the folder's own path
only, so every file the tool then writes asks on its own card.

## Design

- **Folder request:** an `fs` request with args `{"folder": true}` (plus an optional `op`, the operation's name, which
  the card lists). It asks to create and change the files in the folder and below. `op` is the only other argument.
  It is not the contents path (`/fs<dir>/`), which is permission to delete or move what a folder holds and stays
  separate.
- **Removals:** Rust marks the request a removal (`remove`, and the source of `rename`/`move` of a file) with a flag
  that is not part of the request's stored form. Folder removals already write the contents path.
- **Grant match `files`:** what any answer to a folder card mints (once or lasting), with no args pin. It covers the
  folder and what is below, never a removal and never a contents path. A `prefix` grant still covers everything.
  An `exact` grant never covers a folder request: it covers one path.
- **Card:** "`git` wants to create and change files in /files/repo and its subfolders". A lasting choice adds a note that it covers any tool and
  operation there. Grant sentence: "Create and change files in
  /files/repo and below".
- **How long:** a `files` once lease lasts until its call ends, capped at 24 hours, not the 10 minutes of other leases
  (a long clone would ask again).
- **git tool:** declares folder requests for `dir` (read and write) with its `op`; `clone` creates `dir` and its
  parents itself, so no card is needed for a parent.
- **Stored format:** `match_kind` gains the value `files`. Data written by 2.1.0 reads unchanged; no migration.

## A call's own files

A call may remove, replace or move what it created itself without a card, so that a failed clone cleans up after one
approval. The broker records those paths in memory per call, for disk mounts only. A path leaves the record when another
call writes it. A Deny rule still applies, and a path the record does not hold is a removal like any other.

## Not covered

Deleting what the call did not create stays its own card: a checkout or merge that removes files asks for each
(pid-7lb3). `/shared` is not recorded, so a failed clone there asks before removing what it made.

## Tests

- `path.rs`/`grants.rs`: what `files`, `prefix` and `exact` cover, with and without the removal flag.
- `approvals.rs`: a folder card's answers mint `files` with no pin; lease lifetime.
- `git_tool.rs`: a clone with no write grant files one card, deny stops it with one card, allow once completes it;
  nothing outside `dir` is covered; a failed clone cleans up without a second card.
- `vfs.rs`: a call removes only what it made without asking again.
- `git.test.mjs`: the declaration.
