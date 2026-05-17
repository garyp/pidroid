# Decision: storage architecture — what goes where

**Status:** Accepted (2026-05-17)
**Related:** `2026-05-17-bash-on-android-via-jspi.md` (the rejection of the OPFS-everywhere bash simplification is recorded here)

## Context

PiDroid is a Tauri 2.x app on Android. Several data classes have different access patterns and durability requirements:

1. **Credentials** (Stronghold vault + salt) — Rust reads them before Tauri builder runs
2. **App settings** — small, infrequent writes, JS-only
3. **Extensions** — code files written by the agent (self-modification cycle), loaded by pi-coding-agent's extension loader
4. **Extension approvals ledger** (`.approvals.json`) — JS-managed metadata
5. **Agent project files** — what the LLM Read/Write/Edit/Grep/Find/Ls tools touch; bash's filesystem
6. **Sessions** — JSONL append-only conversation history, frequent sync writes from pi-coding-agent's `SessionManager`

We have two distinct storage backends available:

- **Tauri `app_data_dir`** (`/data/data/app.pidroid/files/` on Android) — real OS filesystem, accessible from Rust, supports symlinks/mtime/permissions, externally visible via adb pull, gated by our `fs_bridge` + `approval_policy` infrastructure from Phase 3a
- **OPFS** (Origin Private File System) — browser-managed origin storage, JS-only, supports synchronous file access via `FileSystemSyncAccessHandle` in dedicated Workers, no symlinks, no mtime/permissions, invisible to anything outside the WebView

A spike on 2026-05-17 empirically confirmed (on Android WebView 148):
- OPFS sync handles work in dedicated Workers (definitive round-trip success)
- `SharedArrayBuffer` is permanently absent from Android WebView (independent of headers/version)
- JSPI v3 (`WebAssembly.promising`) is present in WebView 137+

The sync-write durability question for sessions originally motivated this decision. Once OPFS sync handles were confirmed available, we considered three architectures (see "Alternatives considered" below).

## Decision

**Architecture B: OPFS for sessions only; everything else stays in Tauri `app_data_dir`.**

| Data class | Storage | Access pattern |
|---|---|---|
| `.vault-salt` | **Tauri app_data_dir** (`/data/data/app.pidroid/files/.vault-salt`) | Read by Rust before Tauri builder; required path |
| `.stronghold/vault.hold` | **Tauri app_data_dir** | Rust-managed by Stronghold plugin |
| Settings | **Tauri app_data_dir** (`settings.json` when we add it) | JS via `fs_bridge` IPC; small async writes are fine |
| Extensions code | **Tauri app_data_dir** (`extensions/*.ts`) | Written by agent's Write tool through `fs_bridge` with `approval_policy` gating; loaded by pi-coding-agent's extension loader (which uses `node:fs` → our Vite stubs → `fs_bridge` invokes) |
| Extension approvals ledger | **Tauri app_data_dir** (`extensions/.approvals.json`) | Co-located with extensions; gated by `fs_bridge` |
| Agent project files | **Tauri app_data_dir** (under a project subdirectory) | Read/Write/Edit/Grep/Find/Ls tools route through Operations adapter → `fs_bridge` IPC |
| **Sessions** | **OPFS** (in the agent worker; sync access handles) | Pi-coding-agent's `SessionManager` calls `node:fs.writeFileSync()` etc. synchronously; our `node:fs` Vite stub redirects to OPFS sync handles |
| Bash WASI filesystem | **Tauri app_data_dir** (same as agent project files) | WASI imports wrapped via JSPI `Suspending` → async `fs_bridge` invoke; bash and agent tools see the same project files naturally |

## Rationale

### Why sessions go to OPFS
Pi-coding-agent's `SessionManager` is a JavaScript class that calls `fs.writeFileSync()` synchronously from a synchronous call stack. Sync calls from JS into Rust are impossible (Tauri's `invoke` is async-only). The alternatives are:

- Async write queue (fire-and-forget, sub-second data loss window) — works but not durable
- SharedArrayBuffer + `Atomics.wait` to block on async fs — dead on Android WebView
- **OPFS sync handles in the agent worker** — actually sync, actually durable, available on Android WebView 137+

OPFS gives sessions true sync durability with no SharedArrayBuffer dependency. The other downsides of OPFS (no symlinks, no external access) don't apply to sessions — they're internal JSONL nobody reads externally.

### Why everything else stays in Tauri app_data_dir
Even though OPFS would also work for agent project files, extensions, and bash's filesystem, the cost is real:

- **Symlinks.** OPFS doesn't support them. Real-world git repos use them (pnpm-style stores, monorepo cross-refs, doc cross-references). For a coding assistant, breaking on common git patterns is a bad UX.
- **External file access.** OPFS files are invisible to `adb pull`, file managers, and sidecar tools. Users who want "just give me my project files" have to go through a dedicated export feature. Phone-first users mostly don't care; users with more involved workflows do.
- **`fs_bridge` enforcement preservation.** Phase 3a's Rust-side dangerous-path gates (`extensions/`, `settings.json`, Stronghold) fire on `fs_bridge` writes. Keeping extensions and settings in `app_data_dir` keeps that defense-in-depth intact. Moving them to OPFS would mean enforcement happens only at the JS layer.
- **fs metadata.** OPFS doesn't expose mtime, ctime, or permissions. Some agent workflows or tool integrations expect these.

The savings from putting more data in OPFS (mainly: eliminating JSPI-Suspending wrappers for bash WASI fs syscalls) are real but bounded. The bash implementation has substantial complexity regardless (JSPI for non-fs sync→async needs, WASM bundle sourcing, WASI shim integration, ToolPool, abort, resource limits). Saving ~20 fs syscall wrappers is meaningful but not architecture-changing.

### Why not split per-user-intent (Architecture C)
A hybrid where `/work` is in app_data_dir (symlinks, external access) and `/tmp` is in OPFS (ephemeral) is technically possible but adds complexity to bash's WASI fs (dual-mode backend) without commensurate gains. We can revisit if real workflows demand it.

## Consequences

### What carries forward unchanged
- **Phase 3a's full security infrastructure stays as-is.** `approval_policy` Rust module, `fs_bridge` dangerous-path enforcement, extension approval flow, `permission-gate` extension, Stronghold credentials — all of it is consistent with Architecture B with no changes needed.
- **Phase 2.5's Operations adapters keep using `fs_bridge` IPC** for the agent project files. No rewrite to OPFS-backed Operations.
- **Bash WASI fs imports use JSPI `Suspending` wrappers** against async `fs_bridge` invokes (as originally planned in the pre-OPFS bash decision doc). ~20 syscall wrappers, but they're focused work — see the bash decision doc for scope.

### What changes for Phase 4a (Sessions)
- Update `src/stubs/node-fs.ts` to back the methods `SessionManager` actually calls (`readFileSync`, `writeFileSync`, `appendFileSync`, `existsSync`, `mkdirSync`, `unlinkSync`) with OPFS sync handles via `FileSystemSyncAccessHandle`
- Pi-coding-agent's `SessionManager` works unmodified — same JSONL format, same tree logic, same compaction — but durably persisted via OPFS in the agent worker
- Add `navigator.storage.persist()` at agent worker startup to request the browser not evict OPFS storage under pressure
- No migration required (no production users)
- Add "Export session to .jsonl" feature in Settings (reads OPFS, writes to Tauri app_data_dir or shares via Android intent) so users can extract sessions if needed

### What's new infrastructure
- OPFS-backed fs implementations in `src/stubs/node-fs.ts` — a finite set of methods, all sync (the easy ones to back via sync handles)
- Worker-only constraint: SessionManager and any code it transitively calls into fs must run in the agent worker (which it does)
- Cleanup of stale OPFS files: we should periodically prune session files that are no longer referenced. Not urgent for v1.

### What we're explicitly giving up (for sessions)
- Inspecting session JSONL files externally (no `adb pull`). The export feature replaces this.
- File-level backup via OS-level Android backup (OPFS may or may not be included depending on WebView config). We should test and document.
- mtime/ctime on session files — irrelevant; sessions are self-describing via JSONL entries.

### What we're explicitly KEEPING (vs the rejected OPFS-everywhere)
- Symlink support for agent project files (real fs in app_data_dir)
- `adb pull`-ability of agent project files
- Full `fs_bridge` enforcement for extensions/settings writes
- mtime/ctime/permissions on project files

## Alternatives considered

### Architecture A — OPFS for everything agent-touched

All agent-touched data in OPFS: sessions, project files, extensions, bash's filesystem. Tauri `app_data_dir` reduced to just `.vault-salt` and `.stronghold/vault.hold`.

**Pros:**
- Simplest bash architecture: WASI shim uses OPFS sync handles directly, no JSPI for fs at all
- Unified storage model: "PiDroid Tauri = identity; OPFS = working environment"
- Extension self-modification cycle simple: agent writes to OPFS, loader reads from OPFS
- `fs_bridge` collapses to almost nothing

**Cons:**
- No symlinks (breaks git workflows with symlinks)
- No external file visibility (need export feature)
- Loses `fs_bridge` Rust enforcement entirely
- No mtime/ctime/permissions for any agent-touched file

**Why rejected:** The symlink limitation alone is a significant UX cut for any "real" dev workflow. Combined with the loss of defense-in-depth from `fs_bridge` enforcement, the bash simplification doesn't justify the trade.

### Architecture C — Split based on user intent

Sessions in OPFS. Project files (`/work`) in Tauri app_data_dir (symlinks + external access). Ephemeral `/tmp` for bash in OPFS (sync handles). Extensions in app_data_dir. Bash WASI fs uses dual-mode backend: OPFS sync for `/tmp`, JSPI for `/work`.

**Pros:**
- Best of both worlds for different workflows
- Most flexible

**Cons:**
- Highest implementation complexity
- Two fs backends to maintain
- Dual-mode bash WASI fs adds branching everywhere

**Why rejected:** Not justified by current needs. Can revisit if a real workflow demands it.

## OPFS downsides and risks (full catalog)

Recording these here so the tradeoff is fully visible — both for the sessions usage we adopt, and for any future feature that's tempted to reach for OPFS.

### Storage quotas
- Browsers manage origin storage; OPFS counts against the origin's quota
- On Chromium-based browsers (including Android System WebView), the default quota is typically the **larger of 60% of available device storage OR 1 GiB**
- For a phone with 64 GB free, that's ~38 GB quota — generous
- For a phone with 1 GB free, you get 1 GB — small but workable for session data
- We can monitor with `navigator.storage.estimate()` if needed

### Eviction risk
- By default, OPFS is "best effort" storage — can be evicted under storage pressure
- `navigator.storage.persist()` requests "persistent" storage that shouldn't be evicted under normal pressure
- **We will call `persist()` at agent worker startup** (handle the rare false return with a log warning and continue)
- Even persistent storage is cleared by user "clear app data" — that's expected and aligned with user intent
- Android WebView occasionally has bugs where persistent storage gets cleared under aggressive memory/storage pressure — rare but documented; we accept it

### I/O performance
- Sync handles in workers are **fast** — essentially native fs speed, no serialization
- **Faster than Tauri IPC** (which has JS↔Rust serialization overhead per call)
- Async OPFS API (main thread) has more overhead but still competitive
- Net: this is a perf win for sessions, not a loss

### Exclusive write lock
- Only one writable `FileSystemSyncAccessHandle` per file at a time
- For typical session use this is fine (short-lived handles, single writer = the agent worker's SessionManager)
- Could theoretically conflict if multiple workers tried to write the same session file simultaneously, but our architecture has one agent worker per session

### No external access
- Can't `adb pull` files in any usable way (OPFS uses opaque internal naming under `/data/data/<pkg>/app_webview/...`)
- Can't view in file managers, Termux, or any non-WebView Android process
- DevTools (`chrome://inspect` from a connected desktop Chrome) CAN browse OPFS contents — useful for debugging
- For sessions specifically: we add an "Export session to .jsonl" feature so users can extract conversation history when they want it

### No file metadata
- OPFS files don't expose mtime, ctime, or POSIX permissions
- For sessions this is irrelevant (the JSONL entries are self-describing)
- For any future feature that needs metadata, we'd track it in sidecar entries

### No file watching
- Can't be notified of OPFS file changes from outside the WebView
- Internal changes within the same origin are immediate (read-after-write is consistent)
- "Watch a file for external changes" doesn't make sense in a sandboxed OPFS anyway

### No symlinks
- OPFS doesn't support symlinks at all
- Irrelevant for sessions (JSONL files don't symlink)
- Was the deciding factor against putting agent project files in OPFS (see "Alternatives considered" above)

### WebView version dependency
- Need Chromium 137+ for the JSPI work in bash; OPFS sync handles shipped much earlier (Chromium 102, ~March 2022)
- So 137+ is conservatively safe for OPFS; sessions work on any WebView from the last ~4 years
- Old buggy WebView versions exist in the wild; the spike on WebView 148 confirmed our happy path

### API maturity
- OPFS is W3C-standardized and stable in modern browsers (Chrome/Edge 102+, Firefox 111+, Safari 16.4+)
- Some methods are still evolving (e.g., `move()` not in all browsers yet) — we don't use the unstable parts
- The methods SessionManager needs (`getFileHandle({create:true})`, `createSyncAccessHandle()`, `read`/`write`/`flush`/`close`, `removeEntry`) are all stable

### Debugging
- DevTools' Application tab can browse OPFS contents (desktop Chrome)
- `chrome://inspect` from a connected Chrome desktop can reach Android WebView OPFS
- Worse than `cat` from a terminal but manageable
- Logging fs operations from our `node:fs` stub adds traceability when needed

### Crash/abort behavior
- If a worker crashes with an open sync handle, the handle is supposed to be released by the browser
- Anecdotal reports of "ghost handles" exist in some browser bugs that block subsequent opens
- Mitigation: open with `{ mode: "readwrite-unsafe" }` if available, or fall back to retry with delete-and-recreate on a stuck-handle error
- Probably safe in well-tested browsers but worth a defensive retry in our wrapper

### Quota error surface
- `QuotaExceededError` can be thrown on write if we hit the quota — we need to handle this in our `node:fs` stub and either bubble it up to SessionManager (which will throw) or attempt a session compaction first
- For Phase 4a v1: just bubble the error; the user sees "Session save failed: quota exceeded" and can manually export/clean up

## Open questions for implementation

1. **Persistent storage quota request.** Call `navigator.storage.persist()` at agent worker startup. Need to handle the (rare) case where it returns false — log a warning, continue, sessions are eventually-evictable.
2. **OPFS path layout for sessions.** Pi-coding-agent's `SessionManager` calls `getDefaultSessionDir(cwd)` to compute the session directory from the project cwd. Decide whether our `node:fs` stub flattens or preserves the directory hierarchy in OPFS. Pi-coding-agent's tree behavior depends on directory layout, so we likely preserve it.
3. **Export-to-JSONL feature.** Phase 4a (when we plan sessions) needs to include this. UI: Settings → Sessions → "Export current session." Reads from OPFS, writes to a sharable location via Tauri's Share intent or just app_data_dir + a one-shot copy.
4. **OPFS quota monitoring.** Should the app show a warning when OPFS usage approaches the quota? Probably not for v1 — Android will surface storage pressure to the user at the OS level.

## References

- Spike commits: `83b1adc`, `b0b33be` (OPFS probes), `69230a0` (Android salt-path fix), `442bce8`/`fcea1ca` (COOP/COEP add/revert)
- Related decisions: `2026-05-17-bash-on-android-via-jspi.md` (covers the rejected OPFS-everywhere amendment from bash's perspective)
- Phase 3a security plan: `docs/superpowers/plans/2026-05-17-pidroid-phase-3a-security.md` (its assumptions about storage locations remain valid under Architecture B)
- Pi-coding-agent SessionManager source: `node_modules/@earendil-works/pi-coding-agent/dist/core/session-manager.js` (uses sync `node:fs` calls — our OPFS stub satisfies them in the worker)
