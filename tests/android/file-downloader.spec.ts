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
// request gets served as raw bytes).
//
// Cleartext check (brief step 3): the spec downloads from
// http://localhost:1420 (plain HTTP). DownloadManager enforces the
// *requesting app's* network security policy, not any policy of its own.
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
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import {
  adbBin,
  clearAppData,
  clearLogcat,
  dumpLogcat,
  forceStopApp,
  forwardWebViewCdp,
  evaluateInTarget,
  listDevices,
  startApp,
  waitFor,
} from "./helpers/emulator";
import { bundleGuestModule, GUEST_MODULE_GLOBAL } from "./helpers/guest-module";
import { DOWNLOAD_FIXTURE_PATH } from "./global-setup";

const exec = promisify(execFile);
async function adb(...args: string[]): Promise<string> {
  const { stdout } = await exec(adbBin(), args, { maxBuffer: 32 * 1024 * 1024 });
  return stdout;
}

/**
 * POST_NOTIFICATIONS (API 33+) gates whether ANY notification this app posts
 * is actually shown — including the file-downloader plugin's own download-
 * progress notification (see DownloaderPlugin.kt's postProgressNotification).
 * MainActivity requests it at runtime via a system dialog, which this
 * headless suite cannot click through, so grant it directly via `pm grant`
 * (the standard way to pre-grant a runtime permission for instrumented
 * tests). `.catch()`-wrapped: on API < 33 the permission isn't a runtime one
 * and `pm grant` errors ("not a changeable permission type"), which is fine
 * — the notification always shows unconditionally on those versions.
 */
async function grantNotificationPermission(): Promise<void> {
  await adb("shell", "pm", "grant", "app.pidroid", "android.permission.POST_NOTIFICATIONS").catch(
    () => undefined,
  );
}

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
  status: "running" | "paused" | "complete" | "failed";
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

let cdpPort = 0;
let hostFixtureSha256 = "";
let redownloadFixtureSha256 = "";

describe("file-downloader plugin (Android DownloadManager)", () => {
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

    await forceStopApp();
    await clearAppData();
    await clearLogcat();
    await grantNotificationPermission();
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

  // Regression test for: "the download progress notification doesn't do
  // anything when I tap on it". Root cause: DownloadManager's own
  // auto-generated notification has no public API to customize its tap
  // action, and tapping it while a download is running is a known dead end
  // on modern Android. DownloaderPlugin.kt now sets VISIBILITY_HIDDEN
  // (suppressing DownloadManager's own notification) and posts its own via
  // NotificationManager instead, with a content intent that opens the app.
  //
  // Actually tapping a notification from a headless CDP-driven suite isn't
  // practical (it lives in the system notification shade, outside any
  // WebView this suite can reach), so this verifies the two things fully
  // within reach: (1) our own notification — not DownloadManager's — is what
  // gets posted, evidenced by the plugin's `[pidroid:downloads]` logcat
  // marker (only reached once NotificationCompat.Builder + the tap
  // PendingIntent are built without throwing); and (2) it reflects the
  // caller-supplied title and both the "running" and terminal states.
  it(
    "posts PiDroid's own tappable notification (not DownloadManager's) with the caller's title",
    async () => {
      await clearLogcat();
      const relativePath = "test/download-1mb-notification.bin";
      const title = "T-notification-test-model";

      const raw = (await evaluateInTarget(
        cdpPort,
        "page",
        `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  const events = [];
  const start = await mod.startDownload(
    {
      url: ${JSON.stringify(FIXTURE_URL)},
      relativePath: ${JSON.stringify(relativePath)},
      title: ${JSON.stringify(title)},
      description: "Downloading…",
    },
    (e) => events.push(e),
  );
  const downloadId = start.downloadId;
  const isTerminal = (e) => e && (e.status === "complete" || e.status === "failed");
  const deadline = Date.now() + 60000;
  let finalEvent = events.find(isTerminal);
  while (!finalEvent && Date.now() < deadline) {
    await new Promise((r) => setTimeout(r, 200));
    finalEvent = events.find(isTerminal);
  }
  return JSON.stringify({ downloadId, finalEvent });
})()
`.trim(),
      )) as string;
      const { downloadId, finalEvent } = JSON.parse(raw) as {
        downloadId: number;
        finalEvent: DownloadEventLike | undefined;
      };

      expect(finalEvent?.status, `download must reach a terminal status; got ${raw}`).toBe("complete");

      const log = await dumpLogcat();
      const markerLines = log.split("\n").filter((l) => l.includes("[pidroid:downloads]"));
      console.log(
        `[file-downloader.spec] [pidroid:downloads] logcat lines:\n${markerLines.join("\n") || "(none)"}`,
      );

      const postedLines = markerLines.filter(
        (l) => l.includes("notification posted:") && l.includes(`id=${downloadId} `),
      );
      expect(
        postedLines.length,
        `expected at least one "[pidroid:downloads] notification posted" line for id=${downloadId}; ` +
          `logcat lines:\n${markerLines.join("\n")}`,
      ).toBeGreaterThan(0);

      // Every posted line for this download must carry the caller-supplied
      // title — proves this plugin's OWN notification (which knows the
      // title) was posted, not DownloadManager's suppressed one.
      for (const line of postedLines) {
        expect(line).toContain(`title=${title}`);
      }

      // The terminal ("complete") state must have been reflected too, not
      // just the initial "running" sample.
      expect(
        postedLines.some((l) => l.includes("status=complete")),
        `expected a "status=complete" notification update; got:\n${postedLines.join("\n")}`,
      ).toBe(true);

      // No "failed to post notification" warning — a caught exception would
      // mean the notification silently never appeared even though the
      // download itself succeeded.
      const failureLines = markerLines.filter((l) => l.includes("failed to post notification"));
      expect(failureLines, `no notification-posting failures expected; got:\n${failureLines.join("\n")}`).toEqual(
        [],
      );
    },
    90_000,
  );

  // Cancelling must dismiss this plugin's own notification too — otherwise a
  // stale "Downloading…" notification would sit in the shade forever for a
  // download the user explicitly cancelled.
  it(
    "cancelDownload dismisses this plugin's own notification",
    async () => {
      await clearLogcat();
      const relativePath = "test/download-1mb-notification-cancel.bin";

      const raw = (await evaluateInTarget(
        cdpPort,
        "page",
        `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  const events = [];
  const start = await mod.startDownload(
    { url: ${JSON.stringify(FIXTURE_URL)}, relativePath: ${JSON.stringify(relativePath)}, title: "T-cancel-notif" },
    (e) => events.push(e),
  );
  const downloadId = start.downloadId;
  // Give the watcher at least one 200ms poll tick to post the initial
  // notification before we cancel, so there is something to dismiss.
  await new Promise((r) => setTimeout(r, 300));
  await mod.cancelDownload(downloadId);
  await new Promise((r) => setTimeout(r, 1000));
  return JSON.stringify({ downloadId });
})()
`.trim(),
      )) as string;
      const { downloadId } = JSON.parse(raw) as { downloadId: number };

      const log = await dumpLogcat();
      const markerLines = log.split("\n").filter((l) => l.includes("[pidroid:downloads]"));
      // Trailing `\D` boundary (or end-of-line): avoids "id=1" incidentally
      // matching a line that actually says "id=15".
      const cancelledIdPattern = new RegExp(`notification cancelled: id=${downloadId}(\\D|$)`);
      const cancelledLines = markerLines.filter((l) => cancelledIdPattern.test(l));
      expect(
        cancelledLines.length,
        `expected a "[pidroid:downloads] notification cancelled" line for id=${downloadId}; ` +
          `logcat lines:\n${markerLines.join("\n")}`,
      ).toBeGreaterThan(0);
    },
    30_000,
  );
});
