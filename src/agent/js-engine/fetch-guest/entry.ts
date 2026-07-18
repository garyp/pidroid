// Guest entry point: assembles the WHATWG fetch surface and installs it on the
// QuickJS globalThis. This is the module the `?guest` esbuild plugin bundles
// (with its ./codecs, ./headers, ./messages imports flattened) into the single
// self-contained IIFE string that quickjs-engine.ts evaluates inside the VM.
// See docs/superpowers/specs/2026-07-15-javascript-fetch-network-permissions-
// design.md § 6. Streaming/AbortSignal/Blob/FormData are Phase 2C — absent here.
//
// Note: as an ES module, this bundles to a strict-mode IIFE (esbuild prepends
// "use strict"). The guest surface itself has no sloppy-mode dependencies. The
// user's program still runs sloppy (quickjs-engine wraps it in its own
// non-strict `(async () => { … })()`), so readonly-attribute assignments in
// user code still silently no-op rather than throw.
import { base64ToBytes } from "./codecs";
import { Headers } from "./headers";
import { Request, Response, encodeBody } from "./messages";

// __pidroid_host_call is installed on the guest global by quickjs-engine.ts
// (installGlobals) before this source is evaluated.
const HOST = (
  globalThis as unknown as {
    __pidroid_host_call: (method: string, argsJson: string) => Promise<string>;
  }
).__pidroid_host_call;

interface HostFetchResponse {
  status: number;
  statusText: string;
  url: string;
  headers: Array<[string, string]>;
  bodyBase64: string;
  truncated: boolean;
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
  const hostReq = Object.assign({ url: req.url, method: req.method, headers }, encodeBody(req._bodyInit));
  let raw: HostFetchResponse;
  try {
    raw = JSON.parse(await HOST("fetch", JSON.stringify([hostReq]))) as HostFetchResponse;
  } catch (e) {
    // Transport/approval failures surface as a fetch TypeError per spec.
    const message = e && (e as Error).message ? (e as Error).message : String(e);
    throw new TypeError("Failed to fetch: " + message);
  }
  const res = new Response(base64ToBytes(raw.bodyBase64), {
    status: raw.status,
    statusText: raw.statusText,
    headers: raw.headers,
    url: raw.url,
    redirected: raw.url !== req.url,
    type: "basic",
  });
  res.truncated = raw.truncated;
  return res;
}

const g = globalThis as unknown as Record<string, unknown>;
g.Headers = Headers;
g.Request = Request;
g.Response = Response;
g.fetch = fetch;
