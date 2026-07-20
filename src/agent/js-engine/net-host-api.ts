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
import type { JsFetchOpenMeta, JsFetchReadResult, JsFetchResponseMeta, JsFetchResult, JsHostApi } from "./types";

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

export function createNetHostApi(
  opts: CreateNetHostApiOptions,
): Pick<JsHostApi, "fetch" | "fetchOpen" | "fetchRead" | "fetchAbort"> {
  return {
    // The guest fetch() now uses fetchOpen/fetchRead/fetchAbort below (Phase 2C
    // pull-based streaming), but this buffered one-shot is RETAINED: the
    // `web_fetch` extension calls netHostApi.fetch directly (worker.ts), so it
    // is not dead code.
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

    // Approval-gated open, same pattern as `fetch` above: wrapped in
    // withApproval so a per-origin NeedsApproval surfaces the platform-
    // approval sheet and this call replays once granted. The response has no
    // payload (net_fetch_open never reads a body byte before returning).
    fetchOpen: (req, body) =>
      opts.withApproval(async (): Promise<JsFetchOpenMeta> => {
        const envelope = encodeBinaryEnvelope(req, body ?? new Uint8Array(0));
        const raw = await opts.invoke("net_fetch_open", wrapBinaryInvokeBody(envelope));
        const { meta } = decodeBinaryEnvelope(invokeResultToBytes(raw));
        return meta as JsFetchOpenMeta;
      }, opts.requestUI),

    // NOT wrapped in withApproval: the origin was already approval-checked at
    // fetchOpen time. Re-wrapping here would re-prompt on every single read,
    // violating the "approval once per origin, before the first byte"
    // invariant that fetchOpen already established.
    fetchRead: async (streamId, maxBytes): Promise<JsFetchReadResult> => {
      const envelope = encodeBinaryEnvelope({ streamId, maxBytes }, new Uint8Array(0));
      const raw = await opts.invoke("net_fetch_read", wrapBinaryInvokeBody(envelope));
      const { meta, payload } = decodeBinaryEnvelope(invokeResultToBytes(raw));
      // Same reasoning as `fetch`'s body slice() above: copy just the chunk
      // out of the decoded envelope's backing buffer before it crosses to the
      // engine worker.
      return { chunk: payload.slice(), done: (meta as { done: boolean }).done };
    },

    // NOT wrapped in withApproval — same reasoning as fetchRead. Also unlike
    // every other method here, net_fetch_abort's Rust command returns a plain
    // `Result<(), String>` (not a binary envelope): there is no response body
    // to decode, so invoke's result is just awaited and discarded.
    fetchAbort: async (streamId): Promise<void> => {
      const envelope = encodeBinaryEnvelope({ streamId }, new Uint8Array(0));
      await opts.invoke("net_fetch_abort", wrapBinaryInvokeBody(envelope));
    },
  };
}
