# wedow/ticket `tk` v0.3.2 behaviour reference

Source: `/root/.cache/pidroid-ticket/v0.3.2/ticket` (bash, 1510 lines, read in full). Examples marked [RUN] were run on scratch copies with mawk 1.3.4 (the box's `awk`), GNU sed/date/find, `rg` and `jq` installed, `git config user.name` = `Claude`. Anything marked [CODE] was read from the source but not run. Anything marked [INFER] is a guess.

## 0. Environment, wrapper, dispatch

`/home/user/pidroid/scripts/tk` (the wrapper):
- Fetches the pinned commit 266b9d38d5090f1af4e5184afd21b183b3bbe878 into `~/.cache/pidroid-ticket/v0.3.2/ticket`.
- Sets `TICKETS_DIR` to `${TICKETS_DIR:-<repo>/.tickets}`, made absolute, and runs `mkdir -p` on it.
- `cd`s to `$CACHE/pidroid` (an EMPTY directory; there is no plugin or hook). `generate_id` uses `basename $(pwd)` = `pidroid`, which gives prefix `pid`.
- For `create`, injects `-a ""` as the first arguments, so no assignee line is written unless the user passes `-a X` later (later options win).
- Then `exec ticket "$@"`.

Env vars the script reads:
| var | use |
|---|---|
| `TICKETS_DIR` | tickets dir; wins over the parent-walk |
| `TICKET_PAGER` (else `PAGER`) | `show` pipes through it only if stdout is a TTY |
| `EDITOR` (default `vi`) | `edit`, only if stdin and stdout are TTYs |
| `PWD` | dir-name prefix; `.tickets` search |

There are no plugins, hooks or `tk-*` subcommand lookup in this version. [CODE]

Dispatch (`${1:-help}`):
- `help|--help|-h` (or no args) prints help to stdout, exit 0. This skips `init_tickets_dir`.
- Any other command first runs `init_tickets_dir`:
  - If `TICKETS_DIR` is set (non-empty), it is used as is.
  - Otherwise `$PWD` and its parents are searched for a `.tickets` dir, then `/.tickets`.
  - Not found and the command is `create` or `migrate-beads`: `TICKETS_DIR=.tickets` (relative).
  - Not found and any other command, stderr + exit 1:
    ```
    Error: no .tickets directory found (searched parent directories)
    Run 'tk create' to initialize, or set TICKETS_DIR env var
    ```
  - Set but missing on a non-write command, exit 1: `Error: tickets directory '<dir>' does not exist` [RUN].
- Unknown command: `Unknown command: <x>` to stderr, then the full help to stderr, exit 1 [RUN].
- Global `set -euo pipefail`. A missing option value (`create -d` with nothing after it, `ls -a` with nothing after it) gives a bash error `line N: $2: unbound variable`, exit 1 [RUN for create -d].
- The help text says `ticket` (it uses `basename $0`, so the wrapper still shows `ticket`).

External tool dependencies:
| tool | where | if missing |
|---|---|---|
| `awk` | ls/ready/blocked/closed/show/query/dep tree/dep cycle/link | those commands fail. Quirks below are mawk-observed; gawk/BWK awk may differ (marked) |
| `sed`, `find`, `date -u`, `tr`, `head`, `ls -t`, `xargs`, `basename` | everywhere | fail |
| `rg` | optional; used if present, else `grep` | silent fallback. Only the flags `-q`, `-c .`, and basic regexes are used, so the behaviour is the same |
| `jq` | `query FILTER` and `migrate-beads` only | `query` with no filter works without jq. `query FILTER` fails with a "command not found" and exit 127. `migrate-beads` checks and prints `Error: jq is required for migration` |
| `git` | `create` only: `git config user.name` for the default assignee, `|| true` | no git or no user.name gives an empty assignee, so no line |
| `$EDITOR` | `edit` | defaults to `vi` |
| `/dev/urandom` | id generation | n/a |

## 1. File format

Path: `$TICKETS_DIR/<id>.md`, where `<id>` is `<prefix>-<4 chars of [a-z0-9]>`. The filename, not the `id:` line, is what partial matching and `dep`/`link` use.

Frontmatter written by `create` (exact key order; each line is `key: value`):
```
---
id: pid-ab12
status: open
deps: []
links: []
created: 2026-12-15T03:41:23Z
type: task
priority: 2
assignee: bob          (only if non-empty)
external-ref: gh-1     (only if given)
parent: pid-xxxx       (only if given; resolved to the full id of the existing ticket)
tags: [a, b, c]        (only if given)
---
# Title
<blank>
description + blank   (only if -d non-empty)
## Design + blank + text + blank        (only if --design non-empty)
## Acceptance Criteria + blank + text + blank   (only if --acceptance non-empty)
```
Value syntax:
- No quoting or escaping anywhere. Values are raw strings.
- Lists are `[a, b]` (comma-space). The empty list is `[]`.
- `tags`: `--tags "a,b,c"` gives `tags: [a, b, c]` (every `,` becomes `, `). `--tags "a, b"` gives `[a,  b]`, with a double space [CODE: `${tags//,/, }`]. There is no trimming. Readers strip all `[`, `]` and spaces.
- `created` is `date -u +%Y-%m-%dT%H:%M:%SZ`, always UTC with `Z`.
- `priority` and `type` are not validated (`-p foo` is accepted). Defaults are priority `2` and type `task`. The help text lists types `bug|feature|task|epic|chore` and priority 0-4, but nothing enforces them.
- Default `status` is `open`. Valid statuses are exactly `open in_progress closed`. A hand-edited `done` is tolerated by `closed` only (below).
- Body: heading line is `# <title>` (title defaults to `Untitled`; if several positionals are given, the LAST wins). Then a blank line.
- Every block in the body (`description`, `design`, `acceptance`) is followed by exactly one blank line, so a file always ends with `\n\n` (or `\n` + `\n` after the last block). A title-only ticket is `---\n# Title\n\n`. [RUN with cat -A]
- `-d` text goes in verbatim, with no wrapping. Embedded newlines are kept.
- A file written by `create` has no trailing-space or CRLF handling.
- Real-world example (`.tickets/pid-059p.md`) after notes were added by `add-note`:
```
---
id: pid-059p
status: closed
deps: []
links: []
created: 2026-12-14T12:25:07Z
type: task
priority: 1
parent: pid-ba05
tags: [phase-7b, design]
---
# Phase 7b design and plan

Design written (...); next the plan, ...
<blank>
<blank>
## Notes
<blank>
**2026-12-15T03:38:06Z**
<blank>
Done in PR garyp/pidroid#124 (gh-124).
```
The extra blank line before `## Notes` is the trailing blank of the body plus the `\n` that `add-note` prints. The repo's 100 tickets only use the keys id, status, deps, links, created, type, priority, external-ref, parent, tags. Statuses in use are open, in_progress, closed.

Notes (`add-note`):
- If `grep -q '^## Notes'` finds nothing, append `\n## Notes\n`.
- Then always append `\n**<UTC ISO ts>**\n\n<text>\n`.
- Text is `"$*"` (the args joined by a single space), or else stdin (`$(cat)`, which strips trailing newlines) when stdin is not a TTY.
- With no text and stdin a TTY: `Error: no note provided`, exit 1.
- With stdin at /dev/null (not a TTY) an empty note is written and exit is 0 [RUN].
- Output: `Note added to <full id>`.
- Example appended to a file whose body ends `# Leaf D\n\n`:
```
# Leaf D
<blank>
<blank>
## Notes
<blank>
**2026-12-15T03:41:44Z**
<blank>
a b c
```
- A second note adds `\n**ts**\n\ntext\n` below the first (a blank line between notes).

## 2. IDs and matching

Prefix (from `basename "$(pwd)"`, not from TICKETS_DIR):
1. Replace every `-` and `_` with a space, split on whitespace, and take the first character of each segment, concatenated. Case is preserved (this is `awk substr($i,1,1)`, bytes under mawk).
2. If the result has fewer than 2 chars, use the first 3 chars of the dir name (`${dir:0:3}`, which is the whole name if shorter).

| dir | prefix |
|---|---|
| `pidroid` | `pid` (1 segment, so first 3) |
| `demo` | `dem` |
| `my-cool_proj` | `mcp` |
| `Foo-Bar-1` | `FB1` |
| `a--b` | `ab` |
| `ab` | `ab` |
| `x` | `x` |
| `abcdef` | `abc` |
[RUN]

Random part: `LC_ALL=C tr -dc 'a-z0-9' < /dev/urandom | head -c 4`. There is NO collision check. `create` just overwrites an existing `<id>.md` (1 in 36^4 per prefix) [CODE]. ID is printed alone on stdout followed by a newline.

`ticket_path <id>` (used by every command that takes an id, except `dep tree`):
1. Trim leading/trailing whitespace (`read -r id <<< "$id"`).
2. If `$TICKETS_DIR/<id>.md` exists, use it (exact match wins, even if it is also a substring of others).
3. Else `find "$TICKETS_DIR" -maxdepth 1 -name "*<id>*.md" | head -2` (unsorted directory order; the id is a glob, so `*?[` act as wildcards). Count lines:
   - 1 match: use it.
   - 2 or more: stderr `Error: ambiguous ID '<id>' matches multiple tickets`, exit 1.
   - 0: stderr `Error: ticket '<id>' not found`, exit 1.
- Matching is a substring anywhere in the filename (`3wh0`, `dem-3w`, even the prefix `dem`) [RUN].
- An empty id would match everything, hence ambiguous (or a single match if there is one ticket) [INFER].

`dep tree` resolves ids separately (see section 4).

## 3. Commands

Exit code is 0 unless stated. Usage and error messages go to stderr.

### create
`create [title] [-d|--description T] [--design T] [--acceptance T] [-p|--priority N] [-t|--type T] [-a|--assignee A] [--external-ref R] [--parent ID] [--tags a,b]`
- Options take exactly one following arg (`$2`). Other `-x` gives `Unknown option: <x>`, exit 1. The first non-option sets title; a later one overwrites it. `--` is not special.
- Default assignee is `git config user.name` (`""` if unset). The wrapper passes `-a ""`, so there is no assignee line.
- `--parent`: resolved with `ticket_path` (partial OK). On failure, that error and exit 1, with no file created. The full id is stored.
- No dependencies, links, or timestamps other than `created`.
- Prints the new id.
- Creates `$TICKETS_DIR` (mkdir -p) first.

### status / start / close / reopen
- `status <id> <status>`: with fewer than 2 args, stderr `Usage: ticket status <id> <status>` and `Valid statuses: open in_progress closed`, exit 1.
- Invalid status: `Error: invalid status '<s>'. Must be one of: open in_progress closed`, exit 1. Validation happens before id lookup.
- `start`, `close` and `reopen` take one id (`Usage: ticket start <id>` etc. on missing), mapping to `in_progress`, `closed` and `open`.
- Output: `Updated <full id> -> <status>`. It is the same whether or not the status changed.
- Rewrite is via `update_yaml_field` (section 5). No `updated`/`closed` timestamp exists anywhere.
- Closing does not check deps or children.

### dep
- `dep <id> <dep-id>` (fewer than 2 args prints this usage to stderr, exit 1):
  ```
  Usage: ticket dep <id> <dependency-id>
         ticket dep tree <id>  - show dependency tree
         ticket dep cycle      - find dependency cycles
  ```
- Both ids are resolved (partial OK). `<dep-id>` must exist, so a nonexistent dependency is an error.
- Idempotence check is `echo "$current_deps" | grep -q "<full dep id>"` (a regex substring match). If it matches: `Dependency already exists` on stdout, exit 0.
- Otherwise: if the current value is exactly `[]`, set `deps: [<dep>]`. Else replace the first `]` by `, <dep>]` (`sed "s/\]/, $dep_id]/"`), appending at the end.
- Output: `Added dependency: <id> -> <dep>`. Self-dependency is allowed (`dep X X` works, [RUN]). There is no cycle check.
- Not written to the other ticket (no reverse edge).

### undep
- `undep <id> <dep-id>`: usage `Usage: ticket undep <id> <dependency-id>` if fewer than 2 args.
- Not present (substring grep): stdout `Dependency not found`, exit 1.
- Removal: `sed "s/, *<dep>//g; s/<dep>, *//g; s/<dep>//g"`. The result of `[]`, `[, ]` or `[ ]` becomes `[]`.
- Output: `Removed dependency: <id> -/-> <dep>`.
- Removing the only dep gives `deps: []`; removing the first of two gives `deps: [b]` [RUN].

### dep tree / dep cycle
Section 4.

### link / unlink
- `link <id> <id> [id...]`: fewer than 2 args gives `Usage: ticket link <id> <id> [id...]`, exit 1.
- All ids are resolved first (any failure exits 1 with nothing changed).
- Links are SYMMETRIC: each file gets every other id in the list.
- For each file: parse `links:`, keep the existing entries in their order, then append missing ones in awk `for (id in need)` order, which is an awk hash-order and not input order. This is nondeterministic across awks. Gawk and mawk differ. Replicate by sorting, or accept any order. [INFER for gawk, CODE]
- The line is rewritten as `links: [a, b]` (always `, ` separated).
- The file is rewritten wholesale via `awk > file.tmp; mv`.
- Counts one "added" per (file, new link) pair.
- Output: `All links already exist` (count 0), else `Added N link(s) between M tickets` (N counts both directions: linking 3 fresh tickets gives `Added 6 link(s) between 3 tickets` [RUN]).
- Duplicate ids in the arguments are not rejected [INFER].
- The `links:` line must exist. Files without it get no links and count 0 [CODE].
- `unlink <id> <target-id>`: fewer than 2 args gives `Usage: ticket unlink <id> <target-id>`.
- If the first file's `links` doesn't contain target (substring grep): stdout `Link not found`, exit 1.
- Otherwise it removes from both files with the same sed as undep, and normalizes empty to `[]`.
- Output: `Removed link: <id> <-> <target>`.

### ls | list
`ls [--status=X] [-a X | --assignee=X] [-T X | --tag=X]` (unknown args are silently skipped; `--status X` with a space is NOT supported, `X` is ignored).
- One awk pass over `"$TICKETS_DIR"/*.md` (shell glob order, i.e. locale-collated filename order, not sorted by the script. With ids lowercase-alnum this is the same as a byte sort within a prefix. Under `en_US` locale mixed-case prefixes may collate differently from C: in my env `FB1-…` came before `ab-…`.)
- Skips files whose frontmatter has no `id:`.
- Filters are exact matches: status equals X, assignee equals X (missing assignee is `""`), and tag in the comma-split tag list.
- Row: `printf "%-8s [%s] - %s%s\n", id, status, title, dep_str`, where `dep_str` is ` <- [d1, d2]` only if the deps list is non-empty (`deps` with brackets/spaces stripped, then `,` becomes `, `), else empty.
  - `id` is padded to 8 chars (`pid-ab12` is exactly 8, so no padding; longer ids are not truncated; short ones are right-padded with spaces: `zz-0001 ` + space-separator).
  - Status is the literal frontmatter value. The title is the first `# ` line after the frontmatter (`substr($0,3)`), empty if none.
  - Example: `dem-3wh0 [open] - Root <- [dem-olh8, dem-44wa]` [RUN]. It shows ALL statuses, including closed, by default.
- No output and exit 2 (mawk; awk fails on the unexpanded glob) if the directory has no `.md` files [RUN]. stderr is hidden by `2>/dev/null`.

### ready
`ready [-a X] [-T X]` (only those options; `--status` does nothing).
- Candidates: status is `open` or `in_progress`.
- Ready if every dep id has `statuses[dep] == "closed"`. A dep id with no ticket (missing/dangling) has status `""`, so it counts as NOT closed and the ticket is NOT ready (it shows up in `blocked`). [RUN]
- A status of `done` or anything else on a dep also blocks. `parent` is ignored.
- A ticket with no priority line is sorted/printed as priority 2.
- Row: `printf "%-8s [P%s][%s] - %s\n", id, priority, status, title`. Example: `dem-48w2 [P3][open] - Leaf C`.
- Order: priority ascending, then id ascending. Both comparisons are awk `>` on `split()` pieces. mawk and gawk treat numeric-looking strings as numbers (so priority `10` sorts after `9`) but compare non-numeric ones as strings. This is the same for ids unless an id is purely numeric. The sort is a selection-type swap sort, but the result is a total order, so ties don't matter (ids are unique).
- NB the row is joined with `|` internally, so a title containing `|` is truncated at the `|` in output [CODE: `split(output[i], f, "|")`]. Titles with `|` lose everything after it, in both `ready` and `blocked`.

### blocked
`blocked [-a X] [-T X]`
- Candidates: `open`/`in_progress`, deps non-empty, and at least one dep not `closed` (missing counts as not closed).
- Row: `printf "%-8s [P%s][%s] - %s <- %s\n", id, priority, status, title, "[" + only the unclosed deps joined with ", " + "]"`. Example: `dem-3wh0 [P1][open] - Root <- [dem-olh8, dem-44wa]`. Closed deps are omitted from the bracket list.
- Same sort as `ready` (priority then id). Same `|` truncation.

### closed
`closed [--limit=N] [-a X] [-T X]` (default 20; `--limit N` with a space is NOT parsed).
- `ls -t "$TICKETS_DIR"/*.md | head -n 100`: the 100 most recently modified files (mtime, newest first; mtime ties follow `ls -t` name order). If that list is empty, return with no output.
- `xargs awk`: for each of those files keep those with status `closed` OR `done`, matching the assignee and tag filters.
- Row: `%-8s [%s] - %s`, i.e. `dem-olh8 [closed] - Child B`. No deps and no priority.
- Output is the first N rows (`head -n N`).
- Only 100 files are ever considered, so older closed tickets are not shown. Every `status`/`close` rewrite changes mtime (the sed does `> tmp && mv`), and so do `dep`, `link` and `add-note`. A git checkout sets mtime to checkout time, so the order there is arbitrary.

### show
`show <id>`: with no id, `Usage: ticket show <id>`, exit 1.
- Pages through `$TICKET_PAGER` (else `$PAGER`) only if stdout is a TTY and the variable is set.
- The output is the file verbatim, with ONE rewrite: within frontmatter, a `parent: X` line gets `  # <parent title>` appended (two spaces, `#`, space, title) if the parent ticket exists [RUN: `parent: dem-3wh0  # Root`]. If the parent isn't found, the line is unchanged.
- Then computed sections, each preceded by a blank line (`print ""`) and with a blank line after the heading, rows `- <id> [<status>] <title>`:
  1. `## Blockers`: this ticket's deps whose status is not `closed` (in deps-list order; missing deps print as `- <id> [] ` with an empty status and title, trailing space) [RUN]. Only printed if there is at least one.
  2. `## Blocking`: tickets that list this one in their `deps` and whose status is not `closed` (awk hash order, so it is nondeterministic if there are several; sort by id to be safe) [INFER on order].
  3. `## Children`: tickets whose `parent:` equals this id (any status; hash order again).
  4. `## Linked`: this ticket's `links` in file order (when the links list is non-empty), rows as above (missing ones print with empty fields).
- The file ends `\n\n` and the section starts with `print ""`, so you see two blank lines before the first computed section [RUN].
- Frontmatter in the printed file is not sorted or changed.
- Ids with a blank-string `statuses[...]` (missing) just print `[]`.

### edit
`edit <id>`: `Usage: ticket edit <id>` with no id. If stdin AND stdout are TTYs, it runs `${EDITOR:-vi} <file>`. Otherwise it prints `Edit ticket file: <abs path>` and exits 0 [RUN].

### add-note
Section 1. Usage: `Usage: ticket add-note <id> [note text]`.

### query
`query [jq-filter]`: one awk pass, one JSON line per file that has at least one frontmatter field.
- Each frontmatter line starting with a letter becomes a key. The key is everything before the first `: `. The value is the rest, with leading/trailing spaces stripped.
- If the value matches `^\[.*\]$`, it becomes a JSON array of strings (split on `, *`, items trimmed, empty items dropped). Otherwise a JSON string. EVERYTHING is a string: `"priority":"2"`. There is no escaping of `"` or `\` in values.
- Key order = file order. Lines like `parent: x  # c` aren't present in files (only in `show`).
- Compact output, no spaces: `{"id":"dem-3wh0","status":"open","deps":["dem-olh8","dem-44wa"],"links":["dem-48w2"],"created":"2026-12-15T03:41:33Z","type":"task","priority":"1","tags":["x","y"]}`. An empty list is `[]`.
- File order is shell glob order.
- With a filter: `jq -c "select(<filter>)"`, so e.g. `query '.status=="open"'` and `query '.tags|length>0'` work; the filter is the argument to select (a filter that outputs truthy strings selects everything).
- With no tickets and no filter: echoes an empty line. `jq` is required only if there is a filter.

### migrate-beads
`migrate-beads`: reads `.beads/issues.jsonl` in the CWD (`Error: .beads/issues.jsonl not found`, exit 1; `Error: jq is required for migration`). It writes `$TICKETS_DIR/<beads id>.md` using the jq template in the script (same layout as `create`: id, status, deps from `blocks`, links from `related`, created, type, priority, optional assignee/external-ref/parent from `parent-child`, no tags line, then body with `## Notes` containing the raw notes text). It prints `Migrated: <id>` per ticket and then `Migrated N tickets from beads`. Ids are kept as-is (no prefix). [CODE only, not run]

### help
`help`, `--help`, `-h` or no args print the usage text (see the script, lines 1434-1476) to stdout, exit 0. The `edit` line is printed as `Open ticket in $EDITOR`.

## 4. Tree and cycle output

Parsing quirk common to ls/ready/blocked/show/dep tree/dep cycle: awk uses `FS=": "`, so `id`, `status`, `deps`, `assignee` take field 2 (the text between the first and second `: `). A value that contains `: ` is truncated at it. The frontmatter toggles on any line exactly equal to `---` (any occurrence in the body also toggles in_front). The title is the first line starting `# ` that is outside frontmatter. Frontmatter keys are matched by prefix (`/^id:/`, so `idx:` would not match but `identity:` would).

### dep tree [--full] <id>
- With no id: `Usage: ticket dep tree [--full] <id>` to stderr, exit 1.
- Awk errors go to /dev/null (`2>/dev/null`): an ambiguous or unknown id produces NO output and exit 1 [RUN]. The id is a plain substring match on frontmatter ids (`index(id, pattern)`; no exact-match priority, unlike `ticket_path`: an id that is an exact match but also a substring of another ticket is ambiguous here).
- Root line: `<id> [<status>] <title>`. Each child line: `<prefix><connector><id> [<status>] <title>`. The connectors are `├── ` (4 chars: box, 2 box, space) and `└── ` for the last child. The continuation prefix is `│   ` (box + 3 spaces) after a `├──` and 4 spaces after a `└──`.
- Example (non-full) [RUN]:
```
dem-3wh0 [open] Root
├── dem-44wa [open] Mid E
│   └── dem-jzpl [open] Leaf D
│       └── dem-48w2 [open] Leaf C
└── dem-olh8 [open] Child B
```
- `--full` (no dedup):
```
dem-3wh0 [open] Root
├── dem-44wa [open] Mid E
│   ├── dem-48w2 [open] Leaf C
│   └── dem-jzpl [open] Leaf D
│       └── dem-48w2 [open] Leaf C
└── dem-olh8 [open] Child B
    └── dem-48w2 [open] Leaf C
```
- Rules:
  - Nodes are the `deps` edges (parents are ignored). Dep ids that don't exist as tickets are skipped silently (no line).
  - Non-full mode prints each node ONCE, at the DEEPEST depth at which it appears (`max_depth` is computed by a DFS that skips nodes already on the current path, so cycles are cut). A child is printed under a parent only if `depth+1 == max_depth[child]` and it hasn't been printed.
  - Children order: ascending by subtree depth (the max over the node's own max_depth and its children's subtree depths, i.e. the deepest descendant depth), then by id ascending (string compare). Within this the LAST child gets `└──`.
  - Status is shown as `[status]`, with no priority. Both modes skip a child that already appears on the path from the root (cycle guard).
  - The title is printed after a single space with no dash (unlike `ls`).

### dep cycle
- Considers only tickets whose status is not `closed` (including `in_progress` and unknown statuses). Edges are `deps`, to any existing non-closed ticket.
- Prints `No dependency cycles found` if there are none.
- Otherwise for each distinct cycle (normalized by rotation to the smallest id):
```
Cycle 1: dem-48w2 -> dem-3wh0 -> dem-olh8 -> dem-48w2
  dem-3wh0 [open] Root
  dem-olh8 [open] Child B
  dem-48w2 [open] Leaf C
<blank line between cycles>
Cycle 2: ...
```
  Members are printed in their normalized order (smallest id first, then following the cycle), each as `printf "  %-8s [%s] %s\n"`.
- Warning (quirk): the DFS leaves nodes in "gray" state after finding a cycle and returning early, so later starts can report false cycles. In my run a graph with ONE real cycle (3wh0 → olh8 → 48w2 → 3wh0) printed two extra bogus one-node cycles ("Cycle 2: dem-44wa -> dem-48w2", listing only dem-44wa). Which starting node the DFS begins at depends on awk `for (id in statuses)` hash order, so the exact output is awk-dependent (mawk here; gawk may differ). Byte-parity here requires emulating mawk's hash iteration order. This is not practical; treat `dep cycle` as unspecified except for the "No dependency cycles found" case and the one-cycle format. [RUN, mawk]

## 5. Frontmatter rewrite semantics

`update_yaml_field file field value`:
- If ANY line in the file (frontmatter OR body) matches `^field:`, run `sed -i`-style (write to `file.tmp.$$`, then `mv`) on the whole file: `s/^field:.*/field: value/`. All matching lines are replaced, including body lines that begin with `status:`/`deps:`/`links:`. The line keeps its position. [CODE]
- Else insert `field: value` as the line immediately after the first `---` line (so a missing `status` becomes the first key, before `id:`) [RUN: `status: in_progress` came before `id:`].
- Nothing else is touched: no `updated` field exists, the body, trailing newline and other keys are preserved. Only `created` is ever written, at create time. The file's mtime changes on every rewrite (mv of a new file).
- `yaml_field` reads the first matching line between the first and second `---` (value with the `key: ` prefix removed) for `deps` and `links`.
- Because of `sed` on `^deps:`, a value with `/` or `&` would break, but ids never contain those.
- Symmetry: `deps` is one-directional (A lists B). `links` is symmetric (both files). `parent` is one-directional (child stores parent) and is only set at `create`, with no command to change or remove it.
- The `deps`/`links` membership tests are substring regexes (`grep -q "<id>"`), so an id that is a prefix or substring of another listed id can falsely count as present (e.g. `pid-ab` vs `pid-abc1` isn't possible with full 8-char ids, so this is only an issue if ids differ in length). Removal uses the same unanchored `sed`, so the same caveat applies.
- Dangling dep ids stay in `deps` forever; they block (see ready/blocked).

## 6. Statuses and semantics summary

- Statuses: `open`, `in_progress`, `closed`. `status` rejects everything else, but files can contain anything (`done` counts as closed only for the `closed` command, not for ready/blocked/tree/show/cycle, where only the exact `closed` counts as done).
- "ready" = status in (open, in_progress) AND every dep's status is exactly `closed` (dangling deps block).
- "blocked" = status in (open, in_progress) AND at least one dep not `closed`. Every active ticket is in exactly one of ready/blocked.
- Parent/children have no effect on readiness; they only show in `show` (`## Children`, and the `# title` comment on `parent:`).
- No plugin or hook mechanism exists in v0.3.2.
- Parity checklist:
  - Row `printf` formats.
  - Glob order for `ls`/`query`.
  - `ls -t` mtime order for `closed`.
  - The `|` truncation in ready/blocked.
  - `FS=": "` truncation.
  - Hash-ordered output in `link` (appended ids), `show` (Blocking/Children) and `dep cycle`: choose sorted order and accept the difference.
