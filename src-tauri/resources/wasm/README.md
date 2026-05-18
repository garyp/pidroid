# Phase 3b WASM bundle

This directory holds the WASI-compiled shell utilities the `bash` tool
uses at runtime. The five production binaries are sourced externally
(10-15 MB total, binary, gitignored). Only the tiny test fixture
(`tiny-exit.wasm`, ~100 bytes) is checked in.

## Required files (sourced externally)

| File | Purpose | Source |
|---|---|---|
| `wash.wasm` | POSIX-ish shell that drives `coreutils`/etc. | https://github.com/jswasi/wash/releases |
| `coreutils.wasm` | `ls`, `cat`, `cp`, `mv`, `rm`, ... (multicall) | https://github.com/uutils/coreutils/releases (WASI build) |
| `findutils.wasm` | `find`, `xargs`, `locate` (multicall) | https://github.com/uutils/findutils releases |
| `diffutils.wasm` | `diff`, `cmp`, `sdiff` (multicall) | https://github.com/uutils/diffutils releases |
| `ripgrep.wasm` | `rg` for fast grep | https://github.com/BurntSushi/ripgrep — WASI build (custom; see issue tracker) |

Drop them into this directory. They're automatically bundled into the
APK/desktop binary via `src-tauri/tauri.conf.json`'s `bundle.resources`.

## Test fixture

`tiny-exit.wasm` (committed) is a 50-byte WASI module that calls
`proc_exit(0)` immediately. Used by `tests/bash-tool-env.test.ts` and
`tests/tool-pool.test.ts` to exercise the JSPI integration end-to-end
without depending on the production binaries.

Source: `tiny-exit.wat` (same dir). Recompile via `wat2wasm`.
