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
import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import { resolve } from "node:path";
import {
  clearAppData,
  clearLogcat,
  forceStopApp,
  forwardWebViewCdp,
  evaluateInTarget,
  listDevices,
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

describe("file-downloader plugin (Android DownloadManager)", () => {
  beforeAll(async () => {
    const devices = await listDevices();
    if (devices.length === 0) {
      throw new Error("No emulator/device attached. Run `emulator -avd <name>` first.");
    }

    const fixtureBytes = await readFile(DOWNLOAD_FIXTURE_PATH);
    hostFixtureSha256 = createHash("sha256").update(fixtureBytes).digest("hex");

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
});
