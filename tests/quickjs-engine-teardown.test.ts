import { describe, it, expect, vi } from "vitest";
import { QuickJsEngine } from "../src/agent/js-engine/quickjs-engine";
import type { JsFetchOpenMeta, JsFetchRequestMeta, JsHostApi } from "../src/agent/js-engine/types";

// Engine-lifecycle / teardown tests for QuickJsEngine's "drain pending
// host-call settlements before ctx.dispose()" mechanism (see
// HOST_CALL_DRAIN_GRACE_MS + drainPendingHostCalls in quickjs-engine.ts).
//
// Guest code is never required to await a host call's completion before
// returning — AbortController.abort()'s fire-and-forget `fetchAbort` cleanup
// (guest/streams.ts) is the motivating case. exec() therefore drains any
// still-pending host-call settlements (bounded by a grace period) before
// disposing the context, so a settlement racing ctx.dispose() can't crash the
// WASM runtime with "Lifetime not alive".

const signal = (): AbortSignal => new AbortController().signal;

/** Minimal streaming fetch host: fetchOpen registers a stream, fetchRead pops slices. */
function streamingHost(chunks: Uint8Array[]): JsHostApi {
  const notImpl = async (): Promise<never> => {
    throw new Error("not used");
  };
  const streams = new Map<number, Uint8Array[]>();
  let nextId = 1;
  return {
    readFile: notImpl, writeFile: notImpl, readdir: notImpl, stat: notImpl,
    exists: notImpl, mkdir: notImpl, glob: notImpl,
    fetchOpen: async (req: JsFetchRequestMeta): Promise<JsFetchOpenMeta> => {
      const streamId = nextId++;
      streams.set(streamId, chunks.map((c) => c.slice()));
      return {
        streamId, status: 200, statusText: "OK", url: req.url,
        redirected: false, responseType: "basic", headers: [],
      };
    },
    fetchRead: async (streamId: number) => {
      const q = streams.get(streamId);
      if (!q || q.length === 0) {
        streams.delete(streamId);
        return { chunk: new Uint8Array(0), done: true };
      }
      return { chunk: q.shift()!, done: false };
    },
    fetchAbort: async (streamId: number) => {
      streams.delete(streamId);
    },
  };
}

/** Reach the private best-effort drain, which exec()'s finally awaits before dispose. */
function drainOf(engine: QuickJsEngine): (p: Set<Promise<void>>) => Promise<void> {
  return (
    engine as unknown as { drainPendingHostCalls(p: Set<Promise<void>>): Promise<void> }
  ).drainPendingHostCalls.bind(engine);
}

describe("QuickJsEngine teardown — pending host-call drain", () => {
  // Integration guard: a fire-and-forget host call (controller.abort()'s
  // fetchAbort) that is *genuinely still pending* when the guest returns, and
  // that settles by REJECTING after the return. The drain must let the run
  // complete with its real result and must not crash with "Lifetime not alive".
  it("a fire-and-forget host call that rejects AFTER the guest returns does not fail the run or crash", async () => {
    const host = streamingHost([new Uint8Array([1]), new Uint8Array([2]), new Uint8Array([3])]);
    // fetchAbort settles late (still pending at dispose) and rejects.
    host.fetchAbort = async () => {
      await new Promise((r) => setTimeout(r, 40));
      throw new Error("late abort settlement rejected during teardown");
    };
    const r = await new QuickJsEngine().exec(
      `
      const controller = new AbortController();
      const res = await fetch("https://x.test/stream", { signal: controller.signal });
      const reader = res.body.getReader();
      await reader.read();
      controller.abort(); // fire-and-forget fetchAbort; guest returns without awaiting it
      return "done";
      `,
      { host, timeout: 5000, signal: signal() },
    );
    expect(r.error).toBeUndefined();
    expect(r.returnValue).toBe('"done"');
  });

  // Regression: on a loaded Android emulator a fire-and-forget host call's IPC
  // round-trip can outlast a short fixed grace period, so exec() disposed the
  // context with the call's QuickJS-side promise still pending and the WASM
  // runtime aborted ("list_empty(&rt->gc_obj_list)" in JS_FreeRuntime) — seen
  // once in tests/android/javascript-fetch.spec.ts's redirect test (2026-11-20
  // nightly) and passing on the runs either side of it. The call here settles
  // well after the old 250 ms grace but within a realistic slow-device bound.
  it("a fire-and-forget host call that settles slower than a fast device still does not crash the run", async () => {
    const host = streamingHost([new Uint8Array([1]), new Uint8Array([2]), new Uint8Array([3])]);
    host.fetchAbort = async () => {
      await new Promise((r) => setTimeout(r, 600));
    };
    const r = await new QuickJsEngine().exec(
      `
      const controller = new AbortController();
      const res = await fetch("https://x.test/stream", { signal: controller.signal });
      const reader = res.body.getReader();
      await reader.read();
      controller.abort(); // fire-and-forget fetchAbort; guest returns without awaiting it
      return "done";
      `,
      { host, timeout: 5000, signal: signal() },
    );
    expect(r.error).toBeUndefined();
    expect(r.returnValue).toBe('"done"');
  });

  // The Important fix, isolated: the drain runs in exec()'s finally immediately
  // before ctx.dispose(). A pending settlement's `pumped` callback
  // (executePendingJobs / responseHandle dispose) can throw during an
  // error/abort teardown. With the old `Promise.all(pending)` that rejection
  // propagated out of the drain — skipping ctx.dispose() (context leak) AND
  // converting a successful run into a rejected exec(). The drain must instead
  // be unable to reject.
  //
  // RED before the fix (Promise.all rejects), GREEN after (Promise.allSettled).
  it("drain never rejects even if a pending settlement rejects (so ctx.dispose is always reached)", async () => {
    const drain = drainOf(new QuickJsEngine());
    const rejecting = Promise.reject(new Error("settlement threw during teardown"));
    rejecting.catch(() => {}); // keep the runner from flagging it as unhandled
    await expect(drain(new Set([rejecting]))).resolves.toBeUndefined();

    // A mix of rejecting + resolving pending settlements must still resolve.
    const mixed = new Set<Promise<void>>([
      Promise.resolve(),
      (() => {
        const p = Promise.reject(new Error("boom"));
        p.catch(() => {});
        return p;
      })(),
    ]);
    await expect(drain(mixed)).resolves.toBeUndefined();
  });

  // The Minor fix: when the settlements win the race, the grace setTimeout must
  // be cleared so we don't leave a live ~250ms timer per exec().
  // RED before the fix (timer left pending → count 1), GREEN after (cleared → 0).
  it("clears the grace timeout when the settlements win the race", async () => {
    vi.useFakeTimers();
    try {
      const drain = drainOf(new QuickJsEngine());
      // Already-settled set: Promise.allSettled resolves via the (real, unfaked)
      // microtask queue, winning the race against the faked grace timer.
      await drain(new Set([Promise.resolve()]));
      expect(vi.getTimerCount()).toBe(0);
    } finally {
      vi.useRealTimers();
    }
  });

  // Sanity: an empty pending set is a no-op and schedules no timer at all.
  it("does nothing (and schedules no timer) when there are no pending host calls", async () => {
    vi.useFakeTimers();
    try {
      const drain = drainOf(new QuickJsEngine());
      await drain(new Set());
      expect(vi.getTimerCount()).toBe(0);
    } finally {
      vi.useRealTimers();
    }
  });
});
