/**
 * Pi RPC client. Lives on the UI main thread; speaks Pi RPC to the Agent
 * Worker (or to any port-like transport).
 *
 * Designed for reconnection from day one: the port is replaceable via
 * `attach(port)`, so a future background-Service-hosted agent can be
 * connected the same way.
 */
export class PiRpcClient {
    port;
    pending = new Map();
    handlers = new Set();
    nextId = 1;
    constructor(port) {
        this.port = port;
        this.attach(port);
    }
    /** Replace the underlying transport (used for reconnection). */
    attach(port) {
        this.port = port;
        port.onmessage = ({ data }) => this.onMessage(data);
    }
    subscribe(handler) {
        this.handlers.add(handler);
        return () => this.handlers.delete(handler);
    }
    async sendPrompt(message) {
        const id = `cmd-${this.nextId++}`;
        return new Promise((resolve, reject) => {
            this.pending.set(id, { resolve, reject });
            const command = { id, type: "prompt", message };
            this.port.postMessage(command);
        });
    }
    async abort() {
        const id = `cmd-${this.nextId++}`;
        return new Promise((resolve, reject) => {
            this.pending.set(id, { resolve, reject });
            const command = { id, type: "abort" };
            this.port.postMessage(command);
        });
    }
    onMessage(message) {
        if ("type" in message && message.type === "response") {
            const pending = this.pending.get(message.id);
            if (!pending)
                return;
            this.pending.delete(message.id);
            if (message.success)
                pending.resolve();
            else
                pending.reject(new Error(message.error ?? "RPC error"));
            return;
        }
        // Everything else is an event.
        const event = message;
        for (const handler of this.handlers)
            handler(event);
    }
}
