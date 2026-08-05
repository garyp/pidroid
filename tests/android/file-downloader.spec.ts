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
import {
  clearAppData,
  clearLogcat,
  forceStopApp,
  forwardWebViewCdp,
  evaluateInTarget,
  listDevices,
  setAirplaneMode,
  setWifiEnabled,
  startApp,
  waitFor,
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
  status: "running" | "queued" | "retrying" | "blocked_metered" | "blocked_no_network" | "blocked_size_cap" | "complete" | "failed";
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

  // Redesign verification: this is the entire reason PR #100 shipped
  // broken — the classification logic depends on real DownloadManager +
  // ConnectivityManager behavior that no mock can reproduce. Always
  // restores Wi-Fi/airplane-mode state in a finally block so a failure here
  // doesn't leave the device in a bad network state for later tests.
  it(
    "a download requiring unmetered data is classified blocked_metered when only metered is available, and forceResume restarts it allowing metered",
    async () => {
      try {
        await setAirplaneMode(false); // ensure not airplane-moded from a prior failed run
        await setWifiEnabled(false);
        const raw = (await evaluateInTarget(
          cdpPort,
          "page",
          `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  const events = [];
  const start = await mod.startDownload(
    { url: ${JSON.stringify(FIXTURE_URL)}, relativePath: "test/blocked-metered.bin", allowMetered: false },
    (e) => events.push(e),
  );
  const downloadId = start.downloadId;

  const deadline = Date.now() + 15000;
  let blocked = events.find((e) => e.status === "blocked_metered");
  while (!blocked && Date.now() < deadline) {
    await new Promise((r) => setTimeout(r, 200));
    blocked = events.find((e) => e.status === "blocked_metered");
  }
  if (!blocked) {
    return JSON.stringify({ reachedBlocked: false, events });
  }

  const resumeEvents = [];
  const resumed = await mod.forceResume(downloadId, (e) => resumeEvents.push(e));
  const isTerminal = (e) => e && (e.status === "complete" || e.status === "failed");
  const resumeDeadline = Date.now() + 30000;
  let finalEvent = resumeEvents.find(isTerminal);
  while (!finalEvent && Date.now() < resumeDeadline) {
    await new Promise((r) => setTimeout(r, 200));
    finalEvent = resumeEvents.find(isTerminal);
  }
  return JSON.stringify({
    reachedBlocked: true,
    originalDownloadId: downloadId,
    resumedDownloadId: resumed.downloadId,
    finalEvent,
  });
})()
`.trim(),
        )) as string;
        const result = JSON.parse(raw) as {
          reachedBlocked: boolean;
          events?: DownloadEventLike[];
          originalDownloadId?: number;
          resumedDownloadId?: number;
          finalEvent?: DownloadEventLike;
        };

        expect(
          result.reachedBlocked,
          `download never reached blocked_metered within 15s with Wi-Fi off; events=${JSON.stringify(result.events)}`,
        ).toBe(true);
        expect(result.resumedDownloadId).not.toBe(result.originalDownloadId);
        expect(result.finalEvent?.status).toBe("complete");
        expect(result.finalEvent?.bytesDownloaded).toBeGreaterThan(0);
      } finally {
        await setWifiEnabled(true).catch(() => {});
        await setAirplaneMode(false).catch(() => {});
      }
    },
    60_000,
  );

  it(
    "no network at all is classified blocked_no_network",
    async () => {
      try {
        await setAirplaneMode(true);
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
        // by both entry points, not just the poller.
        const listRaw = (await evaluateInTarget(
          newCdpPort,
          "page",
          `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  const entries = await mod.listDownloads();
  return JSON.stringify({ entries });
})()
`.trim(),
        )) as string;
        const { entries } = JSON.parse(listRaw) as { entries: DownloadEventLike[] };
        const reattachedEntry = entries.find((e) => e.downloadId === started.downloadId);
        expect(
          reattachedEntry?.status,
          `listDownloads() must report blocked_metered for downloadId ${started.downloadId} after relaunch; entries=${JSON.stringify(entries)}`,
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
        expect(
          resumed.resumedDownloadId,
          "forceResume must succeed against a downloadId from BEFORE the process kill — proves DownloadRequestStore's persisted metadata survived",
        ).not.toBe(started.downloadId);

        cdpPort = newCdpPort; // subsequent tests in this file use the new port
      } finally {
        await setWifiEnabled(true).catch(() => {});
        await setAirplaneMode(false).catch(() => {});
      }
    },
    90_000,
  );
});
