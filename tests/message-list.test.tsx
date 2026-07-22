// @vitest-environment jsdom
import { describe, it, expect, afterEach } from "vitest";
import { render, screen, cleanup } from "@testing-library/react";
import { MessageList } from "../src/ui/MessageList";
import type { ChatEntry } from "../src/ui/MessageList";

afterEach(cleanup);

describe("MessageList", () => {
  it("renders user entry", () => {
    const entries: ChatEntry[] = [{ id: "1", kind: "user", text: "hello" }];
    render(<MessageList entries={entries} />);
    expect(screen.getByText("hello")).toBeDefined();
  });

  it("renders assistant entry", () => {
    const entries: ChatEntry[] = [{ id: "1", kind: "assistant", text: "hi there", complete: true }];
    render(<MessageList entries={entries} />);
    expect(screen.getByText("hi there")).toBeDefined();
  });

  it("renders multiple entries in order", () => {
    const entries: ChatEntry[] = [
      { id: "1", kind: "user", text: "first" },
      { id: "2", kind: "user", text: "second" },
    ];
    render(<MessageList entries={entries} />);
    const items = screen.getAllByRole("listitem");
    expect(items[0].textContent).toContain("first");
    expect(items[1].textContent).toContain("second");
  });

  it("renders unknown kind as fallback", () => {
    // Cast to satisfy TS — tests the runtime fallback for unrecognised future kinds
    const entries = [{ id: "1", kind: "totally_unknown_kind_xyz" }] as unknown as ChatEntry[];
    render(<MessageList entries={entries} />);
    expect(screen.getByText(/totally_unknown_kind_xyz/)).toBeDefined();
  });

  it("renders diff entry via DiffBlock", () => {
    const entries: ChatEntry[] = [{ id: "1", kind: "diff", before: "hello world", after: "hello earth", path: "file.ts" }];
    render(<MessageList entries={entries} />);
    // DiffBlock renders the diff-body with word segments
    expect(screen.getByText(/world/)).toBeDefined();
    expect(screen.getByText(/earth/)).toBeDefined();
  });

  it("renders list container with role=list", () => {
    const entries: ChatEntry[] = [{ id: "1", kind: "user", text: "hi" }];
    render(<MessageList entries={entries} />);
    expect(screen.getByRole("list")).toBeDefined();
  });

  it("renders a cache_miss_notice entry via CacheMissNoticeCard", () => {
    render(
      <MessageList
        entries={[
          { id: "cm1", kind: "cache_miss_notice", missedTokens: 8000, missedCost: 0.03, idleMs: 100, modelChanged: false },
        ]}
      />,
    );
    const el = document.querySelector(".msg-cache-miss");
    expect(el?.textContent).toMatch(/cache miss/i);
  });

  it("passes tool_call images through to the rendered tool card", () => {
    render(
      <MessageList
        entries={[
          {
            id: "t1",
            kind: "tool_call",
            toolName: "test_image",
            input: "{}",
            status: "ok",
            collapsed: false,
            images: [{ data: "CCCC", mimeType: "image/png" }],
          },
        ]}
      />,
    );
    const img = document.querySelector(".msg-tool-call img") as HTMLImageElement | null;
    expect(img?.getAttribute("src")).toBe("data:image/png;base64,CCCC");
  });
});
