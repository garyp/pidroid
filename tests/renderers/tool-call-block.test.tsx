// @vitest-environment jsdom
import { describe, it, expect, afterEach } from "vitest";
import { render, screen, cleanup } from "@testing-library/react";
import { ToolCallBlock } from "../../src/ui/renderers/ToolCallBlock";

afterEach(cleanup);

describe("ToolCallBlock", () => {
  it("shows tool name", () => {
    render(<ToolCallBlock toolName="read" input="{}" status="pending" collapsed={false} onToggle={() => {}} />);
    expect(screen.getByText(/read/)).toBeDefined();
  });

  it("pending status shows info colour", () => {
    const { container } = render(
      <ToolCallBlock toolName="find_files" input="ls" status="pending" collapsed={false} onToggle={() => {}} />
    );
    expect(container.querySelector(".tool-status")?.getAttribute("style"))
      .toContain("var(--tool-pending)");
  });

  it("ok status shows ok colour", () => {
    const { container } = render(
      <ToolCallBlock toolName="find_files" input="ls" output="file.txt" status="ok" collapsed={false} onToggle={() => {}} />
    );
    expect(container.querySelector(".tool-status")?.getAttribute("style"))
      .toContain("var(--tool-ok)");
  });

  it("collapses input/output when collapsed", () => {
    render(<ToolCallBlock toolName="write" input="data" status="ok" collapsed={true} onToggle={() => {}} />);
    expect(screen.queryByText("data")).toBeNull();
  });

  it("shows renderCall override when provided", () => {
    render(<ToolCallBlock toolName="write" input="x" status="ok" collapsed={false} onToggle={() => {}} renderCall="writing /foo.ts" />);
    expect(screen.getByText("writing /foo.ts")).toBeDefined();
  });

  it("javascript tool shows the code, not a raw key:value dump", () => {
    const input = JSON.stringify({ code: "return 1 + 1;", timeout: 5000 });
    const { container } = render(
      <ToolCallBlock toolName="javascript" input={input} status="ok" collapsed={false} onToggle={() => {}} />,
    );
    // Code is syntax-highlighted (split across token spans), so assert on the
    // reconstructed textContent rather than a single-element text match.
    expect(container.querySelector(".tool-input")?.textContent).toContain("return 1 + 1;");
    expect(container.querySelector(".tool-input")?.textContent).not.toContain("code:");
  });

  it("javascript tool syntax-highlights the code (highlight.js token spans)", () => {
    const input = JSON.stringify({ code: "return 1 + 1;" });
    const { container } = render(
      <ToolCallBlock toolName="javascript" input={input} status="ok" collapsed={false} onToggle={() => {}} />,
    );
    // highlight.js emits hljs-* classed spans inside a `code.hljs` block.
    expect(container.querySelector(".tool-input code.hljs")).not.toBeNull();
    expect(container.querySelector(".tool-input .hljs-keyword")?.textContent).toBe("return");
    expect(container.querySelector(".tool-input .hljs-number")?.textContent).toBe("1");
  });

  it("write tool highlights content by the file's type", () => {
    const input = JSON.stringify({ path: "/src/app.py", content: "def f():\n    return 1" });
    const { container } = render(
      <ToolCallBlock toolName="write" input={input} status="ok" collapsed={false} onToggle={() => {}} />,
    );
    // Python content → hljs spans, and the path is still shown.
    expect(container.querySelector(".tool-input code.hljs")).not.toBeNull();
    expect(container.querySelector(".tool-input .hljs-keyword")?.textContent).toBe("def");
    expect(container.querySelector(".tool-input")?.textContent).toContain("/src/app.py");
  });

  it("write tool leaves content plain for an unknown file type", () => {
    const input = JSON.stringify({ path: "/notes.xyz", content: "just text" });
    const { container } = render(
      <ToolCallBlock toolName="write" input={input} status="ok" collapsed={false} onToggle={() => {}} />,
    );
    expect(container.querySelector(".tool-input code.hljs")).toBeNull();
    expect(container.querySelector(".tool-input")?.textContent).toContain("just text");
  });

  it("write tool accepts the file_path key too", () => {
    const input = JSON.stringify({ file_path: "/src/main.go", content: "package main" });
    const { container } = render(
      <ToolCallBlock toolName="write" input={input} status="ok" collapsed={false} onToggle={() => {}} />,
    );
    expect(container.querySelector(".tool-input .hljs-keyword")?.textContent).toBe("package");
  });

  it("read tool highlights its output by the read path's file type", () => {
    const input = JSON.stringify({ path: "/src/main.rs" });
    const { container } = render(
      <ToolCallBlock
        toolName="read"
        input={input}
        output={"fn main() {}"}
        status="ok"
        collapsed={false}
        onToggle={() => {}}
      />,
    );
    expect(container.querySelector(".tool-output code.hljs")).not.toBeNull();
    expect(container.querySelector(".tool-output .hljs-keyword")?.textContent).toBe("fn");
  });

  it("read tool leaves output plain when the input has no path or isn't JSON", () => {
    const { container: noPath } = render(
      <ToolCallBlock
        toolName="read"
        input={JSON.stringify({ limit: 10 })}
        output={"fn main() {}"}
        status="ok"
        collapsed={false}
        onToggle={() => {}}
      />,
    );
    expect(noPath.querySelector(".tool-output code.hljs")).toBeNull();
    expect(noPath.querySelector(".tool-output")?.textContent).toContain("fn main() {}");

    const { container: notJson } = render(
      <ToolCallBlock
        toolName="read"
        input={"not json at all"}
        output={"fn main() {}"}
        status="ok"
        collapsed={false}
        onToggle={() => {}}
      />,
    );
    expect(notJson.querySelector(".tool-output code.hljs")).toBeNull();
  });

  it("javascript tool shows the timeout when set", () => {
    const input = JSON.stringify({ code: "return 1;", timeout: 5000 });
    render(
      <ToolCallBlock toolName="javascript" input={input} status="ok" collapsed={false} onToggle={() => {}} />,
    );
    expect(screen.getByText(/timeout: 5000ms/)).toBeDefined();
  });

  it("renders stdout, stderr, and return value as distinct sections", () => {
    const { container } = render(
      <ToolCallBlock
        toolName="javascript"
        input={JSON.stringify({ code: "…" })}
        status="ok"
        collapsed={false}
        onToggle={() => {}}
        stdout="line out"
        stderr="line err"
        returnValue="42"
      />,
    );
    const stdout = container.querySelector(".tool-stdout");
    const stderr = container.querySelector(".tool-stderr");
    const ret = container.querySelector(".tool-returnvalue");
    expect(stdout?.textContent).toContain("line out");
    expect(stderr?.textContent).toContain("line err");
    expect(ret?.textContent).toContain("42");
    // All three still live inside the .tool-output container.
    const out = container.querySelector(".tool-output");
    expect(out?.textContent).toContain("line out");
    expect(out?.textContent).toContain("line err");
    expect(out?.textContent).toContain("42");
  });

  it("omits empty stdout/stderr sections but always shows a present return value", () => {
    const { container } = render(
      <ToolCallBlock
        toolName="javascript"
        input={JSON.stringify({ code: "…" })}
        status="ok"
        collapsed={false}
        onToggle={() => {}}
        stdout=""
        stderr=""
        returnValue="7"
      />,
    );
    expect(container.querySelector(".tool-stdout")).toBeNull();
    expect(container.querySelector(".tool-stderr")).toBeNull();
    expect(container.querySelector(".tool-returnvalue")?.textContent).toContain("7");
  });

  it("shows the streaming indicator while streaming and hides it otherwise", () => {
    const { container, rerender } = render(
      <ToolCallBlock
        toolName="javascript"
        input={JSON.stringify({ code: "…" })}
        status="pending"
        collapsed={false}
        onToggle={() => {}}
        stdout="partial"
        streaming
      />,
    );
    expect(container.querySelector(".tool-streaming")).not.toBeNull();

    rerender(
      <ToolCallBlock
        toolName="javascript"
        input={JSON.stringify({ code: "…" })}
        status="ok"
        collapsed={false}
        onToggle={() => {}}
        stdout="partial"
        streaming={false}
      />,
    );
    expect(container.querySelector(".tool-streaming")).toBeNull();
  });

  it("falls back to flat output (no structured sections) for non-javascript tools", () => {
    const { container } = render(
      <ToolCallBlock toolName="find_files" input="ls" output="file.txt" status="ok" collapsed={false} onToggle={() => {}} />,
    );
    expect(container.querySelector(".tool-stdout")).toBeNull();
    expect(container.querySelector(".tool-output")?.textContent).toContain("file.txt");
  });

  it("renders tool-result images via InlineImage when expanded", () => {
    render(
      <ToolCallBlock
        toolName="test_image"
        input="{}"
        output="done"
        status="ok"
        collapsed={false}
        onToggle={() => {}}
        images={[{ data: "AAAA", mimeType: "image/png" }]}
      />,
    );
    const img = document.querySelector(".msg-tool-call img") as HTMLImageElement | null;
    expect(img).not.toBeNull();
    expect(img!.getAttribute("src")).toBe("data:image/png;base64,AAAA");
  });

  it("does not render images when collapsed", () => {
    render(
      <ToolCallBlock
        toolName="test_image"
        input="{}"
        output="done"
        status="ok"
        collapsed={true}
        onToggle={() => {}}
        images={[{ data: "AAAA", mimeType: "image/png" }]}
      />,
    );
    expect(document.querySelector(".msg-tool-call img")).toBeNull();
  });

  it("renders an image-only result (no text output) when expanded", () => {
    render(
      <ToolCallBlock
        toolName="test_image"
        input="{}"
        status="ok"
        collapsed={false}
        onToggle={() => {}}
        images={[{ data: "BBBB", mimeType: "image/jpeg" }]}
      />,
    );
    const img = document.querySelector(".msg-tool-call img") as HTMLImageElement | null;
    expect(img).not.toBeNull();
    expect(img!.getAttribute("src")).toBe("data:image/jpeg;base64,BBBB");
  });
});
