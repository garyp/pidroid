import { describe, it, expect } from "vitest";
import { Blob } from "../src/agent/js-engine/guest/blob";
import { FormData, formDataContentType, formDataToBytes } from "../src/agent/js-engine/guest/formdata";
import { Request, Response, bodyInitToBytes } from "../src/agent/js-engine/guest/messages";
import { GuestReadableStream, type StreamController } from "../src/agent/js-engine/guest/streams";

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

  it("signal defaults to null, exposes the AbortSignal passed via init, and is readonly", () => {
    expect(new Request("https://x.test/").signal).toBeNull();

    const controller = new AbortController();
    const r = new Request("https://x.test/", { signal: controller.signal });
    expect(r.signal).toBe(controller.signal);
    expect(Object.getOwnPropertyDescriptor(r, "signal")?.writable).toBe(false);

    // Readonly IDL attribute: assignment must silently no-op (module scope is
    // strict, so this module's own `r.signal = x` would throw — matching the
    // url/method/headers descriptor check above, not an assignment probe).
  });

  it("clone() propagates signal", () => {
    const controller = new AbortController();
    const r = new Request("https://x.test/", { signal: controller.signal });
    expect(r.clone().signal).toBe(controller.signal);
  });

  it("a Request built from another Request inherits its signal unless overridden", () => {
    const controller = new AbortController();
    const base = new Request("https://x.test/", { signal: controller.signal });
    expect(new Request(base).signal).toBe(controller.signal);

    const other = new AbortController();
    expect(new Request(base, { signal: other.signal }).signal).toBe(other.signal);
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

  it("returns a Blob's own bytes", () => {
    const blob = new Blob(["hello"]);
    expect(Array.from(bodyInitToBytes(blob))).toEqual(Array.from(new TextEncoder().encode("hello")));
  });

  it("serializes a FormData to multipart bytes matching formDataToBytes directly", () => {
    const fd = new FormData();
    fd.append("a", "1");
    expect(Array.from(bodyInitToBytes(fd))).toEqual(Array.from(formDataToBytes(fd)));
  });
});

describe("fetch-guest Content-Type defaulting (extract-a-body)", () => {
  it("a string Request/Response body defaults to text/plain;charset=UTF-8 when unset", () => {
    expect(new Request("https://x.test/", { method: "POST", body: "hi" }).headers.get("content-type")).toBe(
      "text/plain;charset=UTF-8",
    );
    expect(new Response("hi").headers.get("content-type")).toBe("text/plain;charset=UTF-8");
  });

  it("an explicit Content-Type header is not overridden", () => {
    const r = new Request("https://x.test/", {
      method: "POST",
      body: "hi",
      headers: { "content-type": "text/custom" },
    });
    expect(r.headers.get("content-type")).toBe("text/custom");
  });

  it("no Content-Type is added for a byte body (Uint8Array/ArrayBuffer)", () => {
    expect(new Request("https://x.test/", { body: new Uint8Array([1]) }).headers.has("content-type")).toBe(false);
    expect(new Response(new Uint8Array([1])).headers.has("content-type")).toBe(false);
  });

  it("no Content-Type is added when there's no body at all", () => {
    expect(new Request("https://x.test/").headers.has("content-type")).toBe(false);
    expect(new Response().headers.has("content-type")).toBe(false);
  });

  it("a Blob body's own .type becomes the Content-Type", () => {
    const blob = new Blob(["x"], { type: "image/png" });
    expect(new Request("https://x.test/", { method: "POST", body: blob }).headers.get("content-type")).toBe(
      "image/png",
    );
    expect(new Response(blob).headers.get("content-type")).toBe("image/png");
  });

  it("a Blob body with no .type adds no Content-Type", () => {
    expect(new Request("https://x.test/", { body: new Blob(["x"]) }).headers.has("content-type")).toBe(false);
  });

  it("a FormData body's Content-Type is multipart/form-data with a boundary, matching the actual serialized body", () => {
    const fd = new FormData();
    fd.append("a", "1");
    const req = new Request("https://x.test/", { method: "POST", body: fd });
    const ct = req.headers.get("content-type")!;
    expect(ct).toMatch(/^multipart\/form-data; boundary=/);
    const boundary = /boundary=(\S+)/.exec(ct)![1];
    // The SAME boundary must appear in the request's own materialized body
    // bytes — this is the guarantee that motivates memoizing the boundary on
    // the FormData instance (see formdata.ts's _boundary field).
    const bytes = bodyInitToBytes(req._bodyInit);
    expect(new TextDecoder().decode(bytes)).toContain("--" + boundary + "\r\n");
    expect(formDataContentType(fd)).toBe(ct); // re-asking the FormData agrees too
  });

  it("Response.json still sets application/json (not overridden by string-body defaulting)", () => {
    const r = Response.json({ ok: true });
    expect(r.headers.get("content-type")).toBe("application/json");
  });

  it("Response.json respects an explicit Content-Type from init", () => {
    const r = Response.json({ ok: true }, { headers: { "content-type": "application/vnd.custom+json" } });
    expect(r.headers.get("content-type")).toBe("application/vnd.custom+json");
  });
});

describe("fetch-guest Body.blob()", () => {
  it("Response.blob() returns a Blob with the response's Content-Type, correct size/text/arrayBuffer", async () => {
    const r = new Response("hello", { headers: { "content-type": "text/plain" } });
    const blob = await r.blob();
    expect(blob).toBeInstanceOf(Blob);
    expect(blob.type).toBe("text/plain");
    expect(blob.size).toBe(5);
    expect(await blob.text()).toBe("hello");
    expect(Array.from(new Uint8Array(await blob.arrayBuffer()))).toEqual(
      Array.from(new TextEncoder().encode("hello")),
    );
  });

  it("Response.blob() defaults to an empty type when no Content-Type is present", async () => {
    const r = new Response(new Uint8Array([1, 2, 3]));
    const blob = await r.blob();
    expect(blob.type).toBe("");
    expect(blob.size).toBe(3);
  });

  it("blob() participates in the single-use bodyUsed contract", async () => {
    const r = new Response("x");
    await r.blob();
    expect(r.bodyUsed).toBe(true);
    await expect(r.blob()).rejects.toThrow(TypeError);
  });

  it("Request.blob() also works (shared Body mixin)", async () => {
    const req = new Request("https://x.test/", {
      method: "POST",
      body: "hi",
      headers: { "content-type": "text/plain" },
    });
    const blob = await req.blob();
    expect(blob.type).toBe("text/plain");
    expect(await blob.text()).toBe("hi");
  });

  it("blob() REJECTS (does not truncate) past the 10 MB buffer cap, mirroring arrayBuffer()/text()", async () => {
    // Two 6 MB chunks -> 12 MB total, over BODY_BUFFER_CAP_BYTES (see
    // tests/js-engine-streams.test.ts's equivalent arrayBuffer() cap test).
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
    await expect(res.blob()).rejects.toThrow(/buffer limit/);
    expect(aborted).toBe(true); // the over-cap drain aborts the underlying stream
  });
});

describe("fetch-guest Body.formData()", () => {
  it("parses a urlencoded body into a FormData", async () => {
    const r = new Response("a=1&b=two+words", {
      headers: [["Content-Type", "application/x-www-form-urlencoded;charset=UTF-8"]],
    });
    const fd = await r.formData();
    expect(fd).toBeInstanceOf(FormData);
    expect(fd.get("a")).toBe("1");
    expect(fd.get("b")).toBe("two words");
    expect(r.bodyUsed).toBe(true);
  });

  it("parses a multipart body (round-trip through a Request with a FormData body)", async () => {
    const src = new FormData();
    src.append("name", "value");
    const req = new Request("https://x.test/", { method: "POST", body: src });
    // The Request's own Content-Type header carries the boundary.
    const parsed = await req.formData();
    expect(parsed.get("name")).toBe("value");
  });

  it("no-body owner: urlencoded type -> empty FormData, bodyUsed stays false", async () => {
    const r = new Response(undefined, {
      headers: [["Content-Type", "application/x-www-form-urlencoded;charset=UTF-8"]],
    });
    const fd = await r.formData();
    expect(fd).toBeInstanceOf(FormData);
    expect(Array.from(fd.entries())).toEqual([]);
    expect(r.bodyUsed).toBe(false);
  });

  it("no-body owner: multipart type but no body -> TypeError, bodyUsed stays false", async () => {
    const r = new Response(undefined, {
      headers: [["Content-Type", 'multipart/form-data; boundary="boundary"']],
    });
    await expect(r.formData()).rejects.toThrow(TypeError);
    expect(r.bodyUsed).toBe(false);
  });

  it("owner with no/unsupported Content-Type -> TypeError", async () => {
    await expect(new Response(undefined).formData()).rejects.toThrow(TypeError);
    await expect(new Response("x", { headers: [["Content-Type", "text/plain"]] }).formData()).rejects.toThrow(
      TypeError,
    );
  });

  it("is exposed on Request too", async () => {
    const r = new Request("https://x.test/", {
      method: "POST",
      body: "a=1",
      headers: [["Content-Type", "application/x-www-form-urlencoded"]],
    });
    expect(typeof r.formData).toBe("function");
    expect((await r.formData()).get("a")).toBe("1");
  });
});
