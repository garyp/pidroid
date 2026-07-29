// Regression guard for the dev-server boot crash: "Cannot read properties of
// undefined (reading 'bun')".
//
// Vite's dev client (vite/dist/client/env.mjs) materialises every `define` key
// onto globals at runtime by walking its segments. vite.config.ts defines
// "process.env.PI_PACKAGE_DIR", so on the dev server a bare
// `globalThis.process = { env: {…} }` — no `versions` — exists *before* any
// application module evaluates. process-shim's old
// `if (typeof process === "undefined")` guard therefore installed nothing, and
// pi-coding-agent's config.js threw on `process.versions.bun` at module load,
// killing the whole app boot. Every Playwright spec failed at waitForWorkerBoot.
//
// It never reproduced in a production build (where `define` is a static text
// substitution with no runtime global) or in vitest (where Node's real
// `process` has `versions`) — which is exactly why it needs its own test.
import { afterEach, describe, expect, it, vi } from "vitest";
import { applyProcessDefaults } from "../src/stubs/process-shim";

describe("applyProcessDefaults", () => {
  it("fills in versions on the bare process object Vite's dev client leaves behind", () => {
    const viteDevProcess: Record<string, unknown> = {
      env: { PI_PACKAGE_DIR: "/assets/pi-coding-agent" },
    };

    applyProcessDefaults(viteDevProcess);

    // The load-bearing assertion: `versions` must be an object. Reading
    // `.bun` off `undefined` is a TypeError, whereas reading it off `{}` is the
    // falsy answer the runtime gate wants.
    expect(viteDevProcess.versions).toEqual({});
    expect(() => (viteDevProcess.versions as { bun?: string }).bun).not.toThrow();
  });

  it("leaves fields that are already present alone", () => {
    const existing: Record<string, unknown> = {
      env: { PI_PACKAGE_DIR: "/assets/pi-coding-agent" },
      platform: "linux",
    };

    applyProcessDefaults(existing);

    // env must survive intact — it carries the PI_PACKAGE_DIR define, and
    // clobbering it would point pi's docs paths at the wrong mount.
    expect(existing.env).toEqual({ PI_PACKAGE_DIR: "/assets/pi-coding-agent" });
    expect(existing.platform).toBe("linux");
  });

  it("populates an empty object with the full WebView-runtime shape", () => {
    const fresh: Record<string, unknown> = {};

    applyProcessDefaults(fresh);

    expect(fresh.platform).toBe("browser");
    expect(fresh.versions).toEqual({});
    expect(typeof fresh.cwd).toBe("function");
    expect(typeof fresh.nextTick).toBe("function");
    expect((fresh.cwd as () => string)()).toBe("/");
  });
});

describe("process-shim module side effect", () => {
  const realProcess = globalThis.process;

  afterEach(() => {
    Object.defineProperty(globalThis, "process", {
      value: realProcess,
      writable: true,
      configurable: true,
    });
  });

  it("fills in a process the Vite dev client already installed", async () => {
    // This is the test that actually pins the fix. Every assertion in the block
    // above still passes if `applyProcessDefaults(...)` is moved back inside an
    // `if (typeof process === "undefined")` guard — which is exactly the bug.
    // Only driving the module's side effect against a pre-existing `process`
    // catches that.
    //
    // The fixture is the precise shape vite/dist/client/env.mjs leaves behind
    // when vite.config.ts declares `define: { "process.env.PI_PACKAGE_DIR" }`:
    // an object with `env` and nothing else.
    Object.defineProperty(globalThis, "process", {
      value: { env: { PI_PACKAGE_DIR: "/assets/pi-coding-agent" } },
      writable: true,
      configurable: true,
    });

    vi.resetModules();
    await import("../src/stubs/process-shim");

    const installed = globalThis.process as unknown as Record<string, unknown>;
    // pi-coding-agent's config.js reads process.versions.bun at module load.
    expect(typeof installed.versions).toBe("object");
    expect(installed.versions).not.toBeNull();
    // The define'd env survives — clobbering it would point pi's docs paths at
    // the wrong mount.
    expect((installed.env as Record<string, string>).PI_PACKAGE_DIR).toBe(
      "/assets/pi-coding-agent",
    );
  });
});
