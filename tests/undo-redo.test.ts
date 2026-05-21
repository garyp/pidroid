import { describe, it, expect, vi } from "vitest";
import { undoRedoFactory } from "../src/extensions-default/undo-redo";
import type { CustomEntry } from "@earendil-works/pi-coding-agent";

// Minimal mock of ReadonlySessionManager.getEntries()
function makeSessionManager(
  entries: Array<{ type: string; customType?: string; data?: unknown }> = [],
) {
  return {
    getEntries: vi.fn(() => entries),
  };
}

function buildPi(confirmResult: boolean = true) {
  const entries: Array<{ customType: string; data: unknown }> = [];
  const commands: Record<
    string,
    (args: string, ctx: {
      ui: {
        confirm: (title: string, message: string) => Promise<boolean>;
        notify: (message: string, type?: string) => void;
      };
      sessionManager: ReturnType<typeof makeSessionManager>;
    }) => Promise<void>
  > = {};

  const pi = {
    registerCommand: vi.fn(
      (name: string, opts: { handler: (args: string, ctx: unknown) => Promise<void> }) => {
        commands[name] = opts.handler as never;
      },
    ),
    appendEntry: vi.fn((customType: string, data: unknown) => {
      entries.push({ customType, data });
    }),
    on: vi.fn(),
  };

  const ui = {
    confirm: vi.fn().mockResolvedValue(confirmResult),
    notify: vi.fn(),
  };

  return { pi, ui, commands, entries };
}

describe("undo-redo extension", () => {
  it("registers /undo and /redo commands", () => {
    const { pi } = buildPi();
    undoRedoFactory(pi as never);
    const names = (pi.registerCommand.mock.calls as Array<[string, unknown]>).map(([n]) => n);
    expect(names).toContain("/undo");
    expect(names).toContain("/redo");
  });

  it("/undo: confirms then appends undo_checkpoint entry", async () => {
    const { pi, ui, commands, entries } = buildPi(true);
    undoRedoFactory(pi as never);
    const sessionManager = makeSessionManager();
    await commands["/undo"]!("", { ui, sessionManager });
    expect(ui.confirm).toHaveBeenCalledOnce();
    expect(entries).toHaveLength(1);
    expect(entries[0]!.customType).toBe("undo_checkpoint");
  });

  it("/undo: does nothing if user cancels", async () => {
    const { pi, ui, commands, entries } = buildPi(false);
    undoRedoFactory(pi as never);
    const sessionManager = makeSessionManager();
    await commands["/undo"]!("", { ui, sessionManager });
    expect(entries).toHaveLength(0);
  });

  it("/redo: notifies when no undo_checkpoint exists in session history", async () => {
    const { pi, ui, commands } = buildPi(true);
    undoRedoFactory(pi as never);
    const sessionManager = makeSessionManager([]);
    await commands["/redo"]!("", { ui, sessionManager });
    expect(ui.notify).toHaveBeenCalledWith(
      expect.stringContaining("Nothing to redo"),
      "info",
    );
    expect(ui.confirm).not.toHaveBeenCalled();
  });

  it("/redo: confirms then appends redo_checkpoint when undo_checkpoint exists", async () => {
    const { pi, ui, commands, entries } = buildPi(true);
    undoRedoFactory(pi as never);
    const undoEntry: Partial<CustomEntry> = {
      type: "custom",
      customType: "undo_checkpoint",
      id: "e1",
      parentId: null,
      timestamp: new Date().toISOString(),
    };
    const sessionManager = makeSessionManager([undoEntry as CustomEntry]);
    await commands["/redo"]!("", { ui, sessionManager });
    expect(ui.confirm).toHaveBeenCalledOnce();
    const redoEntry = entries.find((e) => e.customType === "redo_checkpoint");
    expect(redoEntry).toBeDefined();
  });
});
