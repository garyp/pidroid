// tests/pi-coding-agent-config-stub.test.ts
//
// Verify our Vite alias stub exports the right hardcoded paths. This tests
// the stub module directly — it does NOT rely on Vite alias resolution
// (which would need integration coverage). The alias resolution is verified
// by the Android E2E in Task 5.7.

import { describe, it, expect } from "vitest";
import {
  getPackageDir,
  getDocsPath,
  getReadmePath,
  getExamplesPath,
} from "../src/stubs/pi-coding-agent-config";

describe("pi-coding-agent-config stub", () => {
  it("getPackageDir returns /assets/pi-coding-agent", () => {
    expect(getPackageDir()).toBe("/assets/pi-coding-agent");
  });

  it("getDocsPath returns /assets/pi-coding-agent/docs", () => {
    expect(getDocsPath()).toBe("/assets/pi-coding-agent/docs");
  });

  it("getReadmePath returns /assets/pi-coding-agent/README.md", () => {
    expect(getReadmePath()).toBe("/assets/pi-coding-agent/README.md");
  });

  it("getExamplesPath returns /assets/pi-coding-agent/examples", () => {
    expect(getExamplesPath()).toBe("/assets/pi-coding-agent/examples");
  });
});
