// Real-touch input regression test. Catches the bug where the WebView
// renders content under Android's system bar (status bar at top, gesture
// nav at bottom), so taps on visible UI elements get swallowed by the
// system before reaching the page.
//
// Validates the edge-to-edge fix landed in commit a7fcbf9 — `viewport-fit=cover`
// + `padding: env(safe-area-inset-*)` keeps interactive content clear of
// the system bars. If someone removes those lines, this test fails.

import { beforeAll, describe, expect, it } from "vitest";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import {
  adbBin,
  clearAppData,
  clearLogcat,
  deviceTap,
  evaluateInTarget,
  forceStopApp,
  forwardWebViewCdp,
  listDevices,
  setNotificationPermission,
  startApp,
  waitFor,
} from "./helpers/emulator";

const execAsync = promisify(execFile);

let cdpPort = 0;
let screenW = 0;
let screenH = 0;

describe("android touchscreen input", () => {
  beforeAll(async () => {
    const devices = await listDevices();
    if (devices.length === 0) throw new Error("No emulator/device attached");
    await forceStopApp();
    await clearAppData();
    await clearLogcat();
    // Deny SYSTEM_ALERT_WINDOW like every other spec: foreground-service.spec
    // (which runs earlier) grants it and only best-effort revokes it in its
    // afterAll. If the grant leaks, AgentService creates its hidden overlay
    // WebView over the screen — invisible to elementFromPoint, but able to
    // swallow every real tap before it reaches the page.
    await execAsync(adbBin(), [
      "shell", "appops", "set", "app.pidroid", "SYSTEM_ALERT_WINDOW", "deny",
    ]).catch(() => undefined);
    // Grant POST_NOTIFICATIONS ahead of the cold start too (2026-08-07 fix):
    // the freshly-cleared app data means the permission is undecided, and
    // MainActivity now fires a real system permission-request dialog on
    // launch. That dialog would take screen focus and could swallow this
    // spec's real `adb shell input tap` before it ever reaches the page --
    // exactly the class of system-level interference this file's real-touch
    // approach exists to catch, just from an unrelated source. Pre-granting
    // means the dialog never appears in the first place.
    await setNotificationPermission(true);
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
      { timeoutMs: 30_000, label: "WebView CDP socket" },
    );
    // Wait for React to mount.
    await waitFor(
      cdpPort,
      async (p) => {
        const json = (await evaluateInTarget(
          p,
          "page",
          "JSON.stringify([...document.querySelectorAll('button.tab')].map(b => b.textContent.trim()))",
        )) as string | undefined;
        return json && json !== "[]" ? JSON.parse(json) : undefined;
      },
      // Service mode boot (WASM + Stronghold + SessionManager) can take up to 30 s.
      { timeoutMs: 60_000, label: "tab bar render" },
    );
    // Physical screen size for CSS→screen coordinate mapping below.
    // `wm size` reports e.g. "Physical size: 1080x2340".
    const { stdout: wmSize } = await execAsync(adbBin(), ["shell", "wm", "size"]);
    const m = /(\d+)x(\d+)/.exec(wmSize);
    if (!m) throw new Error(`could not parse 'wm size' output: ${wmSize}`);
    screenW = Number(m[1]);
    screenH = Number(m[2]);
  }, 90_000);

  // CI-SKIPPED: on the headless GitHub Actions emulator, `adb shell input
  // tap` events never reach the WebView at all. Nightly runs #68-#73
  // eliminated every other explanation one by one: coordinates verified two
  // independent ways (proportional and DPR mapping agree to the pixel), DOM
  // hit-test clean (elementFromPoint resolves to the tab button), display
  // awake (mWakefulness=Awake), no keyguard (isKeyguardShowing=false), no
  // overlay (SYSTEM_ALERT_WINDOW denied), and an in-page event log recorded
  // ZERO pointerdown/touchstart/click events across repeated taps — while
  // all 70 CDP-driven tests pass. Real-input injection is broken in that
  // environment, not in the app. The test stays active for local emulator
  // runs, where it passes and provides the system-bar-overlap coverage it
  // was written for.
  it.skipIf(!!process.env.CI)(
    "tapping a tab button via real touchscreen input navigates",
    async () => {
    // Query the visible center of the Sessions tab in CSS pixels via the
    // DOM, map proportionally onto the physical screen, and dispatch a real
    // adb shell input tap. If the system bar were swallowing the tap
    // (i.e. the tab sat behind a status bar overlay) the test would fail.
    //
    // Proportional mapping (CSS position / viewport size × physical size)
    // instead of multiplying by window.devicePixelRatio: the app's WebView is
    // edge-to-edge fullscreen, so the CSS viewport spans the physical screen
    // exactly, and the proportion holds regardless of density or viewport
    // scaling. The DPR-multiply variant assumed CSS px × dpr = screen px,
    // which broke when the CI emulator moved to the pixel_5 profile (nightly
    // runs #68/#69: every tap landed off-target and the tab never activated).
    const boxJson = (await evaluateInTarget(
      cdpPort,
      "page",
      `(() => {
        const b = [...document.querySelectorAll('button.tab')].find(b => b.textContent.trim() === 'Sessions');
        if (!b) return JSON.stringify({ error: 'Sessions tab not in DOM' });
        const r = b.getBoundingClientRect();
        // Hit-test candidate points inside the button and pick one where the
        // button (or a descendant) is actually the topmost element. A
        // geometrically correct tap is still swallowed if an overlay (e.g.
        // the "Background agent disabled" banner) covers the tab bar — and
        // that occlusion is invisible to getBoundingClientRect.
        for (const [fx, fy] of [[0.5, 0.5], [0.5, 0.25], [0.25, 0.5], [0.75, 0.5], [0.5, 0.75]]) {
          const px = r.left + r.width * fx;
          const py = r.top + r.height * fy;
          const hit = document.elementFromPoint(px, py);
          if (hit && (hit === b || b.contains(hit))) {
            return JSON.stringify({ x: px, y: py, vw: window.innerWidth, vh: window.innerHeight });
          }
        }
        const center = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
        const desc = center ? center.tagName + '.' + (center.className || '') + ' "' + (center.textContent || '').slice(0, 60) + '"' : 'nothing';
        return JSON.stringify({ error: 'Sessions tab occluded; elementFromPoint(center) = ' + desc });
      })()`,
    )) as string;
    const box = JSON.parse(boxJson) as
      | { x: number; y: number; vw: number; vh: number; error?: undefined }
      | { error: string };
    if (box.error !== undefined) throw new Error(box.error);
    const { x, y, vw, vh } = box;
    const deviceX = Math.round((x / vw) * screenW);
    const deviceY = Math.round((y / vh) * screenH);

    // Record incoming pointer events in the page so a failure can distinguish
    // "the tap never reached the WebView" (empty log → system-level swallow)
    // from "it arrived at the wrong coordinates" from "it arrived correctly
    // but the app did not navigate". Run #71 proved the coordinates and DOM
    // hit-test are correct, yet taps still failed on the pixel_5 profile —
    // this log pins down which hop is broken.
    await evaluateInTarget(
      cdpPort,
      "page",
      `(() => {
        window.__tapLog = [];
        for (const t of ['pointerdown', 'touchstart', 'click']) {
          document.addEventListener(t, (e) => {
            const p = e.touches && e.touches[0] ? e.touches[0] : e;
            window.__tapLog.push({ t, x: Math.round(p.clientX ?? -1), y: Math.round(p.clientY ?? -1) });
          }, true);
        }
        return 'armed';
      })()`,
    );

    // Wake the display and dismiss any keyguard before tapping. The
    // emulator-runner's screen_off_timeout bump has been observed to fail
    // during boot ("device not found"), leaving the default 30 s timeout; a
    // sleeping display or keyguard consumes real taps at the system level
    // while CDP keeps working — matching run #72's diagnostics, where the
    // page received zero input events from three correctly-aimed taps.
    await execAsync(adbBin(), ["shell", "input", "keyevent", "KEYCODE_WAKEUP"]).catch(() => undefined);
    await execAsync(adbBin(), ["shell", "wm", "dismiss-keyguard"]).catch(() => undefined);
    await execAsync(adbBin(), [
      "shell", "settings", "put", "system", "screen_off_timeout", "2147483647",
    ]).catch(() => undefined);

    // Tap and wait for the React state update + paint. Input delivery can be
    // dropped or heavily delayed on a loaded CI emulator (nightly run #68:
    // the first tap never activated the tab). Re-tapping the same tab is
    // idempotent, so retry the tap up to 3 times rather than trusting a
    // single delivery.
    let active: string | undefined;
    for (let attempt = 0; attempt < 3 && active === undefined; attempt++) {
      await deviceTap(deviceX, deviceY);
      try {
        active = await waitFor(
          cdpPort,
          async (p) => {
            const label = (await evaluateInTarget(
              p,
              "page",
              "document.querySelector('button.tab.active')?.textContent?.trim()",
            )) as string | undefined;
            return label === "Sessions" ? label : undefined;
          },
          { timeoutMs: 5_000, label: "Sessions tab becomes active" },
        );
      } catch {
        // Tab not active after this tap — retry.
      }
    }
    const tapLog = (await evaluateInTarget(
      cdpPort,
      "page",
      "JSON.stringify(window.__tapLog ?? null)",
    )) as string;
    const activeTab = (await evaluateInTarget(
      cdpPort,
      "page",
      "document.querySelector('button.tab.active')?.textContent?.trim() ?? '<none>'",
    )) as string;
    // Power/keyguard state for the failure message — if the display is asleep
    // or a keyguard is showing, real input never reaches the app.
    const power = await execAsync(adbBin(), ["shell", "dumpsys", "power"]).then(
      (r) => r.stdout.split("\n").filter((l) => /mWakefulness|mHoldingDisplay/i.test(l)).join("; "),
      () => "<dumpsys power failed>",
    );
    const keyguard = await execAsync(adbBin(), ["shell", "dumpsys", "window"]).then(
      (r) => r.stdout.split("\n").filter((l) => /keyguardshowing|mdreaminglockscreen/i.test(l)).slice(0, 3).join("; "),
      () => "<dumpsys window failed>",
    );
    expect(
      active,
      `tab inactive after 3 taps at device (${deviceX},${deviceY}); CSS (${x.toFixed(1)},${y.toFixed(1)}) of ${vw}x${vh}, screen ${screenW}x${screenH}; ` +
        `events received by page: ${tapLog}; active tab now: ${activeTab}; power: ${power}; keyguard: ${keyguard}`,
    ).toBe("Sessions");
    },
  );

  it("the tab row's top edge sits below the system status bar", async () => {
    // Direct assertion of the safe-area fix: env(safe-area-inset-top)
    // must add real padding when running on a real device. If the inset
    // is 0 (regression to the previous behavior), the tab row's top
    // edge would be near y=0 — visually under the status bar.
    const topPx = (await evaluateInTarget(
      cdpPort,
      "page",
      "Math.round(document.querySelector('.tab-bar').getBoundingClientRect().top)",
    )) as number;
    expect(topPx, "tab bar top in CSS pixels (status bar typically ~24-40 CSS px on Pixel)").toBeGreaterThan(10);
  });
});
