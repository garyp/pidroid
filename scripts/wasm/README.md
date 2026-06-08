# Phase 3b WASM bundle

This directory holds the lockfile and build scripts for the WASI-compiled shell
utilities the `bash` tool uses at runtime. The production binaries are pinned
in `scripts/wasm/bundle.lock.json` and fetched on demand by
`scripts/fetch-wasm-bundle.mjs`.

The binaries are written to `public/wasm/`, which Vite serves at the origin root
(`/wasm/<name>`) in dev and copies verbatim into `dist/wasm/` at build. There is
no Rust-side embedding — the WASM files are plain same-origin static assets.
Android builds copy `dist/wasm/` into the APK's Android assets directory via the
`copyAgentOnlyToAndroidAssets` Vite plugin so the service WebView can fetch them
from `https://appassets.androidplatform.net/wasm/<name>`.

## Committed vs fetched files

The binaries themselves are gitignored (they live under `public/wasm/`, which is
covered by the `.gitignore` pattern `public/wasm/*.wasm`). Only
`scripts/wasm/bundle.lock.json` and `scripts/wasm/README.md` are committed here.

The test fixture `tiny-exit.wasm` is committed separately in `src-tauri/resources/`
(see that directory for details).

Production binaries (`wash.wasm`, `coreutils.wasm`) are fetched via
`npm run wasm:fetch` (writes to `public/wasm/`). `diffutils.wasm` is built
from source via `npm run wasm:build-utils`. `findutils.wasm` is deferred —
no WASI-compatible upstream version exists yet (see script comments).
Do not commit binary `.wasm` files; they are gitignored.

**Note:** `coreutils.wasm` is bundled but inert from the LLM's perspective until
subprocess support lands (Phase 3 follow-up). WASI WASM modules cannot spawn other
WASM modules without a host-side shim; until that shim exists wash can only run its
own builtins. See `docs/superpowers/plans/2026-05-17-pidroid-phases-overview.md`
for the full Phase 3 known limitations.

## Pinned bundle (current)

| File | Pin | Size | Source |
|---|---|---|---|
| `wash.wasm` | `v0.1.3` (sha256 `ac94d3cf2fa9d6…`) | 2.3 MB | https://github.com/antmicro/wash/releases/tag/v0.1.3 |
| `coreutils.wasm` | `0.8.0` (sha256 `49a6306ed548cc…`) | 9.1 MB | https://github.com/uutils/coreutils/releases/tag/0.8.0 |

The exact URLs and hashes are in `bundle.lock.json`. The fetch script
verifies SHA256 on every download and refuses to write mismatched bytes.

`coreutils.wasm` is extracted from the upstream release tarball
(`coreutils-0.8.0-wasm32-wasip1.tar.gz`). The lockfile records both the
archive hash (`sha256_archive`) and the extracted-file hash (`sha256`);
the fetch script verifies both.

## How to populate the bundle

### Fetched binaries (wash, coreutils)

Any of the npm scripts below run `wasm:fetch` automatically as a `pre*` hook:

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

### Built-from-source binaries (diffutils only)

The Android scripts above (`android:dev`, `android:build`,
`test:android:build`) also run `wasm:build-utils` automatically via the
`wasm:prepare` pre-hook. Build results are cached in
`~/.cache/pidroid-wasm-build/` and re-used on subsequent runs via stamp
files (a `.stamp` sidecar records the commit hash; if it matches, the
build is skipped). The desktop `npm run build` does **not** run
`wasm:build-utils` — diffutils is not needed there.

`findutils.wasm` is **not** produced by this script — uutils/findutils has
deep Unix syscall dependencies with no WASI equivalents; it is deferred
until upstream adds WASI support.

To populate manually:

```
npm run wasm:build-utils
```

This step requires `rustup target add wasm32-wasip1` (see prerequisites below).

## Updating the pin

1. Edit `bundle.lock.json` — update `url`, `sha256`, `size`, and `tag`.
2. Run `npm run wasm:fetch`. The script will re-download and write the new bytes.
3. Commit `bundle.lock.json`.

To find a new hash without copying bytes by hand: download the artifact
manually, run `sha256sum <file>`, paste into the lockfile.

## Files built from source

`diffutils.wasm` has no upstream WASI release artifact, so it must be
built locally. `findutils.wasm` is deferred — no WASI-compatible upstream
version is available yet.

### Prerequisites

```sh
# Install the wasm32-wasip1 target if not already present
rustup target add wasm32-wasip1

# Optional — enables wasm-opt -Oz post-build optimisation
# Install binaryen from your package manager or https://github.com/WebAssembly/binaryen
```

### Build

```sh
npm run wasm:build-utils
```

This clones (or updates) the uutils forks into
`~/.cache/pidroid-wasm-build/`, builds them, and copies the `.wasm`
outputs to `public/wasm/`:

| File | Source pin | Build cache |
|---|---|---|
| `diffutils.wasm` | `uutils/diffutils@250f935 (post-v0.5.0)` | `~/.cache/pidroid-wasm-build/diffutils/` |
| `findutils.wasm` | deferred — no WASI-compatible upstream yet | — |

Note: Rust builds are not byte-reproducible by default. The tag and Rust
toolchain version are pinned in `scripts/build-wasm-utils.sh`; that is
the best we can do without a hermetic build environment.

This step runs automatically for any `android:*` or `test:android*` script
via the `wasm:prepare` pre-hook. It is NOT part of `npm run build` (desktop)
because findutils and diffutils are not needed there. Stamp files ensure the
build is skipped when the pinned version is already present locally.

## Static asset serving (no Rust embedding)

The WASM binaries are plain static files — there is no Rust `include_bytes!`,
no `build.rs` codegen, and no IPC command involved. Vite serves `public/wasm/`
at `/wasm/<name>` (dev) and copies it verbatim into `dist/wasm/` (build).
The service WebView on Android receives the files via the
`copyAgentOnlyToAndroidAssets` Vite plugin, which copies `dist/wasm/` →
`src-tauri/gen/android/app/src/main/assets/wasm/`.

`WebAssembly.compileStreaming` fetches them from the same origin as the app,
allowing V8's persistent code cache to accelerate warm boots.

## Files not yet pinned

| File | Status |
|---|---|
| `ripgrep.wasm` | mainstream ripgrep has no WASI build; custom build required |

## Test fixture

`tiny-exit.wasm` (96 bytes, committed under `src-tauri/resources/`) is a WASI
module that calls `proc_exit(0)` immediately. Used by `tests/bash-tool-env.test.ts`
and `tests/tool-pool.test.ts` to exercise the JSPI integration end-to-end
without depending on the production binaries.

Source: `tiny-exit.wat` (same dir). Recompile via `wat2wasm` if you edit it.
