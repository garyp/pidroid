// @vitest-environment jsdom
import { describe, it, expect, afterEach, vi } from "vitest";
import { render, cleanup } from "@testing-library/react";
import { Editor, type EditorApi } from "../src/ui/Editor";

afterEach(cleanup);

describe("Editor onEditorReady lifecycle", () => {
  it("calls onEditorReady with an EditorApi on mount", () => {
    const onEditorReady = vi.fn();
    render(<Editor onSend={() => {}} disabled={false} onEditorReady={onEditorReady} />);
    expect(onEditorReady).toHaveBeenCalledTimes(1);
    const api = onEditorReady.mock.calls[0]![0] as EditorApi;
    expect(typeof api.setText).toBe("function");
    expect(typeof api.clearText).toBe("function");
  });

  it("calls onEditorReady with null on unmount, so a parent-held ref can be cleared", () => {
    const onEditorReady = vi.fn();
    const { unmount } = render(
      <Editor onSend={() => {}} disabled={false} onEditorReady={onEditorReady} />,
    );
    onEditorReady.mockClear();
    unmount();
    expect(onEditorReady).toHaveBeenCalledTimes(1);
    expect(onEditorReady).toHaveBeenCalledWith(null);
  });
});
