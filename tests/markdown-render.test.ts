import { describe, it, expect } from "vitest";
import { renderMarkdown } from "../src/ui/syntax/markdown";

describe("renderMarkdown — fenced code highlighting", () => {
  it("highlights a fenced javascript block into hljs token spans", () => {
    const html = renderMarkdown("```js\nconst x = 1;\n```");
    expect(html).toContain('<pre><code class="hljs">');
    expect(html).toContain('class="hljs-keyword"'); // const
    expect(html).toContain('class="hljs-number"'); // 1
  });

  it("highlights a second registered language (python) — proves the common set", () => {
    const html = renderMarkdown("```python\ndef f():\n    return 1\n```");
    expect(html).toContain('class="hljs-keyword"'); // def / return
  });

  it("resolves grammar aliases (ts → typescript, html → xml)", () => {
    expect(renderMarkdown("```ts\ntype A = number;\n```")).toContain('class="hljs-keyword"');
    expect(renderMarkdown("```html\n<div></div>\n```")).toContain('class="hljs-tag"');
  });

  it("falls back to escaped plain text for an unregistered language", () => {
    const html = renderMarkdown("```cobol\nMOVE X TO Y.\n```");
    expect(html).toContain('<pre><code class="hljs">');
    // No token spans were produced, but the code survives verbatim.
    expect(html).not.toContain("hljs-keyword");
    expect(html).toContain("MOVE X TO Y.");
  });

  it("escapes HTML inside a code block (no raw markup leaks through)", () => {
    const html = renderMarkdown("```js\nconst s = `</script><img onerror=x>`;\n```");
    expect(html).not.toContain("<img");
    expect(html).not.toContain("</script>");
    expect(html).toContain("&lt;");
  });

  it("leaves inline code spans unhighlighted (only fenced blocks get hljs)", () => {
    const html = renderMarkdown("use `const` here");
    expect(html).toContain("<code>const</code>");
    expect(html).not.toContain('<code class="hljs">');
  });

  it("still renders ordinary markdown (bold, headings)", () => {
    expect(renderMarkdown("**bold**")).toContain("<strong>bold</strong>");
    expect(renderMarkdown("# Title")).toContain("<h1>Title</h1>");
  });

  it("handles a partial fence mid-stream without throwing (unterminated block)", () => {
    // As a message streams in, the text can end inside an open code fence.
    // marked treats the unterminated fence as a code block to end-of-input;
    // it must highlight what's there so far and never throw.
    let html = "";
    expect(() => {
      html = renderMarkdown("Here:\n```js\nconst x = 1;\nconst y =");
    }).not.toThrow();
    expect(html).toContain('<pre><code class="hljs">');
    expect(html).toContain("const"); // partial code survives
  });
});
