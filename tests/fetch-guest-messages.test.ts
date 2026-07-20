import { describe, it, expect } from "vitest";
import { Request, Response, bodyInitToBytes } from "../src/agent/js-engine/guest/messages";

describe("fetch-guest Response", () => {
  it("defaults status to 200 and computes ok", () => {
    expect(new Response("x").status).toBe(200);
    expect(new Response("x").ok).toBe(true);
    expect(new Response("x", { status: 404 }).ok).toBe(false);
    expect(new Response("x", { status: 204 }).ok).toBe(true);
  });

  it("reads the body as text/json/arrayBuffer", async () => {
    expect(await new Response("hello").text()).toBe("hello");
    expect(await new Response('{"a":1}').json()).toEqual({ a: 1 });
    const buf = await new Response("hi").arrayBuffer();
    expect(Array.from(new Uint8Array(buf))).toEqual([0x68, 0x69]);
  });

  it("is single-use: a second read throws TypeError", async () => {
    const r = new Response("once");
    await r.text();
    expect(r.bodyUsed).toBe(true);
    await expect(r.text()).rejects.toThrow(TypeError);
  });

  it("distinguishes a null body (repeatable, bodyUsed stays false) from an empty body", async () => {
    const noBody = new Response(undefined);
    expect(noBody.bodyUsed).toBe(false);
    expect(await noBody.text()).toBe("");
    expect(await noBody.text()).toBe(""); // repeatable
    expect(noBody.bodyUsed).toBe(false);

    const emptyBody = new Response("");
    expect(emptyBody.bodyUsed).toBe(false);
    expect(await emptyBody.text()).toBe("");
    expect(emptyBody.bodyUsed).toBe(true);
    await expect(emptyBody.text()).rejects.toThrow(TypeError);
  });

  it("Response.json sets content-type and Response.error has type 'error'", () => {
    const r = Response.json({ ok: true });
    expect(r.headers.get("content-type")).toBe("application/json");
    expect(Response.error().type).toBe("error");
  });

  it("keeps the original object shape: bodyUsed is a non-enumerable getter, truncated is absent until set", () => {
    const r = new Response("x");
    // bodyUsed is defined via a getter (like the original), not a plain field —
    // must be non-enumerable so Object.keys/for-in/spread don't expose it.
    const desc = Object.getOwnPropertyDescriptor(r, "bodyUsed");
    expect(desc?.enumerable).toBe(false);
    expect(typeof desc?.get).toBe("function");
    // truncated is set lazily by fetch(); a plain Response must not carry it.
    expect("truncated" in r).toBe(false);
    expect(Object.keys(r)).not.toContain("bodyUsed");
    expect(Object.keys(r)).not.toContain("truncated");
  });
});

describe("fetch-guest Request", () => {
  it("normalizes method and defaults to GET", () => {
    expect(new Request("https://x.test/").method).toBe("GET");
    expect(new Request("https://x.test/", { method: "post" }).method).toBe("POST");
  });

  it("has readonly url/method/headers (non-writable property descriptors)", () => {
    // Assert the descriptor rather than assignment behavior: these modules are
    // ES modules (always strict), so a readonly assignment THROWS here, whereas
    // the QuickJS guest runs as a sloppy-mode script and silently no-ops. The
    // WPT suite covers the sloppy-mode no-op in the real VM; here we verify the
    // underlying guarantee (writable: false) in a mode-independent way.
    const r = new Request("https://x.test/", { method: "GET" });
    for (const key of ["url", "method", "headers"] as const) {
      expect(Object.getOwnPropertyDescriptor(r, key)?.writable).toBe(false);
    }
  });

  it("clones url/method/headers/body", async () => {
    const r = new Request("https://x.test/", { method: "POST", headers: { "x-a": "1" }, body: "hi" });
    const c = r.clone();
    expect(c.url).toBe("https://x.test/");
    expect(c.method).toBe("POST");
    expect(c.headers.get("x-a")).toBe("1");
    expect(await c.text()).toBe("hi");
  });
});

describe("fetch-guest bodyInitToBytes", () => {
  it("encodes a string as its UTF-8 bytes", () => {
    expect(Array.from(bodyInitToBytes("hi"))).toEqual([0x68, 0x69]);
    expect(Array.from(bodyInitToBytes("café"))).toEqual(Array.from(new TextEncoder().encode("café")));
  });

  it("passes an ArrayBuffer through as bytes", () => {
    const buf = new Uint8Array([0, 255, 128, 1]).buffer;
    expect(Array.from(bodyInitToBytes(buf))).toEqual([0, 255, 128, 1]);
  });

  it("passes a typed-array view through as its own bytes (respecting offset/length)", () => {
    const backing = new Uint8Array([9, 9, 1, 2, 3, 9]);
    const view = new Uint8Array(backing.buffer, 2, 3);
    expect(Array.from(bodyInitToBytes(view))).toEqual([1, 2, 3]);
  });

  it("stringifies anything else (e.g. URLSearchParams-like) before UTF-8 encoding", () => {
    const urlSearchParamsLike = { toString: () => "a=1&b=2" };
    expect(Array.from(bodyInitToBytes(urlSearchParamsLike))).toEqual(
      Array.from(new TextEncoder().encode("a=1&b=2")),
    );
  });
});
