// The tests of plan-notes (its `pidroid.test`). The test takes the command and the tap handler from the extension
// object the module exports, and calls them with a stand-in run context. `pidroid:ui` is a mock here: `setSlot` and
// `updateSlot` are `vi.fn`s.
import { createRegistry } from "@earendil-works/pi-durable";
import { describe, expect, it, vi, type Mock } from "vitest";
import { setSlot, updateSlot } from "pidroid:ui";
import PlanNotes from "./index.ts";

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

const handler = PlanNotes.commands!.plan! as unknown as {
  description: string;
  handler: (args: string, ctx: unknown) => Promise<void>;
};
const tap = PlanNotes.onAction as unknown as (action: unknown, ctx: unknown) => Promise<void>;

/** Every `setSlot` call for `slot`, as `[key, surface, opts]`. */
const setsOf = (slot: string) => setSlotMock.mock.calls.filter(c => c[0] === slot).map(c => c.slice(1));

describe("plan-notes", () => {
  it("installs under its name, with no tools", () => {
    const registry = createRegistry();
    registry.install(PlanNotes.extension);
    expect(PlanNotes.extension.name).toBe("plan-notes");
    expect(PlanNotes.extension.tools).toHaveLength(0);
  });

  it("registers /plan and a tap handler", () => {
    expect(Object.keys(PlanNotes.commands!)).toEqual(["plan"]);
    expect(handler.description).toContain("plan");
    expect(tap).toBeDefined();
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

  it("runs side effects only on the pass that has every answer", async () => {
    setSlotMock.mockReset();
    // Each wake runs the handler from the top with the answers given so far; the first unanswered dialog never settles,
    // as a dialog that parks the run does.
    const answers = ["Write tests", "Ship it", ""];
    const sends: unknown[] = [];
    for (let given = 0; given <= answers.length; given++) {
      const stored = answers.slice(0, given);
      let asked = 0;
      let parkedHere: (v: string) => void = () => {};
      const parked = new Promise<string>(resolve => {
        parkedHere = resolve;
      });
      const ctx = {
        conversationId: "c1",
        ui: {
          notify: vi.fn(),
          input: vi.fn(async () => {
            if (asked < stored.length) return stored[asked++];
            parkedHere("parked");
            return new Promise<never>(() => {});
          }),
        },
        sendUserMessage: vi.fn(async (...a: unknown[]) => void sends.push(a[0])),
      };
      const pass = handler.handler("Release", ctx).then(() => "done");
      const settled = await Promise.race([pass, parked]);
      expect(settled).toBe(given === answers.length ? "done" : "parked");
      expect(setSlotMock).toHaveBeenCalledTimes(given === answers.length ? 2 : 0);
    }
    expect(sends).toHaveLength(1);
  });

  it("ticks a step off on a tap, changing only the step's data and the count", async () => {
    setSlotMock.mockReset();
    updateSlotMock.mockReset();
    const context = { index: 1, step: "Ship it", done: [false, false] };
    await tap({ name: "toggle", context, slot: "aboveComposer", key: "plan" }, { conversationId: "c1" });
    const opts = { conversationId: "c1" };
    expect(setSlotMock).not.toHaveBeenCalled();
    expect(updateSlotMock).toHaveBeenCalledWith("aboveComposer", "plan", "/done/1", true, opts);
    expect(updateSlotMock).toHaveBeenCalledWith("aboveComposer", "plan", "/labels/1", "✓ Ship it", opts);
    expect(updateSlotMock).toHaveBeenCalledWith("status", "plan", "/label", "Plan 1/2", opts);
  });

  it("ticks a done step off again", async () => {
    updateSlotMock.mockReset();
    const context = { index: 0, step: "A", done: [true, true] };
    await tap({ name: "toggle", context, slot: "aboveComposer", key: "plan" }, { conversationId: "c1" });
    const opts = { conversationId: "c1" };
    expect(updateSlotMock).toHaveBeenCalledWith("aboveComposer", "plan", "/labels/0", "○ A", opts);
    expect(updateSlotMock).toHaveBeenCalledWith("status", "plan", "/label", "Plan 1/2", opts);
  });

  it("binds each step button to the plan's data, carrying only its index", async () => {
    setSlotMock.mockReset();
    const { ctx } = runContext(["A", ""]);
    await handler.handler("", ctx);
    const text = JSON.stringify(setsOf("aboveComposer")[0]?.[1]);
    expect(text).toContain('"index":0');
    expect(text).toContain('"@path":"/steps/0"');
    expect(text).toContain('"@path":"/done"');
  });

  it("ignores a tap it does not understand", async () => {
    setSlotMock.mockReset();
    updateSlotMock.mockReset();
    await tap({ name: "toggle", context: { index: 5, step: "A", done: [false] }, slot: "aboveComposer", key: "plan" }, { conversationId: "c1" });
    await tap({ name: "other", context: {}, slot: "aboveComposer", key: "plan" }, { conversationId: "c1" });
    expect(setSlotMock).not.toHaveBeenCalled();
    expect(updateSlotMock).not.toHaveBeenCalled();
  });
});
