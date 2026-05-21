// @vitest-environment jsdom
import { describe, it, expect, afterEach } from "vitest";
import { render, screen, cleanup } from "@testing-library/react";
import { CompactionSummaryCard, BranchSummaryCard } from "../../src/ui/renderers/SummaryCards";
import { SkillInvocationMessage } from "../../src/ui/renderers/SkillInvocationMessage";

afterEach(cleanup);

describe("CompactionSummaryCard", () => {
  it("renders summary text and token count", () => {
    render(<CompactionSummaryCard summary="Context compacted." tokensBefore={5000} />);
    expect(screen.getByText(/Context compacted/)).toBeDefined();
    expect(screen.getByText(/5000/)).toBeDefined();
  });
});

describe("BranchSummaryCard", () => {
  it("renders branch name and summary", () => {
    render(<BranchSummaryCard branchName="feature/x" summary="Branched to explore X." />);
    expect(screen.getByText(/feature\/x/)).toBeDefined();
    expect(screen.getByText(/explore X/)).toBeDefined();
  });
});

describe("SkillInvocationMessage", () => {
  it("renders skill name", () => {
    render(<SkillInvocationMessage skillName="brainstorming" argsText="new widget" />);
    expect(screen.getByText(/brainstorming/)).toBeDefined();
  });
});
