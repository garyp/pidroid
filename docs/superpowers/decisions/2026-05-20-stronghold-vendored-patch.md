# Decision: Vendor-patch tauri-plugin-stronghold for async-safe ops + debug work-factor

**Status:** Accepted (2026-05-20)
**Commit:** `4cba478`
**Related:** `src-tauri/vendor/tauri-plugin-stronghold/`, `src-tauri/Cargo.toml` (`[patch.crates-io]`)

## Context

PiDroid's OAuth flow writes credentials via the Tauri `set_credential` command (backed by `tauri-plugin-stronghold`) from two concurrent callers: the main thread (UI `setCredential` after OAuth callback) and the agent worker (via `pi-rpc-server.ts` credential helpers). The two callers reach the same Tokio thread pool simultaneously.

`tauri-plugin-stronghold` (released versions ≤ 2.x at the time) uses blocking `std::sync::Mutex` and `std::sync::RwLock` inside `async` Tokio handler functions. In a Tokio multi-threaded runtime, calling `.lock()` on a blocking mutex inside an async task starves the thread pool: the task holds a thread while waiting, preventing other tasks (including the one that would release the lock) from running. With two concurrent callers, both tasks block waiting for each other — a deadlock.

Separately, the default Argon2 work factor for Stronghold's snapshot encryption is `N = 2^19 = 524,288` iterations, which takes ~30 seconds on an Android emulator. This made every OAuth test wait 30+ seconds on the first `save()` call, consistently exceeding test timeouts.

## Alternatives considered

### Refactor PiDroid to avoid concurrent Stronghold saves

Serialize all credential writes through a single actor (e.g., queue all writes through the agent worker, removing direct main-thread Stronghold access). This was the approach of the temporary workaround (routing credential writes through Pi RPC's `test_set_credential` command), but it required adding test-only Pi RPC commands (protocol pollution) and special-casing credential writes in `App.tsx`. It treated the symptom rather than the root cause. It also adds latency to every credential write — all main-thread writes detour through the worker's message queue.

### Pin to an older Stronghold version without the deadlock

The deadlock exists because of how Tokio is used — not a regression introduced in a specific version. There is no known released version of `tauri-plugin-stronghold` that is free of this issue for concurrent callers.

### File upstream PR, wait for release

Correct long-term action, but unblocks nothing in the current development cycle. The deadlock was actively breaking OAuth Android tests.

## Decision

Vendor the plugin under `src-tauri/vendor/tauri-plugin-stronghold/` with two patches:

1. **Async-safe operations:** Replace `std::sync::Mutex`/`RwLock` with `tokio::sync::Mutex`/`RwLock` (`.await`-able); use `Arc<Stronghold>` so the vault is shared safely across concurrent async tasks. Wrap `save()` in `tokio::task::spawn_blocking` since it performs CPU-intensive Argon2 hashing that should not block the async executor.

2. **Debug work-factor reduction:** In debug builds (when `#[cfg(debug_assertions)]` is true), reduce the Argon2 work factor from `19` (`N = 2^19`, ~30s on emulator) to `1` (`N = 2`, sub-millisecond). This is controlled by a `cfg`-conditional in the vendored code; release builds are unaffected.

The patch is applied via `[patch.crates-io]` in `src-tauri/Cargo.toml`, pointing to the local vendor directory.

## Consequences

**Positive:**
- Concurrent Stronghold saves from main thread and worker no longer deadlock.
- Android OAuth tests complete within their timeouts (first `save()` is <1ms in debug builds).
- Removed all workaround infrastructure: `setCredentialInMemory`/`removeCredentialInMemory` stubs, `test_set_credential`/`test_remove_credential` Pi RPC commands, worker-routing overrides in `App.tsx`.

**Negative:**
- We maintain a fork of `tauri-plugin-stronghold`. Any upstream security patch or feature requires a manual cherry-pick into the vendor copy.
- The vendor directory adds ~several hundred KB to the repo (Rust source only; compiled artifact is not stored).
- The debug work-factor patch is not upstreamable as-is (upstream would need a more principled mechanism for test environments).

## Upstream action

An upstream PR should be filed against `tauri-plugins-workspace` to fix the blocking mutex / async executor issue. Once an upstream release ships the fix, `src-tauri/vendor/tauri-plugin-stronghold/` can be deleted and the `[patch.crates-io]` entry removed from `Cargo.toml`. The debug work-factor reduction may need a separate mechanism (environment variable, Tauri plugin config) if we want to keep that benefit.
