# Phase 3b WASM bundle

This directory holds the WASI-compiled shell utilities the `bash` tool
uses at runtime. The production binaries are pinned in `bundle.lock.json`
and fetched on demand by `scripts/fetch-wasm-bundle.mjs`. The binaries
themselves are gitignored; only the lockfile + `tiny-exit.wasm` are
committed.

## Pinned bundle (current)

| File | Pin | Size | Source |
|---|---|---|---|
| `wash.wasm` | `v0.1.3` (sha256 `ac94d3cf2fa9d6…`) | 2.3 MB | https://github.com/antmicro/wash/releases/tag/v0.1.3 |

The exact URLs and hashes are in `bundle.lock.json`. The fetch script
verifies SHA256 on every download and refuses to write mismatched bytes.

## How to populate the bundle

Any of the npm scripts below will run `wasm:fetch` as a `pre*` hook
automatically:

- `npm run build`
- `npm run android:dev`
- `npm run android:build`
- `npm run test:android:build` (also part of `npm run test:android`)

Or invoke it directly:

```
npm run wasm:fetch
```

Re-running is cheap (the script hashes existing files and skips if they
match the lockfile). If a lockfile entry's hash changes, the script
re-downloads.

## Updating the pin

1. Edit `bundle.lock.json` — update `url`, `sha256`, `size`, and `tag`.
2. Run `npm run wasm:fetch`. The script will re-download and write the new bytes.
3. Commit `bundle.lock.json`.

To find a new hash without copying bytes by hand: download the artifact
manually, run `sha256sum <file>`, paste into the lockfile.

## Files not yet pinned

| File | Status |
|---|---|
| `coreutils.wasm` | uutils ships `coreutils-*-wasm32-wasip1.tar.gz` since v0.7.0 (2024-09) — extract → pin |
| `findutils.wasm` | uutils releases lack WASI assets as of v0.8.0; build from source |
| `diffutils.wasm` | uutils releases lack WASI assets; build from source |
| `ripgrep.wasm` | mainstream ripgrep has no WASI build; custom build required |

When ready to pin one of these: add an entry to `bundle.lock.json`,
add the filename to `ALLOWED` in `src-tauri/src/asset_serving.rs`, and
update the allowlist tripwire test count.

## Test fixture

`tiny-exit.wasm` (96 bytes, committed) is a WASI module that calls
`proc_exit(0)` immediately. Used by `tests/bash-tool-env.test.ts` and
`tests/tool-pool.test.ts` to exercise the JSPI integration end-to-end
without depending on the production binaries.

Source: `tiny-exit.wat` (same dir). Recompile via `wat2wasm` if you
edit it.
