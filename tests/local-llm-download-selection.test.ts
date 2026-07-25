import { describe, it, expect } from "vitest";
import { needsRedownload } from "../src/ui/local-model-download-selection";
import type { ResolvedArtifact } from "../src/local-llm/select-variant";

describe("needsRedownload", () => {
  it("flags a redownload when preferred sha256 differs from what's on disk", () => {
    expect(
      needsRedownload({ downloadedSha256: "a".repeat(64) }, { sha256: "b".repeat(64) } as ResolvedArtifact),
    ).toBe(true);
  });

  it("does not flag a redownload when preferred sha256 matches what's on disk", () => {
    expect(
      needsRedownload({ downloadedSha256: "a".repeat(64) }, { sha256: "a".repeat(64) } as ResolvedArtifact),
    ).toBe(false);
  });

  it("does not flag a redownload when nothing is on disk yet (initial download, not a redownload)", () => {
    expect(needsRedownload(null, { sha256: "a".repeat(64) } as ResolvedArtifact)).toBe(false);
  });
});
