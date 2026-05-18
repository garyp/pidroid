import { describe, expect, it } from "vitest";
import { PiRpcClient, type RpcClientPort } from "../src/pi-rpc/client";
import type { PiRpcWireMessage } from "../src/pi-rpc/types";

function makeFakePort(): {
  port: RpcClientPort;
  sent: PiRpcWireMessage[];
  deliver: (msg: PiRpcWireMessage) => void;
} {
  let onmessage: ((event: { data: unknown }) => void) | null = null;
  const sent: PiRpcWireMessage[] = [];
  const port: RpcClientPort = {
    postMessage(data: unknown) {
      sent.push(data as PiRpcWireMessage);
    },
    get onmessage() {
      return onmessage;
    },
    set onmessage(fn) {
      onmessage = fn;
      // Immediately signal "worker ready" so PiRpcClient drains its outbound
      // queue. In production the real worker emits this from pi-rpc-server.
      fn?.({ data: { type: "worker_ready" } });
    },
  };
  return {
    port,
    sent,
    deliver: (msg: PiRpcWireMessage) => {
      onmessage?.({ data: msg });
    },
  };
}

describe("PiRpcClient — Phase 4a extensions", () => {
  it("sendWithResult resolves with response.result on success", async () => {
    const { port, sent, deliver } = makeFakePort();
    const client = new PiRpcClient(port);
    const promise = client.sendWithResult<string[]>({ type: "list_sessions" } as any);
    const sentCmd = sent[0] as any;
    expect(sentCmd.type).toBe("list_sessions");
    deliver({ type: "response", id: sentCmd.id, success: true, result: ["a", "b"] } as any);
    await expect(promise).resolves.toEqual(["a", "b"]);
  });

  it("sendWithResult rejects with response.error on failure", async () => {
    const { port, sent, deliver } = makeFakePort();
    const client = new PiRpcClient(port);
    const promise = client.sendWithResult({ type: "list_sessions" } as any);
    const sentCmd = sent[0] as any;
    deliver({ type: "response", id: sentCmd.id, success: false, error: "boom" } as any);
    await expect(promise).rejects.toThrow("boom");
  });

  it("send (no result) still resolves with undefined on ack", async () => {
    const { port, sent, deliver } = makeFakePort();
    const client = new PiRpcClient(port);
    const promise = client.send({ type: "abort" } as any);
    const sentCmd = sent[0] as any;
    deliver({ type: "response", id: sentCmd.id, success: true } as any);
    await expect(promise).resolves.toBeUndefined();
  });

  it("newSession sends a new_session command", async () => {
    const { port, sent, deliver } = makeFakePort();
    const client = new PiRpcClient(port);
    const promise = client.newSession();
    const sentCmd = sent[0] as any;
    expect(sentCmd.type).toBe("new_session");
    deliver({ type: "response", id: sentCmd.id, success: true } as any);
    await promise;
  });

  it("clone sends a clone command", async () => {
    const { port, sent, deliver } = makeFakePort();
    const client = new PiRpcClient(port);
    const promise = client.clone();
    const sentCmd = sent[0] as any;
    expect(sentCmd.type).toBe("clone");
    deliver({ type: "response", id: sentCmd.id, success: true } as any);
    await promise;
  });

  it("setSessionName sends with the name payload", async () => {
    const { port, sent, deliver } = makeFakePort();
    const client = new PiRpcClient(port);
    const promise = client.setSessionName("test");
    const sentCmd = sent[0] as any;
    expect(sentCmd.type).toBe("set_session_name");
    expect(sentCmd.name).toBe("test");
    deliver({ type: "response", id: sentCmd.id, success: true } as any);
    await promise;
  });

  it("compact sends with optional customInstructions", async () => {
    const { port, sent, deliver } = makeFakePort();
    const client = new PiRpcClient(port);
    const promise = client.compact("be brief");
    const sentCmd = sent[0] as any;
    expect(sentCmd.type).toBe("compact");
    expect(sentCmd.customInstructions).toBe("be brief");
    deliver({ type: "response", id: sentCmd.id, success: true } as any);
    await promise;
  });

  it("listSessions returns the result", async () => {
    const { port, sent, deliver } = makeFakePort();
    const client = new PiRpcClient(port);
    const promise = client.listSessions<Array<{ id: string }>>();
    const sentCmd = sent[0] as any;
    deliver({
      type: "response",
      id: sentCmd.id,
      success: true,
      result: [{ id: "s1" }, { id: "s2" }],
    } as any);
    await expect(promise).resolves.toEqual([{ id: "s1" }, { id: "s2" }]);
  });
});
