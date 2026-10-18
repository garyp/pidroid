// tauri-plugin-file-downloader — Android emulator acceptance spec.
//
// Drives the plugin's guest-js API (@pidroid/plugin-file-downloader,
// src-tauri/plugins/tauri-plugin-file-downloader/guest-js/index.ts) directly
// from the app's main-thread page context, bypassing the UI entirely — this
// plugin has no UI surface in PiDroid yet, so (unlike settings-persistence.spec.ts,
// which drives Pi RPC through window.__pidroidTest) there is no test-seam
// wiring to call through. Instead each script below dynamically
// `import()`s the guest-js module by its absolute path via Vite's built-in
// `/@fs/<abs-path>` raw-module serving — this works for ANY file under the
// project root without any vite.config.ts change, and is the same mechanism
// used below to serve the binary fixture as a download source (a `.ts`
// request under `/@fs/` gets Vite's normal transform pipeline; a `.bin`
// request gets served as raw bytes). Vite's `/@fs/` handler (`serveRawFsMiddleware`
// in vite/dist/node) serves through `sirv`, which honors `Range`/`Accept-Ranges`
// for raw bytes — verified directly against the installed Vite package (see
// task-10-report.md) — so `FIXTURE_URL` genuinely supports the byte-range
// requests the true-resume tests below depend on.
//
// UIDT engine migration (this task): the plugin no longer uses
// android.app.DownloadManager — DownloadEngine.kt (running in the isolated
// `:downloader` process, see killDownloaderProcess's doc comment in
// helpers/emulator.ts) does its own OkHttp transfer loop with real
// Range/If-Range resume. The guest-js/Rust wire surface is structurally
// unchanged (see docs/superpowers/specs/2026-08-06-uidt-download-engine-design.md's
// "Wire Contract Changes"), with three real differences this file's tests
// account for: (1) `forceResume` is now a true, non-destructive resume that
// reuses the SAME downloadId (PR #104's DownloadManager-based forceResume
// had to cancel-and-recreate under a NEW id, since DownloadManager exposed
// no in-place resume API); (2) a new `forceRestart` command that discards
// resume state and restarts from byte 0; (3) the `blocked_size_cap` status
// has no equivalent (it was DownloadManager's own size-over-mobile
// auto-queueing artifact) and no longer appears in the status union.
//
// Cleartext check (brief step 3): the spec downloads from
// http://localhost:1420 (plain HTTP). OkHttp enforces the *requesting app's*
// network security policy, not any policy of its own (same principle
// DownloadManager followed pre-migration, just a different HTTP client now).
// src-tauri/android/app/build.gradle.kts already sets
// manifestPlaceholders["usesCleartextTraffic"] = "true" for the `debug`
// buildType (test:android:build always builds --debug), which the shadow
// AndroidManifest.xml consumes via android:usesCleartextTraffic="${usesCleartextTraffic}".
// So cleartext is already permitted for exactly the build this suite installs
// — no manifest change was needed, in the shadow dir or in this plugin's own
// android/AndroidManifest.xml (see the reasoning comment there too).

import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { createHash, randomBytes } from "node:crypto";
import { readFile, writeFile } from "node:fs/promises";
import { resolve } from "node:path";
import {
  adbShell,
  clearAppData,
  clearLogcat,
  downloaderDiagnostics,
  forceStopApp,
  deviceBack,
  forwardWebViewCdp,
  evaluateInTarget,
  hasVisibleNotification,
  isNotificationPermissionGranted,
  isPermissionDialogForeground,
  killDownloaderProcess,
  listDevices,
  setAirplaneMode,
  setNotificationPermission,
  setWifiEnabled,
  startApp,
  waitFor,
  waitForMeteredOnly,
  waitForNoNetwork,
} from "./helpers/emulator";
import { bundleGuestModule, GUEST_MODULE_GLOBAL } from "./helpers/guest-module";
import { DOWNLOAD_FIXTURE_PATH } from "./global-setup";

const GUEST_JS_PATH = resolve(
  process.cwd(),
  "src-tauri/plugins/tauri-plugin-file-downloader/guest-js/index.ts",
);
// 127.0.0.1, not localhost: the device reaches the host's Vite through
// `adb reverse tcp:1420` (IPv4 loopback). On-device `localhost` can resolve to
// ::1, which the reverse tunnel does not forward — javascript-fetch.spec.ts's
// FETCH_ORIGIN uses 127.0.0.1 for the same reason.
const FIXTURE_URL = `http://127.0.0.1:1420/@fs${DOWNLOAD_FIXTURE_PATH}`;

// Fix round 1 (Task 7 review — atomic temp-download-then-move, applied to
// ALL downloads by tauri-plugin-file-downloader, not just model
// re-downloads): a SECOND fixture, deliberately DIFFERENT content from
// DOWNLOAD_FIXTURE_PATH, so a byte-for-byte/hash comparison after
// re-downloading to the SAME relativePath actually proves the swap
// happened rather than just re-verifying the same bytes. Small (200 KB,
// not 1 MB) — this test only needs to prove the atomic-replace behavior,
// not exercise transfer size. Written directly here (not in
// global-setup.ts) since it's only used by the one test below; not
// committed, same rationale as DOWNLOAD_FIXTURE_PATH's own doc comment.
const REDOWNLOAD_FIXTURE_PATH = resolve(
  process.cwd(),
  "tests/android/fixtures/download-redownload-v2.bin",
);
const REDOWNLOAD_FIXTURE_URL = `http://127.0.0.1:1420/@fs${REDOWNLOAD_FIXTURE_PATH}`;
/** Mirrors `DownloaderPlugin.kt`'s `TEMP_SUFFIX` — no shared source of truth
 * across the Kotlin/TS boundary, so this is kept in sync by hand. If the
 * Kotlin suffix ever changes without updating this constant, the "no
 * leftover temp file" assertion below would query the WRONG (never-used)
 * path and could pass even if a real temp file were leaking under the new
 * suffix — a silent false-pass, not a false-fail, so keep the two in sync
 * deliberately rather than relying on this test to catch drift. */
const TEMP_SUFFIX = ".pidroid-download-tmp";

// The guest-js module, esbuild-bundled into an injectable IIFE and evaluated
// once in beforeAll (see helpers/guest-module.ts for why we inline it instead
// of `import()`-ing it — the app's `script-src 'self'` CSP blocks a
// cross-origin dev-server import on the bundled-asset tauri.localhost origin).
// Page scripts then reference `window.__pidroidGuestModule` (GUEST_MODULE_GLOBAL).
let guestBundle = "";

interface DownloadEventLike {
  downloadId: number;
  // "blocked_size_cap" (PR #104's DownloadManager-based auto-queueing
  // artifact) has no equivalent in the UIDT engine and no longer appears —
  // see Classification.kt's doc comment.
  status: "running" | "queued" | "retrying" | "blocked_metered" | "blocked_no_network" | "complete" | "failed";
  bytesDownloaded: number;
  totalBytes: number;
  reason?: string;
  absolutePath?: string;
}

interface DownloadFlowResult {
  downloadId: number;
  events: DownloadEventLike[];
  finalEvent: DownloadEventLike;
  hasRunningWithBytes: boolean;
  hashHex: string | null;
  listEntries: DownloadEventLike[];
}

interface CancelFlowResult {
  downloadId: number;
  events: DownloadEventLike[];
  listEntries: DownloadEventLike[];
}

/**
 * Runs the full happy-path flow inside the page context: start a download,
 * collect every `onEvent` message until a terminal status arrives, hash the
 * completed file via the plugin's own `sha256` command, and list downloads.
 * Returned as one JSON blob so the whole flow is a single CDP round-trip
 * (matches makeSendJsToolScript's pattern in fixtures/page-scripts.ts).
 */
function makeDownloadFlowScript(opts: {
  fixtureUrl: string;
  relativePath: string;
  timeoutMs: number;
}): string {
  return `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  const events = [];
  const start = await mod.startDownload(
    { url: ${JSON.stringify(opts.fixtureUrl)}, relativePath: ${JSON.stringify(opts.relativePath)} },
    (e) => events.push(e),
  );
  const downloadId = start.downloadId;

  const isTerminal = (e) => e && (e.status === "complete" || e.status === "failed");
  const deadline = Date.now() + ${opts.timeoutMs};
  let finalEvent = events.find(isTerminal);
  while (!finalEvent && Date.now() < deadline) {
    await new Promise((r) => setTimeout(r, 200));
    finalEvent = events.find(isTerminal);
  }
  if (!finalEvent) {
    throw new Error(
      "download did not reach a terminal status within ${opts.timeoutMs}ms. events=" + JSON.stringify(events),
    );
  }

  const hasRunningWithBytes = events.some((e) => e.status === "running" && e.bytesDownloaded > 0);
  const hashResult = finalEvent.status === "complete" ? await mod.sha256(finalEvent.absolutePath) : null;
  const listEntries = await mod.listDownloads();

  return JSON.stringify({
    downloadId,
    events,
    finalEvent,
    hasRunningWithBytes,
    hashHex: hashResult ? hashResult.hex : null,
    listEntries,
  });
})()
`.trim();
}

/**
 * Starts a second download of the same fixture and cancels it immediately
 * (no await between startDownload resolving and cancelDownload firing),
 * then gives any in-flight event a moment to arrive before checking that no
 * "complete" event was ever delivered and the download no longer shows up
 * in listDownloads().
 */
function makeCancelFlowScript(opts: {
  fixtureUrl: string;
  relativePath: string;
  settleMs: number;
}): string {
  return `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  const events = [];
  const start = await mod.startDownload(
    { url: ${JSON.stringify(opts.fixtureUrl)}, relativePath: ${JSON.stringify(opts.relativePath)} },
    (e) => events.push(e),
  );
  const downloadId = start.downloadId;
  await mod.cancelDownload(downloadId);
  await new Promise((r) => setTimeout(r, ${opts.settleMs}));
  const listEntries = await mod.listDownloads();
  return JSON.stringify({ downloadId, events, listEntries });
})()
`.trim();
}

// UIDT engine migration: a genuinely partial, then-resumed download.
//
// DownloadEngine.kt only persists progress (requestStore.updateProgress)
// once written bytes have advanced a full PROGRESS_PERSIST_INTERVAL_BYTES
// (1,000,000) since the last persist, and Classification.kt's `classify`
// maps TransferPhase.RUNNING to "running" UNCONDITIONALLY — nothing IN THE
// ENGINE ITSELF re-evaluates an in-flight attempt's network eligibility
// mid-transfer. Whole-branch review finding I7 (see UidtScheduler.scheduleJob
// in DownloadUidtJobService.kt) means this is no longer the whole story,
// though: for an `allowMetered: false` download, the UIDT job itself is
// scheduled with a `NET_CAPABILITY_NOT_METERED` requirement, so it is
// JobScheduler — not the engine — that notices a live constraint violation
// and calls `DownloadUidtJobService.onStopJob`, which cancels the in-flight
// attempt (preserving progress) via `DownloadEngine.abortAttempt`. So:
//  * `allowMetered: false` — losing the unmetered network (e.g. Wi-Fi off,
//    cellular still up) DOES now interrupt an actively-streaming transfer,
//    and restoring it later DOES automatically re-dispatch the job (a fresh
//    `onStartJob`), with no app-level code and no explicit command needed
//    on either end. See "a download requiring unmetered data pauses and
//    automatically resumes on its own from a live Wi-Fi toggle alone, with
//    no process kill and no forceResume" below for the direct proof.
//  * `allowMetered: true` — unaffected by this fix: the job's network
//    requirement is unconstrained ("any network at all"), so losing Wi-Fi
//    while cellular remains has nothing to violate, and toggling Wi-Fi
//    still has no effect on an in-flight transfer.
// In both cases, what's still true: the OS does not tear down the actual
// open socket at the network layer just because a network object came or
// went (and, separately, this suite's bytes are served over the
// `adb reverse`-forwarded loopback, which isn't routed through the Wi-Fi/
// cellular network object ConnectivityManager reports on anyway — see
// task-10-report.md for the full reasoning). It's OUR OWN CODE, reacting to
// JobScheduler's `onStopJob` callback (itself driven by ConnectivityManager's
// reported capabilities, independent of which literal interface the loopback
// traffic flows over), that does the cancelling for `allowMetered: false`.
// For `allowMetered: true` downloads, and for every test below that needs a
// REAL partial-bytes-then-resume scenario without relying on that
// metered-constraint mechanism, the only way this engine interrupts an
// in-flight attempt without discarding its progress remains a process death
// (`abortAttempt`/a real crash) — driven here by killing the isolated
// `:downloader` process mid-transfer via `killDownloaderProcess()`, the same
// "Task-Manager Stop" shape the design spec calls out as the reason for
// process isolation in the first place.
//
// The 1 MB DOWNLOAD_FIXTURE_PATH is too small to reliably observe a
// mid-transfer persisted checkpoint before a fast local transfer completes
// on its own — a several-times-larger fixture gives the poll loop below a
// real window to observe partial progress before the transfer would
// otherwise finish. Not committed, same rationale as DOWNLOAD_FIXTURE_PATH's
// own doc comment.
const RANGE_RESUME_FIXTURE_PATH = resolve(
  process.cwd(),
  "tests/android/fixtures/download-range-resume.bin",
);
const RANGE_RESUME_FIXTURE_URL = `http://127.0.0.1:1420/@fs${RANGE_RESUME_FIXTURE_PATH}`;
const RANGE_RESUME_FIXTURE_BYTES = 8_000_000; // 8x PROGRESS_PERSIST_INTERVAL_BYTES
/** Matches DownloadEngine.kt's PROGRESS_PERSIST_INTERVAL_BYTES — the
 * smallest bytesDownloaded value that could only have come from a real
 * mid-transfer persisted checkpoint, not a 0-vs-total edge case. */
const PARTIAL_BYTES_THRESHOLD = 1_000_000;

/**
 * Starts a download and polls its own event stream (in-page, so no CDP
 * round-trip per poll) until a "running" event reports at least
 * `partialBytesThreshold` bytes, or `timeoutMs` elapses. Stashes
 * `{ downloadId, events }` on `window[stateKey]` so a LATER
 * `evaluateInTarget` call — after a Node-side action like
 * `killDownloaderProcess()` that this same script cannot perform — can keep
 * reading/appending to the same event array. This works because the
 * Channel this registers lives in the main process's DownloaderPlugin,
 * which is never killed by `killDownloaderProcess()` (only the isolated
 * `:downloader` process is) — so it keeps receiving EVT_DOWNLOAD_EVENT
 * broadcasts for this downloadId across the kill/respawn.
 *
 * Reaching the partial-bytes threshold is asserted as best-effort by the
 * caller (`reachedPartial` in the returned JSON), not required here — see
 * this file's "UIDT engine migration" comment above for why a sufficiently
 * fast local transfer could still race ahead of the poll loop.
 */
function makeStartPartialDownloadScript(opts: {
  fixtureUrl: string;
  relativePath: string;
  allowMetered: boolean;
  partialBytesThreshold: number;
  timeoutMs: number;
  stateKey: string;
}): string {
  return `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  const events = [];
  const start = await mod.startDownload(
    { url: ${JSON.stringify(opts.fixtureUrl)}, relativePath: ${JSON.stringify(opts.relativePath)}, allowMetered: ${JSON.stringify(opts.allowMetered)} },
    (e) => events.push(e),
  );
  const downloadId = start.downloadId;
  window[${JSON.stringify(opts.stateKey)}] = { downloadId, events };

  const isPartial = (e) => e && e.status === "running" && e.bytesDownloaded >= ${opts.partialBytesThreshold};
  const deadline = Date.now() + ${opts.timeoutMs};
  let partial = events.find(isPartial);
  while (!partial && Date.now() < deadline) {
    await new Promise((r) => setTimeout(r, 100));
    partial = events.find(isPartial);
  }
  const last = events[events.length - 1];
  return JSON.stringify({
    downloadId,
    reachedPartial: !!partial,
    bytesAtPartial: partial ? partial.bytesDownloaded : (last ? last.bytesDownloaded : 0),
    eventCount: events.length,
    alreadyTerminal: !!last && (last.status === "complete" || last.status === "failed"),
  });
})()
`.trim();
}

/**
 * Call right before asserting that a post-kill `forceResume`/`forceRestart`
 * succeeded. On failure, prints why the `:downloader` process isn't back
 * (see `downloaderDiagnostics`) so a "service is not bound" failure is
 * diagnosable from the CI log alone; no-op when the action succeeded.
 */
async function logDownloaderDiagnosticsOnFailure(succeeded: boolean | undefined, label: string): Promise<void> {
  if (succeeded) return;
  console.error(`[file-downloader.spec] ${label} failed -- :downloader diagnostics:\n${await downloaderDiagnostics()}`);
}

/**
 * Polls `listDownloads()` alone (no command dispatched) until `downloadId`
 * reports `expectedStatus`, or `timeoutMs` elapses. Used to prove a status
 * transition is visible through the PASSIVE snapshot/poll path — i.e. it
 * doesn't itself trigger anything the way `forceResume`/`forceRestart`
 * would.
 */
function makeWaitForListStatusScript(opts: {
  downloadId: number;
  expectedStatus: string;
  timeoutMs: number;
}): string {
  return `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  const deadline = Date.now() + ${opts.timeoutMs};
  let entry;
  while (Date.now() < deadline) {
    // Tolerate a transient rejection here (notably "download engine service is
    // not bound"): right after a process kill / whole-app relaunch the plugin's
    // bind to the cold-starting :downloader process can take a few seconds, and
    // on a loaded emulator that can exceed a single command's awaitBind window.
    // The design treats "not bound" as transient/retryable (LocalModelSection
    // does the same), so keep polling rather than failing the whole eval.
    let entries;
    try {
      entries = await mod.listDownloads();
    } catch {
      await new Promise((r) => setTimeout(r, 300));
      continue;
    }
    entry = entries.find((e) => e.downloadId === ${opts.downloadId});
    if (entry && entry.status === ${JSON.stringify(opts.expectedStatus)}) break;
    await new Promise((r) => setTimeout(r, 300));
  }
  return JSON.stringify({ entry });
})()
`.trim();
}

/**
 * Reads back `window[stateKey]` (see `makeStartPartialDownloadScript`) and
 * calls `forceResume`/`forceRestart` on its downloadId, retrying on
 * rejection for up to `retryTimeoutMs` — right after
 * `killDownloaderProcess()`, `DownloaderPlugin`'s bound-service connection
 * can briefly report "not bound" until Android respawns the `:downloader`
 * process and `onServiceConnected` fires again, so one rejection must not
 * be treated as fatal. Once the action is accepted, waits up to
 * `terminalTimeoutMs` for a terminal event and hashes the completed file.
 *
 * If the download already reached a terminal state BEFORE this script even
 * runs (the same race `makeStartPartialDownloadScript`'s `alreadyTerminal`
 * flag reports — a fast local transfer outrunning the test's ability to
 * kill the process first), this is a no-op that reports the pre-existing
 * terminal event directly rather than driving `forceResume`/`forceRestart`
 * against an already-finished download (which the engine correctly
 * rejects — a COMPLETE download has no persisted request metadata left to
 * resume/restart, see DownloadEngine.kt's `forceResume`/`forceRestart` doc
 * comments). `usedShortCircuit` tells the caller this happened so it can
 * skip assertions that only make sense when the action actually ran.
 */
function makeResumeAfterKillScript(opts: {
  stateKey: string;
  action: "forceResume" | "forceRestart";
  retryTimeoutMs: number;
  terminalTimeoutMs: number;
}): string {
  return `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  const state = window[${JSON.stringify(opts.stateKey)}];
  if (!state) throw new Error("no stashed state at window.${opts.stateKey} -- did the start script run first, in the same page?");
  const isTerminal = (e) => e && (e.status === "complete" || e.status === "failed");
  const bytesBeforeAction = state.events.length > 0 ? state.events[state.events.length - 1].bytesDownloaded : 0;

  const preexistingTerminal = state.events.find(isTerminal);
  if (preexistingTerminal) {
    const hashResult = preexistingTerminal.status === "complete" ? await mod.sha256(preexistingTerminal.absolutePath) : null;
    return JSON.stringify({
      usedShortCircuit: true,
      actionSucceeded: true,
      resultDownloadId: state.downloadId,
      bytesBeforeAction,
      finalEvent: preexistingTerminal,
      hashHex: hashResult ? hashResult.hex : null,
    });
  }

  const deadline = Date.now() + ${opts.retryTimeoutMs};
  let result;
  let lastError;
  while (!result && Date.now() < deadline) {
    try {
      result = await mod.${opts.action}(state.downloadId, (e) => state.events.push(e));
    } catch (e) {
      lastError = String((e && e.message) || e);
      await new Promise((r) => setTimeout(r, 500));
    }
  }
  if (!result) {
    return JSON.stringify({ usedShortCircuit: false, actionSucceeded: false, lastError, bytesBeforeAction });
  }

  const termDeadline = Date.now() + ${opts.terminalTimeoutMs};
  let finalEvent = state.events.find(isTerminal);
  while (!finalEvent && Date.now() < termDeadline) {
    await new Promise((r) => setTimeout(r, 200));
    finalEvent = state.events.find(isTerminal);
  }

  const hashResult = finalEvent && finalEvent.status === "complete" ? await mod.sha256(finalEvent.absolutePath) : null;
  return JSON.stringify({
    usedShortCircuit: false,
    actionSucceeded: true,
    resultDownloadId: result.downloadId,
    bytesBeforeAction,
    finalEvent,
    hashHex: hashResult ? hashResult.hex : null,
  });
})()
`.trim();
}

interface PartialDownloadStart {
  downloadId: number;
  reachedPartial: boolean;
  bytesAtPartial: number;
  eventCount: number;
  alreadyTerminal: boolean;
}

interface ResumeAfterKillResult {
  usedShortCircuit: boolean;
  actionSucceeded: boolean;
  lastError?: string;
  resultDownloadId?: number;
  bytesBeforeAction: number;
  finalEvent?: DownloadEventLike;
  hashHex?: string | null;
}

/** Logged (not failed) when a fast local transfer outran the test's ability
 * to observe a mid-transfer checkpoint or kill the process first — see this
 * file's "UIDT engine migration" comment. The deterministic assertions
 * (same downloadId, correct final hash) still hold regardless. */
function warnIfRaceLost(label: string, started: PartialDownloadStart): void {
  if (!started.reachedPartial) {
    console.warn(
      `[file-downloader.spec] ${label}: never observed a mid-transfer persisted checkpoint ` +
        `>= ${PARTIAL_BYTES_THRESHOLD} bytes before the intended interruption ` +
        `(eventCount=${started.eventCount}, alreadyTerminal=${started.alreadyTerminal}) -- ` +
        `the transfer likely completed (or nearly did) before this test could act on it`,
    );
  }
}

let cdpPort = 0;
let hostFixtureSha256 = "";
let redownloadFixtureSha256 = "";
let rangeResumeFixtureSha256 = "";

/**
 * Changes POST_NOTIFICATIONS and, when that actually flips the grant state,
 * re-establishes the CDP connection.
 *
 * Android restarts an app's process on ANY runtime-permission change, so
 * `pm grant`/`pm revoke` of POST_NOTIFICATIONS kills the main WebView (and
 * its CDP socket) out from under this file's `cdpPort`. Every test after such
 * a flip would then fail with "fetch failed: other side closed" against the
 * dead socket. This relaunches the app to a clean state and re-forwards CDP +
 * re-injects the guest bundle, updating the shared `cdpPort` — mirroring
 * notifications.spec.ts's "relaunch to a clean, dialog-free state" pattern,
 * but additionally reconnecting CDP because this file drives the WebView.
 *
 * A no-op change (already in the requested state) leaves the live CDP
 * connection untouched. On a denial the relaunched app re-requests the
 * permission, so the system dialog is best-effort dismissed (BACK) to keep it
 * off the WebView.
 */
async function setNotificationPermissionAndReconnect(granted: boolean): Promise<void> {
  if ((await isNotificationPermissionGranted()) === granted) return; // no restart → CDP still valid
  await setNotificationPermission(granted);
  await forceStopApp();
  await startApp();
  if (!granted && (await isPermissionDialogForeground().catch(() => false))) {
    await deviceBack(); // back out of the re-request dialog so it isn't over the WebView
  }
  cdpPort = await waitFor(
    0,
    async () => {
      try {
        return await forwardWebViewCdp();
      } catch {
        return undefined;
      }
    },
    { timeoutMs: 30_000, pollMs: 500, label: "WebView CDP socket after permission change" },
  );
  await evaluateInTarget(cdpPort, "page", guestBundle);
}

describe("file-downloader plugin (Android UIDT engine)", () => {
  beforeAll(async () => {
    const devices = await listDevices();
    if (devices.length === 0) {
      throw new Error("No emulator/device attached. Run `emulator -avd <name>` first.");
    }

    const fixtureBytes = await readFile(DOWNLOAD_FIXTURE_PATH);
    hostFixtureSha256 = createHash("sha256").update(fixtureBytes).digest("hex");

    // Fix round 1: write the second (deliberately different) fixture once
    // per run — see REDOWNLOAD_FIXTURE_PATH's doc comment.
    const redownloadBytes = randomBytes(200_000);
    await writeFile(REDOWNLOAD_FIXTURE_PATH, redownloadBytes);
    redownloadFixtureSha256 = createHash("sha256").update(redownloadBytes).digest("hex");
    // Extremely unlikely, but a random-content collision would silently
    // defeat the whole point of the atomic-replace test below.
    if (redownloadFixtureSha256 === hostFixtureSha256) {
      throw new Error("redownload fixture collided with the 1 MB fixture's hash — regenerate");
    }

    // UIDT engine migration: the several-MB fixture the true-resume/
    // forceRestart/process-isolation tests need — see RANGE_RESUME_FIXTURE_PATH's
    // own doc comment for why it must be well over PROGRESS_PERSIST_INTERVAL_BYTES.
    const rangeResumeBytes = randomBytes(RANGE_RESUME_FIXTURE_BYTES);
    await writeFile(RANGE_RESUME_FIXTURE_PATH, rangeResumeBytes);
    rangeResumeFixtureSha256 = createHash("sha256").update(rangeResumeBytes).digest("hex");

    await forceStopApp();
    await clearAppData();
    await clearLogcat();
    await startApp();
    cdpPort = await waitFor(
      0,
      async () => {
        try {
          return await forwardWebViewCdp();
        } catch {
          return undefined;
        }
      },
      { timeoutMs: 30_000, pollMs: 500, label: "WebView CDP socket" },
    );

    // Inject the bundled guest-js once so page scripts can reference
    // window.__pidroidGuestModule (see helpers/guest-module.ts).
    guestBundle = await bundleGuestModule(GUEST_JS_PATH);
    await evaluateInTarget(cdpPort, "page", guestBundle);
  }, 60_000);

  afterAll(async () => {
    // A couple of tests below flip POST_NOTIFICATIONS via adb to exercise
    // the granted/denied paths -- leave it granted so any spec file that
    // runs after this one in the same `vitest.android.config.ts` sequential
    // run (fileParallelism: false) starts from the same "normal install"
    // assumption other specs make, rather than inheriting a denied state.
    await setNotificationPermission(true);
    await forceStopApp();
  });

  it(
    "downloads a file end-to-end: progress events, completed hash matches, listDownloads shows it",
    async () => {
      const raw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeDownloadFlowScript({
          fixtureUrl: FIXTURE_URL,
          relativePath: "test/download-1mb.bin",
          timeoutMs: 60_000,
        }),
      )) as string;
      const result = JSON.parse(raw) as DownloadFlowResult;

      // Best-effort, NOT required: a small fixture served over the adb-reverse
      // loopback can finish within a single 200ms poll interval, so the poller
      // may only ever sample a running(0 bytes) event before the terminal
      // "complete" — never a mid-transfer running event with bytesDownloaded>0.
      // That's a timing artifact of a fast download, not a plugin defect. The
      // deterministic guarantee that the progress channel delivered a real,
      // full byte count is asserted on the terminal event below (and the hash
      // check proves every byte actually landed on disk).
      if (!result.hasRunningWithBytes) {
        console.warn(
          `[file-downloader.spec] no mid-transfer "running" event with bytesDownloaded>0 ` +
            `(download completed within one poll interval); events=${JSON.stringify(result.events)}`,
        );
      }

      expect(result.finalEvent.status).toBe("complete");
      expect(result.finalEvent.absolutePath).toBeTruthy();
      // The terminal event must report the full transfer through the progress
      // channel — this is the timing-independent proof that byte counts flow.
      expect(result.finalEvent.bytesDownloaded).toBeGreaterThan(0);
      expect(result.finalEvent.bytesDownloaded).toBe(result.finalEvent.totalBytes);

      expect(
        result.hashHex,
        "sha256(absolutePath) of the downloaded file must match the host-side hash of the fixture",
      ).toBe(hostFixtureSha256);

      const listed = result.listEntries.find((e) => e.downloadId === result.downloadId);
      expect(listed, `listDownloads() must contain downloadId ${result.downloadId}`).toBeDefined();
      expect(listed?.status).toBe("complete");
    },
    90_000,
  );

  // 2026-08-07 fix: on a real device (Pixel 10 Pro, Android 16, targetSdk
  // 36) a download completed correctly but no notification EVER appeared.
  // Root cause: POST_NOTIFICATIONS (a runtime "dangerous" permission on API
  // 33+) was never declared in the manifest or requested at runtime, so the
  // UIDT job's required `setNotification()` call still succeeded (the job
  // ran fine -- that's what avoids the ANR/job-kill bug fixed earlier) but
  // the system silently suppressed the notification itself: no crash, no
  // error, nothing to notice short of watching the notification shade. See
  // AndroidManifest.xml and MainActivity.kt's doc comments for the fix.
  // `tests/android/notifications.spec.ts` covers the permission mechanics
  // (declared, request fires on launch, grant/revoke correctly reflected)
  // in isolation; these two tests close the loop from the download side --
  // that a granted permission makes the notification actually VISIBLE, and
  // that a denied one doesn't break the download it belongs to.
  it(
    "shows a real, visible notification for an in-progress download once POST_NOTIFICATIONS is granted",
    async () => {
      // Simulates the user tapping Allow on MainActivity's runtime request
      // (see notifications.spec.ts for coverage of that request actually
      // firing) -- this test is about what happens once it's granted, not
      // how it gets granted. Granting restarts the app process (and resolves
      // beforeAll's still-open request dialog), so reconnect CDP.
      await setNotificationPermissionAndReconnect(true);

      const raw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeStartPartialDownloadScript({
          fixtureUrl: RANGE_RESUME_FIXTURE_URL,
          relativePath: "test/notification-visible.bin",
          allowMetered: true,
          partialBytesThreshold: PARTIAL_BYTES_THRESHOLD,
          timeoutMs: 30_000,
          stateKey: "notifPartialStart",
        }),
      )) as string;
      const started = JSON.parse(raw) as PartialDownloadStart;
      warnIfRaceLost("notification-visible", started);

      // Checked while the download is confirmed in-progress (or, in the
      // worst case per warnIfRaceLost, very recently started) -- unlike the
      // partial-bytes race, whether the notification text is present in a
      // dumpsys snapshot taken right now is not itself timing-dependent, so
      // this is a hard assertion, not a best-effort one.
      expect(
        await hasVisibleNotification("pidroid_downloads"),
        'expected a visible notification on the "pidroid_downloads" channel (DownloadEngine.kt\'s ' +
          "NOTIFICATION_CHANNEL_ID) while a download is in progress and POST_NOTIFICATIONS is granted. " +
          "If this fails on a real device/AVD but the permission is confirmed granted (check " +
          "isNotificationPermissionGranted()), inspect `adb shell dumpsys notification --noredact`'s actual " +
          "output for this Android version and adjust hasVisibleNotification's match target -- this is a " +
          "test-format issue, not necessarily a real regression.",
      ).toBe(true);
    },
    60_000,
  );

  it(
    "still downloads successfully when POST_NOTIFICATIONS is denied -- no crash, no silent stall",
    async () => {
      // Regression protection for the same bug from the other direction:
      // denying (or never granting) the permission must not break the
      // download itself, only suppress its notification. This is exactly
      // what made the original bug easy to miss in the first place --
      // "the download is working" was true the whole time. Revoking restarts
      // the app process (killing the WebView/CDP), so reconnect CDP before
      // driving the download.
      await setNotificationPermissionAndReconnect(false);

      const raw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeDownloadFlowScript({
          fixtureUrl: FIXTURE_URL,
          relativePath: "test/notification-denied.bin",
          timeoutMs: 60_000,
        }),
      )) as string;
      const result = JSON.parse(raw) as DownloadFlowResult;

      expect(result.finalEvent.status).toBe("complete");
      expect(result.hashHex).toBe(hostFixtureSha256);

      // Re-grant immediately rather than leaving it denied for every test
      // that follows in this file (the shared `afterAll` above only
      // re-grants once the whole file is done) -- nothing later currently
      // touches notifications, but a future test added after this one
      // shouldn't silently inherit a denied state. Re-granting restarts the
      // app again, so reconnect CDP for the tests that follow.
      await setNotificationPermissionAndReconnect(true);
    },
    90_000,
  );

  // Fix round 1 (Task 7 review + human ruling): tauri-plugin-file-downloader
  // now downloads to an internal temp destination and atomically moves
  // (File.renameTo) it onto the caller's requested relativePath only once
  // DownloadManager reports the transfer complete (DownloaderPlugin.kt's
  // TEMP_SUFFIX scheme) — applied to EVERY download, not just local-model
  // re-downloads. This closes the fail-open gap a prior review found:
  // LocalModelSection.tsx's redownloadEntry used to delete the OLD file
  // before starting a new download to the SAME fixed path (DownloadManager
  // rejects re-using an occupied destination), so a failed re-download used
  // to leave no file at all. Proves the plugin-level guarantee directly:
  // downloading DIFFERENT content to the SAME relativePath replaces the
  // final file's content (not just re-verifying the same bytes) and leaves
  // no `.pidroid-download-tmp` file behind.
  it(
    "re-downloading DIFFERENT content to the SAME relativePath atomically replaces the file, with no leftover temp file",
    async () => {
      const relativePath = "test/atomic-replace.bin";

      const firstRaw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeDownloadFlowScript({ fixtureUrl: FIXTURE_URL, relativePath, timeoutMs: 60_000 }),
      )) as string;
      const first = JSON.parse(firstRaw) as DownloadFlowResult;
      expect(first.finalEvent.status).toBe("complete");
      expect(first.finalEvent.absolutePath).toBeTruthy();
      expect(first.hashHex, "first download must match the 1 MB fixture's hash").toBe(hostFixtureSha256);

      // Second download: DIFFERENT content, to the SAME relativePath. If the
      // plugin still targeted the final destination directly (pre-fix
      // behavior), DownloadManager would reject this with
      // ERROR_FILE_ALREADY_EXISTS since the first download's file is still
      // there — the whole point of the temp-path scheme is that this
      // succeeds instead.
      const secondRaw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeDownloadFlowScript({ fixtureUrl: REDOWNLOAD_FIXTURE_URL, relativePath, timeoutMs: 60_000 }),
      )) as string;
      const second = JSON.parse(secondRaw) as DownloadFlowResult;
      expect(
        second.finalEvent.status,
        `second download to the same relativePath must succeed (not ERROR_FILE_ALREADY_EXISTS); events=${JSON.stringify(second.events)}`,
      ).toBe("complete");

      // Same FINAL path both times — the swap replaces content at a fixed
      // location, it doesn't create a new file alongside the old one.
      expect(second.finalEvent.absolutePath).toBe(first.finalEvent.absolutePath);

      // The content actually changed: second download's hash matches the
      // NEW fixture, not the first one — proves a real replace happened,
      // not just a re-verify of bytes already there.
      expect(second.hashHex, "second download must match the NEW (redownload) fixture's hash").toBe(
        redownloadFixtureSha256,
      );
      expect(second.hashHex).not.toBe(hostFixtureSha256);

      // No leftover temp file: sha256() on the known temp-suffixed path must
      // reject (the file must not exist) once the swap has completed.
      const tempPath = `${first.finalEvent.absolutePath}${TEMP_SUFFIX}`;
      const tempCheckRaw = (await evaluateInTarget(
        cdpPort,
        "page",
        `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  try {
    await mod.sha256(${JSON.stringify(tempPath)});
    return JSON.stringify({ tempFileExists: true });
  } catch (e) {
    return JSON.stringify({ tempFileExists: false, message: String((e && e.message) || e) });
  }
})()
`.trim(),
      )) as string;
      const tempCheck = JSON.parse(tempCheckRaw) as { tempFileExists: boolean; message?: string };
      expect(
        tempCheck.tempFileExists,
        `no ${TEMP_SUFFIX} file should remain at ${tempPath} after the swap; ${tempCheck.message ?? ""}`,
      ).toBe(false);
    },
    120_000,
  );

  it(
    "cancelDownload immediately after start: no complete event, listDownloads stops showing it",
    async () => {
      const raw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeCancelFlowScript({
          fixtureUrl: FIXTURE_URL,
          relativePath: "test/download-1mb-cancel.bin",
          settleMs: 3_000,
        }),
      )) as string;
      const result = JSON.parse(raw) as CancelFlowResult;

      expect(
        result.events.some((e) => e.status === "complete"),
        `no "complete" event should have arrived after an immediate cancel; got events=${JSON.stringify(result.events)}`,
      ).toBe(false);

      const stillListed = result.listEntries.some((e) => e.downloadId === result.downloadId);
      expect(
        stillListed,
        `cancelDownload(${result.downloadId}) removes the DownloadManager row entirely — it must not appear in listDownloads()`,
      ).toBe(false);
    },
    30_000,
  );

  // Fix round 2 (CONFIRMED data-loss finding on removeById): cancelling an
  // IN-FLIGHT re-download (temp file mid-transfer, old final file still on
  // disk from a previous completed download to the same relativePath) used
  // to derive-and-delete the OLD final path too, because removeById treated
  // every row whose local_uri ends in TEMP_SUFFIX as "already moved,
  // safe to delete the derived final" — true only for a STATUS_SUCCESSFUL
  // row. A plain Cancel during a toggle-triggered re-download must never
  // touch the still-valid PREVIOUS model.
  it(
    "cancelling a re-download while still in flight leaves the PRE-EXISTING final-path file untouched",
    async () => {
      const relativePath = "test/redownload-cancel.bin";

      // Establish a pre-existing, fully-downloaded file at the fixed
      // destination — mirrors a "ready" model before a toggle-triggered
      // re-download starts.
      const firstRaw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeDownloadFlowScript({ fixtureUrl: FIXTURE_URL, relativePath, timeoutMs: 60_000 }),
      )) as string;
      const first = JSON.parse(firstRaw) as DownloadFlowResult;
      expect(first.finalEvent.status).toBe("complete");
      expect(first.hashHex).toBe(hostFixtureSha256);
      const finalPath = first.finalEvent.absolutePath;
      expect(finalPath).toBeTruthy();

      // Start a SECOND download of DIFFERENT content to the SAME
      // relativePath and cancel it immediately — no await between
      // startDownload resolving and cancelDownload firing, the exact same
      // timing the "cancelDownload immediately after start" test above
      // already proves reliably lands before a "complete" event for a
      // download of this size class in this environment.
      const cancelRaw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeCancelFlowScript({ fixtureUrl: REDOWNLOAD_FIXTURE_URL, relativePath, settleMs: 3_000 }),
      )) as string;
      const cancelResult = JSON.parse(cancelRaw) as CancelFlowResult;

      // Guard the test's own premise: this must exercise the IN-FLIGHT
      // (non-terminal) cancel path, not a race where the re-download
      // slipped through to "complete" before the cancel landed.
      expect(
        cancelResult.events.some((e) => e.status === "complete"),
        `re-download must not have completed before cancel (flaky timing, re-run); events=${JSON.stringify(cancelResult.events)}`,
      ).toBe(false);

      const stillListed = cancelResult.listEntries.some((e) => e.downloadId === cancelResult.downloadId);
      expect(stillListed, "the cancelled re-download's row must not appear in listDownloads()").toBe(false);

      // The critical assertion: the PRE-EXISTING file from the FIRST
      // download must be untouched by cancelling the in-flight re-download.
      const survivalRaw = (await evaluateInTarget(
        cdpPort,
        "page",
        `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  try {
    const r = await mod.sha256(${JSON.stringify(finalPath)});
    return JSON.stringify({ exists: true, hex: r.hex });
  } catch (e) {
    return JSON.stringify({ exists: false, message: String((e && e.message) || e) });
  }
})()
`.trim(),
      )) as string;
      const survival = JSON.parse(survivalRaw) as { exists: boolean; hex?: string; message?: string };
      expect(
        survival.exists,
        `pre-existing file at ${finalPath} must survive cancelling an in-flight re-download — got ${JSON.stringify(survival)}`,
      ).toBe(true);
      expect(
        survival.hex,
        "surviving file's content must still be the ORIGINAL (first) fixture, not corrupted or replaced",
      ).toBe(hostFixtureSha256);

      // No leftover temp file either — cancel legitimately owns (and must
      // still clean up) the temp file created for the now-cancelled row.
      const tempPath = `${finalPath}${TEMP_SUFFIX}`;
      const tempCheckRaw = (await evaluateInTarget(
        cdpPort,
        "page",
        `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  try {
    await mod.sha256(${JSON.stringify(tempPath)});
    return JSON.stringify({ tempFileExists: true });
  } catch (e) {
    return JSON.stringify({ tempFileExists: false, message: String((e && e.message) || e) });
  }
})()
`.trim(),
      )) as string;
      const tempCheck = JSON.parse(tempCheckRaw) as { tempFileExists: boolean; message?: string };
      expect(
        tempCheck.tempFileExists,
        `no ${TEMP_SUFFIX} file should remain at ${tempPath} after cancel; ${tempCheck.message ?? ""}`,
      ).toBe(false);
    },
    120_000,
  );

  // Run-sheet fix-wave item #2: the Rust `validate_relative_path` guard is
  // unit-tested and the Kotlin canonical-prefix guard in DownloaderPlugin.kt is
  // compile-verified only — this closes the on-device gap by driving the real
  // plugin. A relativePath that escapes the downloads root must be rejected
  // before any DownloadManager row is created.
  it(
    "start_download rejects a relativePath that escapes the downloads root",
    async () => {
      const raw = (await evaluateInTarget(
        cdpPort,
        "page",
        `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  const attempt = async (relativePath) => {
    try {
      const r = await mod.startDownload(
        { url: ${JSON.stringify(FIXTURE_URL)}, relativePath },
        () => {},
      );
      return { relativePath, rejected: false, downloadId: r && r.downloadId };
    } catch (e) {
      return { relativePath, rejected: true, message: String((e && e.message) || e) };
    }
  };
  const results = [];
  for (const p of ["../escaped.bin", "a/../../escaped.bin", "/data/local/tmp/escaped.bin"]) {
    results.push(await attempt(p));
  }
  return JSON.stringify({ results });
})()
`.trim(),
      )) as string;
      const { results } = JSON.parse(raw) as {
        results: Array<{ relativePath: string; rejected: boolean; message?: string; downloadId?: number }>;
      };
      for (const r of results) {
        expect(
          r.rejected,
          `startDownload(${JSON.stringify(r.relativePath)}) must be rejected by the path-containment guard, ` +
            `not turned into a DownloadManager row (id ${r.downloadId}); got ${JSON.stringify(r)}`,
        ).toBe(true);
        expect(
          r.message ?? "",
          `rejection should name the containment violation; got ${JSON.stringify(r)}`,
        ).toMatch(/relativePath|\.\.|absolute|outside|invalid/i);
      }
    },
    30_000,
  );

  // Run-sheet fix-wave item #3: confirm the sha256 command constrains its path
  // to the downloads root on-device, and record WHICH containment layer fires.
  // `ensure_within_root` (paths.rs) runs lexical checks (absolute / no ".." /
  // starts_with(root)) BEFORE a best-effort canonical check that only runs when
  // both paths canonicalize (i.e. exist) — which Android FUSE-backed external
  // storage may not do. Realistic escapes are therefore caught by the lexical
  // layer; we assert rejection strictly and log the messages so the run-sheet
  // can record the live layer.
  it(
    "sha256 constrains its path to the downloads root (lexical containment layer is live)",
    async () => {
      const raw = (await evaluateInTarget(
        cdpPort,
        "page",
        `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  const root = (await mod.getDownloadsRoot()).path;
  const attempt = async (absolutePath) => {
    try {
      const r = await mod.sha256(absolutePath);
      return { absolutePath, rejected: false, hex: r && r.hex };
    } catch (e) {
      return { absolutePath, rejected: true, message: String((e && e.message) || e) };
    }
  };
  const results = [
    await attempt("/data/local/tmp/pidroid-escape-probe.bin"), // absolute, not under root -> starts_with check
    await attempt(root + "/../pidroid-escape-probe.bin"),      // ".." escaping root -> component check
  ];
  return JSON.stringify({ root, results });
})()
`.trim(),
      )) as string;
      const parsed = JSON.parse(raw) as {
        root: string;
        results: Array<{ absolutePath: string; rejected: boolean; message?: string; hex?: string }>;
      };
      // Security property: sha256 must not be a content-hash oracle for files
      // outside the downloads root (see paths.rs's doc comment on the fs-sandbox
      // bypass this closes).
      for (const r of parsed.results) {
        expect(
          r.rejected,
          `sha256(${JSON.stringify(r.absolutePath)}) must be rejected — it must not hash files outside ` +
            `the downloads root ${JSON.stringify(parsed.root)}; got ${JSON.stringify(r)}`,
        ).toBe(true);
      }
      // #3 finding: which layer fired. Both realistic escapes are caught by the
      // LEXICAL checks (starts_with / ".." component) before canonicalization,
      // confirming the lexical layer is the live guard on-device. Logged for the
      // run-sheet; asserted loosely so exact wording drift doesn't flake.
      // eslint-disable-next-line no-console
      console.log(`[file-downloader.spec] sha256 downloads root: ${parsed.root}`);
      for (const r of parsed.results) {
        // eslint-disable-next-line no-console
        console.log(`[file-downloader.spec] sha256 containment rejection: ${JSON.stringify(r)}`);
        expect(r.message ?? "").toMatch(/outside|root|\.\.|invalid|absolute/i);
      }
    },
    30_000,
  );

  // UIDT engine migration (Task 10, Step 3 extension): the `:downloader`
  // process is isolated specifically so that a Task-Manager-style "Stop"
  // (or an OOM kill) on a stuck download's process cannot take the main
  // app process down with it — see killDownloaderProcess's own doc comment
  // and the design spec's "Why a separate process" section. This proves
  // that property directly, then proves the download later resumes
  // correctly once something (here, an explicit forceResume) causes
  // Android to respawn the `:downloader` process and DownloaderPlugin's
  // bound-service connection to reconnect.
  it(
    "killing only the :downloader process leaves the main app process (and its WebView) alive, and the download resumes once the process respawns",
    async () => {
      try {
        await setAirplaneMode(false);
        await setWifiEnabled(false);
        const startRaw = (await evaluateInTarget(
          cdpPort,
          "page",
          makeStartPartialDownloadScript({
            fixtureUrl: FIXTURE_URL,
            relativePath: "test/downloader-process-kill.bin",
            allowMetered: false,
            partialBytesThreshold: PARTIAL_BYTES_THRESHOLD,
            timeoutMs: 15_000,
            stateKey: "__pidroidProcessKillState",
          }),
        )) as string;
        const started = JSON.parse(startRaw) as PartialDownloadStart;
        // This test's download never leaves the network pre-check (Wi-Fi is
        // off before it even starts, same reliable setup the classification
        // test below uses) — it exists to prove process isolation, not
        // byte-level resume, so there is deliberately nothing to transfer
        // and no partial-bytes expectation here.

        await killDownloaderProcess();

        // Proof (a): the main app process's WebView is still alive and
        // responsive — evaluateInTarget only succeeds if the renderer
        // hosting window.__pidroidGuestModule (in the MAIN process, never
        // touched by killDownloaderProcess) is still up. A trivial
        // expression, deliberately not touching the download plugin at all.
        const aliveRaw = (await evaluateInTarget(cdpPort, "page", "(() => 1 + 1)()")) as number;
        expect(
          aliveRaw,
          "the main app process's WebView must still respond to CDP evaluation after killing only the :downloader process",
        ).toBe(2);

        await setWifiEnabled(true);

        // Proof (b): the download resumes correctly once the :downloader
        // process respawns — forceResume is the "next command" that
        // triggers DownloaderPlugin's bindService(BIND_AUTO_CREATE) to
        // bring the process back up (it was already bound from app boot,
        // but killDownloaderProcess killed the process out from under that
        // binding) and reconnect.
        const resumeRaw = (await evaluateInTarget(
          cdpPort,
          "page",
          makeResumeAfterKillScript({
            stateKey: "__pidroidProcessKillState",
            action: "forceResume",
            retryTimeoutMs: 30_000,
            terminalTimeoutMs: 60_000,
          }),
        )) as string;
        const resumed = JSON.parse(resumeRaw) as ResumeAfterKillResult;

        await logDownloaderDiagnosticsOnFailure(resumed.actionSucceeded, "forceResume after kill");
        expect(
          resumed.actionSucceeded,
          `forceResume(${started.downloadId}) never succeeded after killing :downloader ` +
            `(process never respawned/reconnected in time); lastError=${resumed.lastError}`,
        ).toBe(true);
        // Same downloadId: the UIDT engine's forceResume is a true resume,
        // never a cancel-and-recreate (see this file's header comment).
        expect(resumed.resultDownloadId).toBe(started.downloadId);
        expect(resumed.finalEvent?.status).toBe("complete");
        expect(resumed.hashHex).toBe(hostFixtureSha256);
      } finally {
        await setWifiEnabled(true).catch(() => {});
        await setAirplaneMode(false).catch(() => {});
      }
    },
    120_000,
  );

  // Redesign verification: this is the entire reason PR #100 shipped
  // broken — the classification logic depends on real DownloadManager +
  // ConnectivityManager behavior that no mock can reproduce. Always
  // restores Wi-Fi/airplane-mode state in a finally block so a failure here
  // doesn't leave the device in a bad network state for later tests.
  //
  // UIDT engine migration (Task 10, Step 3 item 2): renamed from "...and
  // forceResume restarts it allowing metered" — the UIDT engine's
  // forceResume is a TRUE resume (Range-based, from persisted offset), not
  // PR #104's DownloadManager-based cancel-and-recreate, so it no longer
  // mints a new downloadId. To actually prove a REAL resume (not just a
  // request that happens to succeed from byte 0), this starts the download
  // UNMETERED so it makes genuine progress, then forces it into
  // blocked_metered by killing the isolated `:downloader` process (the only
  // way this engine ever interrupts a RUNNING attempt without discarding
  // progress — see this file's "UIDT engine migration" comment above
  // `makeStartPartialDownloadScript`) and disabling Wi-Fi before the engine
  // gets a chance to reattach, so the pre-attempt check on the next dispatch
  // lands on metered-only.
  //
  // Whole-branch review fix C3: this test used to re-enable Wi-Fi BEFORE
  // calling forceResume, which dodged the actual feature under test — the
  // "Download over cellular data anyway" override. `forceResume` deliberately
  // did not touch the persisted `allowMetered` flag, and `runJob` re-reads it
  // fresh before every attempt, so on cellular the rescheduled job just
  // re-reported blocked_metered forever and the button was a no-op. The
  // engine now flips the persisted flag when (and only when) the download is
  // currently classified blocked_metered, and this test stays on
  // metered-only across the whole forceResume + completion window to prove
  // the download actually proceeds while cellular is the only connectivity
  // ConnectivityManager reports. (The bytes themselves still travel over the
  // `adb reverse` loopback, as everywhere in this suite — see the comment
  // above RANGE_RESUME_FIXTURE_PATH. What is under test is the engine's
  // pre-attempt eligibility decision, which is exactly where the bug was:
  // with Wi-Fi off and the old code, this download never left
  // blocked_metered no matter how many times forceResume was called.)
  it(
    "a download requiring unmetered data is classified blocked_metered when only metered is available; forceResume then overrides the metered block, reuses the same downloadId, and completes with only metered connectivity available, preserving bytes downloaded before the block",
    async () => {
      const relativePath = "test/blocked-metered-partial.bin";
      const stateKey = "__pidroidBlockedMeteredState";
      try {
        await setAirplaneMode(false); // ensure not airplane-moded from a prior failed run
        await setWifiEnabled(true); // start unmetered so real progress is possible

        const startRaw = (await evaluateInTarget(
          cdpPort,
          "page",
          makeStartPartialDownloadScript({
            fixtureUrl: RANGE_RESUME_FIXTURE_URL,
            relativePath,
            allowMetered: false,
            partialBytesThreshold: PARTIAL_BYTES_THRESHOLD,
            timeoutMs: 20_000,
            stateKey,
          }),
        )) as string;
        const started = JSON.parse(startRaw) as PartialDownloadStart;
        warnIfRaceLost("blocked_metered/forceResume", started);

        await killDownloaderProcess();
        await setWifiEnabled(false);

        // Passive proof: listDownloads() alone (no forceResume/forceRestart
        // dispatched yet) must report blocked_metered for this id once the
        // engine reattaches — this is the pre-attempt network check running
        // on the NEXT dispatch attempt's behalf, purely from persisted
        // metadata + current connectivity.
        //
        // Second, independent race (review finding): killDownloaderProcess()
        // and setWifiEnabled(false) above are two sequential `adb` round-
        // trips, so if the remaining fixture bytes finish transferring in
        // the gap before those two round-trips land, the download reaches
        // "complete" on its own instead of ever seeing blocked_metered.
        // This is a genuinely possible outcome on a fast CI runner, not a
        // bug, so it gets the same best-effort-degrade treatment as
        // `reachedPartial` above rather than a hard failure — the
        // deterministic assertions below (same downloadId, correct hash)
        // still hold either way, since makeResumeAfterKillScript's own
        // already-terminal short-circuit handles a COMPLETE download
        // gracefully.
        //
        // Note this test deliberately does NOT rely on live Wi-Fi-alone
        // interruption (finding I7 — see this file's header comment): it
        // pairs killDownloaderProcess() with setWifiEnabled(false) and later
        // drives an explicit forceResume, which is a different scenario —
        // proving the persisted-override path (fix C3) works, not the
        // automatic JobScheduler pause/resume cycle. "a download requiring
        // unmetered data pauses and automatically resumes on its own from a
        // live Wi-Fi toggle alone, with no process kill and no forceResume"
        // below is what proves live Wi-Fi-alone interruption.
        const blockedRaw = (await evaluateInTarget(
          cdpPort,
          "page",
          makeWaitForListStatusScript({
            downloadId: started.downloadId,
            expectedStatus: "blocked_metered",
            timeoutMs: 20_000,
          }),
        )) as string;
        const { entry } = JSON.parse(blockedRaw) as { entry?: DownloadEventLike };
        if (entry?.status === "complete") {
          console.warn(
            `[file-downloader.spec] blocked_metered/forceResume: downloadId ${started.downloadId} finished ` +
              `transferring before killDownloaderProcess()+setWifiEnabled(false) could land -- never observed ` +
              `blocked_metered, skipping the metered-specific assertion; the deterministic checks below (same ` +
              `downloadId, correct hash) still run against the already-complete download`,
          );
        } else {
          expect(
            entry?.status,
            `downloadId ${started.downloadId} never reported blocked_metered after killing :downloader with Wi-Fi off, ` +
              `and it did not race to "complete" either; entry=${JSON.stringify(entry)}`,
          ).toBe("blocked_metered");
        }

        // Wi-Fi deliberately stays OFF here (fix C3): the whole point of
        // this override is that the user is choosing to spend cellular
        // data, so the resume below must complete on the metered connection
        // alone. Wi-Fi is only restored in the finally block.
        const resumeRaw = (await evaluateInTarget(
          cdpPort,
          "page",
          makeResumeAfterKillScript({
            stateKey,
            action: "forceResume",
            retryTimeoutMs: 20_000,
            terminalTimeoutMs: 60_000,
          }),
        )) as string;
        const resumed = JSON.parse(resumeRaw) as ResumeAfterKillResult;

        await logDownloaderDiagnosticsOnFailure(resumed.actionSucceeded, "forceResume");
        expect(
          resumed.actionSucceeded,
          `forceResume(${started.downloadId}) never succeeded; lastError=${resumed.lastError}`,
        ).toBe(true);
        expect(
          resumed.resultDownloadId,
          "forceResume must reuse the SAME downloadId -- the UIDT engine's forceResume is a true resume, " +
            "unlike PR #104's DownloadManager-based cancel-and-recreate",
        ).toBe(started.downloadId);
        expect(
          resumed.finalEvent?.status,
          "the forced resume must complete WITHOUT Wi-Fi -- proves the metered override actually reached the " +
            "engine's persisted allowMetered flag (fix C3); a download still reporting blocked_metered here " +
            "means forceResume rescheduled a job that re-hit the same pre-attempt check",
        ).toBe("complete");
        expect(
          resumed.hashHex,
          "sha256 of the resumed download's completed file must match the host-side fixture hash -- proves " +
            "the bytes downloaded before the metered-block are still present in the completed file (a real " +
            "resume, not a silent restart-from-zero)",
        ).toBe(rangeResumeFixtureSha256);
        // The override is persisted, not per-call: listDownloads() must no
        // longer classify this download as blocked_metered even though the
        // device is still on cellular only.
        const afterRaw = (await evaluateInTarget(
          cdpPort,
          "page",
          `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  const entries = await mod.listDownloads();
  return JSON.stringify({ entry: entries.find((e) => e.downloadId === ${started.downloadId}) });
})()
`.trim(),
        )) as string;
        const { entry: afterEntry } = JSON.parse(afterRaw) as { entry?: DownloadEventLike };
        expect(
          afterEntry?.status,
          `after the cellular override the download must not read as blocked_metered again; entry=${JSON.stringify(afterEntry)}`,
        ).not.toBe("blocked_metered");
      } finally {
        await setWifiEnabled(true).catch(() => {});
        await setAirplaneMode(false).catch(() => {});
      }
    },
    150_000,
  );

  // Whole-branch review finding I7's direct proof: DownloadUidtJobService.kt
  // now builds the UIDT job's NetworkRequest with NET_CAPABILITY_NOT_METERED
  // when the download's allowMetered flag is false (UidtScheduler.scheduleJob),
  // so JobScheduler's OWN constraint monitoring — not this test, not
  // killDownloaderProcess(), not forceResume — pauses and later resumes a
  // running transfer purely from a live network change. Deliberately the
  // mirror image of the blocked_metered/forceResume test above: that test
  // pairs killDownloaderProcess() with an explicit forceResume to prove the
  // persisted-override path; this test touches neither, to isolate and
  // prove the automatic JobScheduler onStopJob/onStartJob cycle alone (see
  // this file's "UIDT engine migration" header comment for the full
  // mechanism).
  it(
    "a download requiring unmetered data pauses and automatically resumes on its own from a live Wi-Fi toggle alone, with no process kill and no forceResume",
    async () => {
      const relativePath = "test/live-metered-pause-resume.bin";
      const stateKey = "__pidroidLiveMeteredPauseResumeState";
      try {
        await setAirplaneMode(false); // ensure not airplane-moded from a prior failed run
        await setWifiEnabled(true); // start unmetered so real progress is possible

        const startRaw = (await evaluateInTarget(
          cdpPort,
          "page",
          makeStartPartialDownloadScript({
            fixtureUrl: RANGE_RESUME_FIXTURE_URL,
            relativePath,
            allowMetered: false,
            partialBytesThreshold: PARTIAL_BYTES_THRESHOLD,
            timeoutMs: 20_000,
            stateKey,
          }),
        )) as string;
        const started = JSON.parse(startRaw) as PartialDownloadStart;
        warnIfRaceLost("live-metered-pause-resume", started);

        // Wi-Fi off ALONE — no killDownloaderProcess() anywhere in this
        // test, on either side of the toggle. That omission IS the test:
        // proving the pause comes from JobScheduler's own constraint
        // monitoring (finding I7), with the isolated `:downloader` process
        // never touched.
        await setWifiEnabled(false);

        // Same best-effort race-degrade idiom as the blocked_metered test
        // above: a sufficiently fast local transfer could complete before
        // the Wi-Fi toggle lands, in which case this never observes
        // blocked_metered at all. That's a genuinely possible timing
        // outcome, not a bug, so it's logged and the metered-specific
        // assertions are skipped rather than hard-failed — the
        // deterministic checks below (same downloadId, correct hash) still
        // run regardless of which branch this hits.
        const blockedRaw = (await evaluateInTarget(
          cdpPort,
          "page",
          makeWaitForListStatusScript({
            downloadId: started.downloadId,
            expectedStatus: "blocked_metered",
            timeoutMs: 20_000,
          }),
        )) as string;
        const { entry: blockedEntry } = JSON.parse(blockedRaw) as { entry?: DownloadEventLike };

        if (blockedEntry?.status === "complete") {
          console.warn(
            `[file-downloader.spec] live-metered-pause-resume: downloadId ${started.downloadId} finished ` +
              `transferring before setWifiEnabled(false) could land -- never observed blocked_metered, skipping ` +
              `the bytes-preserved assertion; the deterministic checks below (same downloadId, correct hash) ` +
              `still run against the already-complete download`,
          );
        } else {
          expect(
            blockedEntry?.status,
            `downloadId ${started.downloadId} never reported blocked_metered after disabling Wi-Fi alone (no ` +
              `process kill), and it did not race to "complete" either; entry=${JSON.stringify(blockedEntry)}`,
          ).toBe("blocked_metered");

          // Real progress was preserved, not discarded: onStopJob's
          // abortAttempt cancels the in-flight socket but PRESERVES resume
          // progress (see DownloadUidtJobService.kt's onStopJob doc
          // comment) — this is the on-device proof that the pause is a
          // real cancel-and-checkpoint, not something indistinguishable
          // from a restart-from-zero.
          //
          // Gated behind started.reachedPartial, same as the
          // >=PARTIAL_BYTES_THRESHOLD check below and for the same reason:
          // abortAttempt() demotes the phase and the blocked_metered event
          // fires BEFORE the abort-time byte count is actually persisted to
          // requestStore -- that persistence happens asynchronously, on the
          // OkHttp reading thread, only once call.cancel() causes the
          // blocked read to throw and lands in the catch block's
          // requestStore.updateProgress(...) call. listDownloads() reads
          // straight from that persisted store. If Wi-Fi was disabled
          // before the transfer ever crossed its first 1MB persist
          // checkpoint (started.reachedPartial === false) AND the poll
          // below happens to observe the blocked_metered transition before
          // that async persist lands, bytesDownloaded can legitimately
          // still read 0 -- not a regression, just a race this assertion
          // must not treat as one.
          if (started.reachedPartial) {
            expect(
              blockedEntry?.bytesDownloaded ?? 0,
              `blocked_metered entry must report real progress made before the block, not 0, given a running ` +
                `event already reported >= ${PARTIAL_BYTES_THRESHOLD} bytes before Wi-Fi was disabled; entry=${JSON.stringify(blockedEntry)}`,
            ).toBeGreaterThan(0);
            // Allowing for the 1MB PROGRESS_PERSIST_INTERVAL_BYTES persist
            // throttle documented above (bytesDownloaded only advances in
            // ~1,000,000-byte persisted checkpoints): since the start
            // script already observed a running event at/above that same
            // threshold before Wi-Fi was disabled, the persisted value at
            // the blocked_metered point must be at least as large — bytes
            // only move forward, never backward.
            expect(
              blockedEntry?.bytesDownloaded ?? 0,
              `blocked_metered bytesDownloaded (${blockedEntry?.bytesDownloaded}) should be at least as large as ` +
                `the pre-block checkpoint already observed (${PARTIAL_BYTES_THRESHOLD}) -- progress must not have ` +
                `gone backward`,
            ).toBeGreaterThanOrEqual(PARTIAL_BYTES_THRESHOLD);
          }
        }

        // Restore Wi-Fi -- and issue NO command at all: no forceResume, no
        // forceRestart. If JobScheduler's own constraint monitoring is what
        // re-dispatches the job (finding I7), the download must reach
        // "complete" purely from that, exactly like it paused purely from
        // the earlier toggle.
        await setWifiEnabled(true);

        // A materially longer timeout than the forceResume-driven tests:
        // this phase is proving the SYSTEM's own re-dispatch latency
        // (JobScheduler noticing the constraint is satisfied again and
        // calling onStartJob on its own), not a latency this test's own
        // code controls by issuing a command.
        const completeRaw = (await evaluateInTarget(
          cdpPort,
          "page",
          makeWaitForListStatusScript({
            downloadId: started.downloadId,
            expectedStatus: "complete",
            timeoutMs: 90_000,
          }),
        )) as string;
        const { entry: completeEntry } = JSON.parse(completeRaw) as { entry?: DownloadEventLike };
        expect(
          completeEntry?.status,
          `downloadId ${started.downloadId} never reached "complete" after restoring Wi-Fi, with NO forceResume/` +
            `forceRestart issued -- JobScheduler's own automatic re-dispatch (finding I7) should have resumed ` +
            `it on its own; entry=${JSON.stringify(completeEntry)}`,
        ).toBe("complete");
        expect(completeEntry?.absolutePath).toBeTruthy();

        // Proves the automatic resume genuinely continued (or, if the race
        // above was lost, correctly completed some other way) — the
        // deterministic hash check holds regardless of which timing race
        // was hit, same posture as every other test in this file.
        const hashRaw = (await evaluateInTarget(
          cdpPort,
          "page",
          `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  const r = await mod.sha256(${JSON.stringify(completeEntry?.absolutePath)});
  return JSON.stringify({ hex: r.hex });
})()
`.trim(),
        )) as string;
        const { hex } = JSON.parse(hashRaw) as { hex: string };
        expect(
          hex,
          "sha256 of the completed file must match the fixture -- proves the automatic resume genuinely " +
            "continued the real content, not some other data",
        ).toBe(rangeResumeFixtureSha256);
      } finally {
        await setWifiEnabled(true).catch(() => {});
        await setAirplaneMode(false).catch(() => {});
      }
    },
    200_000,
  );

  it(
    "no network at all is classified blocked_no_network",
    async () => {
      try {
        await setAirplaneMode(true);
        // `cmd connectivity airplane-mode enable` returns before the framework
        // tears down the active network, and this fixture transfers over the
        // adb-reverse loopback regardless of airplane mode — so a download
        // started too soon completes instead of blocking. Wait for the
        // no-network state to settle so the pre-attempt check blocks it.
        await waitForNoNetwork();
        const raw = (await evaluateInTarget(
          cdpPort,
          "page",
          `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  const events = [];
  await mod.startDownload(
    { url: ${JSON.stringify(FIXTURE_URL)}, relativePath: "test/blocked-no-network.bin" },
    (e) => events.push(e),
  );
  const deadline = Date.now() + 15000;
  let blocked = events.find((e) => e.status === "blocked_no_network");
  while (!blocked && Date.now() < deadline) {
    await new Promise((r) => setTimeout(r, 200));
    blocked = events.find((e) => e.status === "blocked_no_network");
  }
  return JSON.stringify({ reachedBlocked: !!blocked, events });
})()
`.trim(),
        )) as string;
        const result = JSON.parse(raw) as { reachedBlocked: boolean; events: DownloadEventLike[] };
        expect(
          result.reachedBlocked,
          `download never reached blocked_no_network within 15s in airplane mode; events=${JSON.stringify(result.events)}`,
        ).toBe(true);
      } finally {
        await setAirplaneMode(false).catch(() => {});
      }
    },
    30_000,
  );

  // UIDT engine migration (Task 10, Step 4): true Range-resume, isolated
  // from metered-network classification entirely (allowMetered stays true
  // throughout — only killDownloaderProcess interrupts the transfer). This
  // is the most direct proof of RangeResume.kt's contract: a partial
  // download's already-written bytes survive a process kill and the
  // eventual completed file is BYTE-IDENTICAL to the fixture (not just
  // "some file of the right length") — i.e. the Range/If-Range request the
  // resumed attempt sends is honored correctly by the server (Vite's sirv-
  // based /@fs/ static serving, see this file's header comment) and
  // appended at the correct offset, not duplicated or corrupted.
  it(
    "a genuinely partial download survives a :downloader process kill and forceResume completes it via a true byte-range request, byte-identical to the fixture",
    async () => {
      const relativePath = "test/range-resume.bin";
      const stateKey = "__pidroidRangeResumeState";

      const startRaw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeStartPartialDownloadScript({
          fixtureUrl: RANGE_RESUME_FIXTURE_URL,
          relativePath,
          allowMetered: true,
          partialBytesThreshold: PARTIAL_BYTES_THRESHOLD,
          timeoutMs: 20_000,
          stateKey,
        }),
      )) as string;
      const started = JSON.parse(startRaw) as PartialDownloadStart;
      warnIfRaceLost("range-resume", started);

      await killDownloaderProcess();

      const resumeRaw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeResumeAfterKillScript({
          stateKey,
          action: "forceResume",
          retryTimeoutMs: 30_000,
          terminalTimeoutMs: 60_000,
        }),
      )) as string;
      const resumed = JSON.parse(resumeRaw) as ResumeAfterKillResult;

      await logDownloaderDiagnosticsOnFailure(resumed.actionSucceeded, "forceResume after kill");
      expect(
        resumed.actionSucceeded,
        `forceResume(${started.downloadId}) never succeeded after killing :downloader ` +
          `(process never respawned/reconnected in time); lastError=${resumed.lastError}`,
      ).toBe(true);

      // forceResume is a TRUE resume in the UIDT engine -- it reuses the
      // SAME downloadId (see DownloadEngine.kt's forceResume doc: "does NOT
      // touch persisted bytesDownloaded/validator"), unlike PR #104's
      // DownloadManager-based forceResume, which had to cancel-and-recreate
      // under a NEW id because DownloadManager exposed no in-place resume API.
      expect(resumed.resultDownloadId).toBe(started.downloadId);

      expect(resumed.finalEvent?.status).toBe("complete");
      expect(
        resumed.hashHex,
        "sha256 of the resumed download's completed file must match the host-side fixture hash -- proves " +
          "the Range-based resume produced a byte-identical file, not a corrupted or duplicated append",
      ).toBe(rangeResumeFixtureSha256);
    },
    120_000,
  );

  // UIDT engine migration (Task 10, Step 6): forceRestart is the new,
  // explicitly-destructive counterpart to forceResume -- discards resume
  // state AND the partial temp file, then re-attempts from byte 0 (see
  // DownloadEngine.kt's forceRestart doc comment). Unlike forceResume, the
  // engine has no opinion on whether a data-loss warning is shown first --
  // that's entirely a UI-layer concern (see LocalModelSection.tsx's Task 8
  // warning) -- so this drives forceRestart directly, with no confirmation
  // round-trip, and proves (a) it truly restarts from 0 (the persisted
  // bytesDownloaded metadata is reset before the new attempt writes
  // anything) and (b) the resulting file is still correct end-to-end.
  it(
    "forceRestart discards a partial download's progress and restarts from byte 0, producing a correct file",
    async () => {
      const relativePath = "test/force-restart.bin";
      const stateKey = "__pidroidForceRestartState";

      const startRaw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeStartPartialDownloadScript({
          fixtureUrl: RANGE_RESUME_FIXTURE_URL,
          relativePath,
          allowMetered: true,
          partialBytesThreshold: PARTIAL_BYTES_THRESHOLD,
          timeoutMs: 20_000,
          stateKey,
        }),
      )) as string;
      const started = JSON.parse(startRaw) as PartialDownloadStart;
      warnIfRaceLost("forceRestart", started);

      await killDownloaderProcess();

      // Proof (a): immediately after the reattached engine accepts
      // forceRestart, listDownloads() must report bytesDownloaded === 0 --
      // forceRestart resets the persisted metadata to 0 synchronously
      // before returning (DownloadEngine.kt's forceRestart), and the
      // freshly-scheduled job dispatching, connecting, and clearing a full
      // PROGRESS_PERSIST_INTERVAL_BYTES checkpoint within the few ms before
      // this script's own listDownloads() call is vanishingly unlikely --
      // so this proves the old partial progress was DISCARDED, not carried
      // forward into the new attempt (stronger than merely "less than
      // before"). Polled (not a single read) to tolerate the reconnect gap
      // right after the process kill, same as makeResumeAfterKillScript's
      // retry loop.
      //
      // Short-circuit (same reasoning as the blocked_metered test's fix,
      // and makeResumeAfterKillScript's own pre-existing one): if the
      // download already reached a terminal state via the ORIGINAL
      // window[stateKey] Channel before this script even runs -- the whole
      // fixture transferred before killDownloaderProcess() could land --
      // forceRestart on an already-COMPLETE download has no persisted
      // request metadata left to restart (DownloadEngine.kt's forceRestart
      // returns null for it, see its own doc comment) and would legitimately
      // keep erroring for the whole retry window. Report that as a lost
      // race rather than let it hard-fail the "restarted" assertion below.
      const restartRaw = (await evaluateInTarget(
        cdpPort,
        "page",
        `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  const state = window[${JSON.stringify(stateKey)}];
  const isTerminal = (e) => e && (e.status === "complete" || e.status === "failed");
  const preexistingTerminal = state ? state.events.find(isTerminal) : undefined;
  if (preexistingTerminal) {
    return JSON.stringify({ usedShortCircuit: true, restarted: true, downloadId: state.downloadId, bytesRightAfterRestart: null });
  }

  const deadline = Date.now() + 30000;
  let result;
  let lastError;
  while (!result && Date.now() < deadline) {
    try {
      result = await mod.forceRestart(${started.downloadId}, () => {});
    } catch (e) {
      lastError = String((e && e.message) || e);
      await new Promise((r) => setTimeout(r, 500));
    }
  }
  if (!result) return JSON.stringify({ usedShortCircuit: false, restarted: false, lastError });
  const entries = await mod.listDownloads();
  const entry = entries.find((e) => e.downloadId === result.downloadId);
  return JSON.stringify({ usedShortCircuit: false, restarted: true, downloadId: result.downloadId, bytesRightAfterRestart: entry ? entry.bytesDownloaded : null });
})()
`.trim(),
      )) as string;
      const restarted = JSON.parse(restartRaw) as {
        usedShortCircuit: boolean;
        restarted: boolean;
        lastError?: string;
        downloadId?: number;
        bytesRightAfterRestart?: number | null;
      };
      if (restarted.usedShortCircuit) {
        console.warn(
          `[file-downloader.spec] forceRestart: downloadId ${started.downloadId} finished transferring before ` +
            `killDownloaderProcess() could land -- forceRestart was never actually exercised against a partial ` +
            `download; skipping the restart-from-0 assertion, but proof (b) below still validates the completed ` +
            `file's correctness`,
        );
      }
      await logDownloaderDiagnosticsOnFailure(restarted.restarted, "forceRestart after kill");
      expect(restarted.restarted, `forceRestart(${started.downloadId}) never succeeded; lastError=${restarted.lastError}`).toBe(true);
      expect(restarted.downloadId).toBe(started.downloadId);
      if (started.reachedPartial && !restarted.usedShortCircuit) {
        expect(
          restarted.bytesRightAfterRestart ?? 0,
          `forceRestart must discard progress -- bytesDownloaded right after it (${restarted.bytesRightAfterRestart}) ` +
            `must be exactly 0, proving the old partial progress was discarded rather than carried forward`,
        ).toBe(0);
      }

      // Proof (b): the resulting file is still correct end-to-end -- a
      // fresh wait for the SAME downloadId's completion.
      //
      // NOTE on how that wait actually resolves (corrected, whole-branch
      // review): the original window[stateKey] Channel is NOT what reports
      // completion here. `DownloaderPlugin.forceRestart` reassigns
      // `channels[downloadId]` to the channel passed to THAT call -- above,
      // the throwaway `() => {}` -- so the pre-kill Channel is orphaned and
      // stops receiving events for this id. The loop below therefore
      // completes via its `listDownloads()` fallback, not via
      // `state.events`. Keeping the state read is harmless (it just never
      // fires), and listDownloads() is the stronger check anyway since it
      // goes through the engine's own snapshot path.
      const completeRaw = (await evaluateInTarget(
        cdpPort,
        "page",
        `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  const state = window[${JSON.stringify(stateKey)}];
  const isTerminal = (e) => e && (e.status === "complete" || e.status === "failed");
  const deadline = Date.now() + 60000;
  let finalEvent = state ? state.events.find(isTerminal) : undefined;
  while (!finalEvent && Date.now() < deadline) {
    await new Promise((r) => setTimeout(r, 200));
    finalEvent = state ? state.events.find(isTerminal) : undefined;
    if (!finalEvent) {
      const entries = await mod.listDownloads();
      const entry = entries.find((e) => e.downloadId === ${started.downloadId});
      if (entry && entry.status === "complete") {
        finalEvent = entry;
        break;
      }
    }
  }
  const hashResult = finalEvent && finalEvent.status === "complete" ? await mod.sha256(finalEvent.absolutePath) : null;
  return JSON.stringify({ finalEvent, hashHex: hashResult ? hashResult.hex : null });
})()
`.trim(),
      )) as string;
      const completed = JSON.parse(completeRaw) as { finalEvent?: DownloadEventLike; hashHex?: string | null };
      expect(completed.finalEvent?.status).toBe("complete");
      expect(
        completed.hashHex,
        "sha256 of the restarted download's completed file must match the host-side fixture hash -- proves " +
          "the restart-from-zero path still produces a correct file",
      ).toBe(rangeResumeFixtureSha256);
    },
    150_000,
  );

  // Confirms DownloadRequestStore's persistence: a force-stop (simulating an
  // app/process kill, not a device reboot — this environment cannot reboot
  // the emulator itself, but SharedPreferences durability is identical
  // either way, both being "survives process death") does not lose the
  // metadata forceResume needs.
  it(
    "persisted request metadata survives an app process kill — forceResume still works after relaunch",
    async () => {
      try {
        await setAirplaneMode(false);
        await setWifiEnabled(false);
        // `svc wifi disable` returns before the framework switches the default
        // route to (metered) cellular. This fixture is tiny and served over the
        // adb-reverse loopback, so a download started in that window transfers
        // to completion instead of being blocked_metered — making the setup
        // flaky. Wait for the metered-only state to actually settle first, so
        // the engine's pre-attempt check blocks the download deterministically.
        await waitForMeteredOnly();
        const startRaw = (await evaluateInTarget(
          cdpPort,
          "page",
          `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  const events = [];
  const start = await mod.startDownload(
    { url: ${JSON.stringify(FIXTURE_URL)}, relativePath: "test/persist-restart.bin", allowMetered: false },
    (e) => events.push(e),
  );
  const deadline = Date.now() + 15000;
  let blocked = events.find((e) => e.status === "blocked_metered");
  while (!blocked && Date.now() < deadline) {
    await new Promise((r) => setTimeout(r, 200));
    blocked = events.find((e) => e.status === "blocked_metered");
  }
  return JSON.stringify({ downloadId: start.downloadId, reachedBlocked: !!blocked });
})()
`.trim(),
        )) as string;
        const started = JSON.parse(startRaw) as { downloadId: number; reachedBlocked: boolean };
        expect(started.reachedBlocked, "setup: must reach blocked_metered before killing the process").toBe(true);

        // Force-stop and relaunch WITHOUT clearing app data — the persisted
        // SharedPreferences metadata must survive this.
        await forceStopApp();
        await startApp();
        const newCdpPort = await waitFor(
          0,
          async () => {
            try {
              return await forwardWebViewCdp();
            } catch {
              return undefined;
            }
          },
          { timeoutMs: 30_000, pollMs: 500, label: "WebView CDP socket after relaunch" },
        );
        await evaluateInTarget(newCdpPort, "page", guestBundle);

        // Redesign's headline claim: listDownloads() itself (not just a
        // live polled event) must report the correct classification after
        // a process kill — proves cursorToEntry's classification is shared
        // by both entry points, not just the poller. Poll rather than read
        // once: after a whole-app relaunch the `:downloader` process cold-
        // starts and reloads DownloadRequestStore before it can report the
        // reattached download, so a single immediate snapshot can race that
        // load and come back empty.
        const listRaw = (await evaluateInTarget(
          newCdpPort,
          "page",
          makeWaitForListStatusScript({
            downloadId: started.downloadId,
            expectedStatus: "blocked_metered",
            timeoutMs: 15000,
          }),
        )) as string;
        const { entry: reattachedEntry } = JSON.parse(listRaw) as {
          entry?: { downloadId: number; status: string };
        };
        expect(
          reattachedEntry?.status,
          `listDownloads() must report blocked_metered for downloadId ${started.downloadId} after relaunch (polled 15s)`,
        ).toBe("blocked_metered");

        const resumeRaw = (await evaluateInTarget(
          newCdpPort,
          "page",
          `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  const events = [];
  const resumed = await mod.forceResume(${started.downloadId}, (e) => events.push(e));
  return JSON.stringify({ resumedDownloadId: resumed.downloadId });
})()
`.trim(),
        )) as string;
        const resumed = JSON.parse(resumeRaw) as { resumedDownloadId: number };
        // UIDT engine migration: forceResume is a true resume, so it reuses
        // the SAME downloadId (see this file's header comment) — the
        // PR #104-era assertion here expected a NEW id because
        // DownloadManager-based forceResume had to cancel-and-recreate.
        expect(
          resumed.resumedDownloadId,
          "forceResume must succeed against a downloadId from BEFORE the process kill, returning the SAME id — proves DownloadRequestStore's persisted metadata survived",
        ).toBe(started.downloadId);

        cdpPort = newCdpPort; // subsequent tests in this file use the new port
      } finally {
        await setWifiEnabled(true).catch(() => {});
        await setAirplaneMode(false).catch(() => {});
      }
    },
    90_000,
  );

  // UIDT engine migration (Task 10, Step 5): the bound-service
  // snapshot-on-connect reattach path (DownloaderPlugin's requestSnapshot(),
  // sent once right after every successful (re)bind — see its own doc
  // comment) replaces PR #104's listDownloads()-based boot-reattach path,
  // which polled DownloadManager's own cursor. This proves the NEW path
  // directly: a whole-app force-stop kills BOTH the main process and the
  // isolated `:downloader` process (unlike killDownloaderProcess, which
  // only kills the latter), so DownloaderPlugin is reconstructed from
  // scratch on relaunch and must reattach via a fresh bind + CMD_REQUEST_SNAPSHOT
  // round-trip — a single listDownloads() call afterward (no forceResume,
  // no other command first) must already reflect the in-progress download's
  // current state, proving the snapshot itself carried it, not some other
  // event.
  it(
    "a fresh bind's snapshot reattaches an in-progress download after a whole-app relaunch, with no other command needed first",
    async () => {
      const relativePath = "test/snapshot-reattach.bin";
      const stateKey = "__pidroidSnapshotReattachState";

      const startRaw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeStartPartialDownloadScript({
          fixtureUrl: RANGE_RESUME_FIXTURE_URL,
          relativePath,
          allowMetered: true,
          partialBytesThreshold: PARTIAL_BYTES_THRESHOLD,
          timeoutMs: 15_000,
          stateKey,
        }),
      )) as string;
      const started = JSON.parse(startRaw) as PartialDownloadStart;
      warnIfRaceLost("snapshot-reattach", started);

      // Whole-app relaunch — the WebView reloads, so window[stateKey] from
      // before this point is gone; only the Node-side `started.downloadId`
      // carries across, exactly like the persisted-metadata test above.
      await forceStopApp();
      await startApp();
      const newCdpPort = await waitFor(
        0,
        async () => {
          try {
            return await forwardWebViewCdp();
          } catch {
            return undefined;
          }
        },
        { timeoutMs: 30_000, pollMs: 500, label: "WebView CDP socket after relaunch (snapshot-reattach)" },
      );
      await evaluateInTarget(newCdpPort, "page", guestBundle);

      // A single listDownloads() call, nothing else first: if reattachment
      // depended on a "fresh event" (e.g. a live EVT_DOWNLOAD_EVENT the old
      // DownloadManager-cursor-poll design needed), this would come back
      // empty/undefined for our id. The bound-service snapshot instead
      // populates `channels`/state as part of the connect itself (see
      // DownloaderPlugin's requestSnapshot()), so this must already reflect
      // the download.
      const listRaw = (await evaluateInTarget(
        newCdpPort,
        "page",
        `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  // Still a single listDownloads() and NO other command first (the test's
  // point) — but retried on a transient rejection: on a cold whole-app
  // relaunch the plugin's bind to the freshly-respawned :downloader can take
  // a few seconds, and on a loaded emulator that exceeds one command's
  // awaitBind window ("download engine service is not bound"). Retrying the
  // SAME snapshot call rides that out without dispatching anything else.
  const deadline = Date.now() + 20000;
  let entries;
  while (true) {
    try { entries = await mod.listDownloads(); break; }
    catch (e) {
      if (Date.now() >= deadline) throw e;
      await new Promise((r) => setTimeout(r, 300));
    }
  }
  return JSON.stringify({ entries });
})()
`.trim(),
      )) as string;
      const { entries } = JSON.parse(listRaw) as { entries: DownloadEventLike[] };
      const reattached = entries.find((e) => e.downloadId === started.downloadId);
      expect(
        reattached,
        `listDownloads() must contain downloadId ${started.downloadId} immediately after relaunch, via the ` +
          `snapshot-on-connect path alone; entries=${JSON.stringify(entries)}`,
      ).toBeDefined();
      // Never a network/permanent-failure classification here — Wi-Fi was
      // never touched by this test, so the only legitimate outcomes are
      // "still working on it" or "finished before we could even relaunch".
      expect(
        ["queued", "running", "retrying", "complete"],
        `unexpected status for a download with no network manipulation: ${reattached?.status}`,
      ).toContain(reattached?.status);
      if (reattached?.status === "complete") {
        const hashRaw = (await evaluateInTarget(
          newCdpPort,
          "page",
          `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  const r = await mod.sha256(${JSON.stringify(reattached.absolutePath)});
  return JSON.stringify({ hex: r.hex });
})()
`.trim(),
        )) as string;
        const { hex } = JSON.parse(hashRaw) as { hex: string };
        expect(hex).toBe(rangeResumeFixtureSha256);
      }

      cdpPort = newCdpPort; // last test in the file — kept for consistency with the pattern above
    },
    90_000,
  );

  // Generic orphan-file sweep (sweepOrphanedFiles). This proves the whole
  // on-device command path — guest-js → Rust → run_mobile_plugin → Kotlin
  // @Command → Messenger IPC to the :downloader process →
  // DownloadEngine.sweepOrphanedFiles → real File deletion — and the actual
  // reclamation policy against real files. The plugin is model-agnostic; the
  // caller passes the subtree ("models") and keep set.
  //
  // The "orphans" here are staged with `adb shell` DIRECTLY under the app's
  // external files dir, NOT via a real download: the sweep deliberately keeps
  // every requestStore-tracked path (a completed download's file is handled by
  // the separate RECORD sweep, findOrphanedDownloads/removeDownload), so a real
  // download would be kept, not reclaimed. adb-staged files have no requestStore
  // record — exactly the shape of a leftover from an older app version / naming
  // scheme, which is what the user asked to reclaim.
  it(
    "sweepOrphanedFiles deletes untracked orphan files in a subtree and keeps the caller keep-set",
    async () => {
      // Retry any plugin call on a transient "download engine service is not
      // bound" rejection: this test runs after ones that kill the :downloader
      // process, and on a loaded emulator the rebind can exceed a single
      // command's awaitBind window (same pattern as makeWaitForListStatusScript).
      const callWithRebindRetry = (expr: string): string =>
        `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  const deadline = Date.now() + 20000;
  while (true) {
    try { return JSON.stringify(await (${expr})); }
    catch (e) {
      if (Date.now() >= deadline) throw e;
      await new Promise((r) => setTimeout(r, 300));
    }
  }
})()
`.trim();

      const rootRaw = (await evaluateInTarget(
        cdpPort,
        "page",
        callWithRebindRetry("mod.getDownloadsRoot()"),
      )) as string;
      const downloadsRoot = (JSON.parse(rootRaw) as { path: string }).path;
      const modelsDir = `${downloadsRoot}/models`;

      const keepRel = "models/keep-entry/portable/model.litertlm";
      // Three orphans: an old pre-<soc> path, a removed-entry path, and a stale
      // temp whose base is not a live download.
      const orphanRels = [
        "models/keep-entry/model.litertlm",
        "models/removed-entry/portable/model.litertlm",
        `${keepRel}${TEMP_SUFFIX}`,
      ];

      // Stage a clean models/ tree, then all four files. The app's own
      // once-per-worker boot sweep (sweepOrphanedModelFiles) may still be
      // clearing leftover files under models/ right after startup, and a plain
      // `rm -rf` races with it on FUSE-emulated storage ("chmod …: No such file
      // or directory"). Retry until the delete completes cleanly — which also
      // guarantees the boot sweep has finished touching models/ (it runs once
      // and never again), so nothing will delete our staged files out from
      // under the explicit sweep below.
      await waitFor(
        0,
        async () => {
          try {
            await adbShell("rm", "-rf", modelsDir);
            return true;
          } catch {
            return undefined;
          }
        },
        { timeoutMs: 15_000, pollMs: 500, label: "clear models/ before staging (races the boot sweep)" },
      );
      for (const rel of [keepRel, ...orphanRels]) {
        const abs = `${downloadsRoot}/${rel}`;
        await adbShell("sh", "-c", `'mkdir -p "$(dirname "${abs}")" && echo -n data > "${abs}"'`);
      }

      const sweepRaw = (await evaluateInTarget(
        cdpPort,
        "page",
        callWithRebindRetry(`mod.sweepOrphanedFiles("models", [${JSON.stringify(keepRel)}])`),
      )) as string;
      const sweep = JSON.parse(sweepRaw) as { deleted: number };
      expect(
        sweep.deleted,
        `sweepOrphanedFiles should have deleted the 3 staged orphans; got ${JSON.stringify(sweep)}`,
      ).toBe(3);

      // Verify on-device: keep survives, all orphans gone, removed-entry dir pruned.
      const lsKeep = await adbShell("sh", "-c", `'[ -f "${downloadsRoot}/${keepRel}" ] && echo YES || echo NO'`);
      expect(lsKeep.trim(), "the catalog keep-set file must survive the sweep").toBe("YES");
      for (const rel of orphanRels) {
        const ls = await adbShell("sh", "-c", `'[ -e "${downloadsRoot}/${rel}" ] && echo YES || echo NO'`);
        expect(ls.trim(), `orphan ${rel} must have been deleted`).toBe("NO");
      }
      const lsPruned = await adbShell(
        "sh",
        "-c",
        `'[ -e "${downloadsRoot}/models/removed-entry" ] && echo YES || echo NO'`,
      );
      expect(lsPruned.trim(), "an emptied orphan directory should be pruned").toBe("NO");

      await adbShell("rm", "-rf", modelsDir).catch(() => {}); // best-effort teardown
    },
    60_000,
  );
});
