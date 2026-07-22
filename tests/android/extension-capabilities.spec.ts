// Android emulator verification for Phase 3's extension capability scoping
// (Task 8 — see .superpowers/sdd/task-8-brief.md).
//
// Exercises the REAL production paths end to end through a real Android
// WebView + real Tauri IPC + the real Rust ExtensionPinStore
// (src-tauri/src/extension_pins.rs) — no mocks:
//
//   - src/agent/extension-capabilities.ts: parseCapabilityManifest / toGrant /
//     DEFAULT_CAPABILITIES.
//   - src/agent/extension-host.ts: wrapPiForExtension's per-method capability
//     gating (METHOD_CAP, denied()).
//   - src/agent/opfs-resource-loader.ts: loadExtensionsAsync's fail-closed pin
//     check, the `new Function(..., ...SHADOWED_GLOBALS, source)` CJS shim
//     that shadows ambient globals, and toGrant(pin.capabilities) wiring.
//   - src-tauri/src/extension_pins.rs: pin_extension / check_extension_pin.
//
// Mirrors tests/e2e/extension-capabilities.spec.ts's three scenarios (commit
// a3e9089), adapted to Android's IPC/CDP mechanics — same trick that spec
// uses to observe otherwise-unobservable-from-outside state: a bundle encodes
// `typeof navigator` / `typeof pi.fetch` into ITS OWN registered command's
// description string, which get_commands (the same Pi RPC command
// extension-loading.spec.ts / extension-pin.spec.ts already exercise) then
// returns verbatim (pi-rpc-server.ts's get_commands case passes
// `cmd.description` through untouched) — a real-wire-path witness of
// SHADOWED_GLOBALS and the network capability gate, not a synthetic stub. It
// also adds a fourth scenario the brief calls out explicitly: a truly
// default-manifest (empty declared capabilities) bundle gets ONLY
// DEFAULT_CAPABILITIES (["events:current-session"]) — NOT register-command
// for free — so calling pi.registerCommand from such a bundle must also be
// refused. This exercises the exact same denied()-throw -> per-bundle
// try/catch -> extension_error diagnostic path as the undeclared-register-tool
// case, just for a different gated method with an empty (not merely
// mismatched) capability set.
//
// The pinning mechanism (pin_extension invoke computed via in-page Web Crypto
// SHA-256, matching src/agent/extension-hash.ts's sha256Hex) is copied
// verbatim from extension-pin.spec.ts's pinExtension() helper, added in
// commit 04acbbe and extended for capabilities in commit b234b3d.
//
// All four bundles are written + pinned in ONE clean boot, then a SINGLE
// restart exercises loadExtensionsAsync for all of them at once — they use
// distinct filenames/extension names so they cannot interfere with each
// other's pin or diagnostics, and batching avoids paying for four separate
// boot/restart cycles (each ~30-90s) when one is sufficient.
//
// UNVERIFIED ON-DEVICE: authored without a local Android emulator available
// in this environment (no adb/SDK/emulator on PATH). Statically checked
// (`npx tsc --noEmit`) and cross-referenced against the real Rust command
// signatures, the real denied() error string, and the real SHADOWED_GLOBALS
// list, but never run against a real device. Must be run in CI (or manually
// against an emulator) before being trusted.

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

// ---------------------------------------------------------------------------
// Fixture bundles.
// ---------------------------------------------------------------------------

// Declares only `register-command`, pinned with exactly that. Its registered
// command's description encodes `typeof navigator` (must be "undefined" —
// SHADOWED_GLOBALS in opfs-resource-loader.ts) and `typeof pi.fetch` (must be
// "undefined" — `network` was not declared/granted), so get_commands's
// returned description is a direct real-wire-path witness of both the
// declared-capability-works case AND the ambient-global-shadowing case.
const DECLARED_EXTENSION_JS = `
/* @pidroid-manifest {"capabilities":["register-command"]} */
module.exports = function(pi) {
  pi.registerCommand("probe-cmd", {
    description: "nav:" + typeof navigator + " fetch:" + typeof pi.fetch,
    handler: async function() {}
  });
};
`.trim();

// No manifest needed — pinned directly (capabilities below) with
// "register-tool" omitted. Calling pi.registerTool is the FIRST statement in
// the factory (no other pi.* calls precede it), so if wrapPiForExtension's
// denied() stub throws, nothing else from this bundle ever registers.
const UNDECLARED_TOOL_EXTENSION_JS = `
module.exports = function(pi) {
  pi.registerTool({
    name: "undeclared-tool",
    description: "should never register — no register-tool capability",
    parameters: { type: "object", properties: {} },
    execute: async function() { return "should not run"; }
  });
};
`.trim();

// No manifest — the "default manifest" case: pinned with an EMPTY
// capabilities array (see pinExtension() call below), so
// toGrant([]) = {"events:current-session"} only. register-command is NOT a
// default capability, so calling pi.registerCommand must also be refused —
// proving the default grant isn't silently broader than
// DEFAULT_CAPABILITIES in src/agent/extension-capabilities.ts.
const DEFAULT_CAPS_EXTENSION_JS = `
module.exports = function(pi) {
  pi.registerCommand("should-never-appear-cmd", {
    description: "should never register — default manifest grants only events:current-session",
    handler: async function() {}
  });
};
`.trim();

// Pinned directly with capabilities including "network" (and
// "register-command", to expose the observation channel). Its command's
// description encodes `typeof pi.fetch`, which must be "function" —
// wrapPiForExtension only assigns wrapped.fetch when `network` is granted
// AND a netFetch dep is supplied (src/agent/worker.ts wires the real
// netHostApi.fetchBuffered as that dep in production).
const NETWORK_EXTENSION_JS = `
module.exports = function(pi) {
  pi.registerCommand("net-cmd", {
    description: "fetch:" + typeof pi.fetch,
    handler: async function() {}
  });
};
`.trim();

// ---------------------------------------------------------------------------
// Boot helpers (mirror tests/android/extension-pin.spec.ts's
// bootAppClean()/restartApp() split and pinExtension()/writeExtensionBundle()
// helpers exactly, since this spec exercises the identical
// pin_extension/check_extension_pin/loadExtensionsAsync machinery — just with
// different bundle content and capability arrays).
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
 * Restart the app WITHOUT clearing app data, so loadExtensionsAsync reruns at
 * boot against the bundles + pins written in the clean boot above (this is
 * how a real app restart, NOT a data wipe, is required for the loader to even
 * see the pins — see extension-pin.spec.ts's restartApp() for the fuller
 * rationale).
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
 * worker-routed `writeOPFS` test-seam helper — NOT Tauri fs_bridge, since
 * OPFSResourceLoader reads user bundles from the OPFS-backed
 * src/stubs/node-fs.ts, not the real filesystem. Requires the worker to
 * already be booted, or the write lands in the wrong WebView's OPFS origin.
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
 * (Web Crypto SHA-256 over UTF-8 bytes -> lowercase hex). window.__TAURI_
 * INTERNALS__ is only injected into the main document (see AGENTS.md's
 * "Workers don't get __TAURI_INTERNALS__ on Android" gotcha) — exactly the
 * "page" CDP target used here.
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

interface SlashCommandInfo {
  name: string;
  description?: string;
  source: string;
}

// Script that calls get_commands via the test seam and returns the serialised
// list, polling until __pidroidTest.getCommands resolves (the worker must be
// up) — same shape as extension-loading.spec.ts's POLL_GET_COMMANDS /
// extension-pin.spec.ts's getCommandNames.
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

async function getCommands(port: number): Promise<SlashCommandInfo[]> {
  const raw = (await evaluateInTarget(port, "page", POLL_GET_COMMANDS)) as string;
  expect(raw, "get_commands timed out waiting for worker to be ready").not.toBe("timeout");
  return JSON.parse(raw) as SlashCommandInfo[];
}

/**
 * Navigate to the Diagnostics tab (src/App.tsx's <nav className="tab-bar">,
 * src/ui/DiagnosticsView.tsx) and read back every `.extension-error-item`
 * entry, expanding each to capture its `.diag-detail` message text. Verbatim
 * copy of extension-pin.spec.ts's READ_EXTENSION_DIAGNOSTICS /
 * readExtensionDiagnostics — see that file's docstring for why replaying
 * client.onExtensionError's ring buffer means navigating here after boot
 * still surfaces the boot-time refusal diagnostic regardless of exact timing.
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

describe("extension capability scoping (Android): declared works, undeclared refused, globals shadowed, network gate", () => {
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
    "loads a correctly-scoped bundle, refuses two under-capabilitied bundles with a named diagnostic, " +
      "and gates pi.fetch behind the network capability — all over real IPC and the real Rust pin store",
    async () => {
      // ── Clean boot, then write + pin all four bundles in one pass ──

      let port = await bootAppClean();

      await writeExtensionBundle(port, "probe.js", DECLARED_EXTENSION_JS);
      await pinExtension(port, "probe", DECLARED_EXTENSION_JS, ["register-command"]);

      await writeExtensionBundle(port, "undeclared-tool-ext.js", UNDECLARED_TOOL_EXTENSION_JS);
      // Pinned with "register-command" but NOT "register-tool" — the bundle
      // only ever calls pi.registerTool, so this capability grant is
      // deliberately irrelevant to what the bundle actually does; it exists
      // only to prove the refusal is capability-specific, not "unpinned".
      await pinExtension(port, "undeclared-tool-ext", UNDECLARED_TOOL_EXTENSION_JS, ["register-command"]);

      await writeExtensionBundle(port, "default-caps-ext.js", DEFAULT_CAPS_EXTENSION_JS);
      // Pinned with an EMPTY capabilities array — the "default manifest" case.
      await pinExtension(port, "default-caps-ext", DEFAULT_CAPS_EXTENSION_JS, []);

      await writeExtensionBundle(port, "net-ext.js", NETWORK_EXTENSION_JS);
      await pinExtension(port, "net-ext", NETWORK_EXTENSION_JS, ["register-command", "network"]);

      // Restart (NOT clear data) so OPFSResourceLoader.loadExtensionsAsync
      // reruns at boot and consults the real ExtensionPinStore for all four
      // bundles just pinned above.
      port = await restartApp();

      const commands = await getCommands(port);
      const names = commands.map((c) => c.name);

      // ── (a) Declared works + (c) globals shadowed + half of (d) ──
      const probeCmd = commands.find((c) => c.name === "/probe-cmd");
      expect(probeCmd, `expected /probe-cmd; got ${JSON.stringify(names)}`).toBeDefined();
      // Ambient global shadowed: navigator read as "undefined" inside the bundle
      // (SHADOWED_GLOBALS in opfs-resource-loader.ts).
      expect(probeCmd!.description).toContain("nav:undefined");
      // Undeclared network: pi.fetch was absent inside this bundle (it only
      // declared register-command).
      expect(probeCmd!.description).toContain("fetch:undefined");

      // ── (b) Undeclared refused (register-tool) ──
      // NB: get_commands enumerates extension *commands*, never agent *tools*,
      // so this absence would hold regardless of gating — it is a sanity guard,
      // not the load-bearing check. The real proof that register-tool gating
      // fired is the named extension_error diagnostic asserted below (the
      // denied() stub's message for undeclared-tool-ext.js).
      expect(names, "undeclared-tool must never register").not.toContain("/undeclared-tool");

      // ── Default-manifest / empty-caps refused (register-command) ──
      expect(names, "should-never-appear-cmd must never register").not.toContain(
        "/should-never-appear-cmd",
      );

      // ── (d) network capability exposes pi.fetch as a function ──
      const netCmd = commands.find((c) => c.name === "/net-cmd");
      expect(netCmd, `expected /net-cmd; got ${JSON.stringify(names)}`).toBeDefined();
      expect(netCmd!.description).toContain("fetch:function");

      // ── Diagnostics: exactly the two under-capabilitied bundles surface a
      //    named extension_error; the two correctly-scoped bundles do not. ──
      const diagnostics = await readExtensionDiagnostics(port);

      const toolDiag = diagnostics.find((e) => e.source.includes("undeclared-tool-ext.js"));
      expect(
        toolDiag,
        `expected a Diagnostics entry for undeclared-tool-ext.js; got ${JSON.stringify(diagnostics)}`,
      ).toBeDefined();
      // wrapPiForExtension's denied() stub's exact error message
      // (src/agent/extension-host.ts).
      expect(toolDiag!.detail).toMatch(
        /extension 'undeclared-tool-ext' called registerTool without the 'register-tool' capability/,
      );

      const defaultCapsDiag = diagnostics.find((e) => e.source.includes("default-caps-ext.js"));
      expect(
        defaultCapsDiag,
        `expected a Diagnostics entry for default-caps-ext.js; got ${JSON.stringify(diagnostics)}`,
      ).toBeDefined();
      expect(defaultCapsDiag!.detail).toMatch(
        /extension 'default-caps-ext' called registerCommand without the 'register-command' capability/,
      );

      expect(diagnostics.some((e) => e.source.includes("probe.js"))).toBe(false);
      expect(diagnostics.some((e) => e.source.includes("net-ext.js"))).toBe(false);
    },
    // One clean boot (60s CDP wait + 30s worker-boot wait) + one restart
    // (same waits) + polling overhead for four writes/pins and the
    // diagnostics UI walk. 180s is generous headroom.
    180_000,
  );
});
