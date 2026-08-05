// Provisioning an on-device LLM model file by DOWNLOADING it through the app's
// own `tauri-plugin-file-downloader`, rather than pushing it with adb.
//
// WHY THIS EXISTS AT ALL (read before "simplifying" this back to an adb push):
// getting the model onto the device used to be a bespoke `adb push`, with a
// `run-as <pkg> cp` fallback, straight into the app's
// `Android/data/<pkg>/files/...` directory. Both halves turned out to be
// unreliable on the nightly CI emulator (google_apis x86_64, API 36):
//   - a direct `adb push` reports SUCCESS while writing through a
//     scoped-storage view that the app's own per-process FUSE mount never
//     observes — the root cause of the "Model file not found" streak that
//     started 2026-07-27, and a failure mode that is invisible locally;
//   - `adb shell run-as <pkg>` cannot even traverse into `/storage/emulated` on
//     that image (`mkdir: '/storage/emulated': Permission denied`) — `run-as`
//     grants the app's UID, not its mount namespace.
// So neither half can reliably place a file the app can read. Downloading
// instead sidesteps all of it: it is the app's OWN process writing the file,
// through its OWN mount namespace, via Android `DownloadManager` — the exact
// path `file-downloader.spec.ts` already proves reliable every night.
// PR #103 moved the LiteRT-LM spec across; the llama.cpp spec followed.
//
// SHARED, NOT DUPLICATED, per spec: the download script and its verification
// are entirely engine-agnostic (they drive the file-downloader plugin's
// guest-js, which knows nothing about LiteRT-LM or llama.cpp), and the whole
// point of the conversion is that BOTH specs provision the same proven way. Two
// hand-maintained copies of a page-context script that `tsc` cannot type-check
// (see makeDownloadModelScript's own note) is exactly the shape that drifts
// silently. `tests/android/helpers/` is where this repo already keeps
// hand-rolled Android-spec helpers of this kind (see `guest-module.ts`, which
// this builds directly on).
//
// The two engines' models still land in SEPARATE on-device subdirectories —
// that separation lives in the caller's `relativePath` (global-setup.ts's
// `modelRelativePath` / `modelRelativePathLlama`), not here, so a run that
// provisions both never has one engine's artifact collide with the other's.

import { resolve } from "node:path";
import { evaluateInTarget } from "./emulator";
import { bundleGuestModule } from "./guest-module";

/** tauri-plugin-file-downloader's guest-js entry, bundled and injected
 * alongside whatever OTHER guest module a spec already put in the page. */
export const DOWNLOADER_GUEST_JS_PATH = resolve(
  process.cwd(),
  "src-tauri/plugins/tauri-plugin-file-downloader/guest-js/index.ts",
);

/** Its own page global, distinct from GUEST_MODULE_GLOBAL, so injecting it
 * never clobbers the local-llm plugin's guest-js (see bundleGuestModule's
 * `globalName` parameter). */
export const DOWNLOADER_MODULE_GLOBAL = "window.__pidroidDownloaderModule";

/**
 * Page-context script: downloads the model via the REAL
 * tauri-plugin-file-downloader plugin and returns its on-device
 * `absolutePath` plus an on-device sha256, so the caller can verify the bytes
 * that actually landed against the host-side hash — belt-and-suspenders, using
 * the plugin's own `sha256` command (the same one file-downloader.spec.ts
 * already trusts) rather than an ad hoc adb one.
 *
 * TYPE-CHECKING TRAP: everything inside this template literal is eval'd in the
 * device's page context and is NEVER seen by `tsc`. The names used here —
 * `startDownload({url, relativePath}, onEvent)` resolving to `{downloadId}`,
 * the `DownloadEvent`'s `status`/`absolutePath` fields, and
 * `sha256(absolutePath)` resolving to `{hex}` — are verified by hand against
 * `src-tauri/plugins/tauri-plugin-file-downloader/guest-js/index.ts`. Re-check
 * them by eye on every edit; the compiler will not catch a typo.
 */
export function makeDownloadModelScript(opts: {
  url: string;
  relativePath: string;
  timeoutMs: number;
}): string {
  return `
(async () => {
  const mod = ${DOWNLOADER_MODULE_GLOBAL};
  const events = [];
  // Awaited (not fire-and-forget) so an invoke-level rejection — a rejected
  // containment check on relativePath, a DownloadManager refusal — surfaces
  // here as a clear throw instead of as a silent "no terminal event" timeout
  // below. The resolved {downloadId} is not needed: the Channel callback
  // already carries every event this script waits on.
  await mod.startDownload(
    { url: ${JSON.stringify(opts.url)}, relativePath: ${JSON.stringify(opts.relativePath)} },
    (e) => events.push(e),
  );
  const isTerminal = (e) => e && (e.status === "complete" || e.status === "failed");
  const deadline = Date.now() + ${opts.timeoutMs};
  let finalEvent = events.find(isTerminal);
  while (!finalEvent && Date.now() < deadline) {
    await new Promise((r) => setTimeout(r, 200));
    finalEvent = events.find(isTerminal);
  }
  if (!finalEvent) {
    throw new Error(
      "model download did not reach a terminal status within ${opts.timeoutMs}ms. events=" + JSON.stringify(events),
    );
  }
  if (finalEvent.status !== "complete") {
    throw new Error("model download failed: " + JSON.stringify(finalEvent));
  }
  const hashResult = await mod.sha256(finalEvent.absolutePath);
  return JSON.stringify({ absolutePath: finalEvent.absolutePath, sha256: hashResult.hex });
})()
`.trim();
}

/**
 * Bundles + injects the downloader guest-js, downloads the model into the
 * app's downloads root at `relativePath`, verifies the on-device sha256
 * against `expectedSha256`, and returns the on-device absolute path to pass to
 * `loadModel({modelPath})`.
 *
 * ORDERING CONTRACT (both specs depend on it): call this from the spec's own
 * `beforeAll`, AFTER `clearAppData()` and AFTER `startApp()`. `pm clear` wipes
 * the app's external app-specific directory (`Android/data/<pkg>/...`) exactly
 * as it wipes `app_data_dir`, so a model provisioned before it would be
 * silently deleted out from under the spec; and the download runs through the
 * app's own Tauri IPC, which does not exist until the app is running.
 */
export async function provisionModelByDownload(
  cdpPort: number,
  opts: { url: string; relativePath: string; expectedSha256: string; timeoutMs: number },
): Promise<string> {
  const downloaderBundle = await bundleGuestModule(
    DOWNLOADER_GUEST_JS_PATH,
    DOWNLOADER_MODULE_GLOBAL,
  );
  await evaluateInTarget(cdpPort, "page", downloaderBundle);

  const raw = (await evaluateInTarget(
    cdpPort,
    "page",
    makeDownloadModelScript({
      url: opts.url,
      relativePath: opts.relativePath,
      timeoutMs: opts.timeoutMs,
    }),
  )) as string;
  const downloaded = JSON.parse(raw) as { absolutePath: string; sha256: string };

  if (downloaded.sha256 !== opts.expectedSha256) {
    throw new Error(
      `model downloaded to ${downloaded.absolutePath} but its on-device sha256 ` +
        `(${downloaded.sha256}) does not match the cached host file's sha256 ` +
        `(${opts.expectedSha256}) — corrupted download or a stale fixture symlink`,
    );
  }
  return downloaded.absolutePath;
}
