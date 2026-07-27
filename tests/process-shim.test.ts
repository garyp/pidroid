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
import { describe, expect, it } from "vitest";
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
