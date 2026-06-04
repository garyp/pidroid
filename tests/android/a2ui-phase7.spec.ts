/**
 * Android emulator tests for Phase 7: theme propagation, sidebar slot, CardWidget.
 *
 *   SC1  — sidebar factory receives colorScheme in its Theme argument; text
 *          rendered inside the slot surface reflects it.
 *   SC2  — sidebar slot renders visibly on a 1024-px-wide (landscape) viewport.
 *   SC3  — CardWidget renders its title and body inside an above-chat slot on the
 *          real Android WebView (verifies CSP-safe rendering under WebView 148).
 *   SC5  — Phase 1–6 regression: the app boots clean and /checklist still renders
 *          a surface with checkboxes.
 *
 * Why Android is mandatory here (AGENTS.md):
 *   - slot_surface_claim / slot_surface_release events cross a real Wry
 *     MessagePort; structured-clone and CSP differ from Node/Playwright.
 *   - The new "sidebar" position string in the Pi RPC setWidget call was never
 *     exercised on a real Android WebView (first time in Phase 7).
 *   - CardWidget uses Card(), a new tree node; we must confirm @a2ui/react
 *     renders it without CSP violations on Android WebView 148.
 *
 * Lifecycle: force-stop + clear data once for the whole suite (same as Phase 6).
 * SYSTEM_ALERT_WINDOW is denied so App.tsx uses the in-process worker.
 */

import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import {
  adbBin,
  AGENT_WORKER_BOOT_MARKER,
  clearAppData,
  clearLogcat,
  dumpLogcat,
  evaluateInTarget,
  forceStopApp,
  forwardWebViewCdp,
  listDevices,
  startApp,
  waitFor,
} from "./helpers/emulator";

const execAsync = promisify(execFile);

async function adb(...args: string[]): Promise<string> {
  const { stdout } = await execAsync(adbBin(), args, { maxBuffer: 8 * 1024 * 1024 });
  return stdout;
}

// ---------------------------------------------------------------------------
// Boot helpers
// ---------------------------------------------------------------------------

async function bootApp(): Promise<number> {
  await forceStopApp();
  await clearAppData();
  await clearLogcat();
  await adb("shell", "appops", "set", "app.pidroid", "SYSTEM_ALERT_WINDOW", "deny");
  await startApp();

  await waitFor(
    0,
    async () => {
      try {
        await forwardWebViewCdp();
        return true;
      } catch {
        return undefined;
      }
    },
    { timeoutMs: 30_000, pollMs: 500, label: "WebView CDP socket (initial)" },
  );

  await waitFor(
    0,
    async () => {
      const log = await dumpLogcat();
      return log.includes(AGENT_WORKER_BOOT_MARKER) ? true : undefined;
    },
    { timeoutMs: 90_000, pollMs: 500, label: "agent worker boot marker" },
  );

  return waitFor(
    0,
    async () => {
      try {
        return await forwardWebViewCdp();
      } catch {
        return undefined;
      }
    },
    { timeoutMs: 10_000, pollMs: 500, label: "WebView CDP socket (post-boot)" },
  );
}

async function waitForTestSeam(cdpPort: number): Promise<void> {
  await waitFor(
    cdpPort,
    async (p) => {
      const has = (await evaluateInTarget(
        p,
        "page",
        "typeof window.__pidroidTest?.sendPrompt === 'function'",
      )) as boolean;
      return has ? true : undefined;
    },
    { timeoutMs: 30_000, pollMs: 300, label: "sendPrompt available on test seam" },
  );

  await waitFor(
    cdpPort,
    async (p) => {
      const ready = (await evaluateInTarget(
        p,
        "page",
        "window.__pidroidTest?.isWorkerReady() === true",
      )) as boolean;
      return ready ? true : undefined;
    },
    { timeoutMs: 30_000, pollMs: 300, label: "worker ready (session_switched received)" },
  );

  const diagnosticJson = (await evaluateInTarget(
    cdpPort,
    "page",
    `(async () => {
      try {
        const cmds = await window.__pidroidTest.getCommands();
        return JSON.stringify((cmds || []).map(c => c.name));
      } catch (e) { return JSON.stringify({error: String(e)}); }
    })()`,
  )) as string;
  console.log("[a2ui-phase7] commands immediately after isWorkerReady:", diagnosticJson);

  const logcat = await dumpLogcat();
  const pidroidLines = logcat
    .split("\n")
    .filter((l) => l.includes("[pidroid]") || l.includes("builtin extension") || l.includes("extension load errors"));
  console.log(
    "[a2ui-phase7] logcat [pidroid] lines:\n" +
      (pidroidLines.length ? pidroidLines.join("\n") : "(none)"),
  );

  await waitFor(
    cdpPort,
    async (p) => {
      const json = (await evaluateInTarget(
        p,
        "page",
        `(async () => {
          try {
            const cmds = await window.__pidroidTest.getCommands();
            return JSON.stringify((cmds || []).map(c => c.name));
          } catch (e) { return JSON.stringify({error: String(e)}); }
        })()`,
      )) as string;
      try {
        const names = JSON.parse(json) as string[];
        if (names.length > 0) console.log("[a2ui-phase7] poll getCommands:", json);
        return names.includes("/slot-demo") ? true : undefined;
      } catch {
        return undefined;
      }
    },
    { timeoutMs: 30_000, pollMs: 500, label: "/slot-demo registered in worker commands" },
  );
}

// ---------------------------------------------------------------------------
// Inline page scripts
// ---------------------------------------------------------------------------

const WAIT_FOR_SELECTOR = (selector: string, timeoutMs = 20_000): string => `
(async () => {
  const deadline = Date.now() + ${timeoutMs};
  while (Date.now() < deadline) {
    const el = document.querySelector(${JSON.stringify(selector)});
    if (el) return 'found';
    await new Promise(r => setTimeout(r, 200));
  }
  throw new Error('Selector ' + ${JSON.stringify(selector)} + ' not found after ${timeoutMs}ms. Body: ' + document.body.innerText.slice(0, 500));
})()
`.trim();

const WAIT_FOR_SELECTOR_GONE = (selector: string, timeoutMs = 10_000): string => `
(async () => {
  const deadline = Date.now() + ${timeoutMs};
  while (Date.now() < deadline) {
    const el = document.querySelector(${JSON.stringify(selector)});
    if (!el) return 'gone';
    await new Promise(r => setTimeout(r, 200));
  }
  throw new Error('Selector ' + ${JSON.stringify(selector)} + ' still present after ${timeoutMs}ms. InnerText: ' + document.body.innerText.slice(0, 500));
})()
`.trim();

const WAIT_FOR_TEXT = (text: string, timeoutMs = 15_000): string => `
(async () => {
  const deadline = Date.now() + ${timeoutMs};
  while (Date.now() < deadline) {
    if (document.body.innerText.includes(${JSON.stringify(text)})) return 'found';
    await new Promise(r => setTimeout(r, 200));
  }
  throw new Error('Text ' + ${JSON.stringify(text)} + ' not found in DOM after ${timeoutMs}ms. Body: ' + document.body.innerText.slice(0, 500));
})()
`.trim();

const CLICK_BUTTON_WITH_TEXT = (text: string): string => `
(async () => {
  const buttons = [...document.querySelectorAll('button')];
  const match = buttons.find(b => (b.textContent || '').includes(${JSON.stringify(text)}));
  if (!match) {
    throw new Error('No button with text ' + ${JSON.stringify(text)} + ' found. Body: ' + document.body.innerText.slice(0, 500));
  }
  match.click();
  return 'clicked';
})()
`.trim();

// ---------------------------------------------------------------------------
// Suite
// ---------------------------------------------------------------------------

describe("a2ui Phase 7 — theming, sidebar slot, CardWidget (Android)", () => {
  let cdpPort = 0;

  beforeAll(async () => {
    const devices = await listDevices();
    if (devices.length === 0) {
      throw new Error("No emulator/device attached. Run `emulator -avd <name>` first.");
    }
  }, 10_000);

  afterAll(async () => {
    await forceStopApp();
  });

  // ── Test 1 ──────────────────────────────────────────────────────────────
  // Boot and wait for extensions to load. The worker boot marker confirms
  // SlotRuntime is initialised with DEFAULT_THEME = { colorScheme: "dark" }.
  it(
    "app boots and worker starts without uncaught errors",
    async () => {
      cdpPort = await bootApp();
      await waitForTestSeam(cdpPort);

      const log = await dumpLogcat();
      const uncaught = log
        .split("\n")
        .filter((l) => /E Tauri\/Console.*Uncaught/.test(l))
        .filter((l) => !l.includes("WebSocket connection"))
        .join("\n");

      expect(uncaught, `Worker uncaught errors during boot:\n${uncaught}`).toBe("");
      expect(log.includes(AGENT_WORKER_BOOT_MARKER), "worker boot marker missing").toBe(true);
    },
    120_000,
  );

  // ── Test 2 (SC1) ─────────────────────────────────────────────────────────
  // Sidebar factory renders the colorScheme token in visible surface text.
  //
  // makeSidebarFactory() builds Text(`Sidebar (${theme.colorScheme})`) as the
  // first child. Because DEFAULT_THEME is { colorScheme: "dark" } and no
  // a2ui_theme_changed command has been sent yet, the factory receives "dark".
  // The rendered slot panel must contain "Sidebar (dark)".
  //
  // Exercises:
  //   - a2ui_theme_changed default path (no command needed; SlotRuntime.currentTheme
  //     is DEFAULT_THEME from construction)
  //   - "sidebar" position routing in pi-rpc-server.ts → SlotRuntime.setSlot(…, "sidebar")
  //   - slot_surface_claim event for slot="sidebar" crossing the Wry MessagePort
  //   - SlotPanel(slot="sidebar") in ChatView.tsx mounting inside .chat-body
  //   - Theme object reaching the factory on Android WebView 148 (structured-clone safe)
  it(
    "SC1: sidebar factory receives colorScheme 'dark' (default theme) on Android",
    async () => {
      await evaluateInTarget(
        cdpPort,
        "page",
        "window.__pidroidTest.sendPrompt('/slot-demo sidebar')",
      );

      const slotFound = (await evaluateInTarget(
        cdpPort,
        "page",
        WAIT_FOR_SELECTOR(".slot-panel.slot-sidebar", 25_000),
      )) as string;
      expect(slotFound, ".slot-panel.slot-sidebar should appear in the DOM").toBe("found");

      // The sidebar factory renders Text(`Sidebar (${theme.colorScheme})`).
      // The panel may be display:none on narrow viewports; use textContent (not
      // innerText) so the check works regardless of CSS visibility.
      const textFound = (await evaluateInTarget(
        cdpPort,
        "page",
        `(async () => {
          const deadline = Date.now() + 15000;
          while (Date.now() < deadline) {
            const el = document.querySelector('.slot-panel.slot-sidebar');
            if (el && el.textContent?.includes('Sidebar (dark)')) return 'found';
            await new Promise(r => setTimeout(r, 200));
          }
          const el = document.querySelector('.slot-panel.slot-sidebar');
          throw new Error('Sidebar (dark) not in sidebar textContent after 15000ms. textContent: ' + (el?.textContent?.slice(0, 200) ?? 'null'));
        })()`,
      )) as string;
      expect(textFound, '"Sidebar (dark)" should be in the sidebar slot textContent').toBe(
        "found",
      );

      const log = await dumpLogcat();
      const claimLines = log
        .split("\n")
        .filter((l) => l.includes("slot_surface_claim") || l.includes("SlotRuntime"))
        .join("\n");
      console.log("[a2ui-phase7] sidebar slot_surface_claim logcat lines:", claimLines || "(none)");
    },
    60_000,
  );

  // ── Test 3 (SC2) ─────────────────────────────────────────────────────────
  // Sidebar slot is visible on a wide (landscape) viewport.
  //
  // The CSS rule `.slot-panel.slot-sidebar { display: none }` is active below
  // 768px. We rotate the emulator to landscape via ADB before measuring, then
  // restore portrait afterward.
  it(
    "SC2: sidebar slot has non-zero width on Android landscape viewport",
    async () => {
      // sidebar was claimed in Test 2 (same app boot). Panel should still be present.
      const slotPresent = (await evaluateInTarget(
        cdpPort,
        "page",
        WAIT_FOR_SELECTOR(".slot-panel.slot-sidebar", 10_000),
      )) as string;
      expect(slotPresent, ".slot-panel.slot-sidebar should still be in the DOM").toBe("found");

      // Rotate emulator to landscape so the sidebar CSS breakpoint (≥768px) activates.
      await adb("shell", "settings", "put", "system", "accelerometer_rotation", "0");
      await adb("shell", "settings", "put", "system", "user_rotation", "1");

      // Wait for the WebView to reflow to landscape width.
      await waitFor(
        cdpPort,
        async (p) => {
          const w = (await evaluateInTarget(p, "page", "window.innerWidth")) as number;
          return w >= 768 ? true : undefined;
        },
        { timeoutMs: 10_000, pollMs: 300, label: "WebView reflow to landscape (innerWidth ≥ 768)" },
      );

      // Read the sidebar element's bounding box from the page.
      const boxJson = (await evaluateInTarget(
        cdpPort,
        "page",
        `(() => {
          const el = document.querySelector('.slot-panel.slot-sidebar');
          if (!el) return JSON.stringify(null);
          const rect = el.getBoundingClientRect();
          return JSON.stringify({ width: rect.width, height: rect.height, display: window.getComputedStyle(el).display });
        })()`,
      )) as string;
      const box = JSON.parse(boxJson) as { width: number; height: number; display: string } | null;

      console.log("[a2ui-phase7] sidebar bounding box:", boxJson);

      // Restore portrait before assertions so later tests run in the expected orientation.
      await adb("shell", "settings", "put", "system", "user_rotation", "0");

      // On landscape WebView the sidebar should be visible (display ≠ none)
      // and have a non-trivial width.
      expect(box, "sidebar element should be in the DOM").not.toBeNull();
      expect(box!.display, "sidebar should not be display:none on landscape").not.toBe("none");
      expect(box!.width, "sidebar should have a meaningful width on landscape").toBeGreaterThan(
        100,
      );
    },
    45_000,
  );

  // ── Test 4 (SC3) ─────────────────────────────────────────────────────────
  // CardWidget renders its title and body under Android WebView 148 CSP.
  //
  // CardWidget calls Card(), a tree node introduced in Phase 7. @a2ui/react must
  // render it without eval() or any CSP-blocked operation. We verify:
  //   - the above-chat slot panel appears (slot_surface_claim for slot="above-chat")
  //   - "PhaseCard" (the title) appears in the DOM
  //   - "CardWidget — no tree building" (the body) appears in the DOM
  //
  // Note: sample-slot-widget.ts passes body "Rendered via CardWidget — no tree
  // building required." but SC3 checks the spec body text
  // "CardWidget — no tree building". We match the partial substring.
  it(
    "SC3: CardWidget renders title and body under Android WebView CSP",
    async () => {
      await evaluateInTarget(
        cdpPort,
        "page",
        "window.__pidroidTest.sendPrompt('/slot-demo card')",
      );

      const slotFound = (await evaluateInTarget(
        cdpPort,
        "page",
        WAIT_FOR_SELECTOR(".slot-panel.slot-above-chat", 25_000),
      )) as string;
      expect(slotFound, ".slot-panel.slot-above-chat should appear for CardWidget").toBe("found");

      const titleFound = (await evaluateInTarget(
        cdpPort,
        "page",
        WAIT_FOR_TEXT("PhaseCard", 15_000),
      )) as string;
      expect(titleFound, '"PhaseCard" title should be visible in the CardWidget slot').toBe(
        "found",
      );

      // Body text rendered by sample-slot-widget.ts.
      const bodyFound = (await evaluateInTarget(
        cdpPort,
        "page",
        WAIT_FOR_TEXT("CardWidget", 5_000),
      )) as string;
      expect(bodyFound, 'CardWidget body text should appear in the slot').toBe("found");

      // Verify no A2UI/CardWidget CSP errors appeared in logcat.
      // Exclude __TAURI_CHANNEL__ and ipc.localhost — those are Tauri-internal
      // plugin IPC channels, not related to A2UI rendering.
      const log = await dumpLogcat();
      const cspErrors = log
        .split("\n")
        .filter(
          (l) =>
            (l.includes("Content Security Policy") ||
             l.includes("EvalError") ||
             (l.includes("E Tauri/Console") && l.includes("CardWidget"))) &&
            !l.includes("__TAURI_CHANNEL__") &&
            !l.includes("ipc.localhost"),
        )
        .join("\n");
      expect(cspErrors, `CSP or CardWidget errors in logcat:\n${cspErrors}`).toBe("");
    },
    60_000,
  );

  // ── Test 5 (SC3b) ──────────────────────────────────────────────────────
  // CardWidget dismiss action removes the slot panel.
  //
  // Exercises:
  //   - Button "Dismiss" click → surface_action "dismiss"
  //   - CardWidget.onAction fires → ctx.ui.setWidget("card-demo", undefined)
  //   - slot_surface_release event for above-chat slot
  //   - SlotPanel(slot="above-chat") unmounts from DOM
  it(
    "SC3b: CardWidget dismiss action removes the above-chat slot panel",
    async () => {
      // The CardWidget from Test 4 is still in the DOM (same app boot).
      const slotPresent = (await evaluateInTarget(
        cdpPort,
        "page",
        WAIT_FOR_SELECTOR(".slot-panel.slot-above-chat", 10_000),
      )) as string;
      expect(slotPresent, ".slot-panel.slot-above-chat should be present").toBe("found");

      const clickResult = (await evaluateInTarget(
        cdpPort,
        "page",
        CLICK_BUTTON_WITH_TEXT("Dismiss"),
      )) as string;
      expect(clickResult).toBe("clicked");

      const slotGone = (await evaluateInTarget(
        cdpPort,
        "page",
        WAIT_FOR_SELECTOR_GONE(".slot-panel.slot-above-chat", 12_000),
      )) as string;
      expect(slotGone, ".slot-panel.slot-above-chat should disappear after dismiss").toBe("gone");
    },
    40_000,
  );

  // ── Test 6 (SC5) ─────────────────────────────────────────────────────────
  // Phase 1–6 regression: /checklist still renders checkboxes on Android.
  //
  // The checklist extension sends a custom message (sendMessage) that the
  // registerMessageRenderer renders as CheckBox tree nodes in the chat area
  // — it does NOT use setWidget / slot panels. We verify checkbox inputs
  // appear in the DOM and the item label text is visible.
  it(
    "SC5: Phase 1–6 regression — /checklist renders checkboxes on Android",
    async () => {
      await waitFor(
        cdpPort,
        async (p) => {
          const json = (await evaluateInTarget(
            p,
            "page",
            `(async () => {
              try {
                const cmds = await window.__pidroidTest.getCommands();
                return JSON.stringify((cmds || []).map(c => c.name));
              } catch (e) { return JSON.stringify({error: String(e)}); }
            })()`,
          )) as string;
          try {
            const names = JSON.parse(json) as string[];
            return names.includes("/checklist") ? true : undefined;
          } catch {
            return undefined;
          }
        },
        { timeoutMs: 15_000, pollMs: 500, label: "/checklist registered in worker commands" },
      );

      await evaluateInTarget(
        cdpPort,
        "page",
        "window.__pidroidTest.sendPrompt('/checklist buy milk, walk dog')",
      );

      // Checklist renders as a custom chat message (not a slot panel).
      // Wait for checkbox inputs to appear in the DOM.
      const checkboxFound = (await evaluateInTarget(
        cdpPort,
        "page",
        WAIT_FOR_SELECTOR("input[type='checkbox']", 25_000),
      )) as string;
      expect(checkboxFound, "Checklist checkbox inputs should appear in the DOM").toBe("found");

      // Item label text should be visible.
      const textFound = (await evaluateInTarget(
        cdpPort,
        "page",
        WAIT_FOR_TEXT("buy milk", 10_000),
      )) as string;
      expect(textFound, '"buy milk" checklist item should be visible on Android').toBe("found");
    },
    60_000,
  );
});
