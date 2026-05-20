// Persistence regressions across app restart. The two storage layers that
// matter for PiDroid sit in different worlds and have different failure
// modes:
//
//   - OPFS (sessions): per-origin browser sandbox, persists for the
//     lifetime of the app's WebView data. Re-mounted on activity restart
//     unless app data is cleared.
//   - Stronghold (credentials): Tauri plugin storing an Argon2-encrypted
//     vault in {app_data_dir}/.stronghold/vault.hold. Survives activity
//     restarts; we want to catch regressions that lose the vault file
//     (e.g. a future refactor of the salt-path logic).
//
// Strategy: write a marker, force-stop the activity, start it again,
// read the marker back. Do NOT clear app data between iterations.

import { beforeAll, describe, expect, it } from "vitest";
import {
  clearAppData,
  clearLogcat,
  dumpLogcat,
  evaluateInTarget,
  forceStopApp,
  forwardWebViewCdp,
  listDevices,
  removeAllForwards,
  startApp,
  waitFor,
} from "./helpers/emulator";

async function waitForWebView(): Promise<number> {
  // Clear stale forwards so we don't attach to a dead socket left over from
  // the previous activity instance (the OS sometimes lingers the unix
  // socket for a few seconds after the WebView process dies).
  await removeAllForwards();
  return waitFor(
    0,
    async () => {
      try {
        return await forwardWebViewCdp();
      } catch {
        return undefined;
      }
    },
    { timeoutMs: 60_000, label: "WebView CDP socket" },
  );
}

async function waitForTabBar(port: number): Promise<void> {
  await waitFor(
    port,
    async (p) => {
      const json = (await evaluateInTarget(
        p,
        "page",
        "JSON.stringify([...document.querySelectorAll('button.tab')].map(b => b.textContent.trim()))",
      )) as string | undefined;
      return json && json !== "[]" ? true : undefined;
    },
    // Service mode boot (WASM + Stronghold + SessionManager) can take up to 30 s.
    { timeoutMs: 60_000, label: "tab bar render" },
  );
}

async function waitForTestApi(port: number): Promise<void> {
  // src/test-seam.ts exposes window.__pidroidTest under PIDROID_TEST_SEAM=1.
  // The APK built for the emulator track has that flag baked in.
  await waitFor(
    port,
    async (p) => {
      const has = (await evaluateInTarget(
        p,
        "page",
        "typeof window.__pidroidTest?.setCredential === 'function'",
      )) as boolean;
      return has ? true : undefined;
    },
    {
      timeoutMs: 10_000,
      label: "window.__pidroidTest available from PIDROID_TEST_SEAM build",
    },
  );
}

async function waitForWorkerBoot(): Promise<void> {
  // Wait for the agent worker to finish its full init sequence (including
  // createStrongholdAuthStorage) before the test calls setCredential.
  //
  // The worker calls Stronghold.load() during createStrongholdAuthStorage
  // (step 5 of worker init). If the test's setCredential (main thread) and
  // the worker's Stronghold.load() run concurrently, the Stronghold plugin
  // can see two parallel load() calls for the same vault path, producing a
  // race that silently drops in-memory writes (second initialize() overwrites
  // the first in the Rust-side StrongholdCollection HashMap).
  //
  // Match the EXACT log line from worker.ts:
  //   "[pidroid] agent worker started (Phase 4a — AgentSessionRuntime + OPFS sessions)"
  // NOT the error message from App.tsx which contains:
  //   "…Check logcat for '[pidroid] agent worker started'."
  // The suffix "(Phase 4a" only appears in the real success log.
  await waitFor(
    0,
    async () => {
      const log = await dumpLogcat();
      return log.includes("[pidroid] agent worker started (Phase 4a") ? true : undefined;
    },
    { timeoutMs: 60_000, label: "agent worker started (Stronghold init complete)" },
  );
}

describe("android persistence across activity restart", () => {
  beforeAll(async () => {
    const devices = await listDevices();
    if (devices.length === 0) throw new Error("No emulator/device attached");
    await forceStopApp();
    // Fresh state for the suite, then NEVER clear during the suite — the
    // whole point is to test cross-restart persistence.
    await clearAppData();
    await clearLogcat();
    await startApp();
  }, 60_000);

  it("Stronghold: credential set in run 1 is still readable in run 2", async () => {
    const PROVIDER = "e2e-test-provider";
    const VALUE = `roundtrip-${Date.now()}-${Math.random().toString(36).slice(2, 10)}`;

    let cdpPort = await waitForWebView();
    await waitForTabBar(cdpPort);
    await waitForTestApi(cdpPort);
    // Wait for the agent worker to finish its full init sequence (including
    // createStrongholdAuthStorage) before calling setCredential. Without this
    // gate, the main-thread Stronghold.load() and the worker's Stronghold.load()
    // can race — both using the same vault path — producing a concurrent-init
    // bug that silently loses the in-memory write.
    await waitForWorkerBoot();

    // Write the credential through the real auth.ts → Stronghold plugin
    // path. If Stronghold writes are silent failures, the read below will
    // return null. The IIFE propagates any thrown error so CDP exceptionDetails
    // is set and evaluateInTarget throws — if this line completes silently,
    // the insert (and save to disk) succeeded.
    await evaluateInTarget(
      cdpPort,
      "page",
      `(async () => { await window.__pidroidTest.setCredential(${JSON.stringify(PROVIDER)}, ${JSON.stringify(VALUE)}); })()`,
    );

    // Quick same-session read to rule out a write-but-immediate-evict bug.
    const sameSession = (await evaluateInTarget(
      cdpPort,
      "page",
      `(async () => { return await window.__pidroidTest.getCredential(${JSON.stringify(PROVIDER)}); })()`,
    )) as string | null;
    expect(sameSession).toBe(VALUE);

    // Small settle — Stronghold's plugin-side save_snapshot can race against
    // process death if we force-stop immediately. Reading once already
    // proved the write went through the in-memory store; we just need the
    // disk flush to complete before tearing down.
    await new Promise((r) => setTimeout(r, 1_000));

    // Restart the activity (does NOT clear app data — the vault file
    // survives on disk). The Stronghold plugin reloads its snapshot from
    // {app_data_dir}/.stronghold/vault.hold on the next openStore().
    await forceStopApp();
    await clearLogcat();
    await startApp();
    cdpPort = await waitForWebView();
    await waitForTabBar(cdpPort);
    await waitForTestApi(cdpPort);
    // Same gate as the first boot — wait for worker init to complete (including
    // Stronghold reload from disk) before reading the credential. This ensures
    // the vault.hold file has been fully loaded into memory before getCredential
    // is called, preventing a race between the worker's Stronghold.load() and
    // the main-thread getCredential.
    await waitForWorkerBoot();

    const afterRestart = (await evaluateInTarget(
      cdpPort,
      "page",
      `(async () => { return await window.__pidroidTest.getCredential(${JSON.stringify(PROVIDER)}); })()`,
    )) as string | null;
    expect(afterRestart, "credential survives activity restart").toBe(VALUE);

    // Cleanup: remove the test credential so we don't pollute later runs.
    await evaluateInTarget(
      cdpPort,
      "page",
      `(async () => { await window.__pidroidTest.removeCredential(${JSON.stringify(PROVIDER)}); })()`,
    );
  });

  it("OPFS: a file written in run 1 is still readable in run 2", async () => {
    const FILE = "e2e-marker.txt";
    const PAYLOAD = `opfs-roundtrip-${Date.now()}`;

    let cdpPort = await waitForWebView();
    await waitForTabBar(cdpPort);

    // Write a file directly through the OPFS DOM API so the test
    // doesn't depend on SessionManager's flush semantics. OPFS is the
    // same layer SessionManager uses; if writes don't persist, neither
    // do session JSONLs.
    await evaluateInTarget(
      cdpPort,
      "page",
      `(async () => {
        const root = await navigator.storage.getDirectory();
        const fh = await root.getFileHandle(${JSON.stringify(FILE)}, { create: true });
        const wh = await fh.createWritable();
        await wh.write(${JSON.stringify(PAYLOAD)});
        await wh.close();
      })()`,
    );

    // Restart the activity.
    await forceStopApp();
    await startApp();
    cdpPort = await waitForWebView();
    await waitForTabBar(cdpPort);

    const content = (await evaluateInTarget(
      cdpPort,
      "page",
      `(async () => {
        try {
          const root = await navigator.storage.getDirectory();
          const fh = await root.getFileHandle(${JSON.stringify(FILE)});
          const file = await fh.getFile();
          return await file.text();
        } catch (e) { return 'ERR: ' + String(e); }
      })()`,
    )) as string;
    expect(content, "OPFS file survives activity restart").toBe(PAYLOAD);

    // Cleanup.
    await evaluateInTarget(
      cdpPort,
      "page",
      `(async () => {
        const root = await navigator.storage.getDirectory();
        try { await root.removeEntry(${JSON.stringify(FILE)}); } catch {}
      })()`,
    );
  });
});
