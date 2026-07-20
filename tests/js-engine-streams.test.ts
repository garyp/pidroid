// Node-level unit tests for the guest ReadableStream (streams.ts) and the
// stream-backed Body mixin on Response (messages.ts). These run the guest
// classes directly in Node (no QuickJS VM), so the 10 MB buffered-accessor cap
// and the reader/async-iterator mechanics are cheap to exercise here; the
// through-the-VM integration lives in tests/js-engine-fetch.test.ts.
import { describe, it, expect } from "vitest";
import {
  bufferedStream,
  GuestReadableStream,
  type StreamController,
  type UnderlyingSource,
} from "../src/agent/js-engine/guest/streams";
import { Response, BODY_BUFFER_CAP_BYTES } from "../src/agent/js-engine/guest/messages";

function collect(stream: GuestReadableStream): Promise<number[]> {
  return (async () => {
    const out: number[] = [];
    const reader = stream.getReader();
    for (;;) {
      const { value, done } = await reader.read();
      if (done) break;
      out.push(...value);
    }
    reader.releaseLock();
    return out;
  })();
}

describe("GuestReadableStream", () => {
  it("default reader reads chunks in order, then done", async () => {
    let n = 0;
    const src: UnderlyingSource = {
      pull(c: StreamController) {
        if (n < 3) c.enqueue(new Uint8Array([n, n + 1]));
        else c.close();
        n++;
      },
    };
    expect(await collect(new GuestReadableStream(src))).toEqual([0, 1, 1, 2, 2, 3]);
  });

  it("getReader throws while locked; releaseLock frees it", () => {
    const s = bufferedStream(new Uint8Array([1]));
    const r = s.getReader();
    expect(s.locked).toBe(true);
    expect(() => s.getReader()).toThrow(TypeError);
    r.releaseLock();
    expect(s.locked).toBe(false);
    expect(() => s.getReader()).not.toThrow();
  });

  it("async iterator yields chunks in order and cancels the source on break", async () => {
    let canceled = false;
    let n = 0;
    const s = new GuestReadableStream({
      pull(c: StreamController) {
        c.enqueue(new Uint8Array([n++]));
      },
      cancel() {
        canceled = true;
      },
    });
    const seen: number[] = [];
    for await (const chunk of s) {
      seen.push(chunk[0]);
      if (seen.length === 3) break; // triggers iterator return() -> cancel()
    }
    expect(seen).toEqual([0, 1, 2]);
    expect(canceled).toBe(true);
  });

  it("a rejected pull errors the stream so read() rejects", async () => {
    const s = new GuestReadableStream({
      pull() {
        return Promise.reject(new Error("boom"));
      },
    });
    const reader = s.getReader();
    await expect(reader.read()).rejects.toThrow("boom");
  });

  it("cancel() marks disturbed, closes, and invokes source.cancel with the reason", async () => {
    let reason: unknown;
    const s = new GuestReadableStream({
      pull(c: StreamController) {
        c.enqueue(new Uint8Array([1]));
      },
      cancel(r?: unknown) {
        reason = r;
      },
    });
    await s.cancel("done here");
    expect(reason).toBe("done here");
    expect(s.disturbed).toBe(true);
    const reader = s.getReader();
    expect((await reader.read()).done).toBe(true);
  });

  it("cancel() after a natural EOF-close does not invoke source.cancel", async () => {
    let cancelCalls = 0;
    const s = new GuestReadableStream({
      pull(c: StreamController) {
        c.close();
      },
      cancel() {
        cancelCalls++;
      },
    });
    const reader = s.getReader();
    expect((await reader.read()).done).toBe(true); // natural EOF
    reader.releaseLock();
    await s.cancel("too late"); // must be a no-op, not a redundant source.cancel()
    expect(cancelCalls).toBe(0);
  });

  it("a second cancel() call does not invoke source.cancel twice", async () => {
    let cancelCalls = 0;
    const s = new GuestReadableStream({
      pull(c: StreamController) {
        c.enqueue(new Uint8Array([1]));
      },
      cancel() {
        cancelCalls++;
      },
    });
    await s.cancel("first");
    await s.cancel("second");
    expect(cancelCalls).toBe(1);
  });

  it("errors the stream (does not hang) when a source's pull() makes no progress", async () => {
    const s = new GuestReadableStream({
      pull() {
        // Contract violation: resolves without enqueue/close/error.
      },
    });
    const reader = s.getReader();
    await expect(reader.read()).rejects.toThrow(/pull\(\)/);
  });
});

// fetchStream() (the network-backed source) is exercised end-to-end through the
// real QuickJS VM in tests/js-engine-fetch.test.ts ("guest fetch streaming
// body"): host-call.ts captures its RAW bridge at module-load, so it can't be
// faked from a Node import here — the VM path is the honest coverage.

describe("Response stream-backed Body", () => {
  it(".body is a ReadableStream drained by for-await", async () => {
    const res = new Response("hello");
    expect(res.body).toBeInstanceOf(GuestReadableStream);
    const out: number[] = [];
    for await (const chunk of res.body!) out.push(...chunk);
    expect(out).toEqual([...new TextEncoder().encode("hello")]);
    expect(res.bodyUsed).toBe(true);
  });

  it("reading .body (getReader) then calling .text() throws 'body already used'", async () => {
    const res = new Response("data");
    res.body!.getReader(); // locks/disturbs
    await expect(res.text()).rejects.toThrow(/body already used/);
  });

  it("calling .text() then reading .body throws (getReader on a disturbed/locked stream)", async () => {
    const res = new Response("data");
    await res.text();
    expect(() => res.body!.getReader()).toThrow(TypeError);
  });

  it("bodyUsed reflects only disturbed, not merely locked (native semantics)", async () => {
    // Native fetch: `new Response("x").body.getReader()` with no read leaves
    // `.bodyUsed` false — locking a reader alone doesn't disturb the body.
    // Regression for bodyUsed previously reporting `locked || disturbed`.
    const res = new Response("hello");
    const reader = res.body!.getReader();
    expect(res.bodyUsed).toBe(false);
    // The stricter throw-guard (locked || disturbed) still applies: a second
    // consumer is refused even though nothing has been read yet.
    await expect(res.text()).rejects.toThrow(/body already used/);
    // Actually reading flips bodyUsed to true.
    await reader.read();
    expect(res.bodyUsed).toBe(true);
  });

  it("a null body exposes .body === null and stays repeatable", async () => {
    const res = new Response(undefined);
    expect(res.body).toBeNull();
    expect(await res.text()).toBe("");
    expect(await res.text()).toBe("");
    expect(res.bodyUsed).toBe(false);
  });

  it("buffered accessor REJECTS (does not truncate) past the 10 MB cap", async () => {
    // Two 6 MB chunks -> 12 MB total, over BODY_BUFFER_CAP_BYTES.
    let sent = 0;
    let aborted = false;
    const big = new GuestReadableStream({
      pull(c: StreamController) {
        if (sent < 2) {
          sent++;
          c.enqueue(new Uint8Array(6 * 1024 * 1024));
        } else {
          c.close();
        }
      },
      cancel() {
        aborted = true;
      },
    });
    const res = new Response(big);
    await expect(res.arrayBuffer()).rejects.toThrow(/buffer limit/);
    expect(aborted).toBe(true); // the over-cap drain aborts the underlying stream
    expect(BODY_BUFFER_CAP_BYTES).toBe(10 * 1024 * 1024);
  });

  it("just under the cap succeeds", async () => {
    const bytes = new Uint8Array(1024);
    const res = new Response(bytes);
    expect((await res.arrayBuffer()).byteLength).toBe(1024);
  });
});
