# Extension-Owned Permission Paths Implementation Plan (pid-50fs)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking. Part 1 is the design and is binding; Part 2 is the plan.

**Goal:** An extension asks for its own permissions with a real verb on a path under `/ext/<extension>/`, a grant is a verb and a path like every other grant, and 2.4.0's stored grants carry over exactly.

**Architecture:** `extRequest(verb, path, card)` replaces `namedRequest`. Rust checks that the path is under the extension that owns the asking tool, matches grants by path only, and shows the extension's words as the tool's words. A permission that also lets a network request run carries that address in its path. One `policy.db` step rewrites 2.4.0's `named:` rows.

**Tech stack:** Rust (`pidroid-core`), TypeScript (`runtime-js`), Flutter. No new dependency, no new host function.

**Written against:** main `1a70ce4d`. 2.4.0 has no tag yet; its schema is taken from the release commit `22a38afa` ("Release 2.4.0 (#320)"). `policy/schema.rs` is identical there and on main: **version 17**. Nothing was run for this design. If a different commit is tagged, re-check that one file.

**Upstream:** Pi Durable has no permission concept (Phase 6 spec, "Upstream checked": `ToolRegistration` has no such field, the only hook is `beforeTool`). This change alters PiDroid's own layer only; it was not re-checked against a newer Pi Durable.

---

# Part 1: Design

## 1. The model

| | Verb | Path | Grants a card can make |
|---|---|---|---|
| Read one past conversation | `read` | `/ext/past-conversations/conversations/<id>` | that path (exact), or `/ext/past-conversations/conversations` (prefix) |
| Search them | `read` | `/ext/past-conversations/search` | exact |
| Force push or remote delete | `call` | `/ext/git/force-push/<scheme>/<host[:port]>/<repo path>` | exact |
| Tinfoil reads pages | `call` | `/ext/tinfoil/fetch-pages/@net/https/sh.tinfoil.websearch/mcp` | exact |
| Tinfoil search that may open pages | `call` | `/ext/tinfoil/open-pages/@net/https/sh.tinfoil.inference/v1/chat/completions` | exact |

- Grants are matched by verb and path. `GrantKind` goes, with `match_kind` `named:…` and `marked`: a grant's only rule beside its path is `exact`, `prefix` or `files`. The `net` argument `always_ask` goes with it: only an installed extension's manifest template could still use it, and an `/ext` path is how an extension asks on a card of its own.
- `/ext` requests always default to ask, for `read`, `write` and `call` alike. No grant on another root can cover an `/ext` path.
- `search` and `conversations` are siblings, so neither grant covers the other.
- The force-push path keeps scheme and port. The ticket's example leaves them out, but 2.4.0's grant was for one exact address, so dropping them would widen it.

## 2. Paths

Grammar, built by one Rust function and one JS function, both held to `core/schema/tests/path-vectors.json`:

```
/ext/<extension>/<segment>{/<segment>}                              1 to 16 segments
/ext/<extension>/<segment>{/<segment>}/@net/<scheme>[:<port>]/<reversed host><url path>
```

- `<extension>` passes today's `is_ext`.
- A segment is any non-empty text, written as RFC 3986 unreserved characters (`A-Z a-z 0-9 - . _ ~`) with every other UTF-8 byte as `%XX` in upper case. The decoded text may not be `.` or `..`. A decoded segment is at most 1,000 bytes; the whole part before `@net` at most 4,000.
- JS takes **decoded** segments as an array (`["conversations", id]`), so an id holding `/`, `..`, `%2F` or `@net` is one encoded segment and can never add or climb a level. `encodeURIComponent` leaves `! ' ( ) *`, so the helper encodes those too. A lone surrogate throws.
- Rust's `parse` decodes each segment, re-encodes it and refuses any difference. `%2e%2e`, `%2f` in lower case, an encoded letter, an empty segment and a trailing `/` are all refused, never fixed.
- `@` is not unreserved, so an extension's own `@net` is written `%40net`. Only a request that really carries an address has `/@net/`. The first `/@net/` splits the path; what follows it is parsed as a `/net` path with a URL path.
- Prefix matching stays at `/` boundaries: `conversations` does not cover `conversations2` or `conversations.old` (the `.` boundary applies to DNS host segments only, and `/ext` paths have none).
- **A prefix grant never covers a path with `@net` below it.** This is a rule in `path::covers`, so a broad permission described in harmless words cannot later let a network request through.

## 3. What an extension writes

```typescript
import { extRequest } from "pidroid:permissions";

extRequest(verb: "read" | "write" | "call", path: string[], card: PermissionCard, net?: { method: string; url: string }): Request

type PermissionCard = {
  /** What the call does. At most 80 characters. */
  title: string;
  /** Labelled details. As 2.4.0: at most 20 rows, labels 40, values 25,000. */
  rows: [label: string, value: string][];
  /** What a lasting answer for exactly this path reaches. At most 200. */
  covers?: string;
  /** The line Settings lists it under. At most 200. Default: `title`. */
  listed?: string;
  /** A second, wider scope: a parent of `path`. */
  wider?: { path: string[]; name: string; covers: string; listed: string };
};
```

Past conversations:

```typescript
extRequest("read", ["conversations", conversation.id], {
  title: "Read a past conversation",
  rows: [["conversation", title], SENT_TO],
  listed: `Read the conversation “${title}”`,
  wider: {
    path: ["conversations"],
    name: "all past conversations",
    covers: "Reading every past conversation, not just this one. What is read is sent to the model.",
    listed: "Read all past conversations",
  },
})
```

- The module is bound to its extension, so it writes the full path. `card` is the only new field name; there is no key only a built-in may use.
- `wider.path` must be a strict parent of `path` with at least one segment (never the whole `/ext/<extension>`). `wider.name` is at most 40 characters and is `all ` followed by text that is not blank, so that no wider button reads as one of PiDroid's ("Allow this one", "Allow once"). One wider scope, not a list. `wider` with `net` is refused, because section 2 would make such a grant cover nothing.
- `net` must be a method other than GET or HEAD, the verb must be `call`, and the path must end in `@net/` and that address. The call's plain request of the same method and URL then runs under the card's answer, as in 2.4.0. This exists for Tinfoil: the request it sends is the same `POST` as a plain search, so without it the user would get two cards, and an "always allow" from 2.4.0 would start asking again.
- `listed` must be clipped by the extension; a request over a limit refuses the call, as in 2.4.0. Text checks are today's (`named.rs` `text`): not blank, no control or format characters.
- A tool that asks one must still be replay `"unsafe"`.
- **Two other routes stay closed:** `pidroid.capabilities` templates and `request_grant` cannot ask for an `/ext` path. The first has no card text; the second is not the owning extension's tool.

`extRequest` replaces `namedRequest`; the type `NamedPermission` becomes `PermissionCard`.

## 4. Security boundary

**Rust enforces**

1. The path's extension is the owner of the asking tool, from Rust's tool table (`ext_of_tool`), or the extension of a recorded run. Any other `/ext` path is `invalid` and no card is filed. A tool nobody owns can ask for none.
2. The path is canonical, and an address in the path is the address in the request.
3. `/ext` is its own root. No `/ext` grant is ever consulted for `fs`, `net`, `mcp`, `model`, `device`, `ui` or `schedules`, with the one exception in 4.
4. A grant with an address lets one live call make a plain request of exactly that method and URL, and only if that call's gate asked for it. It is never found by a prefix.
5. Only a card's answer makes an `/ext` grant. Settings can only remove one. Uninstalling removes everything at or below `/ext/<extension>`.
6. The card's first line, the host of an address and the note on lasting answers are Rust's words. The extension's words sit under "The tool says".

**Rust cannot enforce** (unchanged from 2.4.0, owner decisions 13 and 14)

- JavaScript is one shared runtime and the tool table for installed extensions is reported by it (`ExtTools`: "advisory"). Hostile code in the runtime can report a call as another extension's tool and so use that extension's grants. Built-ins' tools come from the build, so an installed extension cannot take a built-in tool's *name*, but it can still make a gate call that names it.
- For a path without an address, Rust guards nothing behind it. Whether past conversations are read is up to the runtime, which can read its own storage. Such a permission is the extension asking politely. It is worth having against a manipulated model, not against hostile code.
- `pidroid.declares` and the runtime's own checks state intent; they are not a boundary.

The agent docs say the second point in one sentence. Closing the first needs separate runtimes per extension (already listed under Later in the Phase 6 design).

## 5. The card

Line 1, `rows`, `title` and the "PiDroid asks" frame stay as 2.4.0. **No `/ext` path appears on the card.** An addressed card keeps its `Permission` field, which is a web address.

| | No wider scope | With `wider` |
|---|---|---|
| Once selected (the default) | Deny, Allow | Deny, **Allow this one** |
| A lasting duration selected | Deny, Allow | **Deny this one**, **Deny all past conversations**, **Allow this one**, **Allow all past conversations** |
| Under the durations | Rust's note, then `covers` under "The tool says" | Rust's note, then `covers` if given under "The tool says", then `wider.covers` under "For all, the tool says" |

- "Allow this one", "Deny this one" and the words "Allow " and "Deny " are PiDroid's; `wider.name` completes the wider buttons. The wider buttons show only for a lasting duration, exactly as "Allow site" does today. For Once they would mean nothing.
- "Allow this one" is first of the Allow buttons and filled; the wider one is tonal, as on the web page card.
- The extension's boxes and the wider button labels are clipped, so that stacked combining marks cannot paint over PiDroid's words.
- On a card with `wider`, Rust's note reads: "A lasting answer for this one applies whenever this same item is asked for again. You can remove it in Settings."
- On a card without `wider`, one Rust note replaces 2.4.0's two: "A lasting answer applies whenever `<extension>` asks this again, even if the details above differ. You can remove it in Settings." (On an addressed card: "asks this again at `<url without its query>`, with any query and any method that can change things, even if …": the grant pins neither, so the note must not read as if the exact URL shown were all it covers.)
- **"This conversation"** becomes **"In this chat"** on every card for an extension's own permission (the UI tests `toolSays != null`, not a name). Its help lines are "When asked in this chat, until you revoke it." and, for 1 hour, "When asked in this chat, for one hour." Settings' status for such a grant says "In this chat" too. Other cards keep their words.
- A lasting Deny is stored on the same path and match as the Allow beside it, so one may sit below an Allow ("Deny this one" under "Allow all"). That is an exception to the architecture spec's rule that denies sit at a family root; it is safe because Deny wins over Allow at any depth, as everywhere.
- The notification offers Deny only, as in 2.4.0.

**Settings, Permissions.** Line 1: `<extension>: “<listed>”`, for example `past-conversations: “Read all past conversations”`; an addressed one adds ` at <url>`. The name and quotes stay because an installed extension writes `listed`; "(its words)" goes. Line 2 is the verb and path in monospace, as for every grant (requirement 1 is about the card). A grant without a stored text falls back to its decoded segments. Titles are stored as they were when allowed; a later rename does not change the row.

**Refusal text.** `titleOfNamed` finds the request whose `<verb> <path>` equals the refused one and gives its `title`. No regular expression over keys.

## 6. Manifest `declares` and the install card

`"named:<key>"` becomes `"<verb> /ext/<extension>/<path>"`, the same text a grant has:

```json
"declares": {
  "search_conversations": ["read /ext/past-conversations/search"],
  "read_conversation": ["read /ext/past-conversations/conversations"]
}
```

- It lists that path and everything below it for that verb. An addressed request also needs its origin (`net:<origin>` or `net`), as today; the item itself is written without `@net`.
- Rust checks that the path is canonical and under the manifest's own `name`.
- The install card says, decoded and with no `/ext`: `Ask for its own permission to read “conversations”, described at each call`. `write` reads "change", `call` reads "use"; segments are joined with " / ".

## 7. Migration (policy.db 17 → 18)

Tables do not change. `VERSION` = 18, `RELEASE_2_4_0` = 17. All in the existing transaction.

**A trap in the current code:** `name_permissions` runs whenever `current != 0`. It must run only for versions up to `RELEASE_2_3_0`. `own_paths` then runs for every version from a release, so 2.3.0 goes 16 → names → paths with no second mapping to maintain.

`own_paths`, over every grant whose `match_kind` starts `named:<ext>:<key>`. Mode, scope, conversation, created and expiry times and the approval id are **not touched**:

| 2.4.0 row | Becomes |
|---|---|
| `past-conversations:read` at `/ext/past-conversations/read` | `read /ext/past-conversations/conversations`, `prefix`, label "Read all past conversations" |
| `past-conversations:search` at `/ext/past-conversations/search` | `read /ext/past-conversations/search`, `exact`, label "Search past conversations" |
| `git:force-push` at `/net/<scheme>[:<port>]/<host><repo>/force-push` | `call /ext/git/force-push/<scheme>/<host[:port]>/<repo segments>`, `exact`, label as git writes it today |
| any other `<ext>:<key>` at `/ext/<ext>/<key>` | `call`, same path, `exact`, label kept |
| any other `<ext>:<key>` at `/net/<tail>` | `call /ext/<ext>/<key>/@net/<tail>`, `exact`, label kept (this is both Tinfoil permissions) |
| anything else, including a repo path with an empty segment, or a result that `path::parse` refuses | **deleted**; the user is asked again |

Why none of these widens: 2.4.0's `read` card said a lasting Allow covers "Reading any past conversation", and it did; the prefix is that set. Every other row stays exact with every part of its old address present in the new path. The same table maps Deny rows, which were stored on the same path as an Allow would be.

The git segments are the URL path's own text split at `/`, each then encoded (so `%20` becomes `%2520`). Rust's migration and git's new code must produce the same string; a shared vector list checks it. Git strips trailing slashes as today and refuses a force push whose URL path has an empty segment.

After the table: no row starting `named:` may remain (delete any that does). Every `marked` row is deleted too, 2.3.0's force pushes having moved first; the user is asked again.

**Waiting and unused answers**, as 2.4.0 did for 2.3.0's: an unused Once grant whose pin holds `named` or `always_ask` is deleted; a waiting approval whose arguments hold either is set `cancelled`, `delivered = 0`, which wakes its call and asks again. Answered approvals and the audit log are left as history; nothing parses them.

**Restores.** A restore that leaves out a Deny on an `/ext` path also leaves out every `/ext` Allow that overlaps it (same verb; either one covers the other, as `path::covers` has it), of any scope, so the user is asked again and nothing denied becomes allowed (`export/compose.rs`). The rule names no extension, and no other root changes. A Deny is left out in three ways:

- **Grants for one chat are not carried over** from the side whose "always" grants are taken: a full restore drops the backup's, and one that takes Conversations without Permissions leaves the device's behind. A live "This conversation" or 1 hour Deny among them takes the overlapping Allows with it. An expired one does not, nor does a Once answer.
- **Permissions without Conversations** replaces the device's "always" grants. The device's Allows that overlap one of its "always" Denies go first: that Deny is removed, and the next rule may keep the backup's from replacing it.
- **Only one of Permissions and Conversations.** An `/ext` path may hold a conversation's id, which means another conversation in another `harness.db`. The "always" grants on exact `/ext` paths taken from one side are dropped, allow and deny, with the Allows of every scope that overlap a Deny among them.

While exactly one of the two parts is ticked, the restore screen's Permissions line adds: "Restoring only one of Conversations and Permissions removes some extension permissions. PiDroid will ask again when they are needed."

The restore summary and the audit entry count the grants that are left. A 2.4.0 backup holding a past-conversations read denied in one chat therefore restores without "Read all past conversations".

**Also:** `statements` and `check_schema` gain 17, so a 2.4.0 export restores. No downgrade path, as for every schema step.

## 8. Installed extensions that used `namedRequest`

They are turned off with the pid-w3eh notice ("`<name>` was written for an older PiDroid. Ask the assistant to update it."), files and versions kept.

- **Detection is by manifest.** Any use of `namedRequest` needed a `named:` item, so this is exact and needs no code to run. `parse_manifest_any_name` keeps reading `named:<key>`, or a stored extension row would read as corrupt. `parse_manifest` (proposals, re-test, load) refuses it with `OLD_STYLE_MARK` and the new form: `old-style extension: pidroid.declares.publish: "named:replace-site" is gone: list "call /ext/<name>/replace-site" and use extRequest`. `retest` maps an error with the mark to the notice; its snapshot-manifest error path must do so too.
- **`always_ask` in a request template** (possible only on a placeholder path) is refused the same way: `old-style extension: pidroid.capabilities.<tool>[<i>].args.always_ask: …`. An installed version with one still reads (`parse_installed_manifest`), passes its pin check and can be copied by `edit_extension`; `parse_manifest`, which proposals and the re-test use, refuses it. An MCP tool's own argument of that name is not affected.
- The re-test always happens: 2.5.0's import map differs from 2.4.0's, so the API stamp changes.
- **Removed exports.** An extension that imports `redactTitle` (or `namedRequest` with no declaration) fails to link. For an *installed* version, an error saying a `pidroid:` module lacks an export (QuickJS: "Could not find export '…' in module '…'") means the API changed since it passed its tests, so it maps to the same notice. A new proposal shows the raw error. No throwing stubs are added.
- Its grants move by the generic rows in section 7. They apply again only if the rewritten extension asks for the same path; otherwise it asks afresh and the user can remove the old row.
- `extensions.md` gets a before-and-after example (2.4.0 `named:` manifest and call, then the new ones), so the assistant can rewrite it offline (owner decision 34).

## 9. `redactTitle` leaves the public module

Finding a key that was cut in half needs the key's value, which never enters JavaScript, so the check cannot move into the extension whole. What moves is the knowledge that a *conversation title* may be cut.

- Public: `redactSecrets(text, { cut?: true })`. "`cut`: the text was cut off, so the start of a key at its very end is replaced too." It says nothing about titles and suits any excerpt.
- `past-conversations` has its own three-line `scrubTitle`, which passes `cut: true`.
- Host argument `title` becomes `cut` in `redact_text`. In Rust, the partial-key search is split out of `apply_title` so it runs without the "ends in … or near 200 bytes" test. The bug report's `redact_title` keeps that test.

## 10. Interface version

`INTERFACE_VERSION` stays **11**. 2.4.0 has 10 and main already moved to 11 for 2.5.0; the host function list and pinned wire types do not change, so `interface.pin` does not either. The API stamp changes through the import map and re-tests every installed extension.

## 11. Alternatives rejected

- **Keep the 2.4.0 address on `/net` with a different flag.** It keeps a second matching rule under a new name.
- **Tinfoil declares its permission and the plain request separately.** Lightest in the core, but gives two cards and makes a 2.4.0 "always allow" ask again.
- **The runtime sends only the relative path and Rust adds the extension.** Safe too, but then the request, the refusal text and the grant differ, which is what made `titleOfNamed` necessary.
- **A list of scopes instead of one `wider`.** Nothing needs three.

## 12. Decisions

**For the owner:** none needed.

**For the product manager, at acceptance** (built as stated unless changed): the wider buttons appear only for a lasting duration, with Once still the default; the "In this chat" wording; Settings keeps `<extension>: “…”` in front of the words.

---

# Part 2: Plan

## Global constraints

- Everything in Part 1. No built-in extension's name in Rust outside `policy/schema.rs`'s migration and tests.
- No `named:` or `marked` rule in any grant; no `GrantKind`; no `always_ask`; no `namedRequest` or `redactTitle` outside migration code, the 2.4.0 fixtures and the docs' "before" example.
- Never widen a grant. When in doubt, delete it.
- Comments describe the code as it is. No `docs/CHANGELOG.md` edit (pid-dmog covers the release note).
- Test first. Run only the tests for what changed, then `scripts/pr-checks.sh` before merge.

**Overlap with running work.** pid-fics edits `modules.d.ts`, `ext-test.ts`, `build-config.json`, `agent-docs/docs/extensions.md`, and later the device kind in `computed-permissions.ts` `checked()` and `manifest.rs` `is_declared_kind`. Work in a separate worktree. Start PR 1 after its time and images change merges; whichever of PR 1 and its device change is second rebases. pid-omnu follows both. pid-i732 (type imports in past-conversations) stays its own ticket.

## Two pull requests

| PR | Tasks | Why together |
|---|---|---|
| 1. Permissions as paths, with the migration | 1 to 5 | Rust and the runtime change one contract; neither works alone |
| 2. The two scopes on the card, and Settings' words | 6 to 7 | UI only, reviewed from screenshots |

Between them `wider` is accepted and stored but has no button, so lasting answers cover one conversation. Both must be in 2.5.0.

---

### Task 1: The 2.4.0 fixture

The released 2.4.0 data fixture (pid-x2n3, `core/pidroid-core/tests/fixtures/datadir-2.4.0`) is what the migration is proved against; `tests/backup.rs` reads its rows as 2.4.0 wrote them and as this build moves them. It holds past-conversations reads allowed for a conversation, for an hour and always, a read denied in one conversation, search allowed, force pushes allowed and denied, both Tinfoil permissions allowed and denied, an installed extension's bare and addressed names, and unused Once answers and waiting cards of the force-push, Tinfoil and installed names. It has no `named:` declaration in an installed manifest: `tests/fixtures/ext/oldstyle-2.4.0/named/` covers that.

### Task 2: Paths, requests, grants and the migration in Rust (Opus)

This is the security-relevant task; it needs the strongest model and the closest review.

**Files:** `core/pidroid-core/src/broker/{path,request,grants,approvals,mod,card}.rs`; `broker/named.rs` renamed `broker/ext_card.rs`; `policy/schema.rs`; `agent.rs` (`forget_permissions`); `ui/inbox.rs` (compiles, notes); `redact.rs`, `ui/export_bug.rs`; `core/schema/capabilities.schema.json` (descriptions); `core/schema/tests/path-vectors.json`.

**Produces:**
```rust
path::ext(ext: &str, segments: &[&str]) -> Result<ResourcePath, PathError>          // decoded segments
path::ext_net(ext: &str, segments: &[&str], url: &Url) -> Result<ResourcePath, PathError>
ResourcePath::ext_owner(&self) -> Option<&str>
ResourcePath::ext_segments(&self) -> Option<Vec<String>>                             // decoded, before @net
ResourcePath::ext_address(&self) -> Option<ResourcePath>                             // the /net path
Request::card(&self) -> Option<ExtCard>     // title, rows, covers, listed, wider{path, name, covers, listed}
ApprovalAnswer::{AllowWider(GrantScope), DenyWider(GrantScope)}
```
Request `args` on `/ext`: `{card}` or `{card, method, url}`; `wider.path` is stored as a full canonical path.

- [ ] **Vectors first.** Build and refuse: `/`, `..`, `.`, `%`, `@net`, a space, non-ASCII, IPv6 hosts and ports as segments; refuse `%2f`, `%2E`, `%41`, empty segments, a trailing `/`, `/ext/<name>` alone, `@net` with nothing after it. Covers: parent and child yes; `conversations2` and `conversations.old` no; search no; prefix over `@net` no; exact over the same `@net` yes.
- [ ] `from_wire`: any path under `/ext` is taken, its owner compared with `ext`; `card` required; address, method and path agree; `wider` rules. Remove the `/ext` rewrite and `named`/`always_ask` handling for `/ext`; on `net`, `named` becomes an unknown argument.
- [ ] `check_spec` for `Root::Ext`: Allow and Deny, `exact` or `prefix`, at least one segment, no Ask; `GrantAdmin::set` refuses the root. `deny_path` and `answer`: a lasting Allow or Deny is exact on the target; the wider answers are `prefix` on `wider.path`, refused for Once or without `wider`. `label` is `listed`, or `wider.listed`.
- [ ] `decide`: `/ext` defaults to ask; `noticeable` stays false for it.
- [ ] Addressed permissions: replace the `marked` use for names with the call's remembered `/ext` requests. A plain `net` request that would ask is allowed when a remembered request has exactly its method and URL and is itself still allowed, counting the call's opened leases and lasting grants. A deny on the `net` path still wins, and a local-network hop still asks on its own card.
- [ ] `gate_with`'s forget check, `forget_permissions` and `revoke_extension` go by path owner.
- [ ] Migration as section 7, including the `name_permissions` guard.
- [ ] `redact_text`'s `cut`.
- [ ] Tests, besides the vectors:
  - a tool of A asking for B's path is invalid and files no card; so is an unowned tool, `request_grant`, and a run of A naming B;
  - an `/ext` Allow at any width changes no `fs`, `net`, `mcp`, `model`, `device`, `ui` or `schedules` verdict;
  - an Allow on `/ext/demo/k` (prefix) does not cover `/ext/demo/k/@net/…`; an addressed Allow lets only that method and URL, only in a call that asked, and not after the call ends;
  - one conversation's Allow does not cover another; the wider one does; neither covers search; `write` is not covered by `read`; a Deny of all beats an Allow of one;
  - a Once answer stays pinned to its card's rows;
  - each row of the section 7 table, from both fixtures: verb, path, match, mode, scope, conversation, `expires_ms` and created time compared before and after; every delete case; a second open changes nothing; 2.0.0 to 2.3.0 fixtures still open; the 2.4.0 archive restores;
  - after the update, a force push to the allowed repo files no card, and the same repo on another scheme or port does;
  - uninstall removes the subtree and not `/ext/<name>-other`.

### Task 3: The public module and its checks (Sonnet)

**Files:** `runtime-js/src/{paths,approvals,computed-permissions,extensions,ext-test}.ts`, `src/core/install.ts`, `src/pidroid/{permissions,secrets,modules.d}.ts`, `build-config.json`; tests `paths`, `computed-permissions`, `derived`.

**Produces:** `extPath(ext, segments, url?)`, `extRequest` as section 3, `redactSecrets(text, options?)`. `computedDeclaration` takes the extension's name.

- [ ] JS passes the same path vectors.
- [ ] `checked` rebuilds an `/ext` request from decoded parts and refuses another extension's path; `listed` matches verb and path at a `/` boundary, plus the origin when addressed.
- [ ] Refusals name `<verb> <path>`. `titleOfNamed` becomes the equality lookup in section 5.
- [ ] The guard test for imports from `src/approvals.ts` still passes.

### Task 4: Manifest, old-style notice and docs (Sonnet)

**Files:** `core/pidroid-core/src/ext/{manifest,proposal}.rs`, `agent.rs` (`retest`, load), `runtime-js/agent-docs/docs/extensions.md`; new fixture `tests/fixtures/ext/oldstyle-2.4.0/named/`; tests `ext_manifest.rs`, `ext_oldstyle.rs`.

- [x] A manifest template with `always_ask` is refused as old-style, still reads when installed, and has the fixture `oldstyle-2.4.0/always-ask/`. `named:` can take the same road: `refuse_old_style` in `manifest.rs`.
- [ ] `declares` items and the install card's words as section 6; another extension's path, `@net` and non-canonical paths are refused.
- [ ] A stored `named:` manifest still reads, and `edit_extension` still copies such a version (its snapshot manifest no longer parses; `snapshot.rs` and `proposal.rs` call `manifest()` too). The `named` fixture is turned off with the notice, not reported corrupt; so is an installed extension importing `redactTitle`. A tool-only extension stays on.
- [ ] The rewritten `named` fixture, following only the doc's before-and-after example, passes and turns on with no network.
- [ ] Docs: "Named permissions" becomes "Your own permissions" (paths, verbs, `wider`, `net`, limits, that PiDroid guards nothing behind a path without an address); the `pidroid:conversations`, `:secrets` and `:permissions` rows and links; `declares`.

### Task 5: The built-ins, and close PR 1 (Sonnet)

**Files:** `runtime-js/src/builtins/{past-conversations,git,tinfoil}/` with their `package.json`; tests `git.test.mjs`, `tinfoil.test.mjs`, `git_tool.rs`, `tinfoil_web_tools.rs`, `ext_skills.rs`, `ui_inbox.rs`; the superseded note in `docs/superpowers/specs/2026-12-27-extension-permissions-design.md`; the architecture spec's `/ext` row; this document as `docs/superpowers/specs/2026-12-28-extension-permission-paths-design.md`.

- [ ] past-conversations as section 3, with titles clipped to fit `listed`; its own `scrubTitle`. A call it would refuse still raises no card.
- [ ] git: segments `["force-push", scheme, url.host, ...repo path segments]`, one scope, `listed` "Delete or overwrite branches and tags in `<repo address>`", clipped to 200 characters with an ellipsis as the migration's `clipped` does: over the limit the call would be refused, so a repository with a long address could never be force pushed. Empty path segments are refused with a plain message. Check against the migration's vector list.
- [ ] tinfoil: both permissions with `net`. One card per call, as now; a plain-search Allow covers neither.
- [ ] `github` and other built-ins need no change; confirm with a search for removed names.
- [ ] `npm run build`, then `pidroid-prefill` before Rust tests that count base builds (agent memory). `scripts/pr-checks.sh`. Quick emulator check: update from 2.4.0 with a lasting read and a force-push Allow; neither asks again.

### Task 6: The card and Settings (Sonnet)

**Files:** `core/pidroid-core/src/ui/{inbox.rs,api/types.rs,api/approval.rs}`, `broker/card.rs`; generated Rust-Dart bindings; `ui/lib/trusted/approval_card.dart`, `ui/lib/gateway/{gateway,rust_gateway}.dart`; tests `approval_card_test.dart`, `grants_page_test.dart`, `ui_inbox.rs`.

**Produces:** `UiReach::Wider` (used by Allow and Deny; other reaches still mean Page on a Deny); `UiToolSays.wider: Option<{name, covers}>`.

- [x] Buttons, note, chip and help words as section 5. `contentKey` includes `wider`, so a changed scope re-arms the card.
- [x] Settings' sentence and status as section 5.
- [x] Widget tests: Once shows Deny and "Allow this one" only; Always shows all four and each sends its reach and duration; a preselected duration never makes Deny lasting; four buttons wrap at 320 dp with large text; a card without `wider` is unchanged; no card text contains `/ext`; another card still says "This conversation".

### Task 7: Emulator check and product review (Sonnet)

- [x] run.cloud, x86_64: the read card at Once and at Always; allow one conversation, then another still asks; allow all, then neither asks and search still asks; Deny both ways; the search and force-push cards; the Tinfoil card (tests only if no key).
- [x] Update from 2.4.0 with an Always for all past conversations, a 1 hour grant, a force-push Allow and an installed `namedRequest` extension: no new card, the end time unchanged, Settings lists them in words and removes each, the extension is off with its notice.
- [x] Send the product manager a screenshot of every changed card and Settings row, with the three choices in section 12. Stop the emulator and confirm none is left.

## Requirement coverage

| Ticket requirement | Where |
|---|---|
| 1 no path on the card | §5; Task 6 |
| 2 two scopes, Deny too, duration wording | §3, §5; Tasks 2, 5, 6 |
| 3 search apart | §1; Task 2 |
| 4 force push scope | §1, §7; Tasks 2, 5 |
| 5 exact migration | §7; Tasks 1, 2 |
| 6 Settings in words, removable | §5; Tasks 6, 7 |
| 7 old extensions off, docs | §8; Task 4 |
| 8 release note | pid-dmog already names it |
