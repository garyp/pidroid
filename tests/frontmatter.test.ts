/**
 * Unit tests for frontmatter.ts — parseFrontmatter and stripFrontmatter.
 *
 * Covers:
 *   - Basic key: value parsing
 *   - CRLF line endings (Item 5)
 *   - Block scalar `key: |` (Item 4)
 *   - Folded scalar `key: >` (Item 4)
 *   - Missing/empty frontmatter
 *   - stripFrontmatter helper
 */
import { describe, expect, it } from "vitest";
import { parseFrontmatter, stripFrontmatter } from "../src/agent/frontmatter";

describe("parseFrontmatter — basic key: value", () => {
  it("parses simple key/value pairs", () => {
    const src = "---\nname: hello\ndescription: greets you\n---\nbody text";
    const { meta, body } = parseFrontmatter(src);
    expect(meta["name"]).toBe("hello");
    expect(meta["description"]).toBe("greets you");
    expect(body).toBe("body text");
  });

  it("returns empty meta and full source when no frontmatter block", () => {
    const src = "just a body\nno frontmatter";
    const { meta, body } = parseFrontmatter(src);
    expect(meta).toEqual({});
    expect(body).toBe(src);
  });

  it("handles empty value", () => {
    const src = "---\nname: hello\nargumentHint:\n---\nbody";
    const { meta } = parseFrontmatter(src);
    expect(meta["name"]).toBe("hello");
    expect(meta["argumentHint"]).toBe("");
  });

  it("ignores lines without a colon", () => {
    const src = "---\nname: hello\njust-a-line\n---\nbody";
    const { meta } = parseFrontmatter(src);
    expect(meta["name"]).toBe("hello");
    expect(Object.keys(meta)).toHaveLength(1);
  });
});

describe("parseFrontmatter — CRLF line endings (Item 5)", () => {
  it("parses CRLF-terminated frontmatter correctly", () => {
    const src = "---\r\nname: hello\r\ndescription: greets\r\n---\r\nbody text";
    const { meta, body } = parseFrontmatter(src);
    expect(meta["name"]).toBe("hello");
    expect(meta["description"]).toBe("greets");
    expect(body).toBe("body text");
  });

  it("handles mixed CRLF body with CRLF frontmatter", () => {
    const src = "---\r\nkey: value\r\n---\r\nline 1\r\nline 2";
    const { meta, body } = parseFrontmatter(src);
    expect(meta["key"]).toBe("value");
    // Body should start right after the closing ---\r\n
    expect(body).toContain("line 1");
  });

  it("returns no-match for LF source unchanged", () => {
    const src = "---\nname: hello\n---\nbody";
    const { meta } = parseFrontmatter(src);
    expect(meta["name"]).toBe("hello");
  });
});

describe("parseFrontmatter — block scalar key: | (Item 4)", () => {
  it("collects indented lines as literal block scalar", () => {
    const src = [
      "---",
      "name: multi",
      "description: |",
      "  first line",
      "  second line",
      "  third line",
      "---",
      "body",
    ].join("\n");
    const { meta, body } = parseFrontmatter(src);
    expect(meta["name"]).toBe("multi");
    expect(meta["description"]).toBe("first line\nsecond line\nthird line");
    expect(body).toBe("body");
  });

  it("trailing newline is stripped in literal block", () => {
    const src = "---\ndesc: |\n  hello\n  world\n---\nbody";
    const { meta } = parseFrontmatter(src);
    expect(meta["desc"]).toBe("hello\nworld");
    // Should not end with \n
    expect(meta["desc"]).not.toMatch(/\n$/);
  });

  it("block scalar followed by another key", () => {
    const src = [
      "---",
      "description: |",
      "  line one",
      "  line two",
      "name: after",
      "---",
      "body",
    ].join("\n");
    const { meta } = parseFrontmatter(src);
    expect(meta["description"]).toBe("line one\nline two");
    expect(meta["name"]).toBe("after");
  });
});

describe("parseFrontmatter — folded scalar key: > (Item 4)", () => {
  it("folds newlines to spaces in folded scalar", () => {
    const src = [
      "---",
      "description: >",
      "  this is",
      "  a folded",
      "  value",
      "---",
      "body",
    ].join("\n");
    const { meta } = parseFrontmatter(src);
    expect(meta["description"]).toBe("this is a folded value");
  });

  it("trims trailing whitespace from folded scalar", () => {
    const src = "---\ndesc: >\n  hello  \n  world  \n---\nbody";
    const { meta } = parseFrontmatter(src);
    // trailing whitespace trimmed
    expect(meta["desc"]).toBe("hello   world");
    expect(meta["desc"]).not.toMatch(/\s+$/);
  });
});

describe("stripFrontmatter", () => {
  it("removes the frontmatter block and trims leading whitespace", () => {
    const src = "---\nname: hello\n---\n\nbody content here";
    expect(stripFrontmatter(src)).toBe("body content here");
  });

  it("returns source unchanged when no frontmatter block", () => {
    const src = "no frontmatter here";
    expect(stripFrontmatter(src)).toBe(src);
  });

  it("strips CRLF frontmatter", () => {
    const src = "---\r\nname: hello\r\n---\r\nbody";
    expect(stripFrontmatter(src)).toBe("body");
  });
});
