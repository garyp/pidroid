/**
 * Unit tests for capability scoping in wrapPiForExtension (Task 4).
 *
 * Covers:
 * - a fully-declared grant (ALL_CAPABILITIES) reaches raw for every gated method
 * - a partial grant lets declared methods through and throws named errors for
 *   the rest
 * - `on`'s handler ctx is always scoped (scopeCtx wraps the ctx the runner
 *   mints at dispatch time)
 * - registerCommand / registerTool / registerShortcut also scope their ctx
 *   argument when granted
 * - pi.ui tree builders are present regardless of grant (not gated)
 * - pi.fetch is deps.netFetch when `network` is granted, and absent otherwise
 */
import { describe, expect, it, vi } from "vitest";
import { wrapPiForExtension, type ExtensionHostDeps } from "../src/agent/extension-host";
import { toGrant, ALL_CAPABILITIES, type CapabilityGrant } from "../src/agent/extension-capabilities";

function makeRawPi() {
  return {
    on: vi.fn(),
    registerTool: vi.fn(),
    registerCommand: vi.fn(),
    registerProvider: vi.fn(),
    unregisterProvider: vi.fn(),
    registerShortcut: vi.fn(),
    registerEntryRenderer: vi.fn(),
    registerMessageRenderer: vi.fn(),
  };
}

const NO_DEPS: ExtensionHostDeps = { getHistory: () => [], registerCompactableType: () => {} };

describe("wrapPiForExtension: capability gating", () => {
  it("a fully-declared grant reaches raw for every gated method", () => {
    const raw = makeRawPi();
    const grant = toGrant(ALL_CAPABILITIES);
    const pi = wrapPiForExtension("full-ext", raw as never, NO_DEPS, grant) as unknown as Record<
      string,
      (...args: unknown[]) => unknown
    >;

    pi["registerTool"]!({ execute: () => "ok" });
    pi["registerCommand"]!("cmd", { handler: () => "ok" });
    pi["registerProvider"]!("prov", {});
    pi["unregisterProvider"]!("prov");
    pi["registerShortcut"]!("ctrl+x", { handler: () => "ok" });
    pi["registerEntryRenderer"]!("custom", () => undefined);
    pi["registerMessageRenderer"]!("custom", () => undefined);

    expect(raw.registerTool).toHaveBeenCalled();
    expect(raw.registerCommand).toHaveBeenCalled();
    expect(raw.registerProvider).toHaveBeenCalled();
    expect(raw.unregisterProvider).toHaveBeenCalled();
    expect(raw.registerShortcut).toHaveBeenCalled();
    expect(raw.registerEntryRenderer).toHaveBeenCalled();
    // registerMessageRenderer is intercepted into the renderer map, not
    // passed through to raw — asserting it did NOT throw is the contract.
    expect(raw.registerMessageRenderer).not.toHaveBeenCalled();
  });

  it("register-command only: registerCommand reaches raw; registerTool/registerProvider throw named errors", () => {
    const raw = makeRawPi();
    const grant: CapabilityGrant = new Set(["register-command"]);
    const pi = wrapPiForExtension("partial-ext", raw as never, NO_DEPS, grant) as unknown as Record<
      string,
      (...args: unknown[]) => unknown
    >;

    pi["registerCommand"]!("cmd", { handler: () => "ok" });
    expect(raw.registerCommand).toHaveBeenCalled();

    expect(() => pi["registerTool"]!({ execute: () => "ok" })).toThrow(/register-tool/);
    // registerProvider is gated on "register-provider" (not "network") since
    // the register-provider/network split — this grant holds neither, so the
    // denied() stub throws naming "register-provider", the METHOD_CAP gate it
    // fails first.
    expect(() => pi["registerProvider"]!("prov", {})).toThrow(/register-provider/);
    expect(raw.registerTool).not.toHaveBeenCalled();
    expect(raw.registerProvider).not.toHaveBeenCalled();
  });

  it("gated-out registerShortcut and registerMessageRenderer throw naming the 'ui' capability", () => {
    const raw = makeRawPi();
    const grant: CapabilityGrant = new Set([]);
    const pi = wrapPiForExtension("no-ui-ext", raw as never, NO_DEPS, grant) as unknown as Record<
      string,
      (...args: unknown[]) => unknown
    >;

    expect(() => pi["registerShortcut"]!("ctrl+x", { handler: () => "ok" })).toThrow(/ui/);
    expect(() => pi["registerMessageRenderer"]!("custom", () => undefined)).toThrow(/ui/);
    expect(() => pi["registerEntryRenderer"]!("custom", () => undefined)).toThrow(/ui/);
  });

  it("thrown errors name the extension", () => {
    const raw = makeRawPi();
    const grant: CapabilityGrant = new Set([]);
    const pi = wrapPiForExtension("named-ext", raw as never, NO_DEPS, grant) as unknown as Record<
      string,
      (...args: unknown[]) => unknown
    >;

    expect(() => pi["registerTool"]!({ execute: () => "ok" })).toThrow(/named-ext/);
  });

  it("on's handler ctx is scoped: without sessions:all, ctx.switchSession throws", () => {
    const raw = makeRawPi();
    const grant: CapabilityGrant = toGrant([]);
    const pi = wrapPiForExtension("scoped-ext", raw as never, NO_DEPS, grant) as unknown as {
      on: (event: string, handler: (event: unknown, ctx: { switchSession: () => string }) => void) => void;
    };

    let seenCtx: { switchSession: () => string } | undefined;
    pi.on("session_start", (_e, ctx) => {
      seenCtx = ctx;
    });

    // The raw pi received a wrapped handler — invoke it as the runner would,
    // with a fake ctx it minted at dispatch time.
    const rawHandler = raw.on.mock.calls[0]![1] as (e: unknown, ctx: { switchSession: () => string }) => void;
    rawHandler({}, { switchSession: () => "x" });

    expect(seenCtx).toBeDefined();
    expect(() => seenCtx!.switchSession()).toThrow(/sessions:all/);
  });

  it("on's handler ctx is scoped: with sessions:all, ctx.switchSession passes through", () => {
    const raw = makeRawPi();
    const grant: CapabilityGrant = toGrant(["sessions:all"]);
    const pi = wrapPiForExtension("scoped-ext-2", raw as never, NO_DEPS, grant) as unknown as {
      on: (event: string, handler: (event: unknown, ctx: { switchSession: () => string }) => void) => void;
    };

    let seenCtx: { switchSession: () => string } | undefined;
    pi.on("session_start", (_e, ctx) => {
      seenCtx = ctx;
    });

    const rawHandler = raw.on.mock.calls[0]![1] as (e: unknown, ctx: { switchSession: () => string }) => void;
    rawHandler({}, { switchSession: () => "x" });

    expect(seenCtx).toBeDefined();
    expect(seenCtx!.switchSession()).toBe("x");
  });

  it("registerCommand's handler ctx (2nd arg) is scoped when granted", () => {
    const raw = makeRawPi();
    const grant: CapabilityGrant = toGrant(["register-command"]);
    const pi = wrapPiForExtension("cmd-ext", raw as never, NO_DEPS, grant) as unknown as {
      registerCommand: (name: string, opts: { handler: (args: string, ctx: { switchSession: () => string }) => void }) => void;
    };

    let seenCtx: { switchSession: () => string } | undefined;
    pi.registerCommand("mycmd", {
      handler: (_args, ctx) => {
        seenCtx = ctx;
      },
    });

    const rawOpts = raw.registerCommand.mock.calls[0]![1] as {
      handler: (args: string, ctx: { switchSession: () => string }) => void;
    };
    rawOpts.handler("", { switchSession: () => "x" });

    expect(seenCtx).toBeDefined();
    expect(() => seenCtx!.switchSession()).toThrow(/sessions:all/);
  });

  it("registerTool's execute ctx (last arg) is scoped when granted", () => {
    const raw = makeRawPi();
    const grant: CapabilityGrant = toGrant(["register-tool"]);
    const pi = wrapPiForExtension("tool-ext", raw as never, NO_DEPS, grant) as unknown as {
      registerTool: (def: {
        execute: (
          id: string,
          params: unknown,
          signal: unknown,
          onUpdate: unknown,
          ctx: { switchSession: () => string },
        ) => unknown;
      }) => void;
    };

    let seenCtx: { switchSession: () => string } | undefined;
    pi.registerTool({
      execute: (_id, _params, _signal, _onUpdate, ctx) => {
        seenCtx = ctx;
        return "ok";
      },
    });

    const rawDef = raw.registerTool.mock.calls[0]![0] as {
      execute: (
        id: string,
        params: unknown,
        signal: unknown,
        onUpdate: unknown,
        ctx: { switchSession: () => string },
      ) => unknown;
    };
    rawDef.execute("id1", {}, undefined, undefined, { switchSession: () => "x" });

    expect(seenCtx).toBeDefined();
    expect(() => seenCtx!.switchSession()).toThrow(/sessions:all/);
  });

  it("registerShortcut's handler ctx (only arg) is scoped when granted", () => {
    const raw = makeRawPi();
    const grant: CapabilityGrant = toGrant(["ui"]);
    const pi = wrapPiForExtension("shortcut-ext", raw as never, NO_DEPS, grant) as unknown as {
      registerShortcut: (key: string, opts: { handler: (ctx: { switchSession: () => string }) => void }) => void;
    };

    let seenCtx: { switchSession: () => string } | undefined;
    pi.registerShortcut("ctrl+x", {
      handler: (ctx) => {
        seenCtx = ctx;
      },
    });

    const rawOpts = raw.registerShortcut.mock.calls[0]![1] as {
      handler: (ctx: { switchSession: () => string }) => void;
    };
    rawOpts.handler({ switchSession: () => "x" });

    expect(seenCtx).toBeDefined();
    expect(() => seenCtx!.switchSession()).toThrow(/sessions:all/);
  });

  it("pi.ui.Text is present regardless of grant", () => {
    const raw = makeRawPi();
    const grant: CapabilityGrant = new Set([]);
    const pi = wrapPiForExtension("no-caps-ext", raw as never, NO_DEPS, grant) as unknown as {
      ui: Record<string, unknown>;
    };

    expect(typeof pi.ui["Text"]).toBe("function");
  });

  it("network grant sets wrapped.fetch to deps.netFetch", () => {
    const raw = makeRawPi();
    const netFetch = vi.fn();
    const deps: ExtensionHostDeps = { ...NO_DEPS, netFetch };
    const grant: CapabilityGrant = toGrant(["network"]);
    const pi = wrapPiForExtension("fetch-ext", raw as never, deps, grant) as unknown as {
      fetch?: unknown;
    };

    expect(pi.fetch).toBe(netFetch);
  });

  it("without network, pi.fetch is absent", () => {
    const raw = makeRawPi();
    const netFetch = vi.fn();
    const deps: ExtensionHostDeps = { ...NO_DEPS, netFetch };
    const grant: CapabilityGrant = toGrant([]);
    const pi = wrapPiForExtension("no-fetch-ext", raw as never, deps, grant) as unknown as {
      fetch?: unknown;
    };

    expect(pi.fetch).toBeUndefined();
  });
});
