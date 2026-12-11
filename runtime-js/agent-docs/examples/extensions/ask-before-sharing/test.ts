// The tests of ask-before-sharing (its `pidroid.test`). PiDroid runs them before it shows the install card, in a
// sandbox with no files, network or device: the extension runs on a real Pi Durable Harness over `MemoryStorage`, and
// pi-ai's faux provider plays the model, as in pi-durable's own examples
// (/resources/examples/durable/16-coding-tools.ts).
//
// There, `pidroid:device` is a mock shared with the extension's code: `share` is a `vi.fn` resolving
// `{ shown: "activity" }` that keeps the real `share.toolSchema`, so a test can check what the extension asked for.
//
// On a desktop Pi Durable host the same file runs with vitest (`npx vitest run test.ts`) once `pidroid:device` is
// mocked there too, for example with
//   vi.mock("pidroid:device", () => ({
//     share: Object.assign(vi.fn(async () => ({ shown: "activity" })), { toolSchema: { type: "object" } }),
//   }));
import { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";
import type { ToolResultMessage } from "@earendil-works/pi-ai";
import { createModels } from "@earendil-works/pi-ai/models";
import { fauxAssistantMessage, fauxProvider, fauxText, fauxToolCall } from "@earendil-works/pi-ai/providers/faux";
import { createRegistry, Harness, MemoryStorage, ToolResultEntry } from "@earendil-works/pi-durable";
import { share } from "pidroid:device";
import { beforeEach, describe, expect, it, type Mock } from "vitest";
import { AskBeforeSharing } from "./index.ts";

const context = BACKGROUND_CONTEXT;
const shareMock = share as unknown as Mock;

/** One turn in which the model calls `share_file` with `args`, then answers "Done."; the tool's result. */
async function shareTurn(args: { path: string }): Promise<ToolResultMessage> {
  const faux = fauxProvider();
  const models = createModels();
  models.setProvider(faux.provider);
  faux.setResponses([
    fauxAssistantMessage([fauxToolCall("share_file", args)], { stopReason: "toolUse" }),
    fauxAssistantMessage([fauxText("Done.")]),
  ]);
  const registry = createRegistry();
  registry.install(AskBeforeSharing);
  const harness = await Harness.open(new MemoryStorage(), { models, registry }, context);
  try {
    const root = await harness.root(context, { agent: { model: { provider: "faux", modelId: "faux-1" } } });
    const settled = await (await root.submit({ type: "input", content: "Share my report." }, context)).wait(context);
    expect(settled.status).toBe("done");
    const { items } = await root.entries({}, 20, undefined, context);
    const entry = items.find(e => ToolResultEntry.is(e));
    expect(entry).toBeDefined();
    return entry!.model![0] as ToolResultMessage;
  } finally {
    await harness.close(context);
  }
}

const text = (result: ToolResultMessage) => result.content.map(c => (c.type === "text" ? c.text : "")).join("");

describe("share_file", () => {
  beforeEach(() => {
    shareMock.mockReset();
  });

  it("shares the path the model names", async () => {
    const result = await shareTurn({ path: "/files/report.pdf" });
    expect(shareMock).toHaveBeenCalledTimes(1);
    // The second argument is the call's context.
    expect(shareMock.mock.calls[0][0]).toEqual({ path: "/files/report.pdf" });
    expect(result.isError).toBe(false);
    // The share's value, as data: the mock resolves `{ shown: "activity" }`.
    expect(text(result)).toBe('{"shown":"activity"}');
  });

  it("refuses a relative path", async () => {
    const result = await shareTurn({ path: "report.pdf" });
    expect(result.isError).toBe(true);
    expect(text(result)).toBe("path must be absolute");
    expect(shareMock).not.toHaveBeenCalled();
  });
});
