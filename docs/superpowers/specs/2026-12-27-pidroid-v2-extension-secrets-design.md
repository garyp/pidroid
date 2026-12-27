# Extension-declared secrets (pid-ntoq)

An extension declares the secrets it needs and where each may be sent. The built-in GitHub token becomes one such
declaration, and the core holds no GitHub preset (owner decision 35).

## Upstream

Pi Durable 1.12.0 and pi-ai 1.12.0 (latest, checked 2026-12-27) have credential handling for model providers only,
and no way to declare another secret with the places it may go. PiDroid's binding (spec §7.3) is its own mechanism,
and the spec already reserves it for extensions' third-party credentials.

## Declaration

`package.json`, beside `pidroid.providers`:

```json
"secrets": {
  "github-token": {
    "label": "GitHub token",
    "hint": "Fine-grained token: Contents and Pull requests, read and write, on the repositories you use",
    "origins": ["https://api.github.com", "https://github.com"],
    "auth": [
      { "header": "authorization", "prefix": "Bearer " },
      { "header": "authorization", "prefix": "Basic ", "user": "x-access-token" }
    ]
  }
}
```

- The key is the secret's name (`^[a-z0-9-]{1,64}$`). The extension's code uses `pidroid-secret:<name>`.
- Names starting `provider-` or `mcp-`, and other names the core owns, are refused.
- `label`: 1-40 characters. `hint`: optional, at most 200. Both are refused with control or format characters.
- `origins`: 1-8 distinct `https` origins.
- `auth`: 1-3 header slots, the limit of a binding. A `"Basic "` prefix sends `Basic base64(<user>:<value>)` with the
  slot's `user` (no colon); only such a slot has one. In a sealed binding `user` is optional and reads as
  `x-access-token` when absent, which is what 2.3.0 sent.
- A header is a lower-case token; headers that route or frame a request (`host`, `content-length`, `content-type`,
  `content-encoding`, `connection`, `transfer-encoding`, `upgrade`, `te`, `trailer`, `expect`, `origin`, `cookie`,
  `proxy-*`, `x-pidroid-*`) are refused. A prefix is at
  most 32 printable ASCII characters.

`git` and `github` each declare `github-token`, with the same `origins` and `auth`. Neither depends on the other.

## One name, one destination

Declarations of one name must have the same `origins` and `auth`, the `Basic` user included; they make one field. A proposal (or restore) whose
declaration differs from a built-in's or another installed extension's is refused, naming that extension.

A declaration never changes a saved value's binding. The binding is sealed with the value and only the user's save
writes it. So an update to an extension cannot send a saved secret anywhere new: Settings shows where the saved value
goes and, when the declaration differs, asks the user to enter it again.

Sharing a name shares the value, only toward the same origins and headers. Any code in the runtime can already use
any placeholder toward its binding's origins (the binding is the only rule), so this gives nothing new.

## Settings and the install card

Settings → Secrets has one field per declared name, from built-ins and installed extensions that are on: the label,
the hint, "Used by the git and github extensions", "Sent only to api.github.com and github.com", and whether a value
is saved. The destination line is written by Rust from the origins, never by the extension. A saved value is removed
on its field's card, so each secret is one card. The list below holds the other saved values; a row that is neither a
provider's nor an MCP server's key says "No extension that is on uses this." under its name.

The save call passes the name and the origins the page showed; Rust refuses it if the declaration has changed since.
Rust builds the binding from the declaration it holds, never from what the page sends: the origins are only a check.

A built-in's declaration comes from the bundle, which a source change can alter, so "enter it again" applies to
built-ins too, and the source-change card lists the secrets a change adds, moves or drops.

The install card lists, per declared secret: "Asks you for a secret: “<label>”" and "It is sent only to <hosts>."
When a value is already saved toward those destinations it says "Uses your saved secret: “<label>”" with the label
the Settings field shows; a value saved for other destinations gets a line saying it is not sent there. The label is
quoted and the destination line is PiDroid's. A value whose last extension is turned off or deleted stays a row of
the Secrets list, with Remove, under its name.

## Code

- `ext/secrets.rs`: parsing, the clash rule, the card entries' input. Shaped like `ext/providers.rs`.
- `core/bundle` and `jsbuild/derived.rs`: built-ins' `pidroid.secrets`, derived as their providers are.
- `ui/app.rs`, `ui/api`: `declared_secrets()` and `set_declared_secret(name, value, origins)` replace
  `set_github_token` and `has_github_token`.
- `secrets/presets.rs` loses the GitHub constants and binding; `egress` takes the `Basic` user from the slot.

No `pidroid:secrets` module: an extension uses the placeholder, and egress refuses it when nothing is saved, as
`git` and `github` already handle.

## Data

No stored format changes beyond the optional `user`. The token 2.3.0 saved has the binding the `github-token` declaration produces (same name,
origins, slots and method; no `user`), so it keeps working and shows as saved. A test seals the 2.3.0 binding literally and
checks both.

## Not done

Secrets an extension reads in code (JavaScript never holds a value), and plain-`http` local
network origins. Each is an additive field if an extension needs it.
