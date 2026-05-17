/**
 * Pi RPC client. Lives on the UI main thread; speaks Pi RPC to the Agent
 * Worker (or to any port-like transport).
 *
 * Designed for reconnection from day one: the port is replaceable via
 * `attach(port)`, so a future background-Service-hosted agent can be
 * connected the same way.
 */

import type { PiRpcCommand, PiRpcEvent, PiRpcWireMessage } from "./types";

export interface RpcClientPort {
  postMessage(data: unknown): void;
  onmessage: ((event: { data: unknown }) => void) | null;
}

type EventHandler = (event: PiRpcEvent) => void;

export class PiRpcClient {
  private port: RpcClientPort;
  private pending = new Map<string, { resolve: () => void; reject: (e: Error) => void }>();
  private handlers = new Set<EventHandler>();
  private nextId = 1;

  constructor(port: RpcClientPort) {
    this.port = port;
    this.attach(port);
  }

  /** Replace the underlying transport (used for reconnection). */
  attach(port: RpcClientPort): void {
    this.port = port;
    port.onmessage = ({ data }) => this.onMessage(data as PiRpcWireMessage);
  }

  subscribe(handler: EventHandler): () => void {
    this.handlers.add(handler);
    return () => this.handlers.delete(handler);
  }

  /** Send any RPC command. Resolves when the server acks, rejects on error. */
  send(command: Omit<PiRpcCommand, "id">): Promise<void> {
    const id = `cmd-${this.nextId++}`;
    const full: PiRpcCommand = { id, ...(command as any) } as PiRpcCommand;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.port.postMessage(full);
    });
  }

  sendPrompt(message: string): Promise<void> {
    return this.send({ type: "prompt", message } as Omit<PiRpcCommand, "id">);
  }

  abort(): Promise<void> {
    return this.send({ type: "abort" } as Omit<PiRpcCommand, "id">);
  }

  private onMessage(message: PiRpcWireMessage): void {
    if ("type" in message && message.type === "response") {
      const pending = this.pending.get(message.id);
      if (!pending) return;
      this.pending.delete(message.id);
      if (message.success) pending.resolve();
      else pending.reject(new Error(message.error ?? "RPC error"));
      return;
    }
    // Everything else is an event.
    const event = message as PiRpcEvent;
    for (const handler of this.handlers) handler(event);
  }
}
