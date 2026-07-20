// Guest entry point: assembles the WHATWG fetch surface plus the Node-style
// `fs` surface and installs both on the QuickJS globalThis. This is the
// module the `?guest` esbuild plugin bundles (with its ./codecs, ./headers,
// ./messages, ./fs, ./host-call imports flattened) into the single
// self-contained IIFE string that quickjs-engine.ts evaluates inside the VM.
// See docs/superpowers/specs/2026-07-15-javascript-fetch-network-permissions-
// design.md § 6. Phase 2C streaming lives here now: fetch() opens a pull-based
// stream (fetchOpen -> fetchRead/fetchAbort) and hands the response a real guest
// ReadableStream as its body. AbortSignal/Blob/FormData/redirect-modes are still
// later phases — absent here.
//
// Note: as an ES module, this bundles to a strict-mode IIFE (esbuild prepends
// "use strict"). The guest surface itself has no sloppy-mode dependencies. The
// user's program still runs sloppy (quickjs-engine wraps it in its own
// non-strict `(async () => { … })()`), so readonly-attribute assignments in
// user code still silently no-op rather than throw.
import { fs } from "./fs";
import { Headers } from "./headers";
import { hostCall, toTightArrayBuffer } from "./host-call";
import { Request, Response, bodyInitToBytes } from "./messages";
import { fetchStream, GuestReadableStream } from "./streams";

/** Mirror of the Rust NetFetchOpenMeta / TS JsFetchOpenMeta returned by fetchOpen. */
interface HostFetchOpenMeta {
  streamId: number;
  status: number;
  statusText: string;
  url: string;
  redirected: boolean;
  responseType: string;
  headers: Array<[string, string]>;
}

async function fetch(input: unknown, init?: unknown): Promise<Response> {
  const req = new Request(input, init as never);
  if (!/^https?:\/\//i.test(req.url)) {
    throw new TypeError(
      "Failed to fetch: only http and https URLs are supported (got: " + req.url + ")",
    );
  }
  const headers: Array<[string, string]> = [];
  for (const [k, v] of req.headers) headers.push([k, v]);
  // Request bodies are fully materialized guest-side (string/Uint8Array/... ->
  // bytes) and passed to fetchOpen; streamed upload (duplex) is out of scope.
  const bodyBytes = req._bodyInit == null ? null : bodyInitToBytes(req._bodyInit);
  const hostReq = { url: req.url, method: req.method, headers, hasBody: bodyBytes !== null };
  let meta: HostFetchOpenMeta;
  try {
    const result = await (bodyBytes !== null
      ? hostCall("fetchOpen", [hostReq], toTightArrayBuffer(bodyBytes))
      : hostCall("fetchOpen", [hostReq]));
    meta = result.meta as HostFetchOpenMeta;
  } catch (e) {
    // Transport/approval failures surface as a fetch TypeError per spec.
    const message = e && (e as Error).message ? (e as Error).message : String(e);
    throw new TypeError("Failed to fetch: " + message);
  }
  const stream = fetchStream(meta.streamId);
  return new Response(stream, {
    status: meta.status,
    statusText: meta.statusText,
    headers: meta.headers,
    url: meta.url,
    redirected: meta.redirected,
    type: meta.responseType,
  });
}

const g = globalThis as unknown as Record<string, unknown>;
g.Headers = Headers;
g.Request = Request;
g.Response = Response;
g.ReadableStream = GuestReadableStream;
g.fetch = fetch;
g.fs = fs;
