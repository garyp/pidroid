import { describe, expect, it } from "vitest";
import { scrubCredentials, scrubContentArray } from "../src/lib/scrub-credentials";

describe("scrubCredentials", () => {
  it("redacts Anthropic API keys", () => {
    const out = scrubCredentials("the key is sk-ant-api-AbCd1234567890XYZ_-end");
    expect(out).toContain("[REDACTED]");
    expect(out).not.toMatch(/sk-ant-/);
  });

  it("redacts OpenAI project keys", () => {
    expect(scrubCredentials("sk-proj-1234567890abcdefghij_-xyz")).toBe("[REDACTED]");
  });

  it("redacts plain OpenAI keys", () => {
    expect(scrubCredentials("sk-1234567890abcdefghij")).toBe("[REDACTED]");
  });

  it("redacts Bearer tokens", () => {
    const out = scrubCredentials("Authorization: Bearer abcdefghijklmnopqrstuvwxyz123");
    expect(out).toContain("[REDACTED]");
    expect(out).not.toContain("abcdefghijklmnopqrstuvwxyz123");
  });

  it("redacts JWT-shaped tokens", () => {
    const jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c";
    expect(scrubCredentials(jwt)).toBe("[REDACTED]");
  });

  it("redacts Google API keys", () => {
    expect(scrubCredentials("AIzaSyAbCdEfGhIjKlMnOpQrStUvWxYz0123456")).toBe("[REDACTED]");
  });

  it("leaves innocent text unchanged", () => {
    const innocent = "just a normal sentence about sk- syntax and short identifiers";
    expect(scrubCredentials(innocent)).toBe(innocent);
  });

  it("redacts multiple patterns in the same string", () => {
    const mixed = "anthropic key sk-ant-abcdefghij1234567890 and openai sk-proj-1234567890abcdefghij and Bearer abcdefghijklmnopqrstuvwxyz12";
    const out = scrubCredentials(mixed);
    expect(out).not.toMatch(/sk-ant-/);
    expect(out).not.toMatch(/sk-proj-/);
    expect(out).not.toMatch(/abcdefghijklmnopqrstuvwxyz12/);
    expect(out.match(/\[REDACTED\]/g)).toHaveLength(3);
  });

  it("doesn't double-redact Anthropic keys as plain OpenAI", () => {
    // Anthropic pattern fires first; the remaining "[REDACTED]" shouldn't match the OpenAI pattern.
    const out = scrubCredentials("sk-ant-12345678901234567890");
    expect(out).toBe("[REDACTED]"); // single redaction, not "[[REDACTED]]" or similar
  });
});

describe("scrubContentArray", () => {
  it("scrubs text entries only", () => {
    const items = [
      { type: "text", text: "leak: sk-ant-1234567890ABCDEFGHIJ" },
      { type: "image", url: "data:..." },
      { type: "tool_use", name: "read", input: {} },
    ];
    const out = scrubContentArray(items);
    expect(out[0]).toEqual({ type: "text", text: "leak: [REDACTED]" });
    expect(out[1]).toEqual({ type: "image", url: "data:..." });
    expect(out[2]).toEqual({ type: "tool_use", name: "read", input: {} });
  });

  it("passes through items with type === 'text' but no text property", () => {
    const items = [{ type: "text" } as { type: string; text?: string }];
    const out = scrubContentArray(items);
    expect(out[0]).toEqual({ type: "text" });
  });

  it("returns a new array (does not mutate input)", () => {
    const items = [{ type: "text", text: "sk-ant-12345678901234567890" }];
    const out = scrubContentArray(items);
    expect(out).not.toBe(items);
    expect(items[0].text).toBe("sk-ant-12345678901234567890"); // input unchanged
  });
});
