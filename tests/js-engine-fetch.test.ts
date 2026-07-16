import { describe, it, expect } from "vitest";
import { QuickJsEngine } from "../src/agent/js-engine/quickjs-engine";
import type { JsHostApi, JsFetchRequest, JsFetchResponse } from "../src/agent/js-engine/types";

function mockHost(handler: (req: JsFetchRequest) => JsFetchResponse): JsHostApi {
  const notImpl = () => { throw new Error("not used"); };
  return {
    readFile: notImpl as never, writeFile: notImpl as never, readDir: notImpl as never,
    stat: notImpl as never, exists: notImpl as never, mkdir: notImpl as never, glob: notImpl as never,
    fetch: async (req) => handler(req),
  };
}

const b64 = (s: string) => Buffer.from(s, "utf-8").toString("base64");
const signal = () => new AbortController().signal;

describe("guest fetch", () => {
  it("resolves a Response with ok/status/headers/text/json", async () => {
    const host = mockHost(() => ({
      status: 200, statusText: "OK", url: "https://x.test/",
      headers: [["Content-Type", "application/json"]], bodyBase64: b64('{"a":1}'), truncated: false,
    }));
    const engine = new QuickJsEngine();
    const r = await engine.exec(`
      const res = await fetch("https://x.test/");
      const body = await res.json();
      return { ok: res.ok, status: res.status, ct: res.headers.get("content-type"), a: body.a };
    `, { host, timeout: 5000, signal: signal() });
    expect(r.error).toBeUndefined();
    expect(JSON.parse(r.returnValue!)).toEqual({ ok: true, status: 200, ct: "application/json", a: 1 });
  });

  it("4xx resolves with ok:false (does not throw)", async () => {
    const host = mockHost(() => ({
      status: 404, statusText: "Not Found", url: "https://x.test/",
      headers: [], bodyBase64: b64("nope"), truncated: false,
    }));
    const engine = new QuickJsEngine();
    const r = await engine.exec(`
      const res = await fetch("https://x.test/missing");
      return { ok: res.ok, status: res.status, body: await res.text() };
    `, { host, timeout: 5000, signal: signal() });
    expect(JSON.parse(r.returnValue!)).toEqual({ ok: false, status: 404, body: "nope" });
  });

  it("Headers are case-insensitive and second body read throws", async () => {
    const host = mockHost(() => ({
      status: 200, statusText: "OK", url: "https://x.test/", headers: [], bodyBase64: b64("hi"), truncated: false,
    }));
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
});
