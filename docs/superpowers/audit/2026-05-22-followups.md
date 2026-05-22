# Follow-up Items Index (2026-05-22)

Three items that accumulated during the May 2026 implementation work and have no other home. Each needs to be picked up by a future contributor or agent.

---

## 1. `mobile-defaults` is a stub — upstream API gap

**Status:** Stub in production. Blocked on upstream. Low urgency (no user-visible regression), but the extension silently does nothing.

### Problem

The `mobile-defaults` extension was designed to enable auto-compaction on every session start (per Phase 10's UX plan). The Phase 10 implementer discovered that `ExtensionAPI` — the context object passed to extension factory functions — does **not** expose a method to enable or configure auto-compaction. The equivalent setting, `setAutoCompactionEnabled()`, lives on `AgentSession` directly and is not surfaced through the extension context.

### Current state

`src/extensions-default/mobile-defaults.ts` registers a `session_start` handler that logs a stub message and returns immediately. The auto-compaction logic has never run in production.

```
pi.on("session_start", (_event, _ctx) => {
  // TODO: enable auto-compaction when ExtensionAPI exposes it.
  console.log("[mobile-defaults] session_start (auto-compaction stub — upstream API gap)");
});
```

### What is needed to resolve

**Option A (preferred): upstream change.** File an issue with `@earendil-works/pi-coding-agent` to add a settings-write surface to `ExtensionAPI`. Something like `ctx.setAutoCompaction(true)` or a generic `ctx.configureSession({ autoCompaction: true })`. Once upstream ships it, replace the stub body with the real call and delete the TODO comments.

**Option B: PiDroid-side workaround.** PiDroid's main thread already calls `currentSession.setAutoCompactionEnabled(...)` directly. A PiDroid-owned Pi RPC command (e.g., `configure_session_defaults`) could let the worker request session configuration from the main thread at session-start time. More invasive and creates a PiDroid-specific protocol; not recommended unless upstream movement is unlikely.

### Where the code lives

- `src/extensions-default/mobile-defaults.ts` — the stub itself
- `src/agent/worker.ts` — where `mobileDefaultsFactory` is registered at worker boot
- `src/agent/pi-rpc-server.ts` — where `AgentSession` is constructed; the main-thread call site for `setAutoCompactionEnabled` if Option B is pursued

---

## 2. Android emulator CI — WebView install step is flaky

**Status:** Known flake. No single committed fix. Local `npm run test:android:bash` is reliable; the instability is CI-environment-specific.

### Problem

The "Android (emulator)" GitHub Actions workflow (`android.yml`) fails intermittently at the WebView 148 install step. Different failure modes surface on different retriggers, making it look like each fix solves the problem until a different failure mode appears:

| Failure mode | Root cause | Fix applied |
|---|---|---|
| `INSTALL_FAILED_UPDATE_INCOMPATIBLE` | APK package name check was skipped | Added `pm dump` package-name verify in Step 3 of the emulator script |
| `WebView 133 < 137` | `pm install` reported success but the new WebView didn't activate | Added `cmd webviewupdate set-webview-implementation` + `sleep 2` in Step 6 |
| `bootApp` timeouts (8 of 11 tests) | Session resume bug (unrelated to WebView), now fixed | Fixed in session resume logic |
| `git-lfs` object not found | LFS bandwidth quota or LFS pointer not resolved | Retrigger or replenish LFS quota |

### Suspected root causes

1. **Emulator image version drift.** The `google_apis` API 36 image updates periodically on the CI runner. If the updated image ships a newer Google-signed WebView than the bundled APK (148.0.7778.120), `pm install -r -d` may fail because `-d` (downgrade) is required but the script's failure path doesn't distinguish downgrade failures from other install errors clearly.

2. **git-lfs reliability in CI.** The 143 MB APK is fetched via LFS on every run. LFS throttling or quota exhaustion silently produces a pointer file instead of the binary, which `sha256sum -c` then fails.

3. **WebView activation timing.** `cmd webviewupdate set-webview-implementation` is async; the `sleep 2` may not be sufficient on slower runners. If the old WebView is still active when `dumpsys webviewupdate` runs, the version check fails even though the APK installed correctly.

4. **ABI matching.** The bundled APK is x86_64 only. If `android-emulator-runner` ever picks a different arch (arm64 emulation on GitHub's arm64 runners), the APK will silently fail to install or activate.

### What is needed to resolve

- **Short-term:** add explicit logging around each failure path to make the actual failure mode visible without re-investigating from scratch each time. The install script is at `/tmp/run-android-tests.sh` in `android.yml`; add `adb shell pm dump com.google.android.webview | grep versionName` before and after install.
- **Improve the WebView activation wait:** poll `dumpsys webviewupdate` until the installed version appears (or timeout), rather than a fixed `sleep 2`.
- **Consider bumping the bundled APK:** if the CI image's system WebView has advanced past 148, a newer bundled APK would eliminate the downgrade requirement. Procedure is in `ci/webview/README.md`.
- **LFS fallback detection:** if the SHA-256 check fails because LFS produced a pointer file, emit a clearer error ("LFS object not resolved — check quota") rather than the generic sha256sum mismatch.

### Where the code and history live

- `.github/workflows/android.yml` — the full emulator script (Steps 1–7 + WebView install logic)
- `docs/superpowers/decisions/2026-05-20-bundled-webview-apk.md` — decision record for the git-lfs APK approach (details all alternatives tried before landing here)
- `ci/webview/README.md` — procedure for updating the bundled APK
- `docs/dev/ci-cd.md` §"Android Emulator Suite" — background on why `google_apis`, why `pm install -r`, why no release signing

---

## 3. Photon WASM doesn't load in the worker — image resize falls back to full-res

**Status:** Partial implementation. Images are forwarded to the LLM at full resolution when Photon is unavailable. No user-visible error; the cost is extra LLM token usage for large pasted images.

### Problem

Pi 0.75.4 added `resizeImage` / `formatDimensionNote` exports backed by `@silvia-odwyer/photon-node` (already a transitive dep). PiDroid's image-paste path in `src/agent/pi-rpc-server.ts` calls `resizeImage(img, { maxWidth: 2000, maxHeight: 2000 })` via a dynamic `import("@earendil-works/pi-coding-agent")`. The `loadPhoton()` call inside upstream throws in PiDroid's worker environment because Photon's loader uses `createRequire` from `node:module` to locate the `.wasm` file, and PiDroid's `node-module` stub (`src/stubs/node-module.ts`) throws for any `require()` specifier that isn't `fs`, `fs/promises`, `os`, or `stream`.

The throw is caught: the `try/catch` in `pi-rpc-server.ts:588-602` falls back to forwarding the original bytes unchanged. Image paste works end-to-end, but resizing never happens.

### Observed failure path

```
Worker boot:
  import("@earendil-works/pi-coding-agent")  // OK — module already loaded
  → resizeImage(img, ...)
    → loadPhoton()
      → createRequire(import.meta.url)        // stubbed, returns stubRequire
      → stubRequire("@silvia-odwyer/photon-node")
        → throws: "node:module require(...) is not available"
  → catch: forward rawImages unchanged
```

### Why this matters

Pasted images (especially screenshots) are commonly 5–10 MB. At full resolution they cost significant LLM tokens and slow prompt RTT. The resize cap (2000×2000) was designed to address this. On small images the fallback is fine; on large images it degrades UX invisibly.

### Resolution paths

**Option A (recommended): browser-native Canvas resize in PiDroid.**
The worker has access to `OffscreenCanvas` (available in Web Workers). A PiDroid-owned `resizeImageCanvas(img, maxWidth, maxHeight)` helper can use `OffscreenCanvas.getContext("2d").drawImage(...)` to downsample cheaply without any WASM or Node dependencies. Replace the `resizeImage` import with this helper. The Canvas 2D API produces JPEG or PNG output via `OffscreenCanvas.convertToBlob`. This is the most portable path and eliminates the WASM loading problem entirely.

**Option B: extend the `node-module` stub to resolve Photon.**
Add `@silvia-odwyer/photon-node` to the `known` map in `src/stubs/node-module.ts`. Requires bundling Photon's WASM via Vite's `?url` import and plumbing the URL into the resolved module. Invasive and ties PiDroid to Photon's module shape. Not recommended.

**Option C: bypass `loadPhoton()` by importing WASM directly.**
Import Photon's `.wasm` file via `new URL("...", import.meta.url)` and call `WebAssembly.instantiate` directly, bypassing `createRequire`. Requires reading Photon's WASM ABI. More work than Option A for the same result.

### Where the code lives

- `src/agent/pi-rpc-server.ts:578–602` — the try/catch resize path with the fallback
- `src/stubs/node-module.ts` — the `createRequire` stub that throws for Photon
- `docs/superpowers/audit/2026-05-21-pi-0.75.4-upgrade.md` §"Opportunities after we upgrade" item 1 — the original note about `resizeImage` availability

### Test coverage needed when fixed

The fix is worker-side and affects image handling. Required test layers:
1. Unit test: mock `OffscreenCanvas` in Node env (or stub), verify resize output dimensions are capped.
2. Playwright E2E: paste a large image, verify the `images` field of the resulting prompt contains data smaller than the original.
3. Android emulator: required because OffscreenCanvas availability and WASM sandboxing differ between Node and Android WebView. Run `npm run test:android:bash` at minimum; ideally add a targeted Android image-paste spec.
