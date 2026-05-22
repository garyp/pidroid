# WebDriver Failure — Investigation State (2026-05-21)

## Status

**Diagnosis complete. Proposed fix unverified.** WIP changes saved in git stash, not committed because no test run has confirmed the fix actually unblocks the failing suite.

**The WebDriver suite has never had a fully green run** — neither in CI nor in the local Podman container. The "local" loop (`npm run test:webdriver:local`) is itself a Podman + WebKitGTK + Xvfb environment that essentially replicates the CI stack on the developer's machine (added in commit `d22a661` because openSUSE doesn't package WebKitWebDriver). It is NOT a known-good baseline.

The work timeline (May 19–21) was a continuous bug-fix campaign that addressed connection / capability / inspector / boot issues one at a time. The `tauri://` custom-protocol stall diagnosed below is the *latest* layer that surfaced after the earlier ones were resolved.

Re-engaging this requires applying the stash, running the WebDriver suite locally first (since local iterates faster), and only pushing to CI once a local pass is confirmed. If the proposed fix works it will be the **first** fully-green run for this suite — set expectations accordingly.

## The bug

All 5 WebDriver happy-path tests fail with:

```
Error: React .status element never rendered (worker boot stalled or React failed to mount?)
```

React never mounts in the 90-second wait window. Tests 2–5 cascade-fail because no DOM elements exist for them to interact with. This has been failing across multiple CI runs and at least two prior investigation attempts.

## Root cause

**`tauri://` custom-protocol stalls for JS module sub-resource requests under WebKitGTK automation mode (`TAURI_WEBVIEW_AUTOMATION=true`).**

Failure flow:
1. WebDriver navigates to `tauri://localhost` — HTML document loads OK.
2. Browser parses HTML, finds `<script type="module" crossorigin src="./assets/main-*.js">`.
3. Browser tries to fetch `tauri://localhost/assets/main-*.js` via wry's async custom-protocol handler.
4. The fetch **hangs indefinitely** — the async handler never completes in automation mode.
5. The main bundle's first static import (`worker-tauri-host-*.js`) also hangs whenever it's evaluated.
6. `window.__pidroidPerfTimings` never set; React never mounts; `.status` never appears; tests time out after 90 s.

### Why the earlier `void import("./test-seam")` fix wasn't enough

Commit `0890960` changed `await import("./test-seam")` → `void import("./test-seam")`, which addressed a top-level-await bug. But the MAIN bundle itself begins with a static import:

```js
import{i as I,t as Xy,a as ky}from"./worker-tauri-host-B80_21Rd.js";
```

Static imports must resolve before any module code runs. If `worker-tauri-host-*.js` stalls (same `tauri://` handler), the entire main module never executes — including the `window.__pidroidPerfTimings` assignment that would prove React mounted.

### Why `tauri://` stalls in automation mode but works for the HTML

The initial app load (to `tauri://localhost`) happens before WebDriver connects, so the HTML document serves correctly. Subsequent navigations triggered by WebDriver `Navigate To` go through the WebKit automation session, which (empirically) doesn't complete async custom-protocol responses for sub-resources (JS modules).

This is a WebKitGTK-specific limitation. Chromium-based WebViews (Android emulator) don't have it — which is why Android tests work fine.

### Diagnostic evidence (from earlier `[diag-probe]` run)

```json
{
  "scripts": ["tauri://localhost/assets/main-DPYt4Hna.js"],
  "bodyLen": 31,
  "hasPerf": false,
  "fetchCorsStatus": "TypeError: Load failed",
  "fetchNoCorsStatus": "TypeError: Load failed",
  "fetchSameOriginStatus": "TypeError: Load failed",
  "origin": "tauri://localhost",
  "href": "tauri://localhost"
}
```

- `bodyLen: 31` = `<div id="root"></div>` — React never rendered.
- `hasPerf: false` — `main.tsx` never ran.
- Script tag IS in the DOM — HTML parsed OK.
- All `fetch()` calls fail with `TypeError: Load failed` — expected because of `connect-src 'none'` CSP, NOT the root cause (it's the static-import stall).

## Proposed fix (unverified)

**Switch the WebDriver test stack from embedded `tauri://` assets to HTTP-served assets.**

Key insight: when Tauri is built WITHOUT `--features tauri/custom-protocol`, `build.rs` sets `cfg!(dev)=true` and `get_app_url()` returns `devUrl` (`http://localhost:1420`) instead of `tauri://localhost`. Standard HTTP works correctly under WebKitGTK automation.

### What changes in the stash

- **`scripts/run-webdriver-in-container.sh`** — start `vite preview --port 1420` (serves `dist/` via HTTP) before the suite, build Tauri without `--features tauri/custom-protocol`, kill preview server on EXIT.
- **`.github/workflows/webdriver.yml`** — same changes for GitHub Actions.
- **`wdio.conf.ts`** + **`tests/webdriver/happy-path.spec.ts`** — navigate to `http://localhost:1420` instead of `tauri://localhost`.
- **`vite.config.ts`** — supporting changes (a `webdriverModuleNoncePlugin` referenced in a comment somewhere; previous agent flagged it as part of the WIP).
- **`package-lock.json`** — likely an added/updated dep (possibly `vite preview` related).

### Why the fix should be safe

- Tauri IPC (`invoke()`, `listen()`) uses the `ipc://` URI scheme handler, registered regardless of `custom-protocol` feature. IPC works from any page origin.
- `http://localhost` is a "secure context" per W3C — OPFS, JSPI, and SubtleCrypto all work.
- JSPI (`WebAssembly.promising`) does NOT require COOP/COEP — verified via `AgentService.kt` notes and WebKit behavior.
- No CSP restriction on module loading from `http://localhost:1420` (Tauri only injects CSP via the `tauri://` handler; dev mode has no Tauri-injected CSP).

## Where the WIP lives

Three relevant stashes:

| Ref | Purpose |
|-----|---------|
| `stash@{1}` | **Primary** — `webdriver-http-switch-WIP-unverified`. Full proposed fix (6 files modified + the findings doc added as untracked). |
| `stash@{2}` | Earlier diag-probe stash from the initial investigation agent. URL change + fetch probes. Superseded by stash@{1} but preserves the probe instrumentation if you want to re-run it. |

(Note: stash refs shift when new entries are pushed; verify with `git stash list` before applying.)

### Apply the primary stash

```sh
git stash apply stash@{1}
# Verify:
git status -s
git diff --stat HEAD
```

If it conflicts (because base files have since changed), `git stash apply` will leave conflict markers — resolve manually, the changes are small per file.

## Open questions / risks

1. **Does the fix actually work?** The previous agent ran out of usage budget mid-iteration without ever running the WebDriver suite against the proposed fix. The diagnosis is well-supported by the diag-probe evidence, but the fix is unverified.

2. **Vite preview vs production-equivalence.** `vite preview` serves the prod bundle from `dist/` via a simple HTTP server. It's not 100% equivalent to the deployed app (no Tauri custom-protocol headers, no CSP injection). The WebDriver tests run against this rather than the real `tauri://` runtime. **Trade-off**: weaker fidelity to production, in exchange for a working test loop.

3. **Should WebDriver also cover the `tauri://` path?** Long-term, we may want WebDriver to test the real custom-protocol load too (since that's what users hit). One option: keep an `:exhaustive` job that attempts `tauri://` and is allowed to be red, vs. the main job using HTTP for signal. Decision deferred.

4. **`webdriverModuleNoncePlugin` in `vite.config.ts`** — the previous agent's `vite.config.ts` diff is large (176 lines changed). Not all of it may be necessary for the fix; some may be diagnostic scaffolding worth reverting before commit.

5. **CI cost.** WebDriver in CI takes ~5–10 min per run; the fix iteration loop is slow. Local podman loop is faster (~2–5 min).

## Recommended re-engagement plan

1. Apply `stash@{1}`.
2. Read the diff against current `main` — note that `main` has moved substantially since the stash was created (Phases 8/9/10 all landed). Some changes may have minor conflicts.
3. Run locally: `npm run test:webdriver:local` — see if it passes.
4. If yes: review the `vite.config.ts` diff and trim any obviously-diagnostic-only scaffolding. Commit.
5. If no: read the failure mode, iterate on the local loop (avoid burning CI).
6. Once local-green: push and watch CI.

## Prior attempts (for context)

- First investigation agent (much earlier in session) terminated mid-flight by usage cap; left `stash@{2}` with the URL change + fetch probes.
- Second investigation agent (this session) diagnosed root cause and wrote the proposed fix, but spent 1.5h+ iterating without committing — interrupted via TaskStop, work saved as `stash@{1}` + this findings doc.

The pattern of "diagnose, propose, fail to commit before usage runs out" suggests the next attempt should commit the fix-as-is FIRST (even if the test run hasn't completed), then iterate on top via amend commits or follow-ups.

## What the bug is NOT — common confusion

- It's NOT a CI-environment issue. The local Podman container runs the same WebKitGTK + WebKitWebDriver stack and exhibits the same failures.
- It's NOT triggered by being on a remote GitHub runner. It's triggered by the `TAURI_WEBVIEW_AUTOMATION=true` flag combined with WebKitGTK's automation session behaviour around the custom-protocol handler.
- The **Android emulator** test layer (`npm run test:android:bash`) is completely separate and runs reliably — different Tauri target (Android WebView, Chromium-based), different driver (Wry direct + CDP). Don't conflate these when reasoning about local vs CI flakiness.

In short: **the failure is engine-specific (WebKitGTK + automation flag), not environment-specific (CI vs local).**
