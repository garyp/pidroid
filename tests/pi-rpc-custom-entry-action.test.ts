/**
 * Wire-shape test for the custom_entry_action Pi RPC command.
 * This is a typed main→worker fire-and-forget command — the server
 * dispatches it to extension-host's dispatcher map and does not reply.
 */
import { describe, expect, it } from "vitest";
import type { PiRpcCommand } from "../src/pi-rpc/types";

describe("PiRpcCommand: custom_entry_action", () => {
  it("accepts a structurally valid custom_entry_action command", () => {
    const cmd: PiRpcCommand = {
      id: "cmd-1",
      type: "custom_entry_action",
      entryId: "entry-42",
      extensionName: "sample-checklist",
      handlerSubKey: "list-1",
      action: "toggle",
      payload: { itemId: 2 },
    };
    expect(cmd.type).toBe("custom_entry_action");
    expect(cmd.extensionName).toBe("sample-checklist");
  });

  it("survives structured clone (postMessage compatibility)", () => {
    const cmd: PiRpcCommand = {
      id: "cmd-2",
      type: "custom_entry_action",
      entryId: "entry-7",
      extensionName: "todo",
      handlerSubKey: "groceries",
      action: "toggle",
      payload: { itemId: "x-1" },
    };
    const cloned = structuredClone(cmd);
    expect(cloned).toEqual(cmd);
  });
});
