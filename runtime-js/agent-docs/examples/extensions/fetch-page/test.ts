// The test of fetch-page (its `pidroid.test`), run by PiDroid in a sandbox before the install card. The sandbox has no
// network: its `fetch` rejects, so the test checks that the tool reports a fetch that fails as an error result the
// model can act on, and converts nothing. The extension runs on a real Pi Durable Harness over `MemoryStorage`, with
// pi-ai's faux provider as the model (as /resources/examples/extensions/ask-before-sharing/test.ts).
import { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";
import type { ToolResultMessage } from "@earendil-works/pi-ai";
import { createModels } from "@earendil-works/pi-ai/models";
import { fauxAssistantMessage, fauxProvider, fauxText, fauxToolCall } from "@earendil-works/pi-ai/providers/faux";
import { createRegistry, Harness, MemoryStorage, ToolResultEntry } from "@earendil-works/pi-durable";
import { toText } from "pidroid:html";
import { describe, expect, it, type Mock } from "vitest";
import { FetchPage } from "./index.ts";

const context = BACKGROUND_CONTEXT;

describe("fetch_page", () => {
  it("reports a fetch that fails", async () => {
    const faux = fauxProvider();
    const models = createModels();
    models.setProvider(faux.provider);
    faux.setResponses([
      fauxAssistantMessage([fauxToolCall("fetch_page", { url: "https://example.org/" })], { stopReason: "toolUse" }),
      fauxAssistantMessage([fauxText("Done.")]),
    ]);
    const registry = createRegistry();
    registry.install(FetchPage);
    const harness = await Harness.open(new MemoryStorage(), { models, registry }, context);
    try {
      const root = await harness.root(context, { agent: { model: { provider: "faux", modelId: "faux-1" } } });
      const settled = await (await root.submit({ type: "input", content: "Read example.org." }, context)).wait(context);
      expect(settled.status).toBe("done");
      const { items } = await root.entries({}, 20, undefined, context);
      const entry = items.find(e => ToolResultEntry.is(e));
      const result = entry!.model![0] as ToolResultMessage;
      expect(result.isError).toBe(true);
      const text = result.content.map(c => (c.type === "text" ? c.text : "")).join("");
      expect(text.startsWith("The fetch failed: ")).toBe(true);
      expect(toText as unknown as Mock).not.toHaveBeenCalled();
    } finally {
      await harness.close(context);
    }
  });
});
