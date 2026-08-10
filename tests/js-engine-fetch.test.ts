import { describe, it, expect } from "vitest";
import { QuickJsEngine } from "../src/agent/js-engine/quickjs-engine";
import type { JsFetchOpenMeta, JsFetchRequestMeta, JsHostApi } from "../src/agent/js-engine/types";

// A streaming fetch host: fetchOpen registers a stream (its bytes split into
// coalesced slices), fetchRead pops the next slice, fetchAbort discards it. This
// mirrors the real net_fetch_open/read/abort pull protocol the guest now drives,
// replacing the old buffered `fetch` host used before Phase 2C.
interface OpenResult {
  chunks: Uint8Array[];
  meta?: Partial<JsFetchOpenMeta>;
}
interface HostSpy {
  aborts: number[];
  reads: number;
  bodies: Array<{ hasBody: boolean; bytes: number[] }>;
}

function streamingHost(
  handler: (req: JsFetchRequestMeta, body?: Uint8Array) => OpenResult,
  spy?: HostSpy,
): JsHostApi {
  const notImpl = async (): Promise<never> => {
    throw new Error("not used");
  };
  const streams = new Map<number, Uint8Array[]>();
  let nextId = 1;
  return {
    readFile: notImpl, writeFile: notImpl, readdir: notImpl, stat: notImpl,
    exists: notImpl, mkdir: notImpl, glob: notImpl,
    fetchOpen: async (req, body) => {
      spy?.bodies.push({ hasBody: req.hasBody, bytes: Array.from(body ?? []) });
      const { chunks, meta } = handler(req, body);
      const streamId = nextId++;
      streams.set(streamId, chunks.map((c) => c.slice()));
      return {
        streamId, status: 200, statusText: "OK", url: req.url,
        redirected: false, responseType: "basic", headers: [],
        ...meta,
      };
    },
    fetchRead: async (streamId) => {
      if (spy) spy.reads++;
      const q = streams.get(streamId);
      if (!q) throw new Error("unknown stream " + streamId);
      if (q.length === 0) {
        streams.delete(streamId);
        return { chunk: new Uint8Array(0), done: true };
      }
      return { chunk: q.shift()!, done: false };
    },
    fetchAbort: async (streamId) => {
      spy?.aborts.push(streamId);
      streams.delete(streamId);
    },
  };
}

const textOpen = (body: string, over: Partial<JsFetchOpenMeta> = {}): OpenResult => ({
  chunks: body.length > 0 ? [new TextEncoder().encode(body)] : [],
  meta: over,
});

const signal = () => new AbortController().signal;

describe("guest fetch", () => {
  it("resolves a Response with ok/status/headers/text/json", async () => {
    const host = streamingHost(() => textOpen('{"a":1}', { headers: [["Content-Type", "application/json"]] }));
    const engine = new QuickJsEngine();
    const r = await engine.exec(`
      const res = await fetch("https://x.test/");
      const body = await res.json();
      return { ok: res.ok, status: res.status, ct: res.headers.get("content-type"), a: body.a };
    `, { host, timeout: 5000, signal: signal() });
    expect(r.error).toBeUndefined();
    expect(JSON.parse(r.returnValue!)).toEqual({ ok: true, status: 200, ct: "application/json", a: 1 });
  });

  // Mirrors the e2e "grant session on first fetch ... second same-origin fetch
  // does not re-prompt" journey at the engine level, with a real async gap so a
  // response-object lifetime bug specific to the nested dispose-then-pump handler
  // needs two real sequential calls to surface.
  it("two sequential fetches to the same origin each resolve with their own response", async () => {
    let calls = 0;
    const host = streamingHost((req) => {
      calls++;
      return textOpen(`body ${calls} from ${req.url}`, { url: req.url });
    });
    // Add a real async gap to fetchRead so the two runs interleave through the
    // job queue rather than resolving same-tick.
    const inner = host.fetchRead.bind(host);
    host.fetchRead = async (streamId, maxBytes) => {
      await new Promise((resolve) => setTimeout(resolve, 5));
      return inner(streamId, maxBytes);
    };
    const engine = new QuickJsEngine();
    const r = await engine.exec(
      `
      const r1 = await fetch("https://api.example.test/x");
      const body1 = await r1.text();
      const r2 = await fetch("https://api.example.test/y");
      const body2 = await r2.text();
      return { ok: r1.ok && r2.ok, status1: r1.status, status2: r2.status, body1, body2 };
      `,
      { host, timeout: 5000, signal: signal() },
    );
    expect(r.error).toBeUndefined();
    expect(JSON.parse(r.returnValue!)).toEqual({
      ok: true,
      status1: 200,
      status2: 200,
      body1: "body 1 from https://api.example.test/x",
      body2: "body 2 from https://api.example.test/y",
    });
  });

  it("4xx resolves with ok:false (does not throw)", async () => {
    const host = streamingHost(() => textOpen("nope", { status: 404, statusText: "Not Found" }));
    const engine = new QuickJsEngine();
    const r = await engine.exec(`
      const res = await fetch("https://x.test/missing");
      return { ok: res.ok, status: res.status, body: await res.text() };
    `, { host, timeout: 5000, signal: signal() });
    expect(JSON.parse(r.returnValue!)).toEqual({ ok: false, status: 404, body: "nope" });
  });

  it("Headers are case-insensitive and second body read throws", async () => {
    const host = streamingHost(() => textOpen("hi"));
    const engine = new QuickJsEngine();
    const r = await engine.exec(`
      const h = new Headers(); h.append("X-A", "1"); h.append("x-a", "2");
      const res = await fetch("https://x.test/");
      await res.text();
      let threw = false;
      try { await res.text(); } catch { threw = true; }
      return { combined: h.get("x-a"), threw };
    `, { host, timeout: 5000, signal: signal() });
    expect(JSON.parse(r.returnValue!)).toEqual({ combined: "1, 2", threw: true });
  });

  it("rejects a non-http scheme with a TypeError, via the guest scheme gate (not the host)", async () => {
    const host = streamingHost(() => { throw new Error("should not reach host"); });
    const engine = new QuickJsEngine();
    const r = await engine.exec(`
      try { await fetch("file:///etc/passwd"); return "no throw"; }
      catch (e) { return e.name + ":" + e.message; }
    `, { host, timeout: 5000, signal: signal() });
    expect(r.returnValue).toContain("TypeError");
    expect(r.returnValue).toMatch(/only http and https|scheme/i);
    expect(r.returnValue).not.toContain("should not reach host");
  });

  it("carries binary bodies byte-exact in both directions — no base64 anywhere", async () => {
    const spy: HostSpy = { aborts: [], reads: 0, bodies: [] };
    const host = streamingHost(
      (req) => ({ chunks: [new Uint8Array([0, 255, 128, 1])], meta: { url: req.url } }),
      spy,
    );
    const r = await new QuickJsEngine().exec(
      `
      const res = await fetch("https://x.test/up", { method: "POST", body: new Uint8Array([7, 0, 250]) });
      return Array.from(new Uint8Array(await res.arrayBuffer()));
      `,
      { host, timeout: 5000, signal: signal() },
    );
    expect(r.error).toBeUndefined();
    expect(JSON.parse(r.returnValue!)).toEqual([0, 255, 128, 1]);
    expect(spy.bodies).toEqual([{ hasBody: true, bytes: [7, 0, 250] }]);
  });
});

describe("guest fetch Blob/FormData bodies (Task 5)", () => {
  it("a Blob body sends the blob's own Content-Type and exact bytes", async () => {
    const spy: HostSpy = { aborts: [], reads: 0, bodies: [] };
    let sentHeaders: Array<[string, string]> = [];
    const host = streamingHost((req) => {
      sentHeaders = req.headers;
      return textOpen("ok");
    }, spy);
    const r = await new QuickJsEngine().exec(
      `
      const blob = new Blob(["hello"], { type: "text/x-custom" });
      const res = await fetch("https://x.test/up", { method: "POST", body: blob });
      return await res.text();
      `,
      { host, timeout: 5000, signal: signal() },
    );
    expect(r.error).toBeUndefined();
    expect(r.returnValue).toBe('"ok"');
    expect(spy.bodies).toEqual([{ hasBody: true, bytes: Array.from(new TextEncoder().encode("hello")) }]);
    expect(sentHeaders).toContainEqual(["content-type", "text/x-custom"]);
  });

  it("a FormData body sends multipart/form-data with a boundary and the expected parts", async () => {
    const spy: HostSpy = { aborts: [], reads: 0, bodies: [] };
    let sentHeaders: Array<[string, string]> = [];
    const host = streamingHost((req) => {
      sentHeaders = req.headers;
      return textOpen("ok");
    }, spy);
    const r = await new QuickJsEngine().exec(
      `
      const fd = new FormData();
      fd.append("name", "Ada");
      fd.append("upload", new File(["file bytes"], "hi.txt", { type: "text/plain" }));
      const res = await fetch("https://x.test/up", { method: "POST", body: fd });
      return await res.text();
      `,
      { host, timeout: 5000, signal: signal() },
    );
    expect(r.error).toBeUndefined();
    expect(r.returnValue).toBe('"ok"');
    const ctHeader = sentHeaders.find(([k]) => k === "content-type");
    expect(ctHeader).toBeDefined();
    expect(ctHeader![1]).toMatch(/^multipart\/form-data; boundary=/);
    const boundary = /boundary=(\S+)/.exec(ctHeader![1])![1];

    expect(spy.bodies.length).toBe(1);
    const sentText = new TextDecoder().decode(new Uint8Array(spy.bodies[0].bytes));
    expect(sentText).toBe(
      "--" +
        boundary +
        "\r\n" +
        'Content-Disposition: form-data; name="name"\r\n\r\n' +
        "Ada\r\n" +
        "--" +
        boundary +
        "\r\n" +
        'Content-Disposition: form-data; name="upload"; filename="hi.txt"\r\n' +
        "Content-Type: text/plain\r\n" +
        "\r\n" +
        "file bytes\r\n" +
        "--" +
        boundary +
        "--\r\n",
    );
  });

  it("response.blob() returns a Blob with correct type/size/arrayBuffer/text", async () => {
    const host = streamingHost(() => textOpen("hello blob", { headers: [["Content-Type", "text/plain"]] }));
    const r = await new QuickJsEngine().exec(
      `
      const res = await fetch("https://x.test/");
      const blob = await res.blob();
      return {
        type: blob.type,
        size: blob.size,
        text: await blob.text(),
        bytes: Array.from(new Uint8Array(await blob.arrayBuffer())),
      };
      `,
      { host, timeout: 5000, signal: signal() },
    );
    expect(r.error).toBeUndefined();
    expect(JSON.parse(r.returnValue!)).toEqual({
      type: "text/plain",
      size: 10,
      text: "hello blob",
      bytes: Array.from(new TextEncoder().encode("hello blob")),
    });
  });
});

// Redirect-mode surface (Task 6): the guest threads init.redirect to the host
// and reflects the host's responseType/redirected/url on the Response. A
// manual-mode redirect yields an opaque-redirect response (status 0, type
// "opaqueredirect", null body).
describe("guest fetch redirect mode", () => {
  it("defaults redirect to 'follow' and forwards it to the host", async () => {
    let seen: string | undefined;
    const host = streamingHost((req) => {
      seen = req.redirect;
      return textOpen("ok");
    });
    const r = await new QuickJsEngine().exec(
      `const res = await fetch("https://x.test/"); return await res.text();`,
      { host, timeout: 5000, signal: signal() },
    );
    expect(r.error).toBeUndefined();
    expect(seen).toBe("follow");
  });

  it("redirect: 'manual' yields an opaqueredirect response: status 0, type, null (unreadable) body", async () => {
    const spy: HostSpy = { aborts: [], reads: 0, bodies: [] };
    let seen: string | undefined;
    const host = streamingHost((req) => {
      seen = req.redirect;
      // The Rust helper returns an opaque-redirect outcome; the mock mirrors it:
      // no chunks, status 0, type "opaqueredirect".
      return { chunks: [], meta: { status: 0, statusText: "", url: "", responseType: "opaqueredirect" } };
    }, spy);
    const r = await new QuickJsEngine().exec(
      `
      const res = await fetch("https://x.test/redir", { redirect: "manual" });
      return {
        type: res.type,
        status: res.status,
        redirected: res.redirected,
        bodyNull: res.body === null,
        // A null body is not readable; text() resolves to "" per spec.
        text: await res.text(),
      };
      `,
      { host, timeout: 5000, signal: signal() },
    );
    expect(r.error).toBeUndefined();
    expect(JSON.parse(r.returnValue!)).toEqual({
      type: "opaqueredirect",
      status: 0,
      redirected: false,
      bodyNull: true,
      text: "",
    });
    expect(seen).toBe("manual");
    // The host's (empty) stream registration is released for an opaque response.
    expect(spy.aborts.length).toBe(1);
    // reads stay at 0: an opaque body is never streamed.
    expect(spy.reads).toBe(0);
  });

  // Regression for the QuickJS teardown race that made Android nightly #142 fail
  // on tests/android/javascript-fetch.spec.ts's redirect case with
  // "Aborted(Assertion failed: list_empty(&rt->gc_obj_list) ... JS_FreeRuntime)".
  // The opaque-redirect path fires a fire-and-forget fetchAbort (guest/fetch.ts)
  // and returns in the same synchronous continuation, so nothing awaits it. When
  // that call takes longer than HOST_CALL_DRAIN_GRACE_MS to settle — on-device it
  // crosses six thread/process boundaries each way — exec()'s drain gives up and
  // ctx.dispose() used to run while the bridge's deferred promise still held live
  // resolve/reject JSObjects, tripping QuickJS's own gc_obj_list assertion and
  // destroying an otherwise-correct result. The delay here stands in for that
  // loaded-emulator latency; everything else matches the device test's program.
  //
  // Two things keep this test from silently losing its teeth. (1) The delay is
  // 1500ms, not a hair over the 250ms grace: the grace timer starts some ε after
  // the fetchAbort timer (guest return, then resolvePromise settling, then the
  // finally block), so the real margin is delay − grace − ε, and on a loaded
  // runner a tight margin would let the drain win and the test would pass
  // WITHOUT exercising the fix. It costs no wall-clock: exec() still returns
  // after ~250ms. (2) abortSettled asserts the drain genuinely lost that race,
  // turning a vacuous pass into a failure.
  //
  // Note also that part of what this covers — the guards that make a late
  // settlement a no-op — surfaces only as an unhandled rejection
  // ("QuickJSUseAfterFree: Lifetime not alive" from the library's own
  // ctx.newError on the reject path), which vitest reports as a run-level error
  // rather than a failed assertion here. That coverage depends on vitest's
  // unhandled-error detection staying on: dangerouslyIgnoreUnhandledErrors, or
  // anything else that swallows unhandled rejections, would silently drop it.
  it("survives an opaque-redirect fetchAbort that settles after the drain grace expires", async () => {
    const host = streamingHost((req) => {
      if (req.redirect === "manual") {
        return { chunks: [], meta: { status: 0, statusText: "", url: "", responseType: "opaqueredirect" } };
      }
      return textOpen("target body", { url: "https://x.test/target", redirected: true });
    });
    let abortSettled = false;
    const inner = host.fetchAbort.bind(host);
    host.fetchAbort = async (streamId) => {
      // Deliberately far longer than HOST_CALL_DRAIN_GRACE_MS (250ms) so the
      // drain loses the race and teardown runs with this call still in flight.
      await new Promise((resolve) => setTimeout(resolve, 1500));
      await inner(streamId);
      abortSettled = true;
    };
    const r = await new QuickJsEngine().exec(
      `
      const rf = await fetch("https://x.test/redir", { redirect: "follow" });
      const bodyf = await rf.text();
      const rm = await fetch("https://x.test/redir", { redirect: "manual" });
      return {
        followStatus: rf.status,
        followBody: bodyf,
        manualStatus: rm.status,
        manualType: rm.type,
      };
      `,
      { host, timeout: 5000, signal: signal() },
    );
    // Must be checked before anything else awaits: it is what proves exec()
    // returned with the fire-and-forget call still unsettled — i.e. that the
    // teardown path under test actually ran.
    expect(abortSettled).toBe(false);
    expect(r.error).toBeUndefined();
    expect(JSON.parse(r.returnValue!)).toEqual({
      followStatus: 200,
      followBody: "target body",
      manualStatus: 0,
      manualType: "opaqueredirect",
    });
  });

  it("response.type, redirected and url reflect the host's fetchOpen meta", async () => {
    const host = streamingHost(() =>
      textOpen("ok", { url: "https://final.test/x", redirected: true, responseType: "basic" }),
    );
    const r = await new QuickJsEngine().exec(
      `
      const res = await fetch("https://x.test/");
      return { type: res.type, redirected: res.redirected, url: res.url, text: await res.text() };
      `,
      { host, timeout: 5000, signal: signal() },
    );
    expect(r.error).toBeUndefined();
    expect(JSON.parse(r.returnValue!)).toEqual({
      type: "basic",
      redirected: true,
      url: "https://final.test/x",
      text: "ok",
    });
  });
});

describe("guest fetch streaming body", () => {
  it("res.body yields the streamed slices in order via for-await", async () => {
    const host = streamingHost(() => ({
      chunks: [new Uint8Array([1, 2, 3]), new Uint8Array([4, 5]), new Uint8Array([6])],
    }));
    const r = await new QuickJsEngine().exec(
      `
      const res = await fetch("https://x.test/stream");
      const out = [];
      for await (const chunk of res.body) out.push(...chunk);
      return out;
      `,
      { host, timeout: 5000, signal: signal() },
    );
    expect(r.error).toBeUndefined();
    expect(JSON.parse(r.returnValue!)).toEqual([1, 2, 3, 4, 5, 6]);
  });

  it("res.body.getReader() reads slices to completion", async () => {
    const host = streamingHost(() => ({
      chunks: [new Uint8Array([9, 8]), new Uint8Array([7])],
    }));
    const r = await new QuickJsEngine().exec(
      `
      const res = await fetch("https://x.test/stream");
      const reader = res.body.getReader();
      const out = [];
      for (;;) {
        const { value, done } = await reader.read();
        if (done) break;
        out.push(...value);
      }
      return out;
      `,
      { host, timeout: 5000, signal: signal() },
    );
    expect(r.error).toBeUndefined();
    expect(JSON.parse(r.returnValue!)).toEqual([9, 8, 7]);
  });

  it("res.text() drains the whole stream (multiple slices concatenated)", async () => {
    const host = streamingHost(() => ({
      chunks: [new TextEncoder().encode("multi-"), new TextEncoder().encode("slice-"), new TextEncoder().encode("body")],
    }));
    const r = await new QuickJsEngine().exec(
      `const res = await fetch("https://x.test/"); return await res.text();`,
      { host, timeout: 5000, signal: signal() },
    );
    expect(r.error).toBeUndefined();
    expect(JSON.parse(r.returnValue!)).toBe("multi-slice-body");
  });

  it("mixing .body (getReader) and .text() throws 'body already used'", async () => {
    const host = streamingHost(() => textOpen("x"));
    const r = await new QuickJsEngine().exec(
      `
      const res = await fetch("https://x.test/");
      res.body.getReader();
      try { await res.text(); return "no throw"; }
      catch (e) { return e.name + ":" + e.message; }
      `,
      { host, timeout: 5000, signal: signal() },
    );
    expect(r.returnValue).toContain("TypeError");
    expect(r.returnValue).toMatch(/body already used/);
  });

  it("res.body.cancel() aborts the underlying stream via fetchAbort", async () => {
    const spy: HostSpy = { aborts: [], reads: 0, bodies: [] };
    const host = streamingHost(
      () => ({ chunks: [new Uint8Array([1]), new Uint8Array([2]), new Uint8Array([3])] }),
      spy,
    );
    const r = await new QuickJsEngine().exec(
      `
      const res = await fetch("https://x.test/");
      const reader = res.body.getReader();
      await reader.read();
      await reader.cancel();
      return "canceled";
      `,
      { host, timeout: 5000, signal: signal() },
    );
    expect(r.error).toBeUndefined();
    expect(r.returnValue).toBe('"canceled"');
    expect(spy.aborts.length).toBe(1);
  });

  it("a host read rejection surfaces as a stream error the guest can catch", async () => {
    const host = streamingHost(() => textOpen("start"));
    host.fetchRead = async () => {
      throw new Error("connection reset");
    };
    const r = await new QuickJsEngine().exec(
      `
      const res = await fetch("https://x.test/");
      try { await res.text(); return "no throw"; }
      catch (e) { return String(e.message); }
      `,
      { host, timeout: 5000, signal: signal() },
    );
    expect(r.returnValue).toContain("connection reset");
  });
});

// NOTE: run-scoped orphaned-stream cleanup (a fetch the guest opens but never
// finishes reading or aborts itself) is no longer QuickJsEngine's job — it moved
// to JsEngineManager, which owns cleanup for EVERY run terminus (graceful AND a
// watchdog hard-kill that terminates the engine worker outright, skipping this
// exec() teardown). Those assertions now live in tests/js-engine-manager.test.ts
// ("orphaned-stream cleanup"), driving the real manager with a fake spawn/host.

// Guest-level AbortController/AbortSignal (Task 4). Distinct from the `signal`
// helper used throughout this file (that one is the *host-side* Node
// AbortSignal QuickJsEngine.exec() itself takes for engine-level
// timeout/cancellation) — these tests exercise the guest's own
// AbortController/AbortSignal globals (src/agent/js-engine/guest/abort.ts),
// installed inside the VM and driven entirely from guest script.
describe("guest fetch AbortSignal", () => {
  it("aborting after a successful read rejects the next read with AbortError and calls fetchAbort", async () => {
    const spy: HostSpy = { aborts: [], reads: 0, bodies: [] };
    const host = streamingHost(
      () => ({ chunks: [new Uint8Array([1]), new Uint8Array([2]), new Uint8Array([3])] }),
      spy,
    );
    const r = await new QuickJsEngine().exec(
      `
      const controller = new AbortController();
      const res = await fetch("https://x.test/stream", { signal: controller.signal });
      const reader = res.body.getReader();
      const first = await reader.read();
      controller.abort();
      let errName = null;
      try { await reader.read(); }
      catch (e) { errName = e.name; }
      return { first: Array.from(first.value), errName };
      `,
      { host, timeout: 5000, signal: signal() },
    );
    expect(r.error).toBeUndefined();
    expect(JSON.parse(r.returnValue!)).toEqual({ first: [1], errName: "AbortError" });
    expect(spy.aborts.length).toBe(1);
  });

  it("aborting before any read is issued still rejects the eventual read (start()-time wiring)", async () => {
    const spy: HostSpy = { aborts: [], reads: 0, bodies: [] };
    const host = streamingHost(
      () => ({ chunks: [new Uint8Array([1]), new Uint8Array([2])] }),
      spy,
    );
    const r = await new QuickJsEngine().exec(
      `
      const controller = new AbortController();
      const res = await fetch("https://x.test/stream", { signal: controller.signal });
      // Abort before res.body has been read from at all — the pull-on-demand
      // model only calls the source's pull() once a read is pending, so this
      // exercises the stream's start()-time abort wiring, not pull().
      controller.abort();
      let errName = null;
      try { await res.body.getReader().read(); }
      catch (e) { errName = e.name; }
      return errName;
      `,
      { host, timeout: 5000, signal: signal() },
    );
    expect(r.error).toBeUndefined();
    expect(r.returnValue).toBe('"AbortError"');
    expect(spy.aborts.length).toBe(1);
    expect(spy.reads).toBe(0); // aborted before pull() ever ran fetchRead
  });

  it("a pre-aborted signal rejects fetch() immediately, with no fetchOpen issued to the host", async () => {
    let opens = 0;
    const host = streamingHost(() => {
      opens++;
      return textOpen("unused");
    });
    const r = await new QuickJsEngine().exec(
      `
      const controller = new AbortController();
      controller.abort();
      try {
        await fetch("https://x.test/", { signal: controller.signal });
        return "no throw";
      } catch (e) {
        return e.name;
      }
      `,
      { host, timeout: 5000, signal: signal() },
    );
    expect(r.error).toBeUndefined();
    expect(r.returnValue).toBe('"AbortError"');
    expect(opens).toBe(0);
  });

  it("signal.addEventListener('abort', ...) fires once; a second abort() is a no-op", async () => {
    const host = streamingHost(() => textOpen("unused"));
    const r = await new QuickJsEngine().exec(
      `
      const controller = new AbortController();
      let fireCount = 0;
      let lastReason;
      controller.signal.addEventListener("abort", () => {
        fireCount++;
        lastReason = controller.signal.reason;
      });
      controller.abort("first");
      controller.abort("second"); // idempotent: must not re-fire or change the reason
      return { fireCount, lastReason, aborted: controller.signal.aborted };
      `,
      { host, timeout: 5000, signal: signal() },
    );
    expect(r.error).toBeUndefined();
    expect(JSON.parse(r.returnValue!)).toEqual({ fireCount: 1, lastReason: "first", aborted: true });
  });

  it("a rejected fetchRead removes the abort listener; a later abort() does not call fetchAbort again", async () => {
    // Regression for the review-roll-up "abort listener leaks on the stream-
    // error path" finding: fetchStream's dropAndError listener was removed on
    // EOF/cancel but not on a mid-stream read error, so a reused AbortSignal
    // across a fetch that errors out would accumulate a listener and issue a
    // stray fetchAbort on a later, unrelated abort() call.
    const spy: HostSpy = { aborts: [], reads: 0, bodies: [] };
    const host = streamingHost(() => textOpen("start"), spy);
    host.fetchRead = async () => {
      throw new Error("connection reset");
    };
    const r = await new QuickJsEngine().exec(
      `
      const controller = new AbortController();
      const res = await fetch("https://x.test/", { signal: controller.signal });
      let errMsg = null;
      try { await res.text(); } catch (e) { errMsg = e.message; }
      // The listener registered by fetchStream's start() must already be gone
      // by now (removed when the read rejected) — this abort() must NOT issue
      // a second, stray fetchAbort for the already-dead stream.
      controller.abort();
      return errMsg;
      `,
      { host, timeout: 5000, signal: signal() },
    );
    expect(r.error).toBeUndefined();
    expect(r.returnValue).toContain("connection reset");
    expect(spy.aborts.length).toBe(0);
  });
});
