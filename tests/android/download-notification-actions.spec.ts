// tauri-plugin-file-downloader — Android emulator acceptance spec for
// Task 8 of docs/superpowers/plans/2026-08-08-download-notification-actions.md.
//
// Everything else in this feature (Kotlin unit/Robolectric tests, wire
// plumbing, React UI, Playwright E2E) is covered elsewhere -- see the plan
// doc's Tasks 1-7. What none of those layers can prove is the one thing
// this file exists for: that a REAL tap on the notification's Pause/
// Resume/Cancel `Notification.Action` button actually reaches
// `DownloadActionReceiver` -> `DownloadEngine` via a real
// `PendingIntent` -> `BroadcastReceiver` delivery. Robolectric's shadow
// Notification objects are never posted to a real `NotificationManager` and
// have no real system notification shade to tap through; Playwright/CDP
// can drive the WebView but has no reach into system UI outside it at all.
//
// New `uiautomator dump`-based tap helpers live in helpers/emulator.ts
// (`tapNotificationAction`, `expandNotificationShade`, etc.) -- see that
// file's own doc comment for the full rationale and disclosed selector
// assumptions (this sandbox has no `/dev/kvm` and could not verify any of
// this against a real device -- see AGENTS.md and this task's own report).
//
// Structure mirrors file-downloader.spec.ts (page-script builder functions
// returning one JSON blob per `evaluateInTarget` round trip, guest-js
// bundled once via helpers/guest-module.ts and driven directly since this
// plugin has no UI surface) -- kept as a separate file rather than folded
// into that already-~2000-line file, since this suite additionally needs
// the uiautomator tap helpers and has a materially different flow (driving
// system notification UI, not just the guest-js API).

import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { resolve } from "node:path";
import {
  clearAppData,
  clearLogcat,
  collapseNotificationShade,
  forceStopApp,
  forwardWebViewCdp,
  evaluateInTarget,
  hasVisibleNotification,
  killDownloaderProcess,
  listDevices,
  setNotificationPermission,
  startApp,
  tapNotificationAction,
  waitFor,
} from "./helpers/emulator";
import { bundleGuestModule, GUEST_MODULE_GLOBAL } from "./helpers/guest-module";

const GUEST_JS_PATH = resolve(
  process.cwd(),
  "src-tauri/plugins/tauri-plugin-file-downloader/guest-js/index.ts",
);

// These tests must interact with a download's LIVE notification (expand the
// shade, uiautomator-dump, find + tap Pause/Resume/Cancel) before it finishes.
// A plain `@fs` fixture completes over the fast adb-reverse loopback in ~1-2s
// -- faster than that adb-round-trip-heavy sequence -- so its notification is
// already gone by the tap, and a bigger file doesn't help (the loopback just
// transfers it proportionally faster). So this uses vite.config.ts's
// `/test-fixtures/slow-download` endpoint, which STREAMS its body at a
// controlled rate: it reaches the 1 MB partial threshold in ~9s, stays running
// well past the tap, and still completes inside the Resume test's 60s poll.
// See that endpoint's doc comment for the query-param knobs.
const ACTIONS_FIXTURE_URL =
  "http://127.0.0.1:1420/test-fixtures/slow-download?bytes=3000000&chunkBytes=32768&chunkMs=300";

/** Matches DownloadEngine.kt's PROGRESS_PERSIST_INTERVAL_BYTES -- the
 * smallest bytesDownloaded value that could only have come from a real
 * mid-transfer persisted checkpoint (see file-downloader.spec.ts's own copy
 * of this constant/rationale). */
const PARTIAL_BYTES_THRESHOLD = 1_000_000;

interface DownloadEventLike {
  downloadId: number;
  status:
    | "running"
    | "queued"
    | "retrying"
    | "blocked_metered"
    | "blocked_no_network"
    | "paused"
    | "complete"
    | "failed";
  bytesDownloaded: number;
  totalBytes: number;
  reason?: string;
  absolutePath?: string;
}

interface PartialDownloadStart {
  downloadId: number;
  reachedPartial: boolean;
  bytesAtPartial: number;
  eventCount: number;
  alreadyTerminal: boolean;
}

/**
 * Starts a download and polls its own event stream (in-page) until a
 * "running" event reports at least `partialBytesThreshold` bytes, or
 * `timeoutMs` elapses. Stashes `{ downloadId, events }` on
 * `window[stateKey]` -- mirrors file-downloader.spec.ts's
 * `makeStartPartialDownloadScript` (kept as a local copy: these page-script
 * builders are spec-local by existing convention in this codebase, tightly
 * coupled to each file's own flow, not shared via helpers/emulator.ts).
 */
function makeStartPartialDownloadScript(opts: {
  fixtureUrl: string;
  relativePath: string;
  partialBytesThreshold: number;
  timeoutMs: number;
  stateKey: string;
}): string {
  return `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  const events = [];
  const start = await mod.startDownload(
    { url: ${JSON.stringify(opts.fixtureUrl)}, relativePath: ${JSON.stringify(opts.relativePath)}, allowMetered: true },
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

/** Best-effort, not a failure: a fast local transfer can outrun the poll
 * loop above before a mid-transfer checkpoint is observed -- see
 * file-downloader.spec.ts's identical `warnIfRaceLost` for the full
 * rationale. The deterministic status-transition assertions in each test
 * below hold regardless. */
function warnIfRaceLost(label: string, started: PartialDownloadStart): void {
  if (!started.reachedPartial) {
    console.warn(
      `[download-notification-actions.spec] ${label}: never observed a mid-transfer checkpoint ` +
        `>= ${PARTIAL_BYTES_THRESHOLD} bytes (eventCount=${started.eventCount}, alreadyTerminal=${started.alreadyTerminal}) ` +
        `-- the transfer likely completed (or nearly did) before this test's uiautomator tap could act on it`,
    );
  }
}

/** Polls `listDownloads()` until `downloadId` reports `expectedStatus`, or
 * `timeoutMs` elapses. Proves the tap's effect through the PASSIVE
 * snapshot/poll path, not just a live event. */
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
    const entries = await mod.listDownloads();
    entry = entries.find((e) => e.downloadId === ${opts.downloadId});
    if (entry && entry.status === ${JSON.stringify(opts.expectedStatus)}) break;
    await new Promise((r) => setTimeout(r, 300));
  }
  return JSON.stringify({ entry });
})()
`.trim();
}

/** Polls `listDownloads()` until `downloadId` is no longer present, or
 * `timeoutMs` elapses -- the "cancelled" shape: cancelDownload removes the
 * row entirely rather than reporting a terminal status for it (mirrors
 * file-downloader.spec.ts's cancel tests). */
function makeWaitForListGoneScript(opts: { downloadId: number; timeoutMs: number }): string {
  return `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  const deadline = Date.now() + ${opts.timeoutMs};
  let entry = { downloadId: ${opts.downloadId} };
  while (Date.now() < deadline) {
    const entries = await mod.listDownloads();
    entry = entries.find((e) => e.downloadId === ${opts.downloadId});
    if (!entry) break;
    await new Promise((r) => setTimeout(r, 300));
  }
  return JSON.stringify({ stillPresent: !!entry });
})()
`.trim();
}

/**
 * Samples `listDownloads()` `sampleCount` times, `intervalMs` apart, all
 * within ONE `evaluateInTarget` round trip (batched in-page, not driven
 * from Node) -- used for the boot-sweep-exclusion negative assertion: the
 * whole point is proving nothing changes over a window, and separate
 * Node-side CDP round trips would add their own jitter/latency to that
 * window without adding any real signal.
 */
function makeSampleStatusOverWindowScript(opts: {
  downloadId: number;
  sampleCount: number;
  intervalMs: number;
}): string {
  return `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  const samples = [];
  for (let i = 0; i < ${opts.sampleCount}; i++) {
    const entries = await mod.listDownloads();
    const entry = entries.find((e) => e.downloadId === ${opts.downloadId});
    samples.push(entry ? { status: entry.status, bytesDownloaded: entry.bytesDownloaded } : null);
    if (i < ${opts.sampleCount} - 1) await new Promise((r) => setTimeout(r, ${opts.intervalMs}));
  }
  return JSON.stringify({ samples });
})()
`.trim();
}

let cdpPort = 0;
let guestBundle = "";

/**
 * Stops any still-running download job left over from an earlier test, so this
 * test's fresh download is the only one competing for a notification action
 * button.
 *
 * Why it's needed: Android AUTO-GROUPS multiple notifications on the same
 * channel into a collapsed summary (whose children's action buttons don't
 * render), and — worse for Cancel — the Pause/Resume download's UIDT job can
 * keep running (foreground-service notification, with its OWN "Cancel" button)
 * even after that download has completed, so a bare tapNotificationAction
 * ("Cancel") could tap the wrong download's button. Killing the isolated
 * `:downloader` process stops that orphaned job; when the process respawns
 * (on this test's own startDownload) it re-seeds the finished download as
 * COMPLETE from completedPrefs, so it no longer carries a Pause/Cancel action.
 *
 * Deliberately kills ONLY the `:downloader` process, not the whole app
 * (`am force-stop`): a whole-app relaunch reloads the WebView, and re-injecting
 * the guest bundle then races Tauri's `__TAURI_INTERNALS__` setup (intermittent
 * "Cannot read properties of undefined (reading 'transformCallback')"). Killing
 * just `:downloader` leaves the main WebView — and the injected guest module —
 * untouched, so no CDP re-forward or re-injection is needed.
 */
async function stopLeftoverDownloadJobs(): Promise<void> {
  await killDownloaderProcess();
  // Give the foreground-service notification time to tear down and the plugin
  // time to notice the disconnect before this test issues its next command
  // (which respawns the process and rebinds).
  await new Promise((r) => setTimeout(r, 1_000));
}

/**
 * After a whole-app relaunch, (re)injects the guest bundle and waits until it —
 * and Tauri — are actually usable on the fresh page.
 *
 * A bare `evaluateInTarget(port, guestBundle)` right after the CDP socket
 * appears is racy: the WebView can still be finishing its boot (a late reload
 * wipes the just-injected `window.__pidroidGuestModule`, or `__TAURI_INTERNALS__`
 * isn't set up yet), so the first real guest call intermittently throws
 * "Cannot read properties of undefined (reading 'listDownloads')" /
 * "…(reading 'transformCallback')". Re-inject on every poll and gate on a
 * trivial guest command succeeding, so a page that reloaded after an earlier
 * inject simply gets re-injected until it stays put.
 */
async function injectGuestUntilReady(port: number): Promise<void> {
  await waitFor(
    0,
    async () => {
      try {
        await evaluateInTarget(port, "page", guestBundle);
        await evaluateInTarget(
          port,
          "page",
          `(async () => { await ${GUEST_MODULE_GLOBAL}.getDownloadsRoot(); return true; })()`,
        );
        return true;
      } catch {
        return undefined;
      }
    },
    { timeoutMs: 20_000, pollMs: 400, label: "guest/Tauri ready after relaunch" },
  );
}

describe("download notification actions (real device taps, Task 8)", () => {
  beforeAll(async () => {
    const devices = await listDevices();
    if (devices.length === 0) {
      throw new Error("No emulator/device attached. Run `emulator -avd <name>` first.");
    }

    // No fixture file to write: these tests stream from vite.config.ts's
    // `/test-fixtures/slow-download` endpoint (see ACTIONS_FIXTURE_URL).

    await forceStopApp();
    await clearAppData();
    // Grant BEFORE the first launch (pm clear resets the grant to "not
    // decided", pm grant then sets it explicitly) so MainActivity's runtime
    // request never fires and no permission dialog is in the way of any of
    // this file's notification-shade taps -- unlike notifications.spec.ts /
    // file-downloader.spec.ts's permission tests, this file isn't testing
    // the permission mechanics themselves, just relying on notifications
    // actually being visible to tap.
    await setNotificationPermission(true);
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

    guestBundle = await bundleGuestModule(GUEST_JS_PATH);
    await evaluateInTarget(cdpPort, "page", guestBundle);
  }, 90_000);

  afterAll(async () => {
    await collapseNotificationShade().catch(() => undefined);
    await setNotificationPermission(true).catch(() => undefined);
    await forceStopApp().catch(() => undefined);
  });

  // Shared across the Pause -> Resume tests below: the Resume test taps the
  // Resume action on the SAME download the Pause test just paused, proving
  // the two actions round-trip on one real download rather than each
  // testing a disconnected download in isolation.
  let pausedDownloadId = 0;

  it(
    "a real tap on the notification's Pause action reaches DownloadActionReceiver -> DownloadEngine.pauseDownload",
    async () => {
      const relativePath = "test/notif-pause.bin";
      const stateKey = "__pidroidNotifPauseState";

      const startRaw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeStartPartialDownloadScript({
          fixtureUrl: ACTIONS_FIXTURE_URL,
          relativePath,
          partialBytesThreshold: PARTIAL_BYTES_THRESHOLD,
          timeoutMs: 20_000,
          stateKey,
        }),
      )) as string;
      const started = JSON.parse(startRaw) as PartialDownloadStart;
      warnIfRaceLost("notif-pause start", started);
      pausedDownloadId = started.downloadId;

      // Sanity: the notification this test is about to tap through must
      // actually be up first (same channel/assertion file-downloader.spec.ts
      // uses for the same reason).
      expect(
        await waitFor(
          0,
          async () => ((await hasVisibleNotification("pidroid_downloads")) ? true : undefined),
          { timeoutMs: 10_000, pollMs: 300, label: "download notification visible before Pause tap" },
        ).catch(() => false),
        'expected a visible notification on the "pidroid_downloads" channel before attempting to tap its Pause action',
      ).toBe(true);

      const tapped = await tapNotificationAction("Pause", { timeoutMs: 15_000 });
      expect(
        tapped,
        "must find and tap a real 'Pause' Notification.Action button via uiautomator -- see " +
          "helpers/emulator.ts's tapNotificationAction/findNotificationActionNode doc comments for the " +
          "selector assumptions if this fails on a real device (label text 'Pause' unverified against a " +
          "real dump from this sandbox)",
      ).toBe(true);
      await collapseNotificationShade();

      // The real assertion: not that the notification/action existed, but
      // that the tap's BroadcastReceiver delivery actually reached
      // DownloadEngine.pauseDownload and flipped the app's own state --
      // read via listDownloads(), independent of the notification UI.
      const listRaw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeWaitForListStatusScript({ downloadId: started.downloadId, expectedStatus: "paused", timeoutMs: 15_000 }),
      )) as string;
      const { entry } = JSON.parse(listRaw) as { entry?: DownloadEventLike };
      expect(
        entry?.status,
        `listDownloads() must report "paused" for downloadId ${started.downloadId} after the real Pause tap ` +
          `(polled 15s); got ${JSON.stringify(entry)}`,
      ).toBe("paused");
    },
    90_000,
  );

  it(
    "a real tap on the notification's Resume action reaches DownloadActionReceiver -> DownloadEngine.unpauseDownload, and the download completes",
    async () => {
      expect(pausedDownloadId, "setup: the Pause test above must have run first and paused a download").toBeGreaterThan(0);

      // buildNotification's refresh hook (unthrottled for status
      // transitions -- see the plan's Design section) already swapped the
      // action set to {Resume, Cancel} the moment pauseDownload's
      // emitCurrentState fired in the previous test, so the notification is
      // ready to tap without starting anything new.
      expect(
        await waitFor(
          0,
          async () => ((await hasVisibleNotification("pidroid_downloads")) ? true : undefined),
          { timeoutMs: 10_000, pollMs: 300, label: "paused download notification visible before Resume tap" },
        ).catch(() => false),
        'expected the paused download\'s notification to still be visible before attempting to tap Resume',
      ).toBe(true);

      const tapped = await tapNotificationAction("Resume", { timeoutMs: 15_000 });
      expect(
        tapped,
        "must find and tap a real 'Resume' Notification.Action button via uiautomator (label text 'Resume' " +
          "unverified against a real dump from this sandbox -- see helpers/emulator.ts doc comments)",
      ).toBe(true);
      await collapseNotificationShade();

      // First: the tap must have moved it OFF "paused" (proves the tap
      // reached unpauseDownload, not just that time passed).
      const notPausedRaw = (await evaluateInTarget(
        cdpPort,
        "page",
        `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  const deadline = Date.now() + 15000;
  let entry;
  while (Date.now() < deadline) {
    const entries = await mod.listDownloads();
    entry = entries.find((e) => e.downloadId === ${pausedDownloadId});
    if (entry && entry.status !== "paused") break;
    await new Promise((r) => setTimeout(r, 300));
  }
  return JSON.stringify({ entry });
})()
`.trim(),
      )) as string;
      const { entry: resumedEntry } = JSON.parse(notPausedRaw) as { entry?: DownloadEventLike };
      expect(
        resumedEntry?.status,
        `downloadId ${pausedDownloadId} must have left "paused" within 15s of the real Resume tap; got ${JSON.stringify(resumedEntry)}`,
      ).not.toBe("paused");
      expect(resumedEntry, `downloadId ${pausedDownloadId} must still be present in listDownloads() after Resume`).toBeDefined();

      // Second: left to run, it actually finishes -- proves this is a real
      // resume (rescheduled job, real transfer), not just a status-string
      // flip. Also lets this download's notification self-clean
      // (cancelNotification() at the complete terminal point) before the
      // next test starts a fresh one, so the Cancel test below can't
      // accidentally tap into this download's leftover notification.
      const completeRaw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeWaitForListStatusScript({ downloadId: pausedDownloadId, expectedStatus: "complete", timeoutMs: 60_000 }),
      )) as string;
      const { entry: completedEntry } = JSON.parse(completeRaw) as { entry?: DownloadEventLike };
      expect(
        completedEntry?.status,
        `downloadId ${pausedDownloadId} must reach "complete" after Resume (polled 60s); got ${JSON.stringify(completedEntry)}`,
      ).toBe("complete");
      expect(completedEntry?.bytesDownloaded).toBe(completedEntry?.totalBytes);
    },
    90_000,
  );

  it(
    "a real tap on the notification's Cancel action reaches DownloadActionReceiver -> DownloadEngine.cancelDownload",
    async () => {
      const relativePath = "test/notif-cancel.bin";
      const stateKey = "__pidroidNotifCancelState";

      // Stop any leftover running download job so this one's is the only
      // notification carrying a "Cancel" button (see stopLeftoverDownloadJobs).
      await stopLeftoverDownloadJobs();

      const startRaw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeStartPartialDownloadScript({
          fixtureUrl: ACTIONS_FIXTURE_URL,
          relativePath,
          partialBytesThreshold: PARTIAL_BYTES_THRESHOLD,
          timeoutMs: 20_000,
          stateKey,
        }),
      )) as string;
      const started = JSON.parse(startRaw) as PartialDownloadStart;
      warnIfRaceLost("notif-cancel start", started);

      expect(
        await waitFor(
          0,
          async () => ((await hasVisibleNotification("pidroid_downloads")) ? true : undefined),
          { timeoutMs: 10_000, pollMs: 300, label: "download notification visible before Cancel tap" },
        ).catch(() => false),
        'expected a visible notification on the "pidroid_downloads" channel before attempting to tap its Cancel action',
      ).toBe(true);

      const tapped = await tapNotificationAction("Cancel", { timeoutMs: 15_000 });
      expect(
        tapped,
        "must find and tap a real 'Cancel' Notification.Action button via uiautomator (label text 'Cancel' " +
          "unverified against a real dump from this sandbox -- see helpers/emulator.ts doc comments)",
      ).toBe(true);
      await collapseNotificationShade();

      const goneRaw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeWaitForListGoneScript({ downloadId: started.downloadId, timeoutMs: 15_000 }),
      )) as string;
      const { stillPresent } = JSON.parse(goneRaw) as { stillPresent: boolean };
      expect(
        stillPresent,
        `downloadId ${started.downloadId} must no longer appear in listDownloads() after a real Cancel tap ` +
          `(cancelDownload removes the row entirely -- polled 15s)`,
      ).toBe(false);
    },
    90_000,
  );

  it(
    "a paused download's persisted flag survives a whole-app relaunch, and the boot-time reschedule sweep does NOT resume it",
    async () => {
      const relativePath = "test/notif-pause-restart.bin";
      const stateKey = "__pidroidPauseRestartState";

      const startRaw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeStartPartialDownloadScript({
          fixtureUrl: ACTIONS_FIXTURE_URL,
          relativePath,
          partialBytesThreshold: PARTIAL_BYTES_THRESHOLD,
          timeoutMs: 20_000,
          stateKey,
        }),
      )) as string;
      const started = JSON.parse(startRaw) as PartialDownloadStart;
      warnIfRaceLost("pause-restart start", started);

      // Pause via the guest-js command directly rather than a second/third
      // real notification tap: the tap -> BroadcastReceiver delivery path
      // is already proven end-to-end by the "real tap on Pause" test above,
      // and this test's actual subject is persistence + the boot sweep, not
      // tap delivery again -- reusing the already-verified plumbing here
      // keeps this test from depending on notification-shade timing/
      // ordering across a restart, which is unrelated to what it's proving.
      await evaluateInTarget(
        cdpPort,
        "page",
        `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  await mod.pauseDownload(${started.downloadId});
  return JSON.stringify({ ok: true });
})()
`.trim(),
      );
      const pausedRaw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeWaitForListStatusScript({ downloadId: started.downloadId, expectedStatus: "paused", timeoutMs: 10_000 }),
      )) as string;
      const { entry: pausedEntry } = JSON.parse(pausedRaw) as { entry?: DownloadEventLike };
      expect(pausedEntry?.status, "setup: download must be paused before the relaunch").toBe("paused");
      const bytesAtPause = pausedEntry?.bytesDownloaded ?? 0;

      // Whole-app relaunch -- kills BOTH the main process and the isolated
      // `:downloader` process, so DownloadRequestStore's persisted `paused`
      // flag (SharedPreferences) is the only thing that can make this
      // survive, and rescheduleLiveDownloads() (called on the :downloader
      // process's next cold start) is what must correctly skip it. Mirrors
      // file-downloader.spec.ts's "persisted request metadata survives an
      // app process kill" / "snapshot-reattach" restart idiom exactly.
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
        { timeoutMs: 30_000, pollMs: 500, label: "WebView CDP socket after relaunch (pause-restart)" },
      );
      await injectGuestUntilReady(newCdpPort);
      cdpPort = newCdpPort; // last test in the file -- kept for consistency with file-downloader.spec.ts's pattern

      // Proof 1 (paused-survives-restart): listDownloads() must report
      // "paused" again after the relaunch, straight from the reattach
      // path, before anything else is done to it.
      const reattachedRaw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeWaitForListStatusScript({ downloadId: started.downloadId, expectedStatus: "paused", timeoutMs: 15_000 }),
      )) as string;
      const { entry: reattachedEntry } = JSON.parse(reattachedRaw) as { entry?: DownloadEventLike };
      expect(
        reattachedEntry?.status,
        `listDownloads() must report "paused" for downloadId ${started.downloadId} after a whole-app relaunch ` +
          `(polled 15s) -- proves DownloadRequestStore's persisted paused flag survived`,
      ).toBe("paused");

      // Proof 2 (boot-sweep exclusion): NOT just "eventually still shows
      // paused after some transient resume-then-repause" -- sample several
      // times over a real window and assert status/bytesDownloaded never
      // move. rescheduleLiveDownloads() runs once, synchronously, as part
      // of DownloadEngine.init() on the :downloader process's cold start
      // (triggered by the relaunch above); if it incorrectly rescheduled
      // this download despite `paused == true`, a job would start running
      // and bytesDownloaded would climb during this window.
      const windowRaw = (await evaluateInTarget(
        cdpPort,
        "page",
        makeSampleStatusOverWindowScript({ downloadId: started.downloadId, sampleCount: 6, intervalMs: 1_000 }),
      )) as string;
      const { samples } = JSON.parse(windowRaw) as {
        samples: Array<{ status: string; bytesDownloaded: number } | null>;
      };
      expect(samples.every((s) => s !== null), `downloadId ${started.downloadId} must remain in listDownloads() throughout the sample window; samples=${JSON.stringify(samples)}`).toBe(true);
      expect(
        samples.every((s) => s?.status === "paused"),
        `downloadId ${started.downloadId} must stay "paused" for the whole ~5s sample window after relaunch -- ` +
          `any other status means the boot-time reschedule sweep incorrectly picked it up despite paused=true; ` +
          `samples=${JSON.stringify(samples)}`,
      ).toBe(true);
      expect(
        samples.every((s) => s?.bytesDownloaded === bytesAtPause),
        `downloadId ${started.downloadId}'s bytesDownloaded must NOT change while paused across the relaunch ` +
          `(no job should be running to write more) -- expected all samples to stay at ${bytesAtPause}; ` +
          `samples=${JSON.stringify(samples)}`,
      ).toBe(true);
    },
    120_000,
  );
});
