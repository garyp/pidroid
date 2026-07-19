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

  it("ignores unknown message kinds", () => {
    const { port, sent } = makeFakePort();
    const entry = new JsEngineWorkerEntry(port);
    entry.handleMessage({ kind: "not_a_real_kind" });
    entry.handleMessage(null);
    entry.handleMessage("garbage");
    expect(sent).toEqual([]);
  });
});
