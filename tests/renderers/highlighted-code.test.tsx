// @vitest-environment jsdom
import { describe, it, expect, afterEach } from "vitest";
import { render, cleanup } from "@testing-library/react";
import { HighlightedCode } from "../../src/ui/syntax/HighlightedCode";
import { highlightToHtml } from "../../src/ui/syntax/highlight";

afterEach(cleanup);

describe("HighlightedCode — security invariant", () => {
  // The feature runs UNTRUSTED LLM/tool code through highlight.js and then
  // dangerouslySetInnerHTML. highlight.js HTML-escapes the code text and
  // DOMPurify is a second backstop; these tests lock in that contract so a
  // future library/config swap can't silently reopen an XSS hole.
  const PAYLOADS = [
    `</span><img src=x onerror="alert(1)">`,
    `"use strict"; </code><script>alert(document.cookie)</script>`,
    `const a = "<svg onload=alert(1)>";`,
    `x = 1; // <iframe src="javascript:alert(1)"></iframe>`,
  ];

  for (const payload of PAYLOADS) {
    it(`renders malicious code as inert text: ${payload.slice(0, 24)}…`, () => {
      const { container } = render(
        <HighlightedCode code={payload} language="javascript" />,
      );
      // No live nodes were created from the payload.
      expect(container.querySelector("img")).toBeNull();
      expect(container.querySelector("script")).toBeNull();
      expect(container.querySelector("svg")).toBeNull();
      expect(container.querySelector("iframe")).toBeNull();
      // No event-handler or javascript: attributes survived.
      expect(container.querySelector("[onerror]")).toBeNull();
      expect(container.querySelector("[onload]")).toBeNull();
      // Only hljs-classed spans (and the wrapping <code>) exist.
      for (const el of Array.from(container.querySelectorAll("*"))) {
        expect(["CODE", "SPAN"]).toContain(el.tagName);
      }
      // The code text is preserved verbatim (nothing dropped, just escaped).
      expect(container.textContent).toContain(payload);
    });
  }
});

describe("highlightToHtml — fallback path", () => {
  it("escapes and passes through code for an unregistered language", () => {
    const html = highlightToHtml(`<script>alert(1)</script>`, "no-such-lang");
    expect(html).toBe("&lt;script&gt;alert(1)&lt;/script&gt;");
    expect(html).not.toContain("<script>");
  });

  it("escapes ampersands and angle brackets in the fallback", () => {
    expect(highlightToHtml("a && b < c > d", "bogus")).toBe("a &amp;&amp; b &lt; c &gt; d");
  });

  it("highlights a registered language into hljs spans", () => {
    const html = highlightToHtml("return 1;", "javascript");
    expect(html).toContain('class="hljs-keyword"');
    expect(html).not.toContain("<script>");
  });

  it("highlights other registered languages and their aliases", () => {
    expect(highlightToHtml("def f(): pass", "python")).toContain('class="hljs-keyword"');
    expect(highlightToHtml("SELECT 1;", "sql")).toContain('class="hljs-keyword"');
    // alias resolution: "js" → javascript, "py" → python
    expect(highlightToHtml("const x = 1;", "js")).toContain('class="hljs-keyword"');
    expect(highlightToHtml("def f(): pass", "py")).toContain('class="hljs-keyword"');
  });
});
