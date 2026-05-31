/**
 * Unit tests for extension-host.ts.
 *
 * Covers:
 * - wrapPiForExtension auto-tags __pidroidExt when handlerSubKey is set
 * - wrapPiForExtension overwrites any extension-set __pidroidExt value
 * - pass-through of methods we don't override
 * - pi.onCustomEntryAction registration scoped by extension name
 * - last-write-wins on re-registration with console.warn
 * - dispatcher routes to right handler
 * - unknown extension drops with warn
 * - handler throw doesn't crash dispatcher
 * - registerMessageRenderer becomes a warning-only no-op
 * - scoping isolation: same subKey under different extension names
 */
import { describe, expect, it, vi, beforeEach } from "vitest";
import {
  wrapPiForExtension,
  dispatchCustomEntryAction,
  _resetForTests,
} from "../src/agent/extension-host";

function makeRawPi() {
  return {
    appendEntry: vi.fn((customType: string, _data?: unknown) => `entry-${customType}`),
    sendMessage: vi.fn(),
    registerMessageRenderer: vi.fn(),
    on: vi.fn(),
    registerTool: vi.fn(),
    registerCommand: vi.fn(),
    // arbitrary other method to verify pass-through
    someOther: vi.fn().mockReturnValue("pass-through-ok"),
  };
}

describe("extension-host: wrapPiForExtension", () => {
  beforeEach(() => {
    _resetForTests();
    vi.spyOn(console, "warn").mockImplementation(() => {});
  });

  it("passes non-overridden methods through to raw pi", () => {
    const raw = makeRawPi();
    const pi = wrapPiForExtension("todo", raw as never);
    (pi as unknown as { someOther: () => string }).someOther();
    expect(raw.someOther).toHaveBeenCalled();
  });

  it("auto-tags __pidroidExt when data has handlerSubKey", () => {
    const raw = makeRawPi();
    const pi = wrapPiForExtension("sample-checklist", raw as never);
    pi.appendEntry("checklist", { items: [], handlerSubKey: "list-1" });
    expect(raw.appendEntry).toHaveBeenCalledWith("checklist", {
      items: [],
      handlerSubKey: "list-1",
      __pidroidExt: "sample-checklist",
    });
  });

  it("does NOT tag __pidroidExt when data has no handlerSubKey", () => {
    const raw = makeRawPi();
    const pi = wrapPiForExtension("todo", raw as never);
    pi.appendEntry("checklist", { items: [], title: "Todos" });
    expect(raw.appendEntry).toHaveBeenCalledWith("checklist", {
      items: [],
      title: "Todos",
    });
  });

  it("overwrites any extension-set __pidroidExt value silently", () => {
    const raw = makeRawPi();
    const pi = wrapPiForExtension("sample-checklist", raw as never);
    pi.appendEntry("checklist", {
      items: [],
      handlerSubKey: "list-1",
      __pidroidExt: "i-am-pretending-to-be-someone-else",
    });
    expect(raw.appendEntry).toHaveBeenCalledWith("checklist", {
      items: [],
      handlerSubKey: "list-1",
      __pidroidExt: "sample-checklist",
    });
  });

  it("leaves non-object data untouched (no __pidroidExt injection)", () => {
    const raw = makeRawPi();
    const pi = wrapPiForExtension("todo", raw as never);
    pi.appendEntry("note", "just a string");
    expect(raw.appendEntry).toHaveBeenCalledWith("note", "just a string");
  });

  it("records onCustomEntryAction handler keyed by extension name", () => {
    const raw = makeRawPi();
    const pi = wrapPiForExtension("sample-checklist", raw as never);
    const handler = vi.fn();
    (pi as unknown as { onCustomEntryAction: (h: typeof handler) => void }).onCustomEntryAction(handler);
    dispatchCustomEntryAction("sample-checklist", {
      subKey: "list-1",
      action: "toggle",
      payload: { itemId: 2 },
      entryId: "entry-1",
    });
    expect(handler).toHaveBeenCalledWith({
      subKey: "list-1",
      action: "toggle",
      payload: { itemId: 2 },
      entryId: "entry-1",
    });
  });

  it("warns and replaces on re-registration (last-write-wins)", () => {
    const raw = makeRawPi();
    const pi = wrapPiForExtension("ext-a", raw as never);
    const h1 = vi.fn();
    const h2 = vi.fn();
    (pi as unknown as { onCustomEntryAction: (h: typeof h1) => void }).onCustomEntryAction(h1);
    (pi as unknown as { onCustomEntryAction: (h: typeof h2) => void }).onCustomEntryAction(h2);
    expect(console.warn).toHaveBeenCalledWith(
      expect.stringContaining("ext-a"),
    );
    dispatchCustomEntryAction("ext-a", {
      subKey: "x",
      action: "toggle",
      payload: null,
      entryId: "e-1",
    });
    expect(h1).not.toHaveBeenCalled();
    expect(h2).toHaveBeenCalled();
  });

  it("drops + warns when dispatching to an unknown extension", () => {
    dispatchCustomEntryAction("never-registered", {
      subKey: "x",
      action: "toggle",
      payload: null,
      entryId: "e-1",
    });
    expect(console.warn).toHaveBeenCalledWith(
      expect.stringContaining("never-registered"),
    );
  });

  it("does not crash when the handler throws", () => {
    const raw = makeRawPi();
    const pi = wrapPiForExtension("ext-b", raw as never);
    (pi as unknown as { onCustomEntryAction: (h: () => void) => void }).onCustomEntryAction(() => {
      throw new Error("boom");
    });
    expect(() =>
      dispatchCustomEntryAction("ext-b", {
        subKey: "x",
        action: "toggle",
        payload: null,
        entryId: "e-1",
      }),
    ).not.toThrow();
  });

  it("scoping isolation: same subKey under different extension names routes correctly", () => {
    const rawA = makeRawPi();
    const rawB = makeRawPi();
    const piA = wrapPiForExtension("ext-a", rawA as never);
    const piB = wrapPiForExtension("ext-b", rawB as never);
    const handlerA = vi.fn();
    const handlerB = vi.fn();
    (piA as unknown as { onCustomEntryAction: (h: typeof handlerA) => void }).onCustomEntryAction(handlerA);
    (piB as unknown as { onCustomEntryAction: (h: typeof handlerB) => void }).onCustomEntryAction(handlerB);

    dispatchCustomEntryAction("ext-a", {
      subKey: "shared-name",
      action: "toggle",
      payload: null,
      entryId: "e-1",
    });
    dispatchCustomEntryAction("ext-b", {
      subKey: "shared-name",
      action: "toggle",
      payload: null,
      entryId: "e-2",
    });

    expect(handlerA).toHaveBeenCalledTimes(1);
    expect(handlerB).toHaveBeenCalledTimes(1);
    expect(handlerA.mock.calls[0][0].entryId).toBe("e-1");
    expect(handlerB.mock.calls[0][0].entryId).toBe("e-2");
  });

  it("sendMessage: auto-tags __pidroidExt in details when details has handlerSubKey", () => {
    const raw = makeRawPi();
    const pi = wrapPiForExtension("sample-checklist", raw as never);
    pi.sendMessage({
      customType: "checklist",
      content: "Checklist 'list-1':\n[ ] milk",
      display: true,
      details: { items: [{ id: 1, text: "milk", done: false }], title: "list-1", handlerSubKey: "list-1" },
    });
    expect(raw.sendMessage).toHaveBeenCalledWith(
      {
        customType: "checklist",
        content: "Checklist 'list-1':\n[ ] milk",
        display: true,
        details: {
          items: [{ id: 1, text: "milk", done: false }],
          title: "list-1",
          handlerSubKey: "list-1",
          __pidroidExt: "sample-checklist",
        },
      },
      undefined,
    );
  });

  it("sendMessage: does NOT tag __pidroidExt when details has no handlerSubKey", () => {
    const raw = makeRawPi();
    const pi = wrapPiForExtension("todo", raw as never);
    pi.sendMessage({
      customType: "checklist",
      content: "Todos:\n[ ] milk",
      display: true,
      details: { items: [{ id: 1, text: "milk", done: false }], title: "Todos" },
    });
    expect(raw.sendMessage).toHaveBeenCalledWith(
      {
        customType: "checklist",
        content: "Todos:\n[ ] milk",
        display: true,
        details: { items: [{ id: 1, text: "milk", done: false }], title: "Todos" },
      },
      undefined,
    );
  });

  it("sendMessage: passes through when details is absent", () => {
    const raw = makeRawPi();
    const pi = wrapPiForExtension("ext-x", raw as never);
    pi.sendMessage({ customType: "note", content: "hello", display: false });
    expect(raw.sendMessage).toHaveBeenCalledWith(
      { customType: "note", content: "hello", display: false },
      undefined,
    );
  });

  it("registerMessageRenderer registers the factory without calling the raw method or warning", () => {
    const raw = makeRawPi();
    const pi = wrapPiForExtension("legacy-ext", raw as never);
    const factory = (() => undefined) as never;
    pi.registerMessageRenderer("widget", factory);
    // The raw pi.registerMessageRenderer is NOT called — we handle it ourselves.
    expect(raw.registerMessageRenderer).not.toHaveBeenCalled();
    // No warning emitted on first registration.
    expect(console.warn).not.toHaveBeenCalled();
  });
});

describe("extension-host: loader integration shape", () => {
  it("a factory wrapped at load time receives a PiDroid-augmented pi", () => {
    // Simulate what OPFSResourceLoader does: take a user-supplied factory,
    // wrap it so that when it's invoked with a raw pi, it gets the wrapped pi.
    const raw = {
      appendEntry: vi.fn((_t: string, _d?: unknown) => "entry-x"),
      sendMessage: vi.fn(),
      registerMessageRenderer: vi.fn(),
      on: vi.fn(),
      registerTool: vi.fn(),
      registerCommand: vi.fn(),
    } as any;
    const userFactory = vi.fn((pi: any) => {
      pi.appendEntry("checklist", { items: [], handlerSubKey: "list-1" });
      expect(typeof pi.onCustomEntryAction).toBe("function");
    });
    const wrappedFactory = (rawPi: any): void => {
      const pi = wrapPiForExtension("my-ext", rawPi);
      userFactory(pi);
    };
    wrappedFactory(raw);
    expect(raw.appendEntry).toHaveBeenCalledWith("checklist", {
      items: [],
      handlerSubKey: "list-1",
      __pidroidExt: "my-ext",
    });
  });
});
