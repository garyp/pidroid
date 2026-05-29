# Phase 3b WASM bundle

This directory holds the WASI-compiled shell utilities the `bash` tool
uses at runtime. The production binaries are pinned in `bundle.lock.json`
and fetched on demand by `scripts/fetch-wasm-bundle.mjs`. The binaries
themselves are gitignored; only the lockfile + `tiny-exit.wasm` are
committed.

## Committed vs fetched files

Only `tiny-exit.wasm` is committed to the repository (it is the test fixture).
All other binaries (`wash.wasm`, `coreutils.wasm`, `findutils.wasm`, `diffutils.wasm`)
are either fetched via `npm run wasm:fetch` or built via `npm run wasm:build-utils`.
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

### Built-from-source binaries (findutils, diffutils)

The Android scripts above (`android:dev`, `android:build`,
`test:android:build`) also run `wasm:build-utils` automatically via the
`wasm:prepare` pre-hook. Build results are cached in
`~/.cache/pidroid-wasm-build/` and re-used on subsequent runs via stamp
files (a `.stamp` sidecar records the version tag; if it matches, the
build is skipped). The desktop `npm run build` does **not** run
`wasm:build-utils` — findutils and diffutils are not needed there.

To populate them manually:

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

`findutils.wasm` and `diffutils.wasm` have no upstream WASI release
artifacts, so they must be built locally.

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
outputs here:

| File | Source tag | Build cache |
|---|---|---|
| `findutils.wasm` | `uutils/findutils@v0.8.0` | `~/.cache/pidroid-wasm-build/findutils/` |
| `diffutils.wasm` | `uutils/diffutils@v0.5.0` | `~/.cache/pidroid-wasm-build/diffutils/` |

Note: Rust builds are not byte-reproducible by default. The tag and Rust
toolchain version are pinned in `scripts/build-wasm-utils.sh`; that is
the best we can do without a hermetic build environment.

This step runs automatically for any `android:*` or `test:android*` script
via the `wasm:prepare` pre-hook. It is NOT part of `npm run build` (desktop)
because findutils and diffutils are not needed there. Stamp files ensure the
build is skipped when the pinned version is already present locally.

## Compile-time gating (build.rs)

`src-tauri/build.rs` generates `wasm_bundles.rs` in Cargo's `OUT_DIR`
at build time. For each optional binary (coreutils, findutils, diffutils):

- If the `.wasm` file is **present**, `build.rs` emits an
  `include_bytes!` that embeds it into the binary.
- If the `.wasm` file is **absent**, the generated function returns
  `None`, and `asset_serving` returns a "not bundled yet" error at
  runtime instead of failing to compile.

`wash.wasm` and `tiny-exit.wasm` are always required; their absence
causes a hard compile error.

## Files not yet pinned

| File | Status |
|---|---|
| `ripgrep.wasm` | mainstream ripgrep has no WASI build; custom build required |

## Test fixture

`tiny-exit.wasm` (96 bytes, committed) is a WASI module that calls
`proc_exit(0)` immediately. Used by `tests/bash-tool-env.test.ts` and
`tests/tool-pool.test.ts` to exercise the JSPI integration end-to-end
without depending on the production binaries.

Source: `tiny-exit.wat` (same dir). Recompile via `wat2wasm` if you
edit it.
