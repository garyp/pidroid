// @vitest-environment jsdom
import { describe, it, expect, afterEach } from "vitest";
import { render, cleanup } from "@testing-library/react";
import { HighlightedCode } from "../../src/ui/syntax/HighlightedCode";
import { highlightToHtml, getLanguageForPath } from "../../src/ui/syntax/highlight";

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

  it("never throws on a non-string language (honours its contract)", () => {
    // A caller could hand us a non-string (e.g. a bad map lookup). getLanguage
    // does language.toLowerCase() internally, so this must be caught.
    const bad = ((): string => Object as unknown as string)();
    expect(() => highlightToHtml("code", bad)).not.toThrow();
    expect(highlightToHtml("<b>", bad)).toBe("&lt;b&gt;");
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

  it("covers highlight.js common-bundle languages beyond the original set", () => {
    // ruby / php / csharp / go come from the common bundle, not the earlier
    // hand-picked list — proves we ship the full common set.
    expect(highlightToHtml("def f; end", "ruby")).toContain('class="hljs-keyword"');
    expect(highlightToHtml("<?php echo 1; ?>", "php")).toContain("hljs-");
    expect(highlightToHtml("using System;", "csharp")).toContain('class="hljs-keyword"');
    expect(highlightToHtml("package main", "go")).toContain('class="hljs-keyword"');
  });
});

describe("getLanguageForPath", () => {
  it("maps common extensions to languages", () => {
    expect(getLanguageForPath("src/app.ts")).toBe("typescript");
    expect(getLanguageForPath("/a/b/main.py")).toBe("python");
    expect(getLanguageForPath("Foo.java")).toBe("java");
    expect(getLanguageForPath("styles.scss")).toBe("scss");
    expect(getLanguageForPath("index.html")).toBe("xml");
    expect(getLanguageForPath("data.yml")).toBe("yaml");
    expect(getLanguageForPath("C:\\proj\\lib.rs")).toBe("rust");
  });

  it("recognizes extensionless / compound filenames", () => {
    expect(getLanguageForPath("Dockerfile")).toBe("dockerfile");
    expect(getLanguageForPath("path/to/Makefile")).toBe("makefile");
    expect(getLanguageForPath("CMakeLists.txt")).toBe("cmake");
  });

  it("returns undefined for unknown or missing extensions and dotfiles", () => {
    expect(getLanguageForPath("notes.xyz")).toBeUndefined();
    expect(getLanguageForPath("README")).toBeUndefined();
    expect(getLanguageForPath(".bashrc")).toBeUndefined();
    expect(getLanguageForPath("")).toBeUndefined();
  });

  it("never leaks Object.prototype members for names like constructor/__proto__", () => {
    // Plain-object map lookups would inherit these; the result must be a real
    // string or undefined, never a function/object (which would crash the
    // downstream highlighter).
    for (const p of ["constructor", "__proto__", "toString", "foo.constructor", "x.__proto__"]) {
      const lang = getLanguageForPath(p);
      expect(lang === undefined || typeof lang === "string").toBe(true);
    }
    expect(getLanguageForPath("constructor")).toBeUndefined();
    expect(getLanguageForPath("x.__proto__")).toBeUndefined();
  });
});
