// Guest entry point: assembles the WHATWG fetch surface plus the Node-style
// `fs` surface and installs both on the QuickJS globalThis. This is the
// module the `?guest` esbuild plugin bundles (with its ./codecs, ./headers,
// ./messages, ./fs, ./host-call imports flattened) into the single
// self-contained IIFE string that quickjs-engine.ts evaluates inside the VM.
// See docs/superpowers/specs/2026-07-15-javascript-fetch-network-permissions-
// design.md § 6. Phase 2C streaming lives here now: fetch() opens a pull-based
// stream (fetchOpen -> fetchRead/fetchAbort) and hands the response a real guest
// ReadableStream as its body. Task 4 adds AbortSignal cancellation of that
// network leg (see fetch() below); Task 5 adds Blob/File/FormData bodies
// (guest/blob.ts, guest/formdata.ts) — redirect-modes are still a later
// phase, absent here.
//
// Note: as an ES module, this bundles to a strict-mode IIFE (esbuild prepends
// "use strict"). The guest surface itself has no sloppy-mode dependencies. The
// user's program still runs sloppy (quickjs-engine wraps it in its own
// non-strict `(async () => { … })()`), so readonly-attribute assignments in
// user code still silently no-op rather than throw.
import { AbortController, AbortSignal } from "./abort";
import { Blob, File } from "./blob";
import { FormData } from "./formdata";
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

function transportError(e: unknown): TypeError {
  // Transport/approval failures surface as a fetch TypeError per spec.
  const message = e && (e as Error).message ? (e as Error).message : String(e);
  return new TypeError("Failed to fetch: " + message);
}

async function fetch(input: unknown, init?: unknown): Promise<Response> {
  const signal = (init as { signal?: AbortSignal } | undefined)?.signal;
  // Pre-aborted signal: reject immediately, before any network leg opens (no
  // fetchOpen call at all) — per spec, and per task 4's "no fetchOpen was
  // issued to the host" requirement.
  if (signal?.aborted) throw signal.reason;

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
  // Thread the WHATWG redirect mode to the host (default "follow"). mode/
  // credentials are forwarded for wire completeness but are no-ops on the
  // native transport (see net_fetch.rs fetch_with_approval).
  const hostReq = {
    url: req.url,
    method: req.method,
    headers,
    hasBody: bodyBytes !== null,
    redirect: req.redirect,
    mode: req.mode,
    credentials: req.credentials,
  };
  const openPromise = bodyBytes !== null
    ? hostCall("fetchOpen", [hostReq], toTightArrayBuffer(bodyBytes))
    : hostCall("fetchOpen", [hostReq]);

  let meta: HostFetchOpenMeta;
  if (!signal) {
    try {
      meta = (await openPromise).meta as HostFetchOpenMeta;
    } catch (e) {
      throw transportError(e);
    }
  } else {
    // Abort during the fetchOpen await: race it against the open call so
    // fetch() rejects the instant the signal fires, rather than waiting for
    // the (possibly slow/hanging) open to settle on its own.
    let onAbort: (() => void) | undefined;
    const abortRace = new Promise<never>((_, reject) => {
      onAbort = () => reject(signal.reason);
      signal.addEventListener("abort", onAbort);
    });
    try {
      const result = await Promise.race([openPromise, abortRace]);
      meta = result.meta as HostFetchOpenMeta;
    } catch (e) {
      if (signal.aborted) {
        // fetchOpen may still resolve (or already have) after we bailed —
        // make sure the host-side stream it opened doesn't leak. Small race
        // (a stray fetchAbort right after open) is acceptable here. Always
        // reject with the signal's own reason (not whichever of the two
        // raced promises' rejection we happen to have caught as `e`) so an
        // aborted fetch() reliably surfaces `e.name === "AbortError"`.
        openPromise
          .then((r) => hostCall("fetchAbort", [(r.meta as HostFetchOpenMeta).streamId]))
          .catch(() => {});
        throw signal.reason;
      }
      throw transportError(e);
    } finally {
      if (onAbort) signal.removeEventListener("abort", onAbort);
    }
  }

  // An opaque-redirect response (redirect: "manual" hit a redirect) has NO
  // readable body per spec: expose a null body and release the host's (empty)
  // stream registration rather than fronting it with a readable stream.
  const opaque = meta.responseType === "opaqueredirect";
  const body = opaque ? null : fetchStream(meta.streamId, signal);
  if (opaque) hostCall("fetchAbort", [meta.streamId]).catch(() => {});
  return new Response(body, {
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
g.AbortController = AbortController;
g.AbortSignal = AbortSignal;
g.Blob = Blob;
g.File = File;
g.FormData = FormData;
g.fetch = fetch;
g.fs = fs;
