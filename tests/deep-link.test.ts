// Unit tests for src/lib/deep-link.ts — parseDeepLinkUri() and
// redactDeepLinkForLog(). No Tauri APIs used; these run in vitest node environment.

import { describe, expect, it } from "vitest";
import { parseDeepLinkUri, redactDeepLinkForLog } from "../src/lib/deep-link";

describe("parseDeepLinkUri", () => {
  it("parses a basic pidroid:// URI with no query params", () => {
    const { path, params } = parseDeepLinkUri("pidroid://oauth-callback");
    expect(path).toBe("oauth-callback");
    expect([...params.entries()]).toEqual([]);
  });

  it("parses query parameters correctly", () => {
    const { path, params } = parseDeepLinkUri("pidroid://oauth-callback?code=abc123&state=xyz");
    expect(path).toBe("oauth-callback");
    expect(params.get("code")).toBe("abc123");
    expect(params.get("state")).toBe("xyz");
  });

  it("parses a test URI with hello=world", () => {
    const { path, params } = parseDeepLinkUri("pidroid://test?hello=world");
    expect(path).toBe("test");
    expect(params.get("hello")).toBe("world");
  });

  it("handles URIs with encoded query param values", () => {
    const { path, params } = parseDeepLinkUri(
      "pidroid://oauth-callback?code=foo%2Fbar&state=a%3Db",
    );
    expect(path).toBe("oauth-callback");
    expect(params.get("code")).toBe("foo/bar");
    expect(params.get("state")).toBe("a=b");
  });

  it("handles URIs with no host (empty path)", () => {
    // pidroid:// with nothing after → hostname is empty string
    const { path, params } = parseDeepLinkUri("pidroid://");
    expect(path).toBe("");
    expect([...params.entries()]).toEqual([]);
  });

  it("throws for a non-pidroid scheme", () => {
    expect(() => parseDeepLinkUri("https://example.com/callback?code=abc")).toThrow(
      "unexpected scheme",
    );
  });

  it("throws for a completely invalid URI", () => {
    expect(() => parseDeepLinkUri("not a uri")).toThrow("not a valid URL");
  });

  it("throws for an empty string", () => {
    expect(() => parseDeepLinkUri("")).toThrow();
  });
});

describe("redactDeepLinkForLog", () => {
  it("strips the query string (which may carry an OAuth code/state) from a callback URL", () => {
    const redacted = redactDeepLinkForLog("pidroid://oauth-callback?code=SECRET&state=X");
    expect(redacted).not.toContain("SECRET");
    expect(redacted).not.toContain("code=");
    expect(redacted).not.toContain("state=");
    expect(redacted).toContain("pidroid://oauth-callback");
  });

  it("leaves a bare URI with no query string unchanged (scheme+host+path only)", () => {
    expect(redactDeepLinkForLog("pidroid://oauth-callback")).toBe("pidroid://oauth-callback");
  });

  it("preserves the path when there's no query string", () => {
    expect(redactDeepLinkForLog("pidroid://oauth-callback/extra")).toBe(
      "pidroid://oauth-callback/extra",
    );
  });

  it("redacts an access_token/refresh_token-carrying query string too", () => {
    const redacted = redactDeepLinkForLog(
      "pidroid://oauth-callback?access_token=SECRET1&refresh_token=SECRET2",
    );
    expect(redacted).not.toContain("SECRET1");
    expect(redacted).not.toContain("SECRET2");
  });

  it("returns a safe placeholder for a malformed/non-URL input instead of throwing", () => {
    expect(() => redactDeepLinkForLog("not a uri")).not.toThrow();
    const redacted = redactDeepLinkForLog("not a uri");
    expect(redacted).not.toContain("not a uri");
  });

  it("returns a safe placeholder for an empty string instead of throwing", () => {
    expect(() => redactDeepLinkForLog("")).not.toThrow();
  });
});
