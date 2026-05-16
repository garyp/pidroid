/**
 * Minimal pair of message ports for tests. Each port has `postMessage` and
 * `onmessage` matching the browser MessageChannel API just enough for the
 * Pi RPC client and server. Delivery is asynchronous via queueMicrotask.
 */

export interface FakePort {
  postMessage(data: unknown): void;
  onmessage: ((event: { data: unknown }) => void) | null;
  close(): void;
}

export function createInMemoryChannel(): { port1: FakePort; port2: FakePort } {
  let port1Handler: ((event: { data: unknown }) => void) | null = null;
  let port2Handler: ((event: { data: unknown }) => void) | null = null;
  let closed = false;

  const port1: FakePort = {
    postMessage(data) {
      if (closed) return;
      queueMicrotask(() => {
        if (port2Handler) port2Handler({ data });
      });
    },
    get onmessage() {
      return port1Handler;
    },
    set onmessage(handler) {
      port1Handler = handler;
    },
    close() {
      closed = true;
    },
  };

  const port2: FakePort = {
    postMessage(data) {
      if (closed) return;
      queueMicrotask(() => {
        if (port1Handler) port1Handler({ data });
      });
    },
    get onmessage() {
      return port2Handler;
    },
    set onmessage(handler) {
      port2Handler = handler;
    },
    close() {
      closed = true;
    },
  };

  return { port1, port2 };
}
