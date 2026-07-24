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
import { DOWNLOAD_FIXTURE_PATH } from "./global-setup";

const GUEST_JS_PATH = resolve(
  process.cwd(),
  "src-tauri/plugins/tauri-plugin-file-downloader/guest-js/index.ts",
);
const GUEST_JS_URL = `/@fs${GUEST_JS_PATH}`;
const FIXTURE_URL = `http://localhost:1420/@fs${DOWNLOAD_FIXTURE_PATH}`;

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
  guestJsUrl: string;
  fixtureUrl: string;
  relativePath: string;
  timeoutMs: number;
}): string {
  return `
(async () => {
  const mod = await import(${JSON.stringify(opts.guestJsUrl)});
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
  guestJsUrl: string;
  fixtureUrl: string;
  relativePath: string;
  settleMs: number;
}): string {
  return `
(async () => {
  const mod = await import(${JSON.stringify(opts.guestJsUrl)});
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
          guestJsUrl: GUEST_JS_URL,
          fixtureUrl: FIXTURE_URL,
          relativePath: "test/download-1mb.bin",
          timeoutMs: 60_000,
        }),
      )) as string;
      const result = JSON.parse(raw) as DownloadFlowResult;

      expect(
        result.hasRunningWithBytes,
        `expected at least one "running" event with bytesDownloaded > 0; got events=${JSON.stringify(result.events)}`,
      ).toBe(true);

      expect(result.finalEvent.status).toBe("complete");
      expect(result.finalEvent.absolutePath).toBeTruthy();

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
          guestJsUrl: GUEST_JS_URL,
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
});
