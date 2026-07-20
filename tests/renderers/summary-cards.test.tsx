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

  it("shows the context: X → Y estimate when estimatedTokensAfter is present", () => {
    render(
      <CompactionSummaryCard
        summary="Context compacted."
        tokensBefore={5000}
        estimatedTokensAfter={1200}
        reason="threshold"
      />,
    );
    expect(screen.getByText(/context: 5000 → 1200/)).toBeDefined();
  });

  it("labels a manual /compact as (manual)", () => {
    render(
      <CompactionSummaryCard summary="Context compacted." tokensBefore={5000} reason="manual" />,
    );
    expect(screen.getByText(/\(manual\)/)).toBeDefined();
  });

  it("labels a threshold auto-compaction as (auto)", () => {
    render(
      <CompactionSummaryCard summary="Context compacted." tokensBefore={5000} reason="threshold" />,
    );
    expect(screen.getByText(/\(auto\)/)).toBeDefined();
  });

  it("labels an overflow compaction that will retry as (overflow, retrying)", () => {
    render(
      <CompactionSummaryCard
        summary="Context compacted."
        tokensBefore={5000}
        reason="overflow"
        willRetry={true}
      />,
    );
    expect(screen.getByText(/\(overflow, retrying\)/)).toBeDefined();
  });

  it("labels an overflow compaction with no retry as (overflow)", () => {
    render(
      <CompactionSummaryCard
        summary="Context compacted."
        tokensBefore={5000}
        reason="overflow"
        willRetry={false}
      />,
    );
    expect(screen.getByText(/\(overflow\)/)).toBeDefined();
  });

  it("omits the reason label when reason is not provided", () => {
    render(<CompactionSummaryCard summary="Context compacted." tokensBefore={5000} />);
    expect(screen.queryByText(/\(manual\)|\(auto\)|\(overflow/)).toBeNull();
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
