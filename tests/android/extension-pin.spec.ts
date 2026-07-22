// Android emulator verification for Phase 2's extension hash-pinning
// (Task 9 — see .superpowers/sdd/task-9-brief.md).
//
// Exercises the REAL Rust `ExtensionPinStore` (src-tauri/src/extension_pins.rs,
// persistent JSON at `{app_data_dir}/.extension-pins.json`) end to end through
// the real Tauri `pin_extension` / `check_extension_pin` commands and the real
// fail-closed check in `OPFSResourceLoader.loadExtensionsAsync` (checkPin —
// see src/agent/opfs-resource-loader.ts). None of this is mocked the way
// tests/e2e/fixtures/tauri-mock.ts fakes it for Playwright — every invoke()
// here is a genuine Tauri IPC hop into the compiled Rust backend, and every
// app restart below is a genuine Android process kill + relaunch (Rust state
// included), not just a JS-side reload.
//
// Mirrors tests/e2e/extension-pin.spec.ts's three scenarios (round-trip,
// tamper, and — new for the Android mirror — restart persistence), and the
// pinning mechanism tests/android/extension-loading.spec.ts added in commit
// 04acbbe: a real `pin_extension` invoke with an in-page Web Crypto SHA-256 of
// the exact bundle text (same algorithm as src/agent/extension-hash.ts),
// issued via `window.__TAURI_INTERNALS__.invoke(...)` on the main-thread CDP
// target (workers have no `__TAURI_INTERNALS__` on Android — see AGENTS.md).
//
// Device-lifecycle style (single it() spanning multiple boot/restart legs,
// asserting forward across each leg) mirrors tests/android/session-resume.spec.ts,
// since — like session resume — the whole point here is state that must
// survive a REAL app restart (NOT a data wipe): the Rust pin ledger file and
// the OPFS-backed extension bundle both need to still be on disk after the
// app process is killed and relaunched, which `forceStopApp()` + `startApp()`
// (no `clearAppData()`) gives us.
//
// UNVERIFIED ON-DEVICE: authored without a local Android emulator available in
// this environment (no adb/SDK/emulator on PATH). Statically checked
// (`npx tsc --noEmit`) and cross-referenced against the real Rust command
// signatures and loader refusal message, but never run against a real device.
// Must be run in CI (or manually against an emulator) before being trusted.

import { afterAll, beforeAll, describe, expect, it } from "vitest";
import {
  AGENT_WORKER_BOOT_MARKER,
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
import { SEAM_WIRED_EXPR } from "./fixtures/page-scripts";

// A minimal valid extension bundle, same CommonJS shim shape as
// extension-loading.spec.ts's VALID_EXTENSION_JS: OPFSResourceLoader evaluates
// bundles via `new Function("module", "exports", source)(mod, mod.exports)`,
// so the factory must be assigned to module.exports.
//
// The leading manifest comment declares the "register-command" capability
// this bundle uses (Phase 3 capability scoping — see
// src/agent/extension-capabilities.ts): without a matching capability grant
// on the recorded pin, pi.registerCommand throws instead of registering. The
// pinExtension() call in Leg 1 below passes the matching capability that
// actually grants it; the manifest keeps this fixture honest about what it
// needs.
const PROBE_EXTENSION_V1 = `
/* @pidroid-manifest {"capabilities":["register-command"]} */
module.exports = function(pi) {
  pi.registerCommand("probe-cmd", {
    description: "Pin round-trip probe extension",
    handler: async function() {}
  });
};
`.trim();

// Original (pinned) bytes for the tamper-refusal case. Distinct command name
// from PROBE_EXTENSION_V1 so a false-positive load is unambiguous in
// get_commands, and distinct from its own V2 below for the same reason.
const TAMPER_EXTENSION_V1 = `
module.exports = function(pi) {
  pi.registerCommand("tamper-cmd-v1", {
    description: "Tamper test extension (original bytes, this content is pinned)",
    handler: async function() {}
  });
};
`.trim();

// Rewritten bytes — written to the SAME filename AFTER pinning V1's hash,
// with no re-pin call. The bundle on disk no longer matches the ledger, so
// the real checkPin() call in opfs-resource-loader.ts must refuse it. A
// different registered command name (rather than just different comment
// text) means a stray successful load would be immediately visible in
// get_commands, not silently masked by an identical command name.
const TAMPER_EXTENSION_V2 = `
module.exports = function(pi) {
  pi.registerCommand("tamper-cmd-v2", {
    description: "Tamper test extension (bytes changed AFTER pinning, never re-approved)",
    handler: async function() {}
  });
};
`.trim();

// ---------------------------------------------------------------------------
// Boot helpers (mirror tests/android/session-resume.spec.ts's
// bootAppClean()/restartApp() split, and extension-loading.spec.ts's
// waitForWebView/waitForTestSeam/waitForWorkerBoot trio).
// ---------------------------------------------------------------------------

async function waitForWebView(): Promise<number> {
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
    { timeoutMs: 60_000, pollMs: 500, label: "WebView CDP socket" },
  );
}

async function waitForTestSeam(port: number): Promise<void> {
  await waitFor(
    port,
    async (p) => {
      const has = (await evaluateInTarget(p, "page", SEAM_WIRED_EXPR)) as boolean;
      return has ? true : undefined;
    },
    { timeoutMs: 60_000, label: "test seam wired (writeOPFS routed to worker)" },
  );
}

async function waitForWorkerBoot(): Promise<void> {
  await waitFor(
    0,
    async () => {
      const log = await dumpLogcat();
      return log.includes(AGENT_WORKER_BOOT_MARKER) ? true : undefined;
    },
    { timeoutMs: 30_000, label: "agent worker boot marker" },
  );
}

/**
 * Boot the app to a known clean state (force-stop + clear data + start),
 * waiting for the worker-routed test seam to be wired. Returns the CDP port.
 */
async function bootAppClean(): Promise<number> {
  await forceStopApp();
  await clearAppData();
  await clearLogcat();
  await startApp();
  const port = await waitForWebView();
  await waitForTestSeam(port);
  await waitForWorkerBoot();
  return port;
}

/**
 * Restart the app WITHOUT clearing app data — the persistence-cycle step.
 * Force-stops (killing the real Android process, Rust state included) then
 * relaunches. This is the ONLY way `.extension-pins.json` survives between
 * legs of this test: a `clearAppData()` call would wipe app_data_dir and
 * trivially "prove" persistence by re-creating an empty ledger.
 */
async function restartApp(): Promise<number> {
  await forceStopApp();
  await clearLogcat();
  await startApp();
  const port = await waitForWebView();
  await waitForTestSeam(port);
  await waitForWorkerBoot();
  return port;
}

/**
 * Write a bundle into the worker's OPFS extensions directory via the
 * worker-routed `writeOPFS` test-seam helper (same mechanism as
 * extension-loading.spec.ts) — NOT Tauri fs_bridge, since OPFSResourceLoader
 * reads user bundles from the OPFS-backed `src/stubs/node-fs.ts`, not the real
 * filesystem. Requires the worker to already be booted (waitForWorkerBoot
 * above), or the write lands in the wrong WebView's OPFS origin.
 */
async function writeExtensionBundle(port: number, filename: string, content: string): Promise<void> {
  await evaluateInTarget(
    port,
    "page",
    `window.__pidroidTest.writeOPFS(
      ['home', 'user', '.pi', 'resources', 'extensions', ${JSON.stringify(filename)}],
      ${JSON.stringify(content)}
    )`,
  );
}

/**
 * Record a pin against the REAL Rust ExtensionPinStore via a genuine
 * `pin_extension` invoke, computing the SHA-256 in-page over the exact bundle
 * text using the same algorithm as src/agent/extension-hash.ts's sha256Hex
 * (Web Crypto SHA-256 over UTF-8 bytes → lowercase hex). Mirrors
 * extension-loading.spec.ts's pinning mechanism (added in commit 04acbbe)
 * exactly. window.__TAURI_INTERNALS__ is only injected into the main
 * document — exactly the "page" CDP target used here (see AGENTS.md's
 * "Workers don't get __TAURI_INTERNALS__ on Android" gotcha).
 */
async function pinExtension(
  port: number,
  name: string,
  content: string,
  capabilities: string[] = [],
): Promise<void> {
  await evaluateInTarget(
    port,
    "page",
    `(async () => {
      const encoded = new TextEncoder().encode(${JSON.stringify(content)});
      const hashBuffer = await crypto.subtle.digest('SHA-256', encoded);
      const hash = Array.from(new Uint8Array(hashBuffer))
        .map((b) => b.toString(16).padStart(2, '0'))
        .join('');
      await window.__TAURI_INTERNALS__.invoke('pin_extension', {
        name: ${JSON.stringify(name)},
        hash,
        capabilities: ${JSON.stringify(capabilities)},
        approvedAtMs: Date.now(),
      });
    })()`,
  );
}

// Script that calls get_commands via the test seam and returns the serialised
// list, polling until __pidroidTest.getCommands resolves (the worker must be
// up) — same shape as extension-loading.spec.ts's POLL_GET_COMMANDS.
const POLL_GET_COMMANDS = `
(async () => {
  const deadline = Date.now() + 20000;
  while (Date.now() < deadline) {
    if (typeof window.__pidroidTest?.getCommands === 'function') {
      try {
        const cmds = await window.__pidroidTest.getCommands();
        return JSON.stringify(cmds);
      } catch (e) {
        await new Promise(r => setTimeout(r, 300));
        continue;
      }
    }
    await new Promise(r => setTimeout(r, 300));
  }
  return 'timeout';
})()
`.trim();

async function getCommandNames(port: number): Promise<string[]> {
  const raw = (await evaluateInTarget(port, "page", POLL_GET_COMMANDS)) as string;
  expect(raw, "get_commands timed out waiting for worker to be ready").not.toBe("timeout");
  const commands = JSON.parse(raw) as { name: string }[];
  return commands.map((c) => c.name);
}

/**
 * Navigate to the Diagnostics tab (src/App.tsx's <nav className="tab-bar">,
 * src/ui/DiagnosticsView.tsx) and read back every `.extension-error-item`
 * entry, expanding each to capture its `.diag-detail` message text.
 * DiagnosticsView's extensionErrors state is fed by client.onExtensionError,
 * which replays a ring buffer of past extension_error events (src/pi-rpc/client.ts)
 * — so navigating here after boot, regardless of exact timing, still surfaces
 * the boot-time refusal diagnostic emitted from worker.ts's pendingExtensionErrors.
 */
const READ_EXTENSION_DIAGNOSTICS = `
(async () => {
  const sleep = (ms) => new Promise(r => setTimeout(r, ms));

  const diagTab = await (async () => {
    const deadline = Date.now() + 10000;
    while (Date.now() < deadline) {
      const btn = [...document.querySelectorAll('button.tab')]
        .find(b => b.textContent.trim() === 'Diagnostics');
      if (btn) return btn;
      await sleep(200);
    }
    throw new Error('Diagnostics tab button not found');
  })();
  diagTab.click();

  const deadline = Date.now() + 8000;
  while (Date.now() < deadline) {
    if (document.querySelector('.diagnostics')) break;
    await sleep(200);
  }

  const items = [...document.querySelectorAll('.extension-error-item')];
  const out = [];
  for (const item of items) {
    const source = item.querySelector('.diag-name')?.textContent || '';
    item.click(); // expand — .diag-detail only renders once expandedErrors has this index
    await sleep(100);
    const detail = item.querySelector('.diag-detail')?.textContent || '';
    out.push({ source, detail });
  }
  return JSON.stringify(out);
})()
`.trim();

interface ExtensionDiagEntry {
  source: string;
  detail: string;
}

async function readExtensionDiagnostics(port: number): Promise<ExtensionDiagEntry[]> {
  const raw = (await evaluateInTarget(port, "page", READ_EXTENSION_DIAGNOSTICS)) as string;
  return JSON.parse(raw) as ExtensionDiagEntry[];
}

describe("extension pin (Android): round-trip, tamper refusal, restart persistence", () => {
  beforeAll(async () => {
    const devices = await listDevices();
    if (devices.length === 0) {
      throw new Error("No emulator/device attached. Run `emulator -avd <name>` first.");
    }
  }, 10_000);

  afterAll(async () => {
    await forceStopApp();
  });

  it(
    "pin round-trip loads the bundle, tamper without re-pin is refused, and the pin survives a real app restart",
    async () => {
      // ── Leg 1: clean boot, write + pin probe.js, restart, expect it loads ──

      let port = await bootAppClean();

      const probeContent = PROBE_EXTENSION_V1;
      await writeExtensionBundle(port, "probe.js", probeContent);
      await pinExtension(port, "probe", probeContent, ["register-command"]);

      // Reload (restart, NOT clear data) so OPFSResourceLoader.loadExtensionsAsync
      // reruns at boot and consults the real ExtensionPinStore for the bundle
      // just pinned above.
      port = await restartApp();

      const namesAfterPin = await getCommandNames(port);
      expect(
        namesAfterPin,
        `expected /probe-cmd after pin+reload; got ${JSON.stringify(namesAfterPin)}`,
      ).toContain("/probe-cmd");

      // No refusal diagnostic for the bundle we just legitimately approved.
      const diagAfterPin = await readExtensionDiagnostics(port);
      expect(diagAfterPin.some((e) => e.source.includes("probe.js"))).toBe(false);

      // ── Leg 2: tamper — pin tamper.js for V1, then overwrite its bytes to V2
      //    WITHOUT re-pinning, restart, expect real check_extension_pin refuses ──

      await writeExtensionBundle(port, "tamper.js", TAMPER_EXTENSION_V1);
      await pinExtension(port, "tamper", TAMPER_EXTENSION_V1);
      // Rewrite the SAME file's bytes with no corresponding pin_extension call.
      // The ledger still holds sha256(TAMPER_EXTENSION_V1); the bytes on disk
      // now hash to sha256(TAMPER_EXTENSION_V2) — a mismatch the fail-closed
      // checkPin() in opfs-resource-loader.ts must catch before any eval.
      await writeExtensionBundle(port, "tamper.js", TAMPER_EXTENSION_V2);

      port = await restartApp();

      const namesAfterTamper = await getCommandNames(port);
      expect(
        namesAfterTamper,
        `tampered bundle must not register either version's command; got ${JSON.stringify(namesAfterTamper)}`,
      ).not.toContain("/tamper-cmd-v1");
      expect(namesAfterTamper).not.toContain("/tamper-cmd-v2");
      // probe.js is untouched by this leg — its continued presence proves the
      // refusal is scoped to tamper.js, not a loader-wide failure.
      expect(namesAfterTamper).toContain("/probe-cmd");

      const diagAfterTamper = await readExtensionDiagnostics(port);
      const tamperDiag = diagAfterTamper.find((e) => e.source.includes("tamper.js"));
      expect(
        tamperDiag,
        `expected a Diagnostics entry for tamper.js; got ${JSON.stringify(diagAfterTamper)}`,
      ).toBeDefined();
      // Matches opfs-resource-loader.ts's exact refusal wording: "... is not
      // approved for this content (unpinned or modified since approval; ...)".
      expect(tamperDiag!.detail).toMatch(/not approved/i);

      // ── Leg 3: restart persistence — force-stop + relaunch AGAIN, with zero
      //    further pin_extension calls in between, and confirm probe.js still
      //    loads without re-approval. This is the worker-restart/persistence
      //    proof: the ONLY way probe's command can still appear here is if the
      //    Rust ExtensionPinStore actually reloaded probe's pin from
      //    `.extension-pins.json` on disk in a brand-new process — an
      //    in-memory-only ledger would have been destroyed by the force-stop
      //    above (leg 2's restart) or this one, and probe would have needed a
      //    re-pin to keep loading. ──

      port = await restartApp();

      const namesAfterSecondRestart = await getCommandNames(port);
      expect(
        namesAfterSecondRestart,
        `pin must persist across a real app restart with no re-approval; got ${JSON.stringify(namesAfterSecondRestart)}`,
      ).toContain("/probe-cmd");
      // tamper.js remains refused too — its on-disk bytes are still the
      // mismatched V2 content and no re-pin call has happened since leg 2.
      expect(namesAfterSecondRestart).not.toContain("/tamper-cmd-v1");
      expect(namesAfterSecondRestart).not.toContain("/tamper-cmd-v2");
    },
    // Four full boot/restart cycles (60s CDP wait + 30s worker-boot wait each,
    // realistically far less) + polling overhead. 420s is generous headroom.
    420_000,
  );
});
