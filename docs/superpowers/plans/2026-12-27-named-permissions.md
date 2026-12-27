# Named permissions (pid-nwc3, with pid-r9bs)

Design: `docs/superpowers/specs/2026-12-27-extension-permissions-design.md` (pid-nwc3, migration, architect
rulings). Data fixture: `core/pidroid-core/tests/fixtures/datadir-2.3.0` (holds a saved, an unused Once and a waiting
item of each old kind, task ids `fixture-<push|pages|opens>-<saved|once|waiting>`, plus a saved `github-token`).

Test first in every task. Run only the tests for what changed.

## Task 1: Rust core (broker, policy, cards, Settings, uninstall)

- Request argument `named: {key, title, rows: [[label, value]], covers?}`, on a `call` that is also `always_ask`.
  `key`: 1-40 of `[a-z0-9-]`. `title` <= 80, `covers` <= 200, at most 20 rows, label <= 40, value <= 25000 characters, a
  total cap of 130000 (a fetch names five addresses of 2000 characters each, whole once percent-encoded); every string card-safe (`capability::card_unsafe`). Unknown fields, including an extension name,
  are refused.
- Net request: path and URL as for any net request. Resource-less request: the wire path is `/ext` with `named`; Rust
  rewrites it to `/ext/<extension>/<key>` (new root `ext`, default ask, `call` only, no args other than `always_ask`
  and `named`). A wire path below `/ext` is refused.
- `<extension>` is derived in `broker_check` from the tool: `run:<ext>/...` gives `<ext>`, otherwise
  `ExtTools::owner(tool)` (see `Broker::lease_ext`). No owner: the request is invalid. `:` refused in ext and key.
  The stored request text carries the derived name so card, grants and lease pins agree; a wire request that already
  carries it is refused.
- Grant kind: `GrantKind::Named{ext,key}`, stored `match_kind` `named:<ext>:<key>`, exact path, allow only, made only
  by a card answer. `Marked` stays for marked requests with no `named`. A plain call with the same method and URL is
  still covered by a named request's lease (`covered_by_pin`).
- Card: Rust's line first, `<tool> wants to use a permission of <ext> at <host>` (resource-less: `... of <ext>`), then
  the title and rows under "the tool says", never able to look like Rust's line. Lasting note, in Rust's words: an
  Allow covers everything <ext> asks under this name at this address, not only the rows shown; then `covers` as "the
  tool says"; then what a lasting Deny blocks (on a net address, the whole site). Follow the existing card types and
  how Flutter renders them; change the FRB types only if the existing ones cannot carry this.
- Settings (ui/inbox.rs): "<ext>: <title> at <url>" with the title marked as the extension's words. The title has to
  be kept with the grant (`label` column if it fits, else the pin of the card's request).
- Uninstalling an extension removes its `named:<ext>:` grants and its `/ext/<ext>` grants; an update keeps them.
- One policy.db schema step (policy/schema.rs, VERSION + 1, with a RELEASE_2_3_0 constant for 16 if that is what
  2.3.0 writes): `marked` on a path ending `/force-push` becomes `named:git:force-push`; `pages` becomes
  `named:tinfoil:fetch-pages`; `opens` becomes `named:tinfoil:open-pages`. Path, mode, scope, conversation, expiry
  unchanged. Unused Once grants and waiting (unanswered) approvals of those three kinds are deleted by the step, and
  boot with the fixture does not fail. Settings text for a migrated grant (no stored title) reads well.
- Remove `push`, `pages`, `opens_pages`, `covers`, `RefChange`, the kinds `Pages`/`Opens` and their card, Settings and
  manifest text. No git or Tinfoil wording stays in `broker/`.
- `ext/manifest.rs`: `declares` accepts `named:<key>`; the install card describes it.
- Tests: broker unit tests; `tests/backup.rs` opens the 2.3.0 fixture like the earlier ones and checks the migrated
  grants, the dropped items and the kept token.

## Task 2: runtime and built-ins

- `pidroid:permissions` gains `namedRequest(named, net?: {method, url})`, which sets `always_ask`.
  `computedDeclaration` accepts it when `declares` lists `named:<key>` (plus, for a net one, its origin or `net`).
  A tool that asks a named request must be replay `"unsafe"` (documented).
- `ToolPermissions` gains `untrustedContent?: boolean`, replacing `declareToolTraits` for the converted built-ins.
- Convert `git`, `github`, `tinfoil` to export `permissions` and import nothing from `src/approvals.ts`. git
  force push/remote delete: net request at `<repo>/force-push`, key `force-push`, rows naming each delete or
  overwrite. Tinfoil: `/mcp` key `fetch-pages` (a row per page), `/v1/chat/completions` key `open-pages`. Keep the
  `covers` sentences. Delete `alwaysAsk` extras, `readsPages`, `opensPages`, `gitPushRequest` if unused.
- pid-r9bs: `updatePullRequest` without `args.url` declares the request for origin's address, so its card carries the
  same account as with a url.
- Docs: `agent-docs` extensions.md (named requests), the spec and `docs/release/known-limits.md` where they mention
  the removed kinds.

## Task 3: verify

`scripts/pr-checks.sh`, the ext, git, github, tinfoil, approvals, backup and ui_inbox integration tests, Flutter tests
for changed widgets, and the force-push and Tinfoil cards on a run.cloud emulator.
