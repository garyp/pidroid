/**
 * Smoke tests for OPFSResourceLoader — verifies it satisfies the
 * ResourceLoader interface and returns empty results when no resources
 * are present (replacing the former NullResourceLoader test).
 */
import { describe, expect, it, vi } from "vitest";

// Mock node-fs so the loader doesn't try to access OPFS in Node/vitest env.
vi.mock("../src/stubs/node-fs", () => ({
  existsSync: vi.fn().mockReturnValue(false),
  readFileSync: vi.fn(),
  readdirSync: vi.fn().mockReturnValue([]),
  mkdirSync: vi.fn(),
  writeFileSync: vi.fn(),
  primeSyncHandle: vi.fn().mockResolvedValue(undefined),
  initOPFSStub: vi.fn(),
}));

import { OPFSResourceLoader } from "../src/agent/opfs-resource-loader";

describe("OPFSResourceLoader (empty OPFS)", () => {
  const loader = new OPFSResourceLoader();

  it("getExtensions() returns empty arrays and a runtime", () => {
    const result = loader.getExtensions();
    expect(result.extensions).toEqual([]);
    expect(result.errors).toEqual([]);
    expect(result.runtime).toBeDefined();
  });

  it("getSkills() returns empty arrays", () => {
    const result = loader.getSkills();
    expect(result.skills).toEqual([]);
    expect(result.diagnostics).toEqual([]);
  });

  it("getPrompts() returns empty arrays", () => {
    const result = loader.getPrompts();
    expect(result.prompts).toEqual([]);
    expect(result.diagnostics).toEqual([]);
  });

  it("getThemes() returns empty arrays", () => {
    const result = loader.getThemes();
    expect(result.themes).toEqual([]);
    expect(result.diagnostics).toEqual([]);
  });

  it("getAgentsFiles() returns empty array", () => {
    const result = loader.getAgentsFiles();
    expect(result.agentsFiles).toEqual([]);
  });

  it("getSystemPrompt() returns undefined", () => {
    expect(loader.getSystemPrompt()).toBeUndefined();
  });

  it("getAppendSystemPrompt() returns empty array", () => {
    expect(loader.getAppendSystemPrompt()).toEqual([]);
  });

  it("extendResources() is a no-op", () => {
    expect(() => loader.extendResources({})).not.toThrow();
    expect(() => loader.extendResources({ skillPaths: [], promptPaths: [] })).not.toThrow();
  });

  it("reload() resolves without throwing", async () => {
    await expect(loader.reload()).resolves.toBeUndefined();
  });

  it("implements ResourceLoader interface (structurally)", () => {
    expect(typeof loader.getExtensions).toBe("function");
    expect(typeof loader.getSkills).toBe("function");
    expect(typeof loader.getPrompts).toBe("function");
    expect(typeof loader.getThemes).toBe("function");
    expect(typeof loader.getAgentsFiles).toBe("function");
    expect(typeof loader.getSystemPrompt).toBe("function");
    expect(typeof loader.getAppendSystemPrompt).toBe("function");
    expect(typeof loader.extendResources).toBe("function");
    expect(typeof loader.reload).toBe("function");
  });
});
