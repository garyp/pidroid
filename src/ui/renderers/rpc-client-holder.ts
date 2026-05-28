import type { PiRpcClient } from "../../pi-rpc/client";

let client: PiRpcClient | null = null;

export function setRpcClientForRenderers(c: PiRpcClient | null): void {
  client = c;
}

export function getRpcClientForRenderers(): PiRpcClient | null {
  return client;
}
