// Regression test for the Phase-4a-on-Android Tauri-IPC fixes
// (see commit 74c3d38). Each assertion here pins down a non-obvious
// shape that, if it regresses, breaks Tauri Android boot in subtle ways:
//
//   - `process` must exist on globalThis (transitive deps read it at
//     module init time).
//   - `process.versions.node` and `.bun` MUST be undefined — pi-ai's
//     env-key code gates dynamic node:fs/os/path imports on those
//     being truthy. Setting them to a real version string triggers
//     "Failed to fetch dynamically imported module: node:fs" in the
//     worker.
//   - `window === globalThis` inside the worker, because Tauri's
//     @tauri-apps/api/core invoke() reads window.__TAURI_INTERNALS__.
//   - __TAURI_INTERNALS__ must be installed by our proxy in the
//     worker context (Wry on Android doesn't inject it natively).

import { beforeAll, describe, expect, it } from "vitest";
import {
  clearAppData,
  clearLogcat,
  evaluateInTarget,
  forceStopApp,
  forwardWebViewCdp,
  listDevices,
  startApp,
  waitFor,
} from "./helpers/emulator";

let cdpPort = 0;

describe("android global shims", () => {
  beforeAll(async () => {
    const devices = await listDevices();
    if (devices.length === 0) throw new Error("No emulator/device attached");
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
      { timeoutMs: 30_000, label: "WebView CDP socket" },
    );
    // Wait until the process shim is available on the page target (React mounted).
    // Polling avoids a fixed sleep and is more reliable on slow CI emulators.
    await waitFor(
      cdpPort,
      async (p) => {
        try {
          const result = await evaluateInTarget(
            p,
            "page",
            "typeof globalThis.process !== 'undefined' ? true : undefined",
          );
          if (result === true) return true;
        } catch {
          // CDP not ready yet — keep polling
        }
        return undefined;
      },
      { timeoutMs: 15_000, pollMs: 250, label: "process shim ready" },
    );
  }, 60_000);

  it("page: process shim has empty versions (the node/bun runtime gate stays falsy)", async () => {
    const shape = (await evaluateInTarget(
      cdpPort,
      "page",
      "JSON.stringify({ processType: typeof process, platform: process?.platform, node: process?.versions?.node ?? null, bun: process?.versions?.bun ?? null })",
    )) as string;
    const parsed = JSON.parse(shape) as {
      processType: string;
      platform: string;
      node: string | null;
      bun: string | null;
    };
    expect(parsed.processType).toBe("object");
    expect(parsed.platform).toBe("browser");
    expect(parsed.node).toBeNull();
    expect(parsed.bun).toBeNull();
  });

  it("page: __TAURI_INTERNALS__ is the Wry-injected real one, not our worker proxy", async () => {
    // Sanity: the host page DOES get __TAURI_INTERNALS__ from Wry's HTML
    // injection. (The proxy lives in the WORKER context only.) This test
    // distinguishes them so a regression that misplaces the proxy is loud.
    const result = (await evaluateInTarget(
      cdpPort,
      "page",
      "(async () => { try { const r = await window.__TAURI_INTERNALS__.invoke('platform_info'); return JSON.stringify({ ok: true, os: r.os }); } catch (e) { return JSON.stringify({ ok: false, err: String(e) }); } })()",
    )) as string;
    const parsed = JSON.parse(result) as { ok: boolean; os?: string; err?: string };
    expect(parsed.ok, parsed.err ?? "").toBe(true);
    expect(parsed.os).toBe("android");
  });

  it("page: window === globalThis (so worker-side shim aliasing stays sane)", async () => {
    // The worker installs `globalThis.window = globalThis` so Tauri's
    // invoke() (which reads `window.__TAURI_INTERNALS__`) finds the proxy
    // we installed. The main page must NOT need the same alias — window
    // is already its own global.
    const sameOnPage = await evaluateInTarget(cdpPort, "page", "window === globalThis");
    expect(sameOnPage).toBe(true);
  });

  it("workers: at least one is alive and the runtime is fully booted", async () => {
    // We can't eval inside a worker target directly (Chromium pauses
    // workers on attach). Instead we verify the worker's effects on the
    // main page: by the time React has rendered the tab bar, the worker
    // has booted (App.tsx awaits worker construction before setClient
    // and conditionally renders "Booting agent…" until then).
    const labels = await waitFor(
      cdpPort,
      async (p) => {
        const json = (await evaluateInTarget(
          p,
          "page",
          "JSON.stringify([...document.querySelectorAll('button.tab')].map(b => b.textContent.trim()))",
        )) as string | undefined;
        if (!json || json === "[]") return undefined;
        return JSON.parse(json) as string[];
      },
      // Service mode boot (WASM + Stronghold + SessionManager) can take up to 30 s.
      { timeoutMs: 60_000, label: "tab bar render (proxy worker boot via UI)" },
    );
    expect(labels).toContain("Chat");
  });
});
