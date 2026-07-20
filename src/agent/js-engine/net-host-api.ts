// Network host API — createNetHostApi wires the `fetch` JsHostApi method to the
// Rust `net_fetch` command, wrapping the invoke in `withApproval` so a
// per-origin NeedsApproval surfaces the platform-approval sheet and the call
// replays after the user grants. `withApproval` is injected (not imported)
// to keep js-engine free of a pi-rpc-server import edge.
//
// The request/response both travel as a binary envelope (src/lib/binary-
// envelope.ts) — meta JSON + a raw body buffer — so no base64 appears
// anywhere on this path (Task 5 / binary-bridge design § 5).
import type { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { decodeBinaryEnvelope, encodeBinaryEnvelope, invokeResultToBytes, wrapBinaryInvokeBody } from "../../lib/binary-envelope";
import type { RequestPlatformApprovalParams } from "../../pi-rpc/types";
import type { JsFetchResponseMeta, JsFetchResult, JsHostApi } from "./types";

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
    fetch: (req, body) =>
      opts.withApproval(async (): Promise<JsFetchResult> => {
        const envelope = encodeBinaryEnvelope(req, body ?? new Uint8Array(0));
        const raw = await opts.invoke("net_fetch", wrapBinaryInvokeBody(envelope));
        const { meta, payload } = decodeBinaryEnvelope(invokeResultToBytes(raw));
        // payload is a subarray view backed by the whole decoded envelope
        // (meta bytes included); slice() copies just the body so the
        // structured clone across to the engine worker doesn't drag the
        // entire backing buffer along with it.
        return { meta: meta as JsFetchResponseMeta, body: payload.slice() };
      }, opts.requestUI),
  };
}
