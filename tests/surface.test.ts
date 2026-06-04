import { describe, it, expect } from "vitest";
import { Surface } from "../src/agent/widgets/surface";
import type { A2uiWireMessage } from "../src/ui/a2ui/protocol";
import { Text } from "../src/agent/widgets/tree";

function collectEmits(): { messages: A2uiWireMessage[]; sink: (m: A2uiWireMessage) => void } {
  const messages: A2uiWireMessage[] = [];
  return { messages, sink: (m) => messages.push(m) };
}

describe("Surface.create sendDataModel option", () => {
  it("does not include sendDataModel when option is omitted", () => {
    const { messages, sink } = collectEmits();
    const s = new Surface("test-surface", sink);
    s.create(Text("hello"), {});
    const cs = messages.find((m) => m.createSurface !== undefined);
    expect(cs?.createSurface?.sendDataModel).toBeUndefined();
  });

  it("includes sendDataModel:true in createSurface when option is set", () => {
    const { messages, sink } = collectEmits();
    const s = new Surface("test-surface", sink);
    s.create(Text("hello"), {}, { sendDataModel: true });
    const cs = messages.find((m) => m.createSurface !== undefined);
    expect(cs?.createSurface?.sendDataModel).toBe(true);
  });

  it("autoCommit still works (backwards compat)", () => {
    const { messages, sink } = collectEmits();
    const s = new Surface("test-surface", sink);
    s.create(Text("hello"), {}, { autoCommit: true });
    const cs = messages.find((m) => m.createSurface !== undefined);
    expect(cs?.createSurface?.sendDataModel).toBe(true);
  });
});
