// @vitest-environment jsdom
import { describe, it, expect, afterEach } from "vitest";
import { render, screen, cleanup } from "@testing-library/react";
import { WorkingIndicator } from "../src/ui/WorkingIndicator";

afterEach(cleanup);

describe("WorkingIndicator", () => {
  it("renders nothing when not streaming", () => {
    const { container } = render(<WorkingIndicator streaming={false} message={undefined} />);
    expect(container.firstChild).toBeNull();
  });

  it("renders default message when streaming with no override", () => {
    render(<WorkingIndicator streaming={true} message={undefined} />);
    expect(screen.getByText(/thinking/i)).toBeDefined();
  });

  it("renders custom message when set", () => {
    render(<WorkingIndicator streaming={true} message="searching codebase…" />);
    expect(screen.getByText("searching codebase…")).toBeDefined();
  });
});
