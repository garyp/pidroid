# Decision: bash on Android via JSPI (not SharedArrayBuffer)

**Status:** Accepted (2026-05-17)
**Supersedes:** `docs/superpowers/plans/2026-05-17-pidroid-phase-3b-bash-and-wasm.md` (the SAB-based design)
**Amended:** 2026-05-17 with the OPFS-for-all-agent-files refinement (see "Amendment" section below) — JSPI for filesystem is no longer needed; the WASI shim is backed directly by OPFS sync handles.

## Context

When PiDroid eventually adds a working `bash` tool (Phase 3b or wherever it lands), the agent worker needs to run WASI shell utilities (`wash`, `coreutils`, `findutils`, `diffutils`, `ripgrep`) in a Web Worker and bridge their synchronous WASI filesystem calls to async Tauri `fs_bridge` IPC. The original Phase 3b plan assumed `SharedArrayBuffer` + `Atomics.wait` as the sync-to-async bridge. An empirical spike on 2026-05-17 disproved that assumption for Android.

## Empirical findings (spike, 2026-05-17)

Tested on an Android emulator (Pixel 8, Android 16 / API 36) with two WebView versions: the stock Chromium 134 that shipped with the system image, and the latest stable Android System WebView 148.0.7778.120 installed via APKMirror.

| Probe | Chromium 134 | Chromium 148 |
|---|---|---|
| `crossOriginIsolated` | `false` | `false` |
| `typeof SharedArrayBuffer` | `undefined` | `undefined` |
| `new SharedArrayBuffer(8)` | `ReferenceError` | `ReferenceError` |
| `typeof Atomics` | `"object"` | `"object"` |
| `Atomics.wait(...)` | throws (no SAB) | throws (no SAB) |
| `typeof WebAssembly.promising` (JSPI v3) | `undefined` | **`"function"`** |
| `typeof WebAssembly.Suspender` (older JSPI) | `undefined` | `undefined` |
| `WebAssembly.compile` (basic WASM) | works | works |

**Key conclusions:**

1. **`SharedArrayBuffer` is permanently dead on Android System WebView.** Even in the current stable WebView (Chromium 148, May 2026), the constructor is not exposed at all. This is a deliberate platform decision by Google, not a version lag — it's been the consistent answer across multiple Chromium versions and is tracked in [Chromium issue 41436617](https://issues.chromium.org/issues/41436617). Plan around it never coming back.

2. **JSPI v3 (`WebAssembly.promising`) IS available** in Android System WebView 148 (and per Chrome release notes, starting from Chromium 137 in mid-2025). It works **without** COOP/COEP headers, **without** SharedArrayBuffer, **without** any cross-origin isolation. It's the canonical Chromium answer for sync-WASM-on-async-host.

3. **Tauri 2's `app.security.headers` config crashes the Tauri Android app on startup.** The schema accepts the field but the Android runtime aborts (Rust panic during `_start_app`). Empirically reproduced and reverted (commit `fcea1ca`). Doesn't matter for the JSPI path (no headers needed) but is a Tauri-Android gap worth filing upstream when we have time.

4. **Phase 3a's Stronghold salt-path code panicked on Android** because the `directories` crate returns `None` on Android. Fixed in commit `69230a0` by hardcoding `/data/data/<pkg>/files` on Android.

## Decision

When PiDroid implements bash:

### Use JSPI as the sync-WASI-on-async-host bridge

The agent worker compiles each WASI binary (`wash.wasm`, `coreutils.wasm`, etc.) into a `WebAssembly.Module`. For each tool invocation, the Tool Worker instantiates the module with import-table entries wrapped via `new WebAssembly.Suspending(asyncFn)` for each WASI fs syscall the binary uses. The Tool Worker's main entry (e.g., the WASI `_start` export) is wrapped via `WebAssembly.promising(_start)` so it can be `await`-ed from JS. The Suspending-wrapped imports call our async Tauri `fs_bridge` invokes; JSPI handles WASM suspension/resumption transparently.

- No `SharedArrayBuffer`, no `Atomics.wait`, no shared memory protocols, no COOP/COEP headers
- No need to recompile upstream WASI binaries — they were compiled assuming sync imports, and `Suspending` wrappers make our async backends appear sync to the WASM
- Works on desktop Chromium 137+, Firefox 139+, Safari Tech Preview 238+, and Android System WebView 137+

### Platform support floor

WebView Chromium 137+ on Android, ~July 2025 release. Users with older Android System WebView (pre-137) get a clear error from the bash tool ("bash unavailable: WebView version too old, please update Android System WebView via Play Store"). Most active Android users will have 137+ via Play Store auto-updates by the time we ship.

### Detection + fallback

`BashToolEnv.initialize()` at agent-worker startup:
1. Check `typeof (WebAssembly as any).promising === "function"`
2. If yes: load WASI binaries via `asset_serving`, compile to `WebAssembly.Module`, register
3. If no: set `degraded = true`. `BashOperations.exec` throws an actionable error referencing this decision doc.

### Pieces of the old Phase 3b plan that DO carry forward

The old plan's architecture had some pieces that are agnostic of the sync-bridge mechanism. Reuse:

- `ToolPool` — pool of N=4 reusable Web Workers, `run(toolName, args, env, stdin, cwd) → Promise<{stdout, stderr, exitCode}>`, `abort(runId)` cancels via `worker.terminate()` + replace
- `BashToolEnv` — compiles + caches `WebAssembly.Module` instances at startup
- `asset_serving` Rust command — serves bundled `.wasm` from `src-tauri/resources/wasm/` with name allowlist
- WASM bundle (external; gitignored): `wash.wasm`, `coreutils.wasm`, `findutils.wasm`, `diffutils.wasm`, `ripgrep.wasm`
- Resource limits: 256MB heap cap via `WebAssembly.Memory({ maximum: 4096 })`, 5-min timeout via `setTimeout` + `worker.terminate()`
- Pi RPC additions: `bash`, `abort_bash`, `get_commands`
- `permission-gate` extension: extend `GATED_TOOLS` to include `bash`

### Pieces of the old Phase 3b plan that are DROPPED

- The `Atomics.wait` + `SharedArrayBuffer` + `FsRequest` protocol between Tool Worker and Agent Worker (replaced by JSPI-Suspending-wrapped imports)
- `crossOriginIsolated` detection and the COOP/COEP headers requirement
- The `degraded` fallback for COOP/COEP missing (replaced by `degraded` for JSPI missing)
- The MemFS-only fallback path (kept as-is, but the trigger condition changes from "no SAB" to "no JSPI")
- The Tauri `app.security.headers` config edits (and the deferred-to-runtime fallbacks the old plan listed)

## Open questions for when we get to bash

1. **JSPI library support:** does `@bjorn3/browser_wasi_shim` (or an alternative WASI host library) support JSPI-based imports, or do we need to write a thin wrapper ourselves? Quick spike when starting Phase 3b: instantiate a tiny test WASM with one Suspending-wrapped import; if browser_wasi_shim's import-object generator passes our wrappers through unchanged, we're set.

2. **iOS Safari status:** Safari Tech Preview 238 has JSPI per WebKit notes, but Safari stable hasn't shipped it as of May 2026. iOS users may fall through to the "degraded" path until Safari stable picks it up. Re-test before/after we add iOS support.

3. **WASM bundle sourcing:** the five WASI binaries aren't in the repo. Document where to get them (uutils-rs WASI release, jswasi/wash release, ripgrep WASI build) in a `src-tauri/resources/wasm/README.md` when we land the bundle.

4. **Per-tool vs single-binary:** uutils ships a single `coreutils.wasm` multicall binary (`coreutils ls`, `coreutils cat`, etc.). Decide whether `wash` invokes the multicall directly or whether we extract individual `.wasm` binaries per util. Multicall is simpler.

## What this does NOT change

**Sessions remain on the async-write-queue path** (see the Phase 4a session discussion). JSPI is a WASM-to-async-JS bridge; it doesn't help JS-to-async-JS sync conversion. `SessionManager` is pure JavaScript calling `fs.writeFileSync()` from a sync call stack — there's no WASM boundary for JSPI to bridge. Sessions get small writes that are fine batched-and-async. JSPI is bash-shaped, not session-shaped.

## References

- Spike commits: `83b1adc` (diagnostics view), `69230a0` (Android salt-path fix), `fcea1ca` (COOP/COEP revert)
- Spike artifacts: `src/ui/DiagnosticsView.tsx` (probe set is reusable for future WebView spelunking)
- Research synthesis (2026-05-17): documents JSPI v3 shipping in Chromium 137 (V8 blog), Safari TP 238, Firefox 139; APKMirror provided the WebView 148 APK for the empirical test
- Old plan (SAB-based, superseded): `docs/superpowers/plans/2026-05-17-pidroid-phase-3b-bash-and-wasm.md` — read for context on the non-bridge architecture pieces (ToolPool, asset_serving, etc.) which mostly carry forward

---

## Amendment (2026-05-17): OPFS for all agent-touched files

After this decision landed, a followup probe confirmed `FileSystemSyncAccessHandle` works in a dedicated Web Worker on Android System WebView 148 (`createSyncAccessHandle` round-trip: "wrote+read 10 bytes via sync handle"). This significantly simplifies the bash architecture and unifies it with the agent's other tools.

**Updated architecture:**

- **All agent-touched files live in OPFS** (the agent's working directory, sessions, anything the LLM Read/Write/Edit/Grep/Find/Ls tools touch, bash's view of the filesystem).
- **System data stays in Tauri `app_data_dir`** (`.vault-salt`, Stronghold vault, settings.json, `extensions/`, `.approvals.json`).
- **Bash tool worker uses OPFS sync handles directly** for its WASI filesystem. The WASI shim's built-in synchronous file types (`OpenFile`, `Directory`) are backed by `FileSystemSyncAccessHandle` instances, not by SAB-bridged Tauri invokes.
- **JSPI is NO LONGER NEEDED for filesystem** — the entire ~20-syscall Suspending-wrapped import table for fs operations disappears.
- JSPI may still be useful for sync→async needs that aren't filesystem (network egress from bash, sub-binary spawn, etc.), but those are rare or non-existent in the wash + coreutils + ripgrep tool set we're starting with. Bash launches at agent-worker startup will likely not need JSPI at all in v1.

**What this changes vs the main decision body above:**

The original decision still stands on the SAB-vs-JSPI question — SAB is dead, JSPI is the right answer for sync-WASM-on-async-host *when async-host is needed*. The OPFS amendment says: for filesystem, the host doesn't need to be async because OPFS sync handles ARE sync. The JSPI bridge collapses to "not needed for the common case."

**What stays the same:**
- `ToolPool` of 4 reusable Web Workers, abort, resource limits, Pi RPC additions (`bash`, `abort_bash`, `get_commands`), `permission-gate` for bash — all unchanged.
- WebView Chromium 137+ floor — still applies for OPFS sync handles too (FileSystemSyncAccessHandle shipped in Chromium 102, so 137+ is conservatively safe).
- `BashToolEnv` still compiles + caches `WebAssembly.Module` instances.
- `asset_serving` Rust command for the WASM bundle still applies.

**What's dropped vs the JSPI-only design above:**
- The JSPI Suspending wrappers for WASI fs imports (collapse to "use WASI shim's default OPFS-backed types")
- The shared-mutable-state question between the bash worker and the agent worker for fs (OPFS is shared per-origin; both workers see the same files via different access modes)
- Most of the "JSPI for everything" complexity — bash's WASM modules just instantiate against an OPFS-backed WASI host

**Consistency model:**
- Agent main/agent thread: async OPFS API (`getDirectoryHandle`, `getFileHandle`, etc.)
- Bash tool worker: sync OPFS handles (`createSyncAccessHandle`)
- Same OPFS root for both — files written by one are immediately visible to the other
- Exclusive-write-handle constraint: only one writable sync handle per file at a time. Operations are short-lived; coordination is implicit through OPFS's locking semantics.

**Tradeoffs to acknowledge:**
- Agent project files are NOT visible to adb pull or external file managers. Need an "Export project to zip" feature for sharing/backup.
- No mtime/ctime/permissions in OPFS — most agent tools don't need them; future features that do can track in sidecar metadata.
- No symlinks in OPFS — fine for a phone editor; would matter for some advanced bash use cases.
- `fs_bridge`'s dangerous-path enforcement no longer applies to agent project writes (those go to OPFS, not Tauri sandbox). But the enforcement still applies to writes to `extensions/`, `settings.json`, Stronghold — all of which stay in Tauri app_data_dir. The agent's project sandbox IS OPFS, which is itself a tighter sandbox than Tauri fs.

**Spike commits supporting this amendment:**
- `b0b33be` (OPFS Worker probe fix + Worker guard) — followup to `83b1adc`
- OPFS probes confirm: `navigator.storage.getDirectory` works, root accessible, sync handles work in Worker round-trip on Android WebView 148
