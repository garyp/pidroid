# Decision: bash on Android via JSPI (not SharedArrayBuffer)

**Status:** Accepted (2026-05-17)
**Supersedes:** `docs/superpowers/plans/2026-05-17-pidroid-phase-3b-bash-and-wasm.md` (the SAB-based design)
**Amended (later 2026-05-17):** An OPFS-for-all-agent-files refinement was considered (would have eliminated JSPI for filesystem entirely) but **rejected** in favor of Architecture B — see `2026-05-17-storage-architecture.md`. The original JSPI-Suspending-wrapped WASI fs design stands.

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

## Amendment (2026-05-17): considered and rejected — "OPFS for all agent-touched files"

After this decision landed, a followup probe confirmed `FileSystemSyncAccessHandle` works in a dedicated Web Worker on Android System WebView 148 (`createSyncAccessHandle` round-trip: "wrote+read 10 bytes via sync handle"). That opened the possibility of putting ALL agent-touched files in OPFS — sessions, project files, extensions, bash's filesystem — which would eliminate the ~20-syscall JSPI-Suspending-wrapped WASI fs import table for bash. Bash's WASI shim would just use OPFS sync handles directly; no JSPI needed for filesystem at all.

**This refinement was considered and rejected.** The rejection rationale and the storage architecture we adopted instead are recorded in `docs/superpowers/decisions/2026-05-17-storage-architecture.md`. Headline reasons:

- **Symlinks.** OPFS has no symlink support. Git repos with symlinks (cross-workspace references, pnpm-style stores, common monorepo patterns) would break — `git clone` would either fail to check out symlinks or fall back to text-file representations that break downstream tools.
- **External access.** OPFS files are invisible to `adb pull`, file managers, and any external tool. The "give me my project as files" workflow requires a separate export feature.
- **`fs_bridge` enforcement preservation.** Phase 3a's Rust-side dangerous-path enforcement (extensions dir, settings, Stronghold) only fires on `fs_bridge` writes. OPFS writes bypass it. Even though OPFS is its own sandbox, losing the explicit Rust gate is a real defense-in-depth regression.

The savings from eliminating ~20 JSPI-Suspending fs syscall wrappers were judged not worth the dev-experience regression (symlinks) and the loss of defense-in-depth (`fs_bridge` enforcement).

**Architecture B (adopted) keeps the original bash design from the main decision body above:**
- Agent project files in Tauri `app_data_dir`
- Bash WASI fs imports wrapped via JSPI `Suspending` — async Tauri `invoke` under the hood
- Symlinks, mtime, external access, `fs_bridge` gates all preserved
- OPFS is used ONLY for sessions (sync-write durability) via Vite stub redirect of `node:fs`

**Spike artifacts that remain valuable regardless of which storage architecture is chosen:**
- `b0b33be` (OPFS Worker probe fix + Worker guard) — followup to `83b1adc`
- OPFS probes confirm: `navigator.storage.getDirectory` works, root accessible, sync handles work in Worker round-trip on Android WebView 148 — the capability is there if we ever want to reach for it for a new use case
