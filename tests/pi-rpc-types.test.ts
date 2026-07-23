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

describe("PiRpcClient — extension_error subscription", () => {
  it("onExtensionError fires when an extension_error event arrives", () => {
    const { port, deliver } = makeFakePort();
    const client = new PiRpcClient(port);
    const received: Array<{ source: string; message: string }> = [];
    const unsub = client.onExtensionError((source, message) => {
      received.push({ source, message });
    });
    deliver({ type: "extension_error", source: "/ext/bad.js", message: "SyntaxError: bad" });
    expect(received).toEqual([{ source: "/ext/bad.js", message: "SyntaxError: bad" }]);
    unsub();
    // After unsubscribe, further events are not received.
    deliver({ type: "extension_error", source: "/ext/other.js", message: "Error: other" });
    expect(received).toHaveLength(1);
  });

  it("onExtensionError does not fire for other event types", () => {
    const { port, deliver } = makeFakePort();
    const client = new PiRpcClient(port);
    const received: unknown[] = [];
    client.onExtensionError((s, m) => received.push({ s, m }));
    deliver({ type: "credential_persist_failed", message: "nope" } as any);
    deliver({ type: "agent_start" });
    expect(received).toHaveLength(0);
  });

  it("_dispatchEventForTesting triggers onExtensionError subscribers", () => {
    const { port } = makeFakePort();
    const client = new PiRpcClient(port);
    const received: Array<{ source: string; message: string }> = [];
    client.onExtensionError((source, message) => received.push({ source, message }));
    client._dispatchEventForTesting({ type: "extension_error", source: "/seam/ext.js", message: "injected" });
    expect(received).toEqual([{ source: "/seam/ext.js", message: "injected" }]);
  });
});

describe("PiRpcClient — getBufferedExtensionErrors", () => {
  it("returns an empty array before any extension_error event has arrived", () => {
    const { port } = makeFakePort();
    const client = new PiRpcClient(port);
    expect(client.getBufferedExtensionErrors()).toEqual([]);
  });

  it("returns every buffered event, and is safe to call repeatedly without side effects", () => {
    const { port, deliver } = makeFakePort();
    const client = new PiRpcClient(port);
    deliver({ type: "extension_error", source: "/ext/a.js", message: "bad a" });
    deliver({ type: "extension_error", source: "/ext/b.js", message: "bad b" });

    // Calling it twice in a row (simulating React StrictMode double-invoking
    // a `useState` lazy initializer) must return the same snapshot both
    // times, with no accumulation and no effect on the underlying buffer —
    // this is exactly the property DiagnosticsView's initializer relies on
    // to avoid the double-invoke duplication that `onExtensionError`'s
    // replay-via-callback loop is NOT safe against (see its doc comment).
    const first = client.getBufferedExtensionErrors();
    const second = client.getBufferedExtensionErrors();
    expect(first).toEqual([
      { source: "/ext/a.js", message: "bad a" },
      { source: "/ext/b.js", message: "bad b" },
    ]);
    expect(second).toEqual(first);
  });

  it("does not include events delivered after the snapshot was taken", () => {
    const { port, deliver } = makeFakePort();
    const client = new PiRpcClient(port);
    deliver({ type: "extension_error", source: "/ext/a.js", message: "bad a" });
    const snapshot = client.getBufferedExtensionErrors();
    deliver({ type: "extension_error", source: "/ext/b.js", message: "bad b" });
    // The earlier snapshot is a copy, not a live view.
    expect(snapshot).toEqual([{ source: "/ext/a.js", message: "bad a" }]);
    expect(client.getBufferedExtensionErrors()).toEqual([
      { source: "/ext/a.js", message: "bad a" },
      { source: "/ext/b.js", message: "bad b" },
    ]);
  });
});
