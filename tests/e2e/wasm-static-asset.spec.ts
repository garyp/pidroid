import { test, expect } from "@playwright/test";

test.describe("WASM static asset serving", () => {
  test("/wasm/wash.wasm serves 200 with application/wasm", async ({ request }) => {
    const res = await request.get("/wasm/wash.wasm");
    expect(res.status()).toBe(200);
    expect(res.headers()["content-type"]).toBe("application/wasm");
    const body = await res.body();
    expect(body.byteLength).toBeGreaterThan(0);
    // WASM magic number: \0asm
    expect([body[0], body[1], body[2], body[3]]).toEqual([0x00, 0x61, 0x73, 0x6d]);
  });
});
