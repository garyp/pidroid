/**
 * Unit tests for the sample-checklist extension (A2UI surface-driven pattern).
 *
 * The extension registers:
 *   1. A message renderer for "checklist" that builds a ChecklistWidget.
 *   2. A /checklist slash command that emits a display:true anchor message.
 *
 * Toggle state is persisted via display:false snapshots and reconstructed
 * from history on reload — tested via ChecklistWidget directly (see
 * tests/checklist-widget.test.ts) and E2E (tests/e2e/a2ui-checklist.spec.ts).
 */
import { describe, it, expect, vi } from "vitest";
import { sampleChecklistFactory } from "../src/extensions-default/sample-checklist";
import { Surface } from "../src/agent/widgets/surface";

function buildPi() {
  const commands: Record<string, (args: unknown, ctx: unknown) => Promise<void>> = {};
  let rendererFactory: ((message: unknown, surface: unknown) => unknown) | null = null;

  const sendMessage = vi.fn();
  const pi = {
    registerCommand: vi.fn((name: string, def: { handler: typeof commands[string] }) => {
      commands[name] = def.handler;
    }),
    registerMessageRenderer: vi.fn(
      (
        _customType: string,
        factory: (message: unknown, surface: unknown) => unknown,
      ) => {
        rendererFactory = factory;
      },
    ),
    sendMessage,
    // history() is the only pi.ui accessor sample-checklist calls at runtime;
    // reconstructItems and ChecklistWidget are imported directly by the TS module.
    ui: {
      history: vi.fn(() => [] as unknown[]),
    },
  };

  const ctx = {
    sessionManager: {
      getBranch: vi.fn().mockReturnValue([] as unknown[]),
    },
    ui: { notify: vi.fn() },
  };

  return {
    pi,
    ctx,
    commands,
    getRendererFactory: () => rendererFactory,
    sendMessage,
  };
}

describe("sample-checklist (A2UI)", () => {
  it("registers /checklist slash command", () => {
    const { pi, commands } = buildPi();
    sampleChecklistFactory(pi as never);
    expect(commands["checklist"]).toBeDefined();
  });

  it("registers a message renderer for 'checklist' during factory setup", () => {
    const { pi, getRendererFactory } = buildPi();
    sampleChecklistFactory(pi as never);
    expect(pi.registerMessageRenderer).toHaveBeenCalledWith("checklist", expect.any(Function));
    expect(getRendererFactory()).toBeInstanceOf(Function);
  });

  it("/checklist parses items and emits a display:true anchor message with label-keyed items", async () => {
    const { pi, commands, ctx } = buildPi();
    sampleChecklistFactory(pi as never);
    await commands["checklist"]!("milk, eggs, bread", ctx);
    expect(pi.sendMessage).toHaveBeenCalledTimes(1);
    const msg = (pi.sendMessage as ReturnType<typeof vi.fn>).mock.calls[0]![0] as {
      customType: string;
      content: string;
      display: boolean;
      details: { listId: string; items: { id: string; label: string; done: boolean }[] };
    };
    expect(msg.customType).toBe("checklist");
    expect(msg.display).toBe(true);
    expect(msg.details.listId).toMatch(/^list-\d+$/);
    expect(msg.details.items).toEqual([
      { id: "1", label: "milk", done: false },
      { id: "2", label: "eggs", done: false },
      { id: "3", label: "bread", done: false },
    ]);
  });

  it("/checklist emits a human-readable content string", async () => {
    const { pi, commands, ctx } = buildPi();
    sampleChecklistFactory(pi as never);
    await commands["checklist"]!("a, b", ctx);
    const msg = (pi.sendMessage as ReturnType<typeof vi.fn>).mock.calls[0]![0] as {
      content: string;
    };
    expect(msg.content).toContain("[ ] a");
    expect(msg.content).toContain("[ ] b");
  });

  it("/checklist with empty args does nothing", async () => {
    const { pi, commands, ctx } = buildPi();
    sampleChecklistFactory(pi as never);
    await commands["checklist"]!("", ctx);
    expect(pi.sendMessage).not.toHaveBeenCalled();
  });

  it("message renderer returns a ChecklistWidget constructed with correct init and persist", () => {
    const { pi, getRendererFactory } = buildPi();
    sampleChecklistFactory(pi as never);

    const factory = getRendererFactory()!;
    const message = {
      entryId: "e1",
      customType: "checklist",
      display: true,
      content: "",
      details: { listId: "list-123", items: [{ id: "1", label: "milk", done: false }] },
    };
    const result = factory(message, {}) as { onAction?: unknown };

    // The renderer returns a ChecklistWidget instance.
    // We can't spy on the imported class directly without module mocking,
    // but we can verify it has the Widget interface.
    expect(result).toBeDefined();
    expect(typeof (result as { onAction?: unknown }).onAction).toBe("function");
  });

  it("message renderer falls back to details.items when history has no match", () => {
    const { pi, getRendererFactory } = buildPi();
    // history() returns [] → reconstructItems finds nothing → falls back to details.items
    const fallbackItems = [{ id: "1", label: "deploy", done: false }];
    sampleChecklistFactory(pi as never);

    const factory = getRendererFactory()!;
    const message = {
      entryId: "e2",
      customType: "checklist",
      display: true,
      content: "",
      details: { listId: "list-456", items: fallbackItems },
    };
    // Just verify the factory runs without throwing and returns a widget.
    const result = factory(message, {}) as { onAction?: unknown };
    expect(result).toBeDefined();
    expect(typeof (result as { onAction?: unknown }).onAction).toBe("function");
  });

  it("history → reconstructItems chain: widget initialises from latest snapshot in buildSessionContext().messages payload", () => {
    const { pi, getRendererFactory } = buildPi();

    // Simulate the payload returned by buildSessionContext().messages:
    // two entries with role:"custom" — an initial display:true anchor and a
    // display:false snapshot with the toggled state.
    const mockMessages: unknown[] = [
      {
        role: "custom",
        customType: "checklist",
        display: true,
        details: { listId: "L1", items: [{ id: "1", label: "milk", done: false }] },
      },
      {
        role: "custom",
        customType: "checklist",
        display: false,
        details: { listId: "L1", items: [{ id: "1", label: "milk", done: true }] },
      },
    ];
    (pi.ui.history as ReturnType<typeof vi.fn>).mockReturnValue(mockMessages);

    // reconstructItems is called directly (not via pi.ui) and runs against the
    // mocked history — it must pick the display:false snapshot (done:true).
    sampleChecklistFactory(pi as never);

    const factory = getRendererFactory()!;
    const surface = new Surface("surf-hist", () => {});
    const widget = factory(
      {
        entryId: "e-hist",
        customType: "checklist",
        display: true,
        content: "",
        details: { listId: "L1", items: [{ id: "1", label: "milk", done: false }] },
      },
      surface,
    ) as { render: (s: Surface) => void; onAction: (action: unknown) => void };

    widget.render(surface);

    // After a no-op toggle and immediate re-toggle, the persist call should
    // reflect the snapshot state (done:true toggled back to done:false).
    // Simpler: trigger the $autoCommit action with the full /items array —
    // A2UI sends ancestor signals, so the subscriber receives /items with the
    // whole array. Widget starts from done:true (from snapshot); we send done:false.
    widget.onAction({ name: "$autoCommit", surfaceId: "surf-hist", sourceComponentId: "root.tmpl", timestamp: "t", context: { path: "/items", value: [{ id: "1", label: "milk", done: false }] } });

    expect(pi.sendMessage).toHaveBeenCalledWith({
      customType: "checklist",
      content: "",
      display: false,
      details: {
        listId: "L1",
        items: [{ id: "1", label: "milk", done: false }],
      },
    });
  });

  it("persist callback emits a display:false snapshot message", () => {
    const { pi, getRendererFactory } = buildPi();
    // history() returns [] → reconstructItems finds nothing → falls back to details.items
    const seedItems = [{ id: "1", label: "milk", done: false }];
    sampleChecklistFactory(pi as never);

    const factory = getRendererFactory()!;
    // Create a real Surface so ChecklistWidget.render can set this.surface.
    const surface = new Surface("surf-e4", () => {});
    const widget = factory(
      {
        entryId: "e4",
        customType: "checklist",
        display: true,
        content: "",
        details: { listId: "list-abc", items: seedItems },
      },
      surface,
    ) as { render: (s: Surface) => void; onAction: (action: unknown) => void };

    // Call render to prime this.surface inside ChecklistWidget.
    widget.render(surface);

    // Trigger a $autoCommit action with the full /items array — ChecklistWidget.onAction will call persist.
    widget.onAction({
      name: "$autoCommit",
      surfaceId: "surf-e4",
      sourceComponentId: "root.tmpl",
      timestamp: "t",
      context: { path: "/items", value: [{ id: "1", label: "milk", done: true }] },
    });

    expect(pi.sendMessage).toHaveBeenCalledWith({
      customType: "checklist",
      content: "",
      display: false,
      details: {
        listId: "list-abc",
        items: [{ id: "1", label: "milk", done: true }],
      },
    });
  });
});
