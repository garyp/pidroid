# Extensions declare their own permissions (pid-jcr9, pid-nwc3)

Permissions lane, 2026-12-27. Owner: extensions handle their own permissions, with no extension-specific code in the
core (owner decision 35).

## pid-jcr9: computed requests

- New public module `pidroid:permissions` (public built-ins and installed extensions alike): `netRequest`, `fsRequest`,
  `fsFolderRequest` and their types. No top-level registration call.
- An extension's entry module exports data:
  `export const permissions = { <tool>: { requests(args, {cwd, conversationId}) => Request[] | Promise<Request[]>, says?(args) => string | undefined } }`.
  `installExtension` and `installBuiltin` read it. A tool uses either this or `package.json` templates, not both, and
  only its own extension's tools may be named.
- `package.json` `pidroid.declares.<tool>` lists what the computed requests may touch: `"fs"`, `"net"` (any host) or
  `"net:https://host"`, `"named:<key>"` (below). The install card shows it. A computed request outside the list refuses
  the call with a message naming the request (never silently dropped). Checked in the runtime: like every declaration
  it is intent, not a boundary (owner decisions 13, 14); Rust still validates each request and checks each host call.
- A `requests` function that throws refuses the call.

## pid-nwc3: a permission an extension names

Superseded by `2026-12-28-extension-permission-paths-design.md`: an extension's own permission is a verb on a path
below `/ext/<extension>/`, asked for with `extRequest`, and `pidroid.declares` lists `<verb> <path>`. `namedRequest`
and `named:<key>` are gone.

A request may carry `named: {key, title, rows: [[label, value]], covers}`, with `always_ask: true`:

- On a `net` request: the permission is (address, extension, key). git: address `<repo>/force-push` (unchanged), key
  `force-push`. Tinfoil: `/mcp` key `fetch-pages`, `/v1/chat/completions` key `open-pages`.
- With no resource (pid-n7fh): `call /ext/<extension>/<key>`, a new generic root, default ask.
- `<extension>` is set by the runtime from the tool's stamp, not by the extension. Rust checks `key` (short
  identifier) and that every string is bounded and card-safe. A row's value holds a web address in full (25,000
  characters, 130,000 for all the text together), since a card never cuts one.
- The card: Rust's line ("<tool> wants to use a permission defined by <extension> for a request to <host> that may not be reversible"), then `title` and `rows` shown as
  "the tool says"; the lasting note is Rust's generic risk sentence plus `covers` as "the tool says". Once, This
  conversation, 1 hour and Always as now. A lasting Allow covers later requests of the same (address, extension, key)
  only. A lasting Deny covers the same as a lasting Allow.
- The call's plain request with the same method and URL still runs under the card's lease (Tinfoil needs it).
- Settings: "<extension>: <title> at <url>", with the title marked as the extension's words.
- Stored as `match_kind` = `named:<extension>:<key>`. `marked` stays for a marked request with no key (manifest
  templates with `always_ask`).
- Removed from Rust: `push`, `pages`, `opens_pages`, `covers`, the kinds `pages` and `opens`, their text.

## Migration from 2.3.0 (one policy.db schema step)

`marked` at a path ending `/force-push` -> `named:git:force-push`; `pages` -> `named:tinfoil:fetch-pages`; `opens` ->
`named:tinfoil:open-pages`. Path, mode, scope, conversation and expiry unchanged. A waiting card and an unused Once
answer for these are dropped, and the call asks again. Fixture `datadir-2.3.0` holds one grant of each kind.

## Architect review (2026-12-27): approved, with these rulings

- `pidroid.declares` stays, as coarse as above.
- Rust derives `<extension>` from its record of which extension owns the tool (as `lease_ext` does). A request
  carries only `key`; one that names an extension is refused.
- "The tool says" is enough if Rust's own line comes first and names the real host, the title and rows are capped in
  count and total size, and nothing the extension writes can look like Rust's line.
- The lasting note says, in Rust's words, that an Allow covers everything the extension asks under that name at that
  address, not only the rows shown, since rows differ per call. A Once answer stays pinned to the exact rows. A Rust
  sentence says what a lasting Deny blocks.
- Product review, replacing "Deny is as now (family root)" for named requests: a lasting Deny covers what the
  lasting Allow does, that named permission at that address. The card shows the address as `Permission`, with no
  method, since nothing need be sent to it.
- Uninstalling an extension removes its named grants; an update keeps them.
- The migration fixture also holds a waiting card and an unused Once answer of each old kind; boot drops them and
  does not fail.
- `requests` has a time limit in the gate, and the docs say it runs again on every wake, so it has no side effects.
- A permission on `/ext/…` guards no resource, so only the gate enforces it.
- With the `named:<extension>:<key>` form, `:` is refused in both parts.
