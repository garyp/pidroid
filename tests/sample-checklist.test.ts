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

  const sendMessage = vi.fn();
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
    sendMessage,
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
    sendMessage,
  };
}

describe("sample-checklist", () => {
  it("registers /checklist slash command", () => {
    const { pi, commands } = buildPi();
    sampleChecklistFactory(pi as never);
    expect(commands["checklist"]).toBeDefined();
  });

  it("/checklist parses items and emits an interactive entry", async () => {
    const { pi, commands, ctx } = buildPi();
    sampleChecklistFactory(pi as never);
    await commands["checklist"]!("milk, eggs, bread", ctx);
    expect(pi.sendMessage).toHaveBeenCalledTimes(1);
    const msg = (pi.sendMessage as ReturnType<typeof vi.fn>).mock.calls[0]![0] as {
      customType: string;
      content: string;
      display: boolean;
      details: { items: { id: number; text: string; done: boolean }[]; handlerSubKey: string };
    };
    expect(msg.customType).toBe("checklist");
    expect(msg.display).toBe(true);
    expect(msg.details.items).toEqual([
      { id: 1, text: "milk", done: false },
      { id: 2, text: "eggs", done: false },
      { id: 3, text: "bread", done: false },
    ]);
    expect(msg.details.handlerSubKey).toBeTruthy();
  });

  it("toggle action mutates the right item and emits a new entry", async () => {
    const { pi, commands, ctx, getActionHandler } = buildPi();
    sampleChecklistFactory(pi as never);
    await commands["checklist"]!("a, b, c", ctx);
    const firstMsg = (pi.sendMessage as ReturnType<typeof vi.fn>).mock.calls[0]![0] as {
      details: { handlerSubKey: string };
    };
    const subKey = firstMsg.details.handlerSubKey;
    (pi.sendMessage as ReturnType<typeof vi.fn>).mockClear();

    getActionHandler()!({
      subKey,
      action: "toggle",
      payload: { itemId: 2 },
      entryId: "entry-1",
    });

    expect(pi.sendMessage).toHaveBeenCalledTimes(1);
    const msg = (pi.sendMessage as ReturnType<typeof vi.fn>).mock.calls[0]![0] as {
      details: { items: { done: boolean }[] };
    };
    expect(msg.details.items[1].done).toBe(true);
  });

  it("dispatch with an unknown subKey is a silent no-op (no emit)", async () => {
    const { pi, getActionHandler } = buildPi();
    sampleChecklistFactory(pi as never);
    getActionHandler()!({
      subKey: "never-existed",
      action: "toggle",
      payload: { itemId: 1 },
      entryId: "entry-99",
    });
    expect(pi.sendMessage).not.toHaveBeenCalled();
  });

  it("session_start reconstructs lists from history (latest snapshot per subKey)", async () => {
    const { pi, eventHandlers, ctx, getActionHandler } = buildPi();
    sampleChecklistFactory(pi as never);

    // Two historical entries for subKey "list-A": the latest is the live state.
    // One historical entry for subKey "list-B".
    ctx.sessionManager.getBranch.mockReturnValue([
      {
        type: "custom_message",
        customType: "checklist",
        details: {
          items: [{ id: 1, text: "milk", done: false }],
          handlerSubKey: "list-A",
          __pidroidExt: "sample-checklist",
        },
      },
      {
        type: "custom_message",
        customType: "checklist",
        details: {
          items: [{ id: 1, text: "milk", done: true }],
          handlerSubKey: "list-A",
          __pidroidExt: "sample-checklist",
        },
      },
      {
        type: "custom_message",
        customType: "checklist",
        details: {
          items: [{ id: 1, text: "deploy", done: false }],
          handlerSubKey: "list-B",
          __pidroidExt: "sample-checklist",
        },
      },
    ]);

    await eventHandlers["session_start"]![0]!({}, ctx);

    // Toggle list-A: latest snapshot had milk done=true, so toggling flips it to false.
    (pi.sendMessage as ReturnType<typeof vi.fn>).mockClear();
    getActionHandler()!({
      subKey: "list-A",
      action: "toggle",
      payload: { itemId: 1 },
      entryId: "old-entry",
    });
    expect(pi.sendMessage).toHaveBeenCalledTimes(1);
    const msgA = (pi.sendMessage as ReturnType<typeof vi.fn>).mock.calls[0]![0] as {
      details: { items: { done: boolean }[] };
    };
    expect(msgA.details.items[0].done).toBe(false);

    // Toggle list-B: snapshot had deploy done=false, so toggling flips it to true.
    (pi.sendMessage as ReturnType<typeof vi.fn>).mockClear();
    getActionHandler()!({
      subKey: "list-B",
      action: "toggle",
      payload: { itemId: 1 },
      entryId: "old-entry",
    });
    const msgB = (pi.sendMessage as ReturnType<typeof vi.fn>).mock.calls[0]![0] as {
      details: { items: { done: boolean }[] };
    };
    expect(msgB.details.items[0].done).toBe(true);
  });
});
