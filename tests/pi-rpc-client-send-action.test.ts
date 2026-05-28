/**
 * Verify PiRpcClient.sendCustomEntryAction posts a fire-and-forget command.
 */
import { describe, expect, it, vi } from "vitest";
import { PiRpcClient } from "../src/pi-rpc/client";

function makeFakePort() {
  const posted: unknown[] = [];
  return {
    posted,
    port: {
      postMessage: vi.fn((data: unknown) => { posted.push(data); }),
      onmessage: null as unknown,
    },
  };
}

describe("PiRpcClient.sendCustomEntryAction", () => {
  it("posts the command without awaiting a response", () => {
    const { posted, port } = makeFakePort();
    const client = new PiRpcClient(port as never);
    // Force worker-ready so the command is sent immediately instead of queued.
    (client as unknown as { workerReady: boolean }).workerReady = true;

    client.sendCustomEntryAction({
      entryId: "e-1",
      extensionName: "sample-checklist",
      handlerSubKey: "list-1",
      action: "toggle",
      payload: { itemId: 2 },
    });

    expect(posted).toHaveLength(1);
    expect(posted[0]).toMatchObject({
      type: "custom_entry_action",
      entryId: "e-1",
      extensionName: "sample-checklist",
      handlerSubKey: "list-1",
      action: "toggle",
      payload: { itemId: 2 },
    });
    expect((posted[0] as { id?: string }).id).toMatch(/^cmd-/);
  });
});
