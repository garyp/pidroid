// Unit tests for src/lib/deep-link.ts — specifically parseDeepLinkUri().
// No Tauri APIs used; these run in vitest node environment.

import { describe, expect, it } from "vitest";
import { parseDeepLinkUri } from "../src/lib/deep-link";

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
