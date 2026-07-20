// Guest entry point: assembles the WHATWG fetch surface plus the Node-style
// `fs` surface and installs both on the QuickJS globalThis. This is the
// module the `?guest` esbuild plugin bundles (flattening its ./abort, ./blob,
// ./codecs, ./fetch, ./formdata, ./fs, ./headers, ./host-call, ./messages,
// ./streams imports) into the single self-contained IIFE string that
// quickjs-engine.ts evaluates inside the VM. See docs/superpowers/specs/
// 2026-07-15-javascript-fetch-network-permissions-design.md § 6.
//
// Keep this file to assembly + install ONLY — every surface's implementation
// lives in its own module (fetch.ts, messages.ts, streams.ts, headers.ts,
// blob.ts, formdata.ts, abort.ts, fs.ts). Don't grow feature logic here.
//
// Note: as an ES module, this bundles to a strict-mode IIFE (esbuild prepends
// "use strict"). The guest surface itself has no sloppy-mode dependencies. The
// user's program still runs sloppy (quickjs-engine wraps it in its own
// non-strict `(async () => { … })()`), so readonly-attribute assignments in
// user code still silently no-op rather than throw.
import { AbortController, AbortSignal } from "./abort";
import { Blob, File } from "./blob";
import { fetch } from "./fetch";
import { FormData } from "./formdata";
import { fs } from "./fs";
import { Headers } from "./headers";
import { Request, Response } from "./messages";
import { GuestReadableStream } from "./streams";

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
