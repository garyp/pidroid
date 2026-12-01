// The greeter's tests: one turn on a real Harness over `MemoryStorage`, the faux provider calling `greet`. Tests get
// no files, so the Harness's environment (`HarnessOptions.env`) is a stub that records what `greet` writes.
import { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";
import { createModels } from "@earendil-works/pi-ai/models";
import { fauxAssistantMessage, fauxProvider, fauxText, fauxToolCall } from "@earendil-works/pi-ai/providers/faux";
import { createRegistry, Harness, MemoryStorage, ToolResultEntry } from "@earendil-works/pi-durable";
import type { ExecutionEnv } from "@earendil-works/pi-durable/env";
import { describe, expect, it } from "vitest";
import { Greeter } from "./index.ts";

const context = BACKGROUND_CONTEXT;

describe("greet", () => {
  it("greets by name and saves the greeting", async () => {
    const faux = fauxProvider();
    const models = createModels();
    models.setProvider(faux.provider);
    faux.setResponses([
      fauxAssistantMessage([fauxToolCall("greet", { name: "Ada", path: "/workspace/hello.txt" })], {
        stopReason: "toolUse",
      }),
      fauxAssistantMessage([fauxText("Done.")]),
    ]);
    const writes: [string, unknown][] = [];
    const env = {
      writeFile: async (path: string, content: unknown) => {
        writes.push([path, content]);
        return { ok: true, value: undefined };
      },
    } as unknown as ExecutionEnv;
    const registry = createRegistry();
    registry.install(Greeter);
    const harness = await Harness.open(new MemoryStorage(), { models, registry, env: () => env }, context);
    try {
      const root = await harness.root(context, { agent: { model: { provider: "faux", modelId: "faux-1" } } });
      const settled = await (await root.submit({ type: "input", content: "Greet Ada." }, context)).wait(context);
      expect(settled.status).toBe("done");
      const { items } = await root.entries({}, 20, undefined, context);
      const entry = items.find(e => ToolResultEntry.is(e));
      const text = entry!.model![0].content.map((c: { text?: string }) => c.text ?? "").join("");
      expect(text).toBe("Hello, Ada!");
      expect(writes).toEqual([["/workspace/hello.txt", "Hello, Ada!"]]);
    } finally {
      await harness.close(context);
    }
  });
});
