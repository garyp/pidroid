import { describe, expect, it } from "vitest";
import { createMockStreamFn } from "../src/agent/mock-llm";

describe("mock LLM streamFn", () => {
  it("emits a single assistant message ending with the user's last text", async () => {
    const streamFn = createMockStreamFn();
    const stream = await streamFn(
      { id: "mock-model", provider: { id: "mock" } } as any,
      {
        messages: [
          { role: "user", content: [{ type: "text", text: "hello world" }] },
        ],
      } as any,
      {},
    );

    const events: any[] = [];
    for await (const event of stream) {
      events.push(event);
    }

    const textDeltas = events
      .filter((e) => e.type === "text_delta")
      .map((e) => e.delta)
      .join("");

    expect(textDeltas).toContain("hello world");
    expect(events.at(-1)?.type).toBe("done");
  });
});
