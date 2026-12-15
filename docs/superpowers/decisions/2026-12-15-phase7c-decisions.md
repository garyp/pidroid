# Phase 7c decisions

Design: `../specs/2026-12-14-pidroid-v2-git-and-tickets-design.md` ("Phase 7c"). Plan:
`../plans/2026-12-15-pidroid-v2-phase7c-tickets.md`. tk's behaviour: `../references/tk-v0.3.2.md`.

Decided by the agent between phases (`AGENTS.md` "Autonomy between phases"); for the owner to check.

| Question | Decision | Why |
|---|---|---|
| How does the model find deferred tools with no MCP server listed? (`tool_search` was installed only while a server was listed, so `git` from 7b was unreachable without one.) | Install `tool_search` whenever a deferred built-in exists. | Deferred tools cost no context only if something can load them; one small tool definition is the price. |
| Parity where tk's own output is unspecified (awk hash order in `link`, `show`'s Blocking and Children; shell glob order) | Byte order of ids. | Deterministic, and the same as tk's for lowercase ids in practice. |
| `dep cycle` | Report real cycles only. | tk v0.3.2 can print false cycles (stale DFS state, reference §4). |
| Titles containing `\|` in `ready`/`blocked` | Kept whole. | tk truncates them by accident (it joins rows with `\|`). |
| Cycles on `dep` | Refused, naming the cycle; a self-dependency too. `link` is never refused. | The spec asks for it; tk has no check. Links are symmetric "related" links, not dependency edges. |
| Membership in `deps`/`links` | Exact id match. | tk greps substrings, so ids of different lengths can match by accident. |
| A partial id with `*`, `?` or `[` | Matched literally. | tk passes it to `find -name` as a glob; ids never contain those characters. |
| `link` on a ticket with no `links:` line | Adds the line. | tk silently links nothing there. |
| `dep tree`'s root id | Resolved like every other command (exact match first). | tk uses a plain substring match there only, so an exact id that is part of another is ambiguous. |
| Where the library lives | `runtime-js/src/builtins/tickets/lib/`, inside the tickets built-in. | The library is part of the built-in; `src/builtins` holds only registered built-ins, and a subfolder of one is not itself a built-in. |
| Id collisions | Retry with a new random id. | tk overwrites the existing file (1 in 36^4). |
| Id prefix in a clone whose folder isn't named like the repo | The prefix all existing tickets share; else tk's rule on the folder name; `create` takes `prefix`. | A clone at `/files/repos/x` must still make `pid-…` ids for PiDroid. |
| Field changes (title, type, priority, tags, parent, description, design, acceptance) | `ticket_write` `set`, writing tk's layout. | tk has no command; `edit` opens an editor. |
| `closed` order | File modification time, newest first, as tk. | Parity; there is no close timestamp in the format. In a fresh clone the order is arbitrary, as with tk. |
| The spec's "what's ready" prompt template | Not built. | PiDroid's prompt templates come only from the user's `/files/prompts`; a built-in template needs new plumbing. `ticket_list` with `view: "ready"` covers it, and the owner can add a template file. |
| The prompt section's trigger | A folder the `git` tool worked on in this runtime has `.tickets/`. | The spec's rule; per runtime, not persisted, which is enough to point at the tools in a working session. |
| Emulator testing | J32's search also finds `ticket_list`; no new journey. | The emulator can't reach a loopback git fixture (7b decision); the runtime test covers the flow. |
| Markdown in `description`, `design` or `acceptance` that tk's format reads as structure (`create` and `set`) | Refuse a line that is exactly `## Design`, `## Acceptance Criteria`, `## Notes` or `---` (trailing whitespace tolerated), naming the line and why; nothing is written. Other level-2 headings are body text. | Those headings are the only ones the library splits sections at (and `## Notes` is what tk's `add-note` finds); `---` toggles tk's awk frontmatter state. tk's `create` writes such text verbatim. |
| Reading the frontmatter (owner) | Read it with the `yaml` package (`failsafe` schema: every scalar is its source text). Writing keeps tk's layout. `create` and `set` refuse a `type`, `assignee`, `external-ref`, `parent` or tag that YAML would not read back as the same unquoted text (`: `, ` #`, a leading indicator). A file whose frontmatter is not valid YAML fails with an error naming the file. | The frontmatter is YAML; tk reads it with awk, so the writer must emit only text both readers agree on. tk's awk cuts a value at `: `; the YAML reader takes the whole value, or rejects the file. |
