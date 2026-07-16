// Network host API — createNetHostApi wires the `fetch` JsHostApi method to the
// Rust `net_fetch` command, wrapping the invoke in `withApproval` so a
// per-origin NeedsApproval surfaces the platform-approval sheet and the call
// replays after the user grants. `withApproval` is injected (not imported)
// to keep js-engine free of a pi-rpc-server import edge.
import type { invoke as tauriInvoke } from "@tauri-apps/api/core";
import type { RequestPlatformApprovalParams } from "../../pi-rpc/types";
import type { JsFetchResponse, JsHostApi } from "./types";

type InvokeFn = typeof tauriInvoke;

type RequestApprovalUI = (
  method: "request_platform_approval",
  params: RequestPlatformApprovalParams,
) => Promise<{ token: string; lifetime: "once" | "session" | "project" }>;

export interface CreateNetHostApiOptions {
  invoke: InvokeFn;
  requestUI: RequestApprovalUI;
  withApproval: <T>(fn: () => Promise<T>, requestUI: RequestApprovalUI) => Promise<T>;
}

export function createNetHostApi(opts: CreateNetHostApiOptions): Pick<JsHostApi, "fetch"> {
  return {
    fetch: (req) =>
      opts.withApproval(() => opts.invoke<JsFetchResponse>("net_fetch", { req }), opts.requestUI),
  };
}
