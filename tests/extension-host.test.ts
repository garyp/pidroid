/**
 * Unit tests for extension-host.ts.
 *
 * Covers:
 * - wrapPiForExtension passes non-overridden methods through to raw pi
 * - sendMessage passes through unchanged (no __pidroidExt injection)
 * - registerMessageRenderer intercepts and stores the factory without calling raw pi
 * - registerMessageRenderer warns on re-registration (last-write-wins)
 * - pi.ui exposes tree builders and a history accessor
 */
import { describe, expect, it, vi, beforeEach } from "vitest";
import { wrapPiForExtension, resetRegisteredRenderers } from "../src/agent/extension-host";
import { ALL_CAPABILITIES, toGrant } from "../src/agent/extension-capabilities";

// This suite predates capability scoping (Task 4) and is not about gating —
// grant everything so existing behavior (pass-through, renderer override,
// pi.ui) is unaffected. Gating itself is covered by
// tests/extension-host-capabilities.test.ts.
const FULL_GRANT = toGrant(ALL_CAPABILITIES);

function makeRawPi() {
  return {
    appendEntry: vi.fn((customType: string, _data?: unknown) => `entry-${customType}`),
    sendMessage: vi.fn(),
    registerMessageRenderer: vi.fn(),
    on: vi.fn(),
    registerTool: vi.fn(),
    registerCommand: vi.fn(),
    someOther: vi.fn().mockReturnValue("pass-through-ok"),
  };
}

describe("extension-host: wrapPiForExtension", () => {
  beforeEach(() => {
    resetRegisteredRenderers();
    vi.spyOn(console, "warn").mockImplementation(() => {});
  });

  it("passes non-overridden methods through to raw pi", () => {
    const raw = makeRawPi();
    const pi = wrapPiForExtension("todo", raw as never, undefined, FULL_GRANT);
    (pi as unknown as { someOther: () => string }).someOther();
    expect(raw.someOther).toHaveBeenCalled();
  });

  it("sendMessage passes through to raw pi unchanged", () => {
    const raw = makeRawPi();
    const pi = wrapPiForExtension("ext-x", raw as never, undefined, FULL_GRANT);
    pi.sendMessage({ customType: "note", content: "hello", display: false });
    expect(raw.sendMessage).toHaveBeenCalledWith(
      { customType: "note", content: "hello", display: false },
    );
  });

  it("sendMessage passes through with details unchanged", () => {
    const raw = makeRawPi();
    const pi = wrapPiForExtension("todo", raw as never, undefined, FULL_GRANT);
    pi.sendMessage({
      customType: "checklist",
      content: "Todos:\n[ ] milk",
      display: true,
      details: { items: [{ id: 1, text: "milk", done: false }], title: "Todos" },
    });
    expect(raw.sendMessage).toHaveBeenCalledWith({
      customType: "checklist",
      content: "Todos:\n[ ] milk",
      display: true,
      details: { items: [{ id: 1, text: "milk", done: false }], title: "Todos" },
    });
  });

  it("registerMessageRenderer stores the factory without calling raw pi", () => {
    const raw = makeRawPi();
    const pi = wrapPiForExtension("legacy-ext", raw as never, undefined, FULL_GRANT);
    const factory = (() => undefined) as never;
    pi.registerMessageRenderer("widget", factory);
    expect(raw.registerMessageRenderer).not.toHaveBeenCalled();
    expect(console.warn).not.toHaveBeenCalled();
  });

  it("registerMessageRenderer warns on re-registration (last-write-wins)", () => {
    const raw = makeRawPi();
    const pi = wrapPiForExtension("ext-a", raw as never, undefined, FULL_GRANT);
    const f1 = (() => undefined) as never;
    const f2 = (() => undefined) as never;
    pi.registerMessageRenderer("widget", f1);
    pi.registerMessageRenderer("widget", f2);
    expect(console.warn).toHaveBeenCalledWith(expect.stringContaining("ext-a"));
  });

  it("pi.ui exposes tree builders and a history accessor", () => {
    const raw = makeRawPi();
    const history = [{ role: "custom", customType: "checklist" }];
    const pi = wrapPiForExtension("ext-x", raw as never, { getHistory: () => history, registerCompactableType: () => {} }, FULL_GRANT);
    const ui = (pi as unknown as { ui: Record<string, unknown> }).ui;
    expect(typeof ui["Text"]).toBe("function");
    expect(typeof ui["Row"]).toBe("function");
    expect(typeof ui["Column"]).toBe("function");
    expect(typeof ui["Button"]).toBe("function");
    expect(typeof ui["List"]).toBe("function");
    expect(typeof ui["bind"]).toBe("function");
    expect(typeof ui["history"]).toBe("function");
    expect((ui["history"] as () => unknown[])()).toBe(history);
  });
});
