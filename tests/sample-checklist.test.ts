/**
 * Unit tests for the sample-checklist extension.
 *
 * The extension provides a /checklist slash command, owns a Map<subKey, items>
 * of user-facing lists, registers one onCustomEntryAction handler that routes
 * by subKey, and reconstructs state from session history on session_start.
 */
import { describe, it, expect, vi } from "vitest";
import { sampleChecklistFactory } from "../src/extensions-default/sample-checklist";

function buildPi() {
  const commands: Record<string, (args: unknown, ctx: unknown) => Promise<void>> = {};
  const eventHandlers: Record<string, Array<(event: unknown, ctx: unknown) => Promise<void>>> = {};
  let actionHandler: ((event: { subKey: string; action: string; payload: unknown; entryId: string }) => void) | null = null;

  const appendEntry = vi.fn();
  const pi = {
    registerCommand: vi.fn((name: string, def: { handler: typeof commands[string] }) => {
      commands[name] = def.handler;
    }),
    on: vi.fn((event: string, h: (typeof eventHandlers[string])[number]) => {
      eventHandlers[event] ??= [];
      eventHandlers[event]!.push(h);
    }),
    onCustomEntryAction: vi.fn((h: typeof actionHandler) => {
      actionHandler = h;
    }),
    appendEntry,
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
    eventHandlers,
    getActionHandler: () => actionHandler,
    appendEntry,
  };
}

describe("sample-checklist", () => {
  it("registers /checklist slash command", () => {
    const { pi, commands } = buildPi();
    sampleChecklistFactory(pi as never);
    expect(commands["checklist"]).toBeDefined();
  });

  it("/checklist parses items and emits an interactive entry", async () => {
    const { pi, commands, ctx, appendEntry } = buildPi();
    sampleChecklistFactory(pi as never);
    await commands["checklist"]!("milk, eggs, bread", ctx);
    expect(appendEntry).toHaveBeenCalledTimes(1);
    const [customType, data] = appendEntry.mock.calls[0]!;
    expect(customType).toBe("checklist");
    expect(data).toMatchObject({
      items: [
        { id: 1, text: "milk", done: false },
        { id: 2, text: "eggs", done: false },
        { id: 3, text: "bread", done: false },
      ],
    });
    expect((data as { handlerSubKey: string }).handlerSubKey).toBeTruthy();
  });

  it("toggle action mutates the right item and emits a new entry", async () => {
    const { pi, commands, ctx, appendEntry, getActionHandler } = buildPi();
    sampleChecklistFactory(pi as never);
    await commands["checklist"]!("a, b, c", ctx);
    const firstCall = appendEntry.mock.calls[0]!;
    const subKey = (firstCall[1] as { handlerSubKey: string }).handlerSubKey;
    appendEntry.mockClear();

    getActionHandler()!({
      subKey,
      action: "toggle",
      payload: { itemId: 2 },
      entryId: "entry-1",
    });

    expect(appendEntry).toHaveBeenCalledTimes(1);
    const [, data] = appendEntry.mock.calls[0]!;
    expect((data as { items: { done: boolean }[] }).items[1].done).toBe(true);
  });

  it("dispatch with an unknown subKey is a silent no-op (no emit)", async () => {
    const { pi, appendEntry, getActionHandler } = buildPi();
    sampleChecklistFactory(pi as never);
    // No /checklist call → handler registered but lists Map is empty.
    getActionHandler()!({
      subKey: "never-existed",
      action: "toggle",
      payload: { itemId: 1 },
      entryId: "entry-99",
    });
    expect(appendEntry).not.toHaveBeenCalled();
  });

  it("session_start reconstructs lists from history (latest snapshot per subKey)", async () => {
    const { pi, eventHandlers, ctx, getActionHandler, appendEntry } = buildPi();
    sampleChecklistFactory(pi as never);

    // Two historical entries for subKey "list-A": the latest is the live state.
    // One historical entry for subKey "list-B".
    ctx.sessionManager.getBranch.mockReturnValue([
      {
        type: "custom_entry",
        customType: "checklist",
        data: {
          items: [{ id: 1, text: "milk", done: false }],
          handlerSubKey: "list-A",
          __pidroidExt: "sample-checklist",
        },
      },
      {
        type: "custom_entry",
        customType: "checklist",
        data: {
          items: [{ id: 1, text: "milk", done: true }],
          handlerSubKey: "list-A",
          __pidroidExt: "sample-checklist",
        },
      },
      {
        type: "custom_entry",
        customType: "checklist",
        data: {
          items: [{ id: 1, text: "deploy", done: false }],
          handlerSubKey: "list-B",
          __pidroidExt: "sample-checklist",
        },
      },
    ]);

    await eventHandlers["session_start"]![0]!({}, ctx);

    // Now toggle should work on both lists, mutating the latest reconstructed state.
    appendEntry.mockClear();
    getActionHandler()!({
      subKey: "list-A",
      action: "toggle",
      payload: { itemId: 1 },
      entryId: "old-entry",
    });
    expect(appendEntry).toHaveBeenCalledTimes(1);
    expect((appendEntry.mock.calls[0]![1] as { items: { done: boolean }[] }).items[0].done).toBe(false);

    appendEntry.mockClear();
    getActionHandler()!({
      subKey: "list-B",
      action: "toggle",
      payload: { itemId: 1 },
      entryId: "old-entry",
    });
    expect((appendEntry.mock.calls[0]![1] as { items: { done: boolean }[] }).items[0].done).toBe(true);
  });
});
