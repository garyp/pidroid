import { describe, expect, it, vi } from "vitest";
import { JsEngineWorkerEntry, type PortLike } from "../src/js-engine-worker/entry";

function makeFakePort() {
  const sent: unknown[] = [];
  const port: PortLike = {
    postMessage: (m) => sent.push(m),
    onmessage: null,
  };
  return { port, sent };
}

describe("JsEngineWorkerEntry", () => {
  it("runs a program with no host calls and posts js_result", async () => {
    const { port, sent } = makeFakePort();
    const entry = new JsEngineWorkerEntry(port);
    entry.handleMessage({ kind: "js_run", id: 1, code: "return 1 + 1;", timeout: 5000 });
    await vi.waitFor(() => expect(sent.length).toBeGreaterThan(0));
    expect(sent[0]).toEqual({
      kind: "js_result",
      id: 1,
      stdout: "",
      stderr: "",
      returnValue: "2",
      error: undefined,
    });
  });

  it("streams console output as js_stream before the final js_result", async () => {
    const { port, sent } = makeFakePort();
    const entry = new JsEngineWorkerEntry(port);
    entry.handleMessage({
      kind: "js_run",
      id: 30,
      code: `console.log("hi"); console.error("uhoh"); return 5;`,
      timeout: 5000,
    });
    await vi.waitFor(() => expect(sent.some((m) => (m as { kind?: string }).kind === "js_result")).toBe(true));

    const streams = sent.filter((m) => (m as { kind?: string }).kind === "js_stream") as Array<{
      stdout: string;
      stderr: string;
    }>;
    expect(streams.length).toBeGreaterThan(0);
    expect(streams.map((s) => s.stdout).join("")).toBe("hi\n");
    expect(streams.map((s) => s.stderr).join("")).toBe("uhoh\n");

    const result = sent.find((m) => (m as { kind?: string }).kind === "js_result");
    expect(result).toEqual({
      kind: "js_result",
      id: 30,
      stdout: "hi\n",
      stderr: "uhoh\n",
      returnValue: "5",
      error: undefined,
    });
  });

  it("relays a host call over the port and resolves on js_host_result", async () => {
    const { port, sent } = makeFakePort();
    const entry = new JsEngineWorkerEntry(port);
    entry.handleMessage({
      kind: "js_run",
      id: 2,
      code: `return await fs.readFile("/work/foo.txt", "utf8");`,
      timeout: 5000,
    });

    await vi.waitFor(() => expect(sent.length).toBeGreaterThan(0));
    const hostCall = sent[0] as { kind: string; id: number; method: string; args: unknown[] };
    expect(hostCall.kind).toBe("js_host_call");
    expect(hostCall.method).toBe("readFile");
    expect(hostCall.args).toEqual(["/work/foo.txt"]);

    entry.handleMessage({
      kind: "js_host_result",
      id: hostCall.id,
      value: new TextEncoder().encode("hello from host"),
    });

    await vi.waitFor(() => expect(sent.some((m) => (m as { kind?: string }).kind === "js_result")).toBe(true));
    expect(sent.find((m) => (m as { kind?: string }).kind === "js_result")).toEqual({
      kind: "js_result",
      id: 2,
      stdout: "",
      stderr: "",
      returnValue: JSON.stringify("hello from host"),
      error: undefined,
    });
  });

  it("propagates a js_host_result error into the guest", async () => {
    const { port, sent } = makeFakePort();
    const entry = new JsEngineWorkerEntry(port);
    entry.handleMessage({
      kind: "js_run",
      id: 3,
      code: `
      try {
        await fs.writeFile("/extensions/evil.js", "x");
        return "no throw";
      } catch (e) {
        return "caught: " + e.message;
      }
      `,
      timeout: 5000,
    });

    await vi.waitFor(() => expect(sent.length).toBeGreaterThan(0));
    const hostCall = sent[0] as { id: number };
    entry.handleMessage({ kind: "js_host_result", id: hostCall.id, error: "NeedsApproval: write to /extensions" });

    await vi.waitFor(() => expect(sent.some((m) => (m as { kind?: string }).kind === "js_result")).toBe(true));
    expect(sent.find((m) => (m as { kind?: string }).kind === "js_result")).toEqual({
      kind: "js_result",
      id: 3,
      stdout: "",
      stderr: "",
      returnValue: JSON.stringify("caught: NeedsApproval: write to /extensions"),
      error: undefined,
    });
  });

  it("rejects a second js_run while one is in flight", async () => {
    const { port, sent } = makeFakePort();
    const entry = new JsEngineWorkerEntry(port);
    entry.handleMessage({
      kind: "js_run",
      id: 10,
      code: `return await fs.readFile("/a");`,
      timeout: 5000,
    });
    await vi.waitFor(() => expect(sent.length).toBeGreaterThan(0)); // the host call for run 10

    entry.handleMessage({ kind: "js_run", id: 11, code: "return 1;", timeout: 5000 });
    await vi.waitFor(() =>
      expect(sent.some((m) => (m as { id?: number }).id === 11)).toBe(true),
    );
    const busyResult = sent.find((m) => (m as { id?: number }).id === 11);
    expect(busyResult).toEqual({
      kind: "js_result",
      id: 11,
      stdout: "",
      stderr: "",
      error: "engine worker busy with another run",
    });

    // Unblock run 10 so it doesn't leak into the next test.
    const hostCall = sent[0] as { id: number };
    entry.handleMessage({ kind: "js_host_result", id: hostCall.id, value: new TextEncoder().encode("x") });
    await vi.waitFor(() => expect(sent.some((m) => (m as { id?: number }).id === 10)).toBe(true));
  });

  it("js_abort aborts the matching in-flight run once execution resumes", async () => {
    // The interrupt handler can only be checked while the interpreter is
    // actually ticking — not while asyncify has the whole WASM instance
    // suspended awaiting a host call (spec §2.2). So this test aborts while
    // suspended, then supplies the host result to let execution resume,
    // proving the abort is observed as soon as the interpreter gets control
    // back — a permanently-unresolved host call (no js_host_result at all)
    // is exactly the case the manager's terminate fallback exists for
    // (Task 6), not something the bare engine worker can resolve alone.
    const { port, sent } = makeFakePort();
    const entry = new JsEngineWorkerEntry(port);
    entry.handleMessage({
      kind: "js_run",
      id: 20,
      code: `await fs.readFile("/a"); while (true) {}`,
      timeout: 60_000,
    });
    await vi.waitFor(() => expect(sent.length).toBeGreaterThan(0));

    entry.handleMessage({ kind: "js_abort", id: 999 }); // mismatched id — no-op
    entry.handleMessage({ kind: "js_abort", id: 20 });

    const hostCall = sent[0] as { id: number };
    entry.handleMessage({
      kind: "js_host_result",
      id: hostCall.id,
      value: new TextEncoder().encode("too late"),
    });

    await vi.waitFor(() =>
      expect(sent.some((m) => (m as { id?: number; kind?: string }).id === 20 && (m as { kind?: string }).kind === "js_result")).toBe(true),
    );
    const result = sent.find((m) => (m as { kind?: string }).kind === "js_result") as { error?: string };
    expect(result.error).toBe("execution aborted");
  });

  // Task 2 (js-engine fetch Phase 2C): fetchOpen/fetchRead/fetchAbort ride the
  // SAME js_host_call/js_host_result pair as readFile above — no new wire
  // message kind. Each of the four calls below gets its own id (proving
  // independent id-correlation, not a single multiplexed exchange), and the
  // read's binary chunk crosses the relay + the quickjs meta/body bridge
  // byte-exact (no base64, no JSON-number-array re-encoding).
  it("relays fetchOpen/fetchRead/fetchAbort as independent id-correlated host calls, chunk bytes byte-exact", async () => {
    const { port, sent } = makeFakePort();
    const entry = new JsEngineWorkerEntry(port);
    entry.handleMessage({
      kind: "js_run",
      id: 40,
      code: `
      // No TextDecoder in the QuickJS guest global scope (only the fetch
      // guest surface's Response/Body glue installs one, and fetchOpen/
      // fetchRead don't route through it yet — Task 3) — collect raw bytes
      // and decode outside the VM instead.
      const openRaw = await __pidroid_host_call("fetchOpen", JSON.stringify([{ url: "https://x.test/", headers: [], hasBody: false }]));
      const open = JSON.parse(openRaw.metaJson);
      let bytes = [];
      while (true) {
        const readRaw = await __pidroid_host_call("fetchRead", JSON.stringify([open.streamId]));
        const read = JSON.parse(readRaw.metaJson);
        if (read.done) break;
        bytes = bytes.concat(Array.from(new Uint8Array(readRaw.body)));
      }
      await __pidroid_host_call("fetchAbort", JSON.stringify([open.streamId]));
      return { streamId: open.streamId, status: open.status, bytes };
      `,
      timeout: 5000,
    });

    // 1) fetchOpen
    await vi.waitFor(() => expect(sent.length).toBeGreaterThan(0));
    const openCall = sent[0] as { kind: string; id: number; method: string; args: unknown[] };
    expect(openCall.kind).toBe("js_host_call");
    expect(openCall.method).toBe("fetchOpen");
    entry.handleMessage({
      kind: "js_host_result",
      id: openCall.id,
      value: {
        streamId: 9,
        status: 200,
        statusText: "OK",
        url: "https://x.test/",
        redirected: false,
        responseType: "basic",
        headers: [],
      },
    });

    // 2) first fetchRead — a real chunk
    await vi.waitFor(() => expect(sent.length).toBeGreaterThan(1));
    const read1 = sent[1] as { kind: string; id: number; method: string; args: unknown[] };
    expect(read1.method).toBe("fetchRead");
    // Guest called fetchRead with only a streamId, so maxBytes arrives as the
    // relay's own explicit `undefined` (invokeHostMethod's fetchRead case
    // reads args[1] positionally) — not simply omitted from the array.
    expect(read1.args).toEqual([9, undefined]);
    expect(read1.id).not.toBe(openCall.id); // independent id, not reused from fetchOpen
    entry.handleMessage({
      kind: "js_host_result",
      id: read1.id,
      value: { chunk: new Uint8Array([104, 105]), done: false }, // "hi"
    });

    // 3) second fetchRead — EOF
    await vi.waitFor(() => expect(sent.length).toBeGreaterThan(2));
    const read2 = sent[2] as { kind: string; id: number; method: string; args: unknown[] };
    expect(read2.method).toBe("fetchRead");
    expect(read2.id).not.toBe(read1.id);
    entry.handleMessage({
      kind: "js_host_result",
      id: read2.id,
      value: { chunk: new Uint8Array(0), done: true },
    });

    // 4) fetchAbort
    await vi.waitFor(() => expect(sent.length).toBeGreaterThan(3));
    const abortCall = sent[3] as { kind: string; id: number; method: string; args: unknown[] };
    expect(abortCall.method).toBe("fetchAbort");
    expect(abortCall.args).toEqual([9]);
    entry.handleMessage({ kind: "js_host_result", id: abortCall.id, value: undefined });

    await vi.waitFor(() => expect(sent.some((m) => (m as { kind?: string }).kind === "js_result")).toBe(true));
    const result = sent.find((m) => (m as { kind?: string }).kind === "js_result") as {
      returnValue?: string;
      error?: string;
    };
    expect(result.error).toBeUndefined();
    expect(JSON.parse(result.returnValue!)).toEqual({
      streamId: 9,
      status: 200,
      bytes: Array.from(new TextEncoder().encode("hi")),
    });
  });

  it("ignores unknown message kinds", () => {
    const { port, sent } = makeFakePort();
    const entry = new JsEngineWorkerEntry(port);
    entry.handleMessage({ kind: "not_a_real_kind" });
    entry.handleMessage(null);
    entry.handleMessage("garbage");
    expect(sent).toEqual([]);
  });
});
