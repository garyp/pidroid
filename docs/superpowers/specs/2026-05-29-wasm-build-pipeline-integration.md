# Spec: Integrate wasm:build-utils into the Build Pipeline

**Date:** 2026-05-29
**Status:** Approved

## Problem

`findutils.wasm` and `diffutils.wasm` are built from source (uutils forks) because neither ships upstream WASI release artifacts. The build step (`npm run wasm:build-utils`) is currently manual — developers must run it once before their first APK build, and again whenever the pinned versions change. Forgetting it produces a silent "asset_serving: findutils.wasm is not bundled yet" failure visible only in the diagnostics tab at runtime. CI never builds these binaries, so APK releases are shipped without them.

## Goals

- `npm run android:dev`, `android:build`, and `test:android:build` automatically produce findutils and diffutils without any extra manual step, both locally and in CI.
- Running these commands when the binaries are already up-to-date is fast (seconds, not minutes).
- CI caches the build outputs so that cache-hit runs are effectively free.
- The desktop/browser build path (`npm run build`) is unaffected — it does not need findutils or diffutils.
- `ripgrep.wasm` is out of scope (no upstream WASI build exists).

## Non-goals

- Committing `.wasm` binaries to the repository.
- Adding WASM binary tests to the fast-suite CI (`_fast-suite.yml`). Actual WASM execution requires JSPI + real Tauri IPC; that coverage already lives in `tests/android/bash.spec.ts`.
- Distributing pre-built binaries via `bundle.lock.json` / hosted artifacts.

## Design

### 1. Stamp file skip logic in `build-wasm-utils.sh`

Before building each binary, the script checks two conditions:

1. `src-tauri/resources/wasm/<name>.wasm` exists.
2. `src-tauri/resources/wasm/<name>.wasm.stamp` exists and contains exactly the expected version tag.

If both pass, the script prints a skip message and moves on. If either fails (file missing, stamp missing, or stamp contains a different version), the full build runs as today.

After a successful build and copy, the script writes `<name>.wasm.stamp` containing the version tag (e.g. `v0.8.0`). Both `.wasm` and `.stamp` files are gitignored — they live alongside each other in `src-tauri/resources/wasm/`.

**Version upgrade path:** updating the pinned version tag in `build-wasm-utils.sh` causes the stamp check to fail on the next run, triggering an automatic rebuild. No manual cache invalidation needed.

### 2. `wasm:prepare` npm script

A new `wasm:prepare` script in `package.json` runs:

```
npm run wasm:fetch && npm run wasm:build-utils
```

This is the single entry point for "ensure all WASM binaries are present." Pre-hooks that previously called only `wasm:fetch` are updated selectively:

| npm script | Pre-hook before | Pre-hook after |
|---|---|---|
| `build` | `wasm:fetch` | `wasm:fetch` (unchanged — desktop doesn't need findutils/diffutils) |
| `android:dev` | `wasm:fetch` | `wasm:prepare` |
| `android:build` | `wasm:fetch` | `wasm:prepare` |
| `test:android:build` | `wasm:fetch` | `wasm:prepare` |

### 3. CI changes

Affected workflows: `build-apk.yml` and `android.yml`. The `_fast-suite.yml` workflow is unchanged.

**Add `wasm32-wasip1` Rust target.** Both workflows already use `dtolnay/rust-toolchain@stable` with Android targets. Adding `wasm32-wasip1` to each `targets` list is a one-liner.

**Add a cache step** before the npm build step, covering:

- `src-tauri/resources/wasm/` — built `.wasm` files and `.stamp` files
- `~/.cache/pidroid-wasm-build/` — cloned uutils source repos (avoids re-cloning on cache miss)
- `~/.cargo/registry/` and `~/.cargo/git/` — Cargo dependency downloads for the uutils builds

Cache key:

```
wasm-built-${{ runner.os }}-${{ hashFiles('scripts/build-wasm-utils.sh') }}
```

Keying on the build script hash invalidates the cache automatically when the pinned version tags change. No separate version tracking is needed at the CI level.

**Cache behaviour:**
- Hit → stamp files present → `wasm:prepare` skips both tools in seconds.
- Miss → full build runs (clone if needed, cargo build, stamp write) → cache saved for subsequent runs.

## Files changed

| File | Change |
|---|---|
| `scripts/build-wasm-utils.sh` | Add stamp file check (skip-if-present) and stamp write after successful build |
| `.gitignore` (wherever `*.wasm` is currently excluded) | Add `*.stamp` alongside the existing wasm exclusions |
| `package.json` | Add `wasm:prepare` script; update pre-hooks for `android:*` and `test:android:build` |
| `.github/workflows/build-apk.yml` | Add `wasm32-wasip1` target; add cache step |
| `.github/workflows/android.yml` | Add `wasm32-wasip1` target; add cache step |

## Testing

No new test files required. The existing `tests/android/bash.spec.ts` exercises `find` and `diff` commands end-to-end and serves as the acceptance criterion that the binaries are present and functional. A passing Android bash suite after these changes confirms the integration works.
