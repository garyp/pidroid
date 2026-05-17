import { describe, expect, it } from "vitest";
import { createMockStreamFn } from "../src/agent/mock-llm";
describe("mock LLM streamFn", () => {
    it("emits a single assistant message ending with the user's last text", async () => {
        const streamFn = createMockStreamFn();
        const stream = await streamFn({ id: "mock-model", provider: { id: "mock" } }, {
            messages: [
                { role: "user", content: [{ type: "text", text: "hello world" }] },
            ],
        }, {});
        const events = [];
        for await (const event of stream) {
            events.push(event);
        }
        const textDeltas = events
            .filter((e) => e.type === "text_delta")
            .map((e) => e.delta)
            .join("");
        expect(textDeltas).toBe("Hello! You said: hello world");
        expect(events.at(-1)?.type).toBe("done");
        // Verify partial.content[0].text accumulates correctly on each text_delta
        const deltaEvents = events.filter((e) => e.type === "text_delta");
        let running = "";
        for (const d of deltaEvents) {
            running += d.delta;
            expect(d.partial?.content?.[0]?.text).toBe(running);
        }
        // Verify text_end carries the full response text
        const textEnd = events.find((e) => e.type === "text_end");
        expect(textEnd?.content).toBe("Hello! You said: hello world");
    });
});
