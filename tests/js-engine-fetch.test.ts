import { describe, it, expect } from "vitest";
import { QuickJsEngine } from "../src/agent/js-engine/quickjs-engine";
import type { JsHostApi, JsFetchRequestMeta, JsFetchResult } from "../src/agent/js-engine/types";

function mockHost(
  handler: (req: JsFetchRequestMeta, body?: Uint8Array) => JsFetchResult,
): JsHostApi {
  const notImpl = async (): Promise<never> => {
    throw new Error("not used");
  };
  return {
    readFile: notImpl, writeFile: notImpl, readdir: notImpl, stat: notImpl,
    exists: notImpl, mkdir: notImpl, glob: notImpl,
    fetchOpen: notImpl, fetchRead: notImpl, fetchAbort: notImpl,
    fetch: async (req, body) => handler(req, body),
  };
}

const textResult = (body: string, over: Partial<JsFetchResult["meta"]> = {}): JsFetchResult => ({
  meta: { status: 200, statusText: "OK", url: "https://x.test/", headers: [], truncated: false, ...over },
  body: new TextEncoder().encode(body),
});

const signal = () => new AbortController().signal;

describe("guest fetch", () => {
  it("resolves a Response with ok/status/headers/text/json", async () => {
    const host = mockHost(() => textResult('{"a":1}', { headers: [["Content-Type", "application/json"]] }));
    const engine = new QuickJsEngine();
    const r = await engine.exec(`
      const res = await fetch("https://x.test/");
      const body = await res.json();
      return { ok: res.ok, status: res.status, ct: res.headers.get("content-type"), a: body.a };
    `, { host, timeout: 5000, signal: signal() });
    expect(r.error).toBeUndefined();
    expect(JSON.parse(r.returnValue!)).toEqual({ ok: true, status: 200, ct: "application/json", a: 1 });
  });

  // Mirrors the e2e "grant session on first fetch ... second same-origin
  // fetch does not re-prompt" journey (tests/e2e/javascript-fetch-journey.spec.ts)
  // at the engine level, with a real async gap (setTimeout, not a same-tick
  // Promise.resolve) between each host call's kickoff and resolution — the
  // second fetch's hostCallHandle invocation happens nested inside the
  // first's dispose-then-pump handler (quickjs-engine.ts), so a response-
  // object lifetime bug specific to that nesting needs two real sequential
  // calls to surface, not one.
  it("two sequential fetches to the same origin each resolve with their own response", async () => {
    let calls = 0;
    const host = mockHost(() => {
      throw new Error("unused — overridden below");
    });
    host.fetch = async (req) => {
      calls++;
      const n = calls;
      await new Promise((resolve) => setTimeout(resolve, 5));
      return textResult(`body ${n} from ${req.url}`, { url: req.url });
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
    const host = mockHost(() => textResult("nope", { status: 404, statusText: "Not Found" }));
    const engine = new QuickJsEngine();
    const r = await engine.exec(`
      const res = await fetch("https://x.test/missing");
      return { ok: res.ok, status: res.status, body: await res.text() };
    `, { host, timeout: 5000, signal: signal() });
    expect(JSON.parse(r.returnValue!)).toEqual({ ok: false, status: 404, body: "nope" });
  });

  it("Headers are case-insensitive and second body read throws", async () => {
    const host = mockHost(() => textResult("hi"));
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
    const host = mockHost(() => { throw new Error("should not reach host"); });
    const engine = new QuickJsEngine();
    const r = await engine.exec(`
      try { await fetch("file:///etc/passwd"); return "no throw"; }
      catch (e) { return e.name + ":" + e.message; }
    `, { host, timeout: 5000, signal: signal() });
    expect(r.returnValue).toContain("TypeError");
    // Proves the GUEST scheme gate fired, not a host-side throw wrapped to
    // TypeError: the mock host's fetch throws "should not reach host", so if
    // the guest gate were removed this assertion would fail.
    expect(r.returnValue).toMatch(/only http and https|scheme/i);
    expect(r.returnValue).not.toContain("should not reach host");
  });

  it("carries binary bodies byte-exact in both directions — no base64 anywhere", async () => {
    let seen: { hasBody: boolean; bytes: number[] } | undefined;
    const host = mockHost((req, body) => {
      seen = { hasBody: req.hasBody, bytes: Array.from(body ?? []) };
      return {
        meta: { status: 200, statusText: "OK", url: req.url, headers: [], truncated: false },
        body: new Uint8Array([0, 255, 128, 1]),
      };
    });
    const r = await new QuickJsEngine().exec(
      `
      const res = await fetch("https://x.test/up", { method: "POST", body: new Uint8Array([7, 0, 250]) });
      return Array.from(new Uint8Array(await res.arrayBuffer()));
      `,
      { host, timeout: 5000, signal: signal() },
    );
    expect(r.error).toBeUndefined();
    expect(JSON.parse(r.returnValue!)).toEqual([0, 255, 128, 1]);
    expect(seen).toEqual({ hasBody: true, bytes: [7, 0, 250] });
  });
});
