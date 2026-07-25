/**
 * Dogfood test for Task 4b: every built-in extension declares its OWN minimal
 * capability set (per worker.ts's built-in list), and each declaration is both
 * SUFFICIENT (the extension registers/runs cleanly under exactly that grant)
 * and NECESSARY (dropping any one declared capability breaks something real
 * — a registration-time throw, or a runtime failure surfaced through the
 * extension's own tool/command result).
 *
 * This exercises the REAL built-in factories from src/extensions-default/*
 * wrapped through the REAL wrapPiForExtension (src/agent/extension-host.ts),
 * not a stand-in — an under-declared capability in worker.ts's list would
 * fail here, which is the point of the dogfood.
 *
 * The capability table below mirrors worker.ts's built-in list (Task 4b Step
 * 2). If worker.ts's declarations ever drift from this table, keep them in
 * sync — this file is the executable spec for what each built-in needs.
 */
import { describe, it, expect, vi } from "vitest";
import type { Mock } from "vitest";
import { wrapPiForExtension, resetRegisteredRenderers, type ExtensionHostDeps } from "../src/agent/extension-host";
import { ALL_CAPABILITIES, toGrant, type Capability, type CapabilityGrant } from "../src/agent/extension-capabilities";

import { mobileDefaultsFactory } from "../src/extensions-default/mobile-defaults";
import { undoRedoFactory } from "../src/extensions-default/undo-redo";
import { todoFactory } from "../src/extensions-default/todo";
import { webFetchFactory } from "../src/extensions-default/web-fetch";
import { anthropicOAuthProviderFactory } from "../src/extensions-default/anthropic-oauth-provider";
import { localModelProviderFactory } from "../src/extensions-default/local-model-provider";
import { sampleChecklistFactory } from "../src/extensions-default/sample-checklist";
import { sampleProgressFactory } from "../src/extensions-default/sample-progress";
import { sampleFormFactory } from "../src/extensions-default/sample-form";
import { sampleFormattingFactory } from "../src/extensions-default/sample-formatting";
import { sampleSlotWidgetFactory } from "../src/extensions-default/sample-slot-widget";
import { cacheMissNoticesFactory } from "../src/extensions-default/cache-miss-notices";
import { testImageToolFactory } from "../src/extensions-default/test-image-tool";
import type { ExtensionAPI, ExtensionFactory } from "@earendil-works/pi-coding-agent";

const NO_DEPS: ExtensionHostDeps = { getHistory: () => [], registerCompactableType: () => {} };

// Mirrors worker.ts's built-in list (Task 4b Step 2). Kept side-by-side so a
// future edit to one prompts an edit to the other.
const DECLARED: Record<string, readonly Capability[]> = {
  "mobile-defaults": [],
  "undo-redo": ["ui", "register-command"],
  todo: ["ui", "register-tool", "register-command"],
  "web-fetch": ["register-tool", "network"],
  "anthropic-oauth": ["network"],
  "local-model-provider": ["network"],
  "sample-checklist": ["ui", "register-command"],
  "sample-progress": ["ui", "register-command"],
  "sample-form": ["ui", "register-command"],
  "sample-formatting": ["ui", "register-command"],
  "sample-slot-widget": ["ui", "register-command"],
  "cache-miss-notices": ["ui"],
  "test-image": ["register-tool"],
};

/** A raw pi stub that captures every registration call so tests can invoke the
 * (capability-scoped) handlers/execute fns the same way the real runner would. */
function makeCapturingRawPi() {
  const raw = {
    registerTool: vi.fn(),
    registerCommand: vi.fn(),
    registerProvider: vi.fn(),
    unregisterProvider: vi.fn(),
    registerShortcut: vi.fn(),
    registerEntryRenderer: vi.fn(),
    registerMessageRenderer: vi.fn(),
    on: vi.fn(),
    sendMessage: vi.fn(),
    appendEntry: vi.fn(),
  };
  return raw;
}

function findCall(mock: Mock, matchFirstArg: string): unknown[] | undefined {
  return mock.mock.calls.find((call) => call[0] === matchFirstArg);
}

describe("built-in extensions declare their minimal capabilities (dogfood)", () => {
  it("every declared capability set is a subset of ALL_CAPABILITIES", () => {
    for (const [name, caps] of Object.entries(DECLARED)) {
      for (const c of caps) {
        expect(ALL_CAPABILITIES, `${name} declares unknown capability ${c}`).toContain(c);
      }
    }
  });

  const registerOnly: Array<{ name: string; factory: ExtensionFactory; deps?: ExtensionHostDeps }> = [
    { name: "mobile-defaults", factory: mobileDefaultsFactory },
    { name: "test-image", factory: testImageToolFactory },
    {
      name: "anthropic-oauth",
      factory: anthropicOAuthProviderFactory({
        exchange: async () => ({ access: "a", refresh: "r", expires: 0 }),
        refresh: async () => ({ access: "a", expires: 0 }),
        pkce: async () => ({ verifier: "v", challenge: "c" }),
      }),
    },
    { name: "sample-checklist", factory: sampleChecklistFactory },
    { name: "sample-progress", factory: sampleProgressFactory },
    { name: "sample-form", factory: sampleFormFactory },
    { name: "sample-formatting", factory: sampleFormattingFactory },
    // cache-miss-notices: registerMessageRenderer (ui) + on("message_end")
    // (events default) at registration — both allowed under its declared grant.
    { name: "cache-miss-notices", factory: cacheMissNoticesFactory },
    // local-model-provider: pi.registerProvider() unconditionally at the top
    // of the factory (see local-model-provider.ts) — same "network"-gated
    // shape as anthropic-oauth above, even though it never touches pi.fetch
    // (its transport is Tauri invoke(), not the fetch shim). `invoke` is
    // never called at registration time, so a stub that throws if invoked is
    // fine here.
    {
      name: "local-model-provider",
      factory: localModelProviderFactory({
        invoke: (() => {
          throw new Error("invoke should not be called at registration time");
        }) as never,
      }),
    },
  ];

  for (const { name, factory } of registerOnly) {
    it(`${name}: registers cleanly under its declared grant`, () => {
      resetRegisteredRenderers();
      const raw = makeCapturingRawPi();
      const grant = toGrant(DECLARED[name]!);
      const pi = wrapPiForExtension(name, raw as never, NO_DEPS, grant);
      expect(() => factory(pi)).not.toThrow();
    });
  }

  // --- Necessity: dropping "register-command" breaks registration for every
  // built-in that declares it (registerCommand is called unconditionally at
  // the top of each of these factories). ---
  const needsRegisterCommand = [
    "sample-checklist",
    "sample-progress",
    "sample-form",
    "sample-formatting",
    "sample-slot-widget",
  ] as const;
  const factoriesByName: Record<string, ExtensionFactory> = {
    "sample-checklist": sampleChecklistFactory,
    "sample-progress": sampleProgressFactory,
    "sample-form": sampleFormFactory,
    "sample-formatting": sampleFormattingFactory,
    "sample-slot-widget": sampleSlotWidgetFactory,
  };
  for (const name of needsRegisterCommand) {
    it(`${name}: under-declaring (dropping register-command) breaks registration`, () => {
      resetRegisteredRenderers();
      const raw = makeCapturingRawPi();
      const reduced = new Set(DECLARED[name]!.filter((c) => c !== "register-command")) as CapabilityGrant;
      const pi = wrapPiForExtension(name, raw as never, NO_DEPS, reduced);
      expect(() => factoriesByName[name]!(pi)).toThrow(/register-command/);
    });
  }

  // --- Necessity: dropping "ui" breaks registration for the four built-ins
  // that call registerMessageRenderer unconditionally at registration time. ---
  const needsUiAtRegistration = ["sample-checklist", "sample-progress", "sample-form", "sample-formatting"] as const;
  for (const name of needsUiAtRegistration) {
    it(`${name}: under-declaring (dropping ui) breaks registration`, () => {
      resetRegisteredRenderers();
      const raw = makeCapturingRawPi();
      const reduced = new Set(DECLARED[name]!.filter((c) => c !== "ui")) as CapabilityGrant;
      const pi = wrapPiForExtension(name, raw as never, NO_DEPS, reduced);
      expect(() => factoriesByName[name]!(pi)).toThrow(/ui/);
    });
  }

  it("cache-miss-notices: under-declaring (dropping ui) breaks registration", () => {
    // registerMessageRenderer is ui-gated and called unconditionally at
    // registration, so dropping ui makes the factory throw immediately.
    resetRegisteredRenderers();
    const raw = makeCapturingRawPi();
    const pi = wrapPiForExtension("cache-miss-notices", raw as never, NO_DEPS, new Set<Capability>([]));
    expect(() => cacheMissNoticesFactory(pi)).toThrow(/ui/);
  });

  it("anthropic-oauth: under-declaring (dropping network) breaks registration", () => {
    const raw = makeCapturingRawPi();
    const factory = anthropicOAuthProviderFactory({
      exchange: async () => ({ access: "a", refresh: "r", expires: 0 }),
      refresh: async () => ({ access: "a", expires: 0 }),
      pkce: async () => ({ verifier: "v", challenge: "c" }),
    });
    const pi = wrapPiForExtension("anthropic-oauth", raw as never, NO_DEPS, new Set<Capability>([]));
    expect(() => factory(pi)).toThrow(/network/);
  });

  it("local-model-provider: under-declaring (dropping network) breaks registration", () => {
    const raw = makeCapturingRawPi();
    const factory = localModelProviderFactory({
      invoke: (() => {
        throw new Error("invoke should not be called at registration time");
      }) as never,
    });
    const pi = wrapPiForExtension("local-model-provider", raw as never, NO_DEPS, new Set<Capability>([]));
    expect(() => factory(pi)).toThrow(/network/);
  });

  // --- undo-redo: registerCommand-only at registration; ctx.ui is used
  // inside the command handlers (runtime, not registration time). ---
  describe("undo-redo", () => {
    it("registers cleanly under its declared grant", () => {
      const raw = makeCapturingRawPi();
      const pi = wrapPiForExtension("undo-redo", raw as never, NO_DEPS, toGrant(DECLARED["undo-redo"]!));
      expect(() => undoRedoFactory(pi)).not.toThrow();
      expect(raw.registerCommand).toHaveBeenCalledTimes(2);
    });

    it("under-declaring (dropping register-command) breaks registration", () => {
      const raw = makeCapturingRawPi();
      const reduced = new Set<Capability>(["ui"]);
      const pi = wrapPiForExtension("undo-redo", raw as never, NO_DEPS, reduced);
      expect(() => undoRedoFactory(pi)).toThrow(/register-command/);
    });

    it("under-declaring (dropping ui) breaks the /undo handler at invocation time", async () => {
      const raw = makeCapturingRawPi();
      const reduced = new Set<Capability>(["register-command"]);
      const pi = wrapPiForExtension("undo-redo", raw as never, NO_DEPS, reduced);
      undoRedoFactory(pi);

      const undoCall = findCall(raw.registerCommand, "undo")!;
      const handler = (undoCall[1] as { handler: (args: string, ctx: unknown) => Promise<void> }).handler;
      // ctx.ui is proxied to a throwing stub without "ui" — any access throws.
      await expect(handler("", { ui: { confirm: async () => true } })).rejects.toThrow(/ui/);
    });

    it("with its full declared grant, the /undo handler runs cleanly", async () => {
      const raw = makeCapturingRawPi();
      const pi = wrapPiForExtension("undo-redo", raw as never, NO_DEPS, toGrant(DECLARED["undo-redo"]!));
      undoRedoFactory(pi);

      const undoCall = findCall(raw.registerCommand, "undo")!;
      const handler = (undoCall[1] as { handler: (args: string, ctx: unknown) => Promise<void> }).handler;
      await expect(handler("", { ui: { confirm: async () => true } })).resolves.not.toThrow();
    });
  });

  // --- todo: registerTool + registerCommand at registration; ctx.ui is used
  // inside execute()/the /todos handler. ---
  describe("todo", () => {
    it("registers cleanly under its declared grant", () => {
      const raw = makeCapturingRawPi();
      const pi = wrapPiForExtension("todo", raw as never, NO_DEPS, toGrant(DECLARED["todo"]!));
      expect(() => todoFactory(pi)).not.toThrow();
      expect(raw.registerTool).toHaveBeenCalled();
      expect(raw.registerCommand).toHaveBeenCalled();
    });

    it("under-declaring (dropping register-tool) breaks registration", () => {
      const raw = makeCapturingRawPi();
      const reduced = new Set<Capability>(["ui", "register-command"]);
      const pi = wrapPiForExtension("todo", raw as never, NO_DEPS, reduced);
      expect(() => todoFactory(pi)).toThrow(/register-tool/);
    });

    it("under-declaring (dropping ui) breaks tool execute() at invocation time", async () => {
      const raw = makeCapturingRawPi();
      const reduced = new Set<Capability>(["register-tool", "register-command"]);
      const pi = wrapPiForExtension("todo", raw as never, NO_DEPS, reduced);
      todoFactory(pi);

      const toolDef = raw.registerTool.mock.calls[0]![0] as {
        execute: (id: string, params: unknown, signal: unknown, onUpdate: unknown, ctx: unknown) => Promise<unknown>;
      };
      const ctx = { ui: { setWidget: () => {}, notify: () => {} } };
      await expect(toolDef.execute("id1", { action: "list" }, undefined, undefined, ctx)).rejects.toThrow(/ui/);
    });

    it("with its full declared grant, tool execute() runs cleanly", async () => {
      const raw = makeCapturingRawPi();
      const pi = wrapPiForExtension("todo", raw as never, NO_DEPS, toGrant(DECLARED["todo"]!));
      todoFactory(pi);

      const toolDef = raw.registerTool.mock.calls[0]![0] as {
        execute: (id: string, params: unknown, signal: unknown, onUpdate: unknown, ctx: unknown) => Promise<unknown>;
      };
      const ctx = { ui: { setWidget: () => {}, notify: () => {} } };
      await expect(toolDef.execute("id1", { action: "list" }, undefined, undefined, ctx)).resolves.toBeTruthy();
    });
  });

  // --- sample-slot-widget: registerCommand-only at registration; ctx.ui is
  // used inside the command handlers. ---
  describe("sample-slot-widget", () => {
    it("under-declaring (dropping ui) breaks the /slot-demo handler at invocation time", async () => {
      const raw = makeCapturingRawPi();
      const reduced = new Set<Capability>(["register-command"]);
      const pi = wrapPiForExtension("sample-slot-widget", raw as never, NO_DEPS, reduced);
      sampleSlotWidgetFactory(pi);

      const slotDemoCall = findCall(raw.registerCommand, "slot-demo")!;
      const handler = (slotDemoCall[1] as { handler: (args: unknown, ctx: unknown) => Promise<void> }).handler;
      await expect(handler("above", { ui: { setWidget: () => {} } })).rejects.toThrow(/ui/);
    });

    it("with its full declared grant, the /slot-demo handler runs cleanly", async () => {
      const raw = makeCapturingRawPi();
      const pi = wrapPiForExtension("sample-slot-widget", raw as never, NO_DEPS, toGrant(DECLARED["sample-slot-widget"]!));
      sampleSlotWidgetFactory(pi);

      const slotDemoCall = findCall(raw.registerCommand, "slot-demo")!;
      const handler = (slotDemoCall[1] as { handler: (args: unknown, ctx: unknown) => Promise<void> }).handler;
      await expect(handler("above", { ui: { setWidget: () => {} } })).resolves.not.toThrow();
    });
  });

  // --- web-fetch: registerTool at registration; pi.fetch (network) is used
  // inside execute(). This is THE dogfood case called out in the task brief:
  // web-fetch now calls pi.fetch, so its "network" declaration is what makes
  // fetching possible at all. ---
  describe("web-fetch", () => {
    it("registers cleanly and fetches successfully under its declared grant", async () => {
      const raw = makeCapturingRawPi();
      const netFetch = vi.fn().mockResolvedValue({
        meta: { status: 200, statusText: "OK", url: "https://example.com/", headers: [], truncated: false },
        body: new TextEncoder().encode("hi"),
      });
      const deps: ExtensionHostDeps = { ...NO_DEPS, netFetch };
      const pi = wrapPiForExtension("web-fetch", raw as never, deps, toGrant(DECLARED["web-fetch"]!));
      expect(() => webFetchFactory()(pi)).not.toThrow();

      const toolDef = raw.registerTool.mock.calls[0]![0] as {
        execute: (id: string, params: unknown) => Promise<{ content: Array<{ text: string }>; details: unknown }>;
      };
      const result = await toolDef.execute("id1", { url: "https://example.com/" });
      expect(result.content[0]!.text).toContain("200");
      expect(netFetch).toHaveBeenCalled();
    });

    it("under-declaring (dropping register-tool) breaks registration", () => {
      const raw = makeCapturingRawPi();
      const netFetch = vi.fn();
      const deps: ExtensionHostDeps = { ...NO_DEPS, netFetch };
      const pi = wrapPiForExtension("web-fetch", raw as never, deps, new Set<Capability>(["network"]));
      expect(() => webFetchFactory()(pi)).toThrow(/register-tool/);
    });

    it("under-declaring (dropping network) leaves pi.fetch absent — the tool fails at call time, not registration", async () => {
      const raw = makeCapturingRawPi();
      const netFetch = vi.fn();
      const deps: ExtensionHostDeps = { ...NO_DEPS, netFetch };
      const reduced = new Set<Capability>(["register-tool"]); // network dropped
      const pi = wrapPiForExtension("web-fetch", raw as never, deps, reduced);
      // Registration itself does not throw — pi.fetch is only touched inside execute().
      expect(() => webFetchFactory()(pi)).not.toThrow();

      const toolDef = raw.registerTool.mock.calls[0]![0] as {
        execute: (id: string, params: unknown) => Promise<{ content: Array<{ text: string }>; details: unknown }>;
      };
      const result = await toolDef.execute("id1", { url: "https://example.com/" });
      // web_fetch's execute() catches the failure and reports it as an error
      // result rather than throwing (see web-fetch.ts) — so the assertion is
      // on the *content*, and that the underlying netFetch was never reached.
      expect(result.content[0]!.text).toMatch(/error/i);
      expect(result.details).toBeNull();
      expect(netFetch).not.toHaveBeenCalled();
    });
  });

  it("test-image: under-declaring (dropping register-tool) breaks registration", () => {
    const raw = makeCapturingRawPi();
    const pi = wrapPiForExtension("test-image", raw as never, NO_DEPS, new Set<Capability>([]));
    expect(() => testImageToolFactory(pi as unknown as ExtensionAPI)).toThrow(/register-tool/);
  });
});
