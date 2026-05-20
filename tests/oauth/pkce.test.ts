import { describe, expect, it } from "vitest";
import {
  base64UrlEncode,
  computeCodeChallenge,
  generateCodeVerifier,
  generateStateToken,
} from "../../src/oauth/pkce";

// ── generateCodeVerifier ──────────────────────────────────────────────────────

describe("generateCodeVerifier", () => {
  it("generates a verifier of the requested length", () => {
    const v = generateCodeVerifier(64);
    expect(v).toHaveLength(64);
  });

  it("defaults to 96 characters", () => {
    const v = generateCodeVerifier();
    expect(v).toHaveLength(96);
  });

  it("accepts the minimum length of 43", () => {
    const v = generateCodeVerifier(43);
    expect(v).toHaveLength(43);
  });

  it("accepts the maximum length of 128", () => {
    const v = generateCodeVerifier(128);
    expect(v).toHaveLength(128);
  });

  it("throws below the minimum length", () => {
    expect(() => generateCodeVerifier(42)).toThrow(/between 43 and 128/);
  });

  it("throws above the maximum length", () => {
    expect(() => generateCodeVerifier(129)).toThrow(/between 43 and 128/);
  });

  it("uses only unreserved RFC 3986 characters", () => {
    const v = generateCodeVerifier(128);
    expect(v).toMatch(/^[A-Za-z0-9\-._~]+$/);
  });

  it("generates different values on each call (randomness)", () => {
    const a = generateCodeVerifier();
    const b = generateCodeVerifier();
    // Collision probability with 96 chars from 66-char alphabet ≈ negligible.
    expect(a).not.toBe(b);
  });
});

// ── generateStateToken ────────────────────────────────────────────────────────

describe("generateStateToken", () => {
  it("returns a non-empty string", () => {
    const t = generateStateToken();
    expect(typeof t).toBe("string");
    expect(t.length).toBeGreaterThan(0);
  });

  it("generates different values on each call", () => {
    const a = generateStateToken();
    const b = generateStateToken();
    expect(a).not.toBe(b);
  });

  it("returns base64url-safe characters only", () => {
    const t = generateStateToken();
    expect(t).toMatch(/^[A-Za-z0-9\-_]+$/);
  });

  it("is different from a concurrently generated code_verifier (no mirror allowed)", () => {
    // The state token must never equal the code_verifier — some IdPs reject
    // requests where state === verifier as a security measure.
    const verifier = generateCodeVerifier();
    const state = generateStateToken();
    expect(state).not.toBe(verifier);
  });
});

// ── computeCodeChallenge ──────────────────────────────────────────────────────

describe("computeCodeChallenge", () => {
  it("produces a non-empty base64url string", async () => {
    const challenge = await computeCodeChallenge("hello");
    expect(challenge).toMatch(/^[A-Za-z0-9\-_]+$/);
    expect(challenge.length).toBeGreaterThan(0);
  });

  it("does not include base64 padding characters", async () => {
    const challenge = await computeCodeChallenge("hello");
    expect(challenge).not.toContain("=");
    expect(challenge).not.toContain("+");
    expect(challenge).not.toContain("/");
  });

  it("is deterministic for the same verifier", async () => {
    const a = await computeCodeChallenge("test-verifier-abc123");
    const b = await computeCodeChallenge("test-verifier-abc123");
    expect(a).toBe(b);
  });

  it("produces different outputs for different verifiers", async () => {
    const a = await computeCodeChallenge("verifier-one");
    const b = await computeCodeChallenge("verifier-two");
    expect(a).not.toBe(b);
  });

  it("produces the correct SHA-256 challenge for a known verifier", async () => {
    // Known-answer test: SHA-256("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk") =
    // E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM (RFC 7636 Appendix B).
    const challenge = await computeCodeChallenge(
      "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk",
    );
    expect(challenge).toBe("E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
  });

  it("produces a 43-character output for SHA-256 (256 bits → 32 bytes → 43 base64url chars)", async () => {
    const challenge = await computeCodeChallenge(generateCodeVerifier());
    // BASE64URL of 32 bytes = ceil(32 * 4/3) = 43 chars (no padding).
    expect(challenge).toHaveLength(43);
  });
});

// ── base64UrlEncode ───────────────────────────────────────────────────────────

describe("base64UrlEncode", () => {
  it("encodes an empty byte array to an empty string", () => {
    expect(base64UrlEncode(new Uint8Array(0))).toBe("");
  });

  it("uses URL-safe characters (- and _ instead of + and /)", () => {
    // Encode bytes that would produce + or / in standard base64.
    // 0b11111011 = 0xfb, 0b11101111 = 0xef → standard: +/ → url: -_
    const result = base64UrlEncode(new Uint8Array([0xfb, 0xef]));
    expect(result).not.toContain("+");
    expect(result).not.toContain("/");
    expect(result).toMatch(/^[A-Za-z0-9\-_]+$/);
  });

  it("omits padding (=) characters", () => {
    const result = base64UrlEncode(new Uint8Array([1, 2]));
    expect(result).not.toContain("=");
  });
});
