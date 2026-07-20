// Network host API — createNetHostApi wires the streaming fetch host methods
// (fetchOpen/fetchRead/fetchAbort) to the Rust `net_fetch_open`/`net_fetch_read`/
// `net_fetch_abort` commands, plus a `fetchBuffered` helper used by the
// `web_fetch` extension. `fetchOpen` (and `fetchBuffered`, which opens once)
// wrap the invoke in `withApproval` so a per-origin NeedsApproval surfaces the
// platform-approval sheet and the call replays after the user grants;
// fetchRead/fetchAbort are NOT wrapped — approval already happened at open,
// once per origin. `withApproval` is injected (not imported) to keep js-engine
// free of a pi-rpc-server import edge.
//
// The request/response both travel as a binary envelope (src/lib/binary-
// envelope.ts) — meta JSON + a raw body buffer — so no base64 appears
// anywhere on this path (Task 5 / binary-bridge design § 5).
import type { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { decodeBinaryEnvelope, encodeBinaryEnvelope, invokeResultToBytes, wrapBinaryInvokeBody } from "../../lib/binary-envelope";
import type { RequestPlatformApprovalParams } from "../../pi-rpc/types";
import type { JsFetchOpenMeta, JsFetchReadResult, JsFetchRequestMeta, JsFetchResponseMeta, JsFetchResult, JsHostApi } from "./types";

type InvokeFn = typeof tauriInvoke;

/**
 * Total-body cap for `fetchBuffered` (the `web_fetch` extension's one-shot
 * drain), in bytes. Replaces the old buffered `net_fetch` command's Rust-side
 * `NET_FETCH_BODY_CAP_BYTES` — the cap now lives guest-side, applied while
 * draining the streaming path. The streaming commands themselves impose no
 * total-size cap (only a per-stream read-ahead ceiling in Rust).
 */
export const WEB_FETCH_BUFFER_CAP_BYTES = 10 * 1024 * 1024;

type RequestApprovalUI = (
  method: "request_platform_approval",
  params: RequestPlatformApprovalParams,
) => Promise<{ token: string; lifetime: "once" | "session" | "project" }>;

export interface CreateNetHostApiOptions {
  invoke: InvokeFn;
  requestUI: RequestApprovalUI;
  withApproval: <T>(fn: () => Promise<T>, requestUI: RequestApprovalUI) => Promise<T>;
}

/**
 * The streaming fetch host methods (guest-bridge `JsHostApi` subset) plus the
 * agent-worker-only `fetchBuffered` helper. `fetchBuffered` is deliberately NOT
 * a `JsHostApi` method — it is not reachable from the guest bridge; only the
 * `web_fetch` extension (agent-worker side) calls it.
 */
export interface NetHostApi extends Pick<JsHostApi, "fetchOpen" | "fetchRead" | "fetchAbort"> {
  /**
   * Buffered, one-shot fetch for the `web_fetch` extension: opens the stream
   * once (approval-gated at open), drains reads until EOF or the
   * WEB_FETCH_BUFFER_CAP_BYTES cap, and returns the old buffered `JsFetchResult`
   * shape ({meta,body}). On the cap it aborts the stream and sets
   * `meta.truncated`; on natural EOF `truncated` is false.
   */
  fetchBuffered(req: JsFetchRequestMeta, body?: Uint8Array): Promise<JsFetchResult>;
}

export function createNetHostApi(opts: CreateNetHostApiOptions): NetHostApi {
  // Raw (un-approval-wrapped) invokes. `fetchOpen` and `fetchBuffered` each add
  // a SINGLE withApproval around `rawOpen`; `fetchRead`/`fetchAbort` are the raw
  // funcs directly (never approval-gated — approval already happened at open,
  // once per origin, so re-wrapping would re-prompt on every read).
  const rawOpen = async (req: JsFetchRequestMeta, body?: Uint8Array): Promise<JsFetchOpenMeta> => {
    const envelope = encodeBinaryEnvelope(req, body ?? new Uint8Array(0));
    const raw = await opts.invoke("net_fetch_open", wrapBinaryInvokeBody(envelope));
    const { meta } = decodeBinaryEnvelope(invokeResultToBytes(raw));
    return meta as JsFetchOpenMeta;
  };

  const rawRead = async (streamId: number, maxBytes?: number): Promise<JsFetchReadResult> => {
    const envelope = encodeBinaryEnvelope({ streamId, maxBytes }, new Uint8Array(0));
    const raw = await opts.invoke("net_fetch_read", wrapBinaryInvokeBody(envelope));
    const { meta, payload } = decodeBinaryEnvelope(invokeResultToBytes(raw));
    // slice() copies just the chunk out of the decoded envelope's backing
    // buffer before it crosses to the engine worker (see fetchRead below).
    return { chunk: payload.slice(), done: (meta as { done: boolean }).done };
  };

  const rawAbort = async (streamId: number): Promise<void> => {
    const envelope = encodeBinaryEnvelope({ streamId }, new Uint8Array(0));
    await opts.invoke("net_fetch_abort", wrapBinaryInvokeBody(envelope));
  };

  return {
    // Approval-gated open: wrapped in withApproval so a per-origin NeedsApproval
    // surfaces the platform-approval sheet and this call replays once granted.
    // The response has no payload (net_fetch_open never reads a body byte before
    // returning).
    fetchOpen: (req, body) => opts.withApproval(() => rawOpen(req, body), opts.requestUI),

    // NOT wrapped in withApproval: the origin was already approval-checked at
    // fetchOpen time. Re-wrapping here would re-prompt on every single read,
    // violating the "approval once per origin, before the first byte"
    // invariant that fetchOpen already established.
    fetchRead: rawRead,

    // NOT wrapped in withApproval — same reasoning as fetchRead. Also unlike
    // every other method here, net_fetch_abort's Rust command returns a plain
    // `Result<(), String>` (not a binary envelope): there is no response body
    // to decode, so invoke's result is just awaited and discarded.
    fetchAbort: rawAbort,

    // Agent-worker helper for the `web_fetch` extension. Approval fires ONCE, at
    // the open (the whole drain runs inside a single withApproval); rawRead/
    // rawAbort inside are never re-gated. Draining stops at EOF or the
    // WEB_FETCH_BUFFER_CAP_BYTES cap — on the cap the stream is aborted and the
    // body clamped to the cap with truncated:true.
    fetchBuffered: (req, body) =>
      opts.withApproval(async (): Promise<JsFetchResult> => {
        const open = await rawOpen(req, body);
        const chunks: Uint8Array[] = [];
        let total = 0;
        let truncated = false;
        for (;;) {
          // Coalesce up to the remaining budget; whole chunks are returned, so a
          // single chunk may still push `total` past the cap (clamped below).
          const remaining = WEB_FETCH_BUFFER_CAP_BYTES - total;
          const { chunk, done } = await rawRead(open.streamId, remaining);
          if (chunk.length > 0) {
            chunks.push(chunk);
            total += chunk.length;
          }
          // Only truncate once the cap is EXCEEDED, not merely reached: a body
          // of EXACTLY the cap that then EOFs must report truncated:false and
          // must not abort an already-finished stream. `remaining` clamps to 0
          // once total===cap, so the next read (maxBytes=0, clamped to 1
          // server-side) either confirms EOF here (done:true, empty chunk —
          // clean break below, no truncation) or delivers one more byte,
          // pushing total past the cap on the next iteration.
          if (total > WEB_FETCH_BUFFER_CAP_BYTES) {
            truncated = true;
            await rawAbort(open.streamId);
            break;
          }
          if (done) break;
        }

        let bodyBuf = concatChunks(chunks, total);
        if (truncated && bodyBuf.length > WEB_FETCH_BUFFER_CAP_BYTES) {
          bodyBuf = bodyBuf.subarray(0, WEB_FETCH_BUFFER_CAP_BYTES);
        }

        const meta: JsFetchResponseMeta = {
          status: open.status,
          statusText: open.statusText,
          url: open.url,
          headers: open.headers,
          truncated,
          responseType: open.responseType,
        };
        return { meta, body: bodyBuf };
      }, opts.requestUI),
  };
}

/** Concatenate `chunks` (whose lengths sum to `total`) into one buffer. */
function concatChunks(chunks: Uint8Array[], total: number): Uint8Array {
  const out = new Uint8Array(total);
  let offset = 0;
  for (const chunk of chunks) {
    out.set(chunk, offset);
    offset += chunk.length;
  }
  return out;
}
