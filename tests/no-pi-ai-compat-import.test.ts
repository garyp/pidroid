import { describe, it, expect } from "vitest";
import { execSync } from "node:child_process";

describe("no-pi-ai-compat-import", () => {
  it("no source imports @earendil-works/pi-ai/compat", () => {
    let hits = "";
    try {
      hits = execSync("grep -rn \"pi-ai/compat\" src/ tests/ --include=*.ts --include=*.tsx", {
        encoding: "utf8",
      });
    } catch {
      hits = ""; // grep exits 1 when no match — that's the passing case
    }
    expect(hits.trim()).toBe("");
  });
});
