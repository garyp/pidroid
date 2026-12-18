// The tests of plan-notes (its `pidroid.test`). `pidroid:ui` is a mock here: each function is a `vi.fn`, so the test
// reads the handlers the extension registered from `registerCommand` and `onAction`, and calls them with a stand-in
// run context.
import { describe, expect, it, vi, type Mock } from "vitest";
import { onAction, registerCommand, setSlot, updateSlot } from "pidroid:ui";
import { PlanNotes } from "./index.ts";

const registered = registerCommand as unknown as Mock;
const onActionMock = onAction as unknown as Mock;
const setSlotMock = setSlot as unknown as Mock;
const updateSlotMock = updateSlot as unknown as Mock;

/** A run context whose `input` answers with `answers` in order, then with `undefined`. */
function runContext(answers: (string | undefined)[]) {
  const queue = [...answers];
  const input = vi.fn(async () => queue.shift());
  const notify = vi.fn();
  const sendUserMessage = vi.fn(async () => {});
  return { ctx: { conversationId: "c1", ui: { input, notify }, sendUserMessage }, input, notify, sendUserMessage };
}

const handler = (registered.mock.calls[0] as unknown[])[1] as {
  description: string;
  handler: (args: string, ctx: unknown) => Promise<void>;
};
const tap = onActionMock.mock.calls[0]?.[0] as (action: unknown, ctx: unknown) => Promise<void>;

/** Every `setSlot` call for `slot`, as `[key, surface, opts]`. */
const setsOf = (slot: string) => setSlotMock.mock.calls.filter(c => c[0] === slot).map(c => c.slice(1));

describe("plan-notes", () => {
  it("installs under its name, with no tools", () => {
    expect(PlanNotes.name).toBe("plan-notes");
  });

  it("registers /plan and a tap handler", () => {
    expect(registered).toHaveBeenCalledTimes(1);
    expect(registered.mock.calls[0]?.[0]).toBe("plan");
    expect(handler.description).toContain("plan");
    expect(onActionMock).toHaveBeenCalledTimes(1);
  });

  it("asks for steps until one is empty, then shows the plan and the count", async () => {
    setSlotMock.mockReset();
    const { ctx, input, sendUserMessage } = runContext(["Write tests", "Ship it", ""]);
    await handler.handler("Release", ctx);
    expect(input).toHaveBeenCalledTimes(3);
    const above = setsOf("aboveComposer");
    expect(above).toHaveLength(1);
    expect(above[0]?.[2]).toEqual({ conversationId: "c1" });
    const text = JSON.stringify(above[0]?.[1]);
    expect(text).toContain("○ Write tests");
    expect(text).toContain("○ Ship it");
    const status = setsOf("status");
    expect(status).toHaveLength(1);
    expect((status[0]?.[1] as { data: unknown }).data).toEqual({ label: "Plan 0/2" });
    expect(sendUserMessage).toHaveBeenCalledTimes(1);
    expect((sendUserMessage.mock.calls[0] as unknown[])[1]).toEqual({ triggerTurn: false });
  });

  it("shows nothing when the first dialog is cancelled", async () => {
    setSlotMock.mockReset();
    const { ctx, notify, sendUserMessage } = runContext([undefined]);
    await handler.handler("", ctx);
    expect(setSlotMock).not.toHaveBeenCalled();
    expect(sendUserMessage).not.toHaveBeenCalled();
    expect(notify).toHaveBeenCalledTimes(1);
  });

  it("ticks a step off on a tap, and updates the count", async () => {
    setSlotMock.mockReset();
    updateSlotMock.mockReset();
    const context = { index: 1, title: "Release", steps: ["Write tests", "Ship it"], done: [false, false] };
    await tap({ name: "toggle", context, slot: "aboveComposer", key: "plan" }, { conversationId: "c1" });
    const above = setsOf("aboveComposer");
    expect(above).toHaveLength(1);
    const text = JSON.stringify(above[0]?.[1]);
    expect(text).toContain("○ Write tests");
    expect(text).toContain("✓ Ship it");
    expect(updateSlotMock).toHaveBeenCalledWith("status", "plan", "/label", "Plan 1/2", { conversationId: "c1" });
  });

  it("ticks a done step off again", async () => {
    updateSlotMock.mockReset();
    const context = { index: 0, title: "Release", steps: ["A", "B"], done: [true, true] };
    await tap({ name: "toggle", context, slot: "aboveComposer", key: "plan" }, { conversationId: "c1" });
    expect(updateSlotMock).toHaveBeenCalledWith("status", "plan", "/label", "Plan 1/2", { conversationId: "c1" });
  });

  it("ignores a tap it does not understand", async () => {
    setSlotMock.mockReset();
    updateSlotMock.mockReset();
    await tap({ name: "toggle", context: { index: 5, title: "x", steps: ["A"], done: [false] }, slot: "aboveComposer", key: "plan" }, { conversationId: "c1" });
    await tap({ name: "other", context: {}, slot: "aboveComposer", key: "plan" }, { conversationId: "c1" });
    expect(setSlotMock).not.toHaveBeenCalled();
    expect(updateSlotMock).not.toHaveBeenCalled();
  });
});
