# Remove the redundant `/share` extension and the orphaned `shareEndpoint` setting

**Date:** 2026-07-19
**Status:** Accepted

> **Update (2026-07-27):** the `share_text` command referenced throughout has
> been replaced by `share_file`, which shares a FileProvider `content://` URI
> instead of the JSONL text — see
> [`2026-07-27-share-exported-file-as-uri.md`](2026-07-27-share-exported-file-as-uri.md).
> This decision's conclusion is unchanged: `export_session_jsonl` remains the
> single path for getting a session out of the app.

## Context

The bash/WASI subsystem was retired (commits `7b9f3e4`, `b91a6f6`), which removed
the only backend `pi.exec` ever had in PiDroid. An audit for surviving
shell-execution dependencies found `web_fetch` (since migrated to the Rust
`net_fetch` command in PR #50) and one remaining caller: the `session-share`
extension, whose `/share` command read the session JSONL via
`pi.exec("cat", [sessionFile])` — now dead — before handing it to the native
share sheet via `invoke("share_text")`.

Fixing `/share` in place surfaced a larger problem: **it duplicates
`export_session_jsonl`.** The Export button in `SessionsView` invokes that RPC,
which already:

1. writes the **canonical** session JSONL via `AgentSession.exportToJsonl`,
2. tries the native share sheet (`share_text`) **first**, and
3. falls back to writing under `app_data_dir/exports/` (with cleanup) on desktop.

So on Android, "Export" already *is* "share via the native sheet" — with a
canonical format and a desktop fallback that `/share` lacks. `/share` is a
strictly-worse, now-broken subset.

The two were not always the same. The original Phase-10 design
(`docs/ux/phase-10-default-extensions-design.md` § 6) had `/share` **POST the
session to a configured HTTPS `shareEndpoint`** — genuinely distinct from a local
export. That design was abandoned when `/share` was rewritten to use the native
share sheet, but the `shareEndpoint` field was left behind in
`CurrentSettingsResult` (`src/pi-rpc/types.ts`). It is now fully orphaned: never
populated by the `get_current_settings` handler, never read by any UI, present
only in the type declaration and one wire-contract test's allowlist.

## Decision

Delete the `session-share` extension (`/share`) and the orphaned `shareEndpoint`
setting. `export_session_jsonl` (the Export button) becomes the single path for
getting a session out of the app, sharing included.

Keep the `share_text` Tauri command and `export_session_jsonl` untouched — the
export path depends on them.

## Consequences

- **Lost:** the chat-editor entry point. `/share` was typeable inline while
  chatting; Export lives only in the session list. If an inline share command is
  wanted later, re-add `/share` as a *thin alias* that triggers the same
  `export_session_jsonl` pipeline — not a reimplementation. This keeps one
  canonical, Android-verified code path.
- **Removed drift:** the dead `shareEndpoint` field and its wire-contract
  allowlist entry go away, so the settings surface no longer advertises a
  capability that does not exist.
- **No behavior change to Export:** canonical JSONL, share-sheet-first, desktop
  fallback all preserved.

## Rejected alternatives

- **Fix `/share` to read the file** (drain + `readFileSync`, or reconstruct from
  `getEntries()`): entrenches the duplication; two share paths to maintain.
- **Restore the HTTPS-endpoint POST design:** only worth it if remote-server
  sharing is a real product goal. It is not currently, and it would need the
  SettingsView field the original design's TODO never delivered.
