/**
 * Shared FakePortInstance helper for ToolPool tests.
 *
 * ToolPool delegates worker spawning to spawnToolWorker() from
 * worker-tauri-proxy. Tests mock that module to return instances of
 * FakePortInstance so they can drive ToolWorkerMessage exchanges without
 * spinning up a real Worker.
 */

import type { ToolWorkerMessage } from "../../src/agent/tool-pool-protocol";

export type FakePortInstance = {
  onmessage: ((ev: { data: unknown }) => void) | null;
  postMessage: (data: unknown) => void;
  start: () => void;
  close: () => void;
  simulateMessage: (msg: ToolWorkerMessage) => void;
  closed: boolean;
  sentMessages: unknown[];
};

export function makeFakePort(): FakePortInstance {
  const port: FakePortInstance = {
    onmessage: null,
    closed: false,
    sentMessages: [],
    start() { /* no-op */ },
    postMessage(data: unknown) {
      this.sentMessages.push(data);
    },
    close() {
      this.closed = true;
    },
    simulateMessage(msg: ToolWorkerMessage) {
      this.onmessage?.({ data: msg });
    },
  };
  return port;
}
